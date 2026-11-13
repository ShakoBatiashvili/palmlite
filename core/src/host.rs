//! The [`CoreHost`] object Swift owns, and the state shared by server tasks.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, watch};

use crate::api::{ConnectedDevice, HostConfig, HostDelegate, HostError, HostEvent, LinkHost, PairingInfo};
use crate::auth::{self, Pairing, TrustStore, TrustedDevice};
use crate::input::{Command, InputEngine, Interrupts, LayoutMap, Notice, SessionId, Tuning};
use crate::protocol::{Features, KeyboardLayout, NoticeLevel, ServerMessage, VolumeState};
use crate::{server, tls};

pub(crate) enum Outgoing {
    Message(ServerMessage),
    Close { reason: String, reconnect: bool },
}

pub(crate) const STOPPED_SHARING: &str = "The Mac stopped sharing.";

pub(crate) struct LiveSession {
    pub info: ConnectedDevice,
    pub tx: mpsc::UnboundedSender<Outgoing>,
}

pub(crate) struct State {
    pub trust: TrustStore,
    pub pairing: Pairing,
    pub layout: Option<KeyboardLayout>,
    pub volume: Option<VolumeState>,
    pub paused: bool,
    pub caps_lock: bool,
    pub sessions: HashMap<SessionId, LiveSession>,
}

pub(crate) struct Shared {
    pub config: RwLock<HostConfig>,
    pub delegate: Arc<dyn HostDelegate>,
    pub engine: Mutex<Sender<Command>>,
    pub interrupts: Arc<Interrupts>,
    /// The trusted-device file revision written last; see [`Shared::save_trust`].
    trust_written: Mutex<u64>,
    /// Open connections per address; see `server::ConnectionSlot`.
    pub connections: Mutex<HashMap<IpAddr, usize>>,
    state: Mutex<State>,
    pub tls: RwLock<Option<Arc<tls::Identity>>>,
    pub port: AtomicU16,
    next_id: AtomicU64,
    pub permission: Box<dyn Fn() -> bool + Send + Sync>,
}

impl Shared {
    pub(crate) fn new(
        config: HostConfig,
        delegate: Arc<dyn HostDelegate>,
        engine: &InputEngine,
        permission: Box<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        let dir = data_dir(&config);
        let trust = TrustStore::load(dir.as_ref().map(|d| d.join("devices.json")));
        Self {
            config: RwLock::new(config),
            delegate,
            engine: Mutex::new(engine.sender()),
            interrupts: engine.interrupts(),
            trust_written: Mutex::new(0),
            connections: Mutex::new(HashMap::new()),
            state: Mutex::new(State {
                trust,
                pairing: Pairing::new(Instant::now()),
                layout: None,
                volume: None,
                paused: false,
                caps_lock: false,
                sessions: HashMap::new(),
            }),
            tls: RwLock::new(None),
            port: AtomicU16::new(0),
            next_id: AtomicU64::new(1),
            permission,
        }
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn config(&self) -> HostConfig {
        self.config.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn engine(&self, command: Command) {
        let _ = self.engine.lock().unwrap_or_else(|p| p.into_inner()).send(command);
    }

    /// Call the delegate. Never call this while holding the state lock.
    pub fn emit(&self, event: HostEvent) {
        self.delegate.on_event(event);
    }

    pub fn broadcast(&self, message: ServerMessage) {
        for session in self.state().sessions.values() {
            let _ = session.tx.send(Outgoing::Message(message.clone()));
        }
    }

    pub fn send_to(&self, session: SessionId, message: ServerMessage) {
        if let Some(live) = self.state().sessions.get(&session) {
            let _ = live.tx.send(Outgoing::Message(message));
        }
    }

    /// Write changes to the trusted devices. Saving syncs to disk, so call it
    /// after the state lock is released, never while holding it.
    pub fn save_trust(&self) {
        let pending = self.state().trust.pending_save();
        if let Some(save) = pending {
            let revision = save.revision();
            if !save.write(&self.trust_written) {
                // Housekeeping tries again, so a device paired while the disk
                // was full isn't forgotten when PalmLite next opens.
                self.state().trust.save_failed(revision);
            }
        }
    }

    pub fn trust_unsaved(&self) -> bool {
        self.state().trust.unsaved()
    }

    /// Forget devices that haven't connected for too long. Returns whether
    /// any were removed.
    pub fn prune_trust(&self) -> bool {
        let removed = self.state().trust.prune_expired(auth::unix_now());
        if removed {
            self.save_trust();
            self.emit(HostEvent::DevicesChanged);
        }
        removed
    }

    pub fn features(&self) -> Features {
        // The control channel only exists over TLS.
        Features { secure: true, permission: (self.permission)() }
    }

    pub fn data_dir(&self) -> Option<PathBuf> {
        data_dir(&self.config())
    }

    fn notice(&self, notice: Notice) {
        let (session, code, message) = match notice {
            Notice::CapsLock(on) => {
                self.state().caps_lock = on;
                self.broadcast(ServerMessage::CapsLock { on });
                return;
            }
            Notice::SecureInput(session) => (
                session,
                "secureInput",
                "A password field on the Mac is blocking typed input. Click outside it or type on the Mac.",
            ),
            Notice::NoPermission(session) => {
                (session, "permission", "PalmLite needs Accessibility permission on the Mac to control it.")
            }
        };
        self.send_to(
            session,
            ServerMessage::Notice { level: NoticeLevel::Warning, code: code.into(), message: message.into() },
        );
        if matches!(notice, Notice::NoPermission(_)) {
            self.emit(HostEvent::Notice { message: message.into() });
        }
    }
}

fn data_dir(config: &HostConfig) -> Option<PathBuf> {
    (!config.data_dir.is_empty()).then(|| PathBuf::from(&config.data_dir))
}

/// Interfaces that VPNs and mesh networks create on macOS: WireGuard and
/// most VPN apps use `utun`, ZeroTier uses `feth`.
const VPN_INTERFACES: [&str; 8] = ["utun", "ipsec", "ppp", "tun", "tap", "wg", "zt", "feth"];
/// Apple's peer-to-peer links (AirDrop, Sidecar). Devices there aren't on
/// the Mac's network, only nearby.
const PEER_TO_PEER_INTERFACES: [&str; 2] = ["awdl", "llw"];

fn is_vpn(name: &str) -> bool {
    VPN_INTERFACES.iter().any(|prefix| name.starts_with(prefix))
}

fn is_peer_to_peer(name: &str) -> bool {
    PEER_TO_PEER_INTERFACES.iter().any(|prefix| name.starts_with(prefix))
}

/// IPv4 addresses a phone might reach, Wi-Fi and Ethernet first.
pub fn lan_addresses() -> Vec<IpAddr> {
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut found: Vec<(u8, IpAddr)> = interfaces
        .into_iter()
        .filter(|iface| !iface.is_loopback() && !is_vpn(&iface.name) && !is_peer_to_peer(&iface.name))
        .filter_map(|iface| {
            let IpAddr::V4(v4) = iface.ip() else { return None };
            if v4.is_link_local() || v4.is_unspecified() {
                return None;
            }
            let rank = if iface.name.starts_with("en") { 0 } else { 1 };
            Some((rank, IpAddr::V4(v4)))
        })
        .collect();
    found.sort();
    found.dedup_by_key(|(_, ip)| *ip);
    found.into_iter().map(|(_, ip)| ip).collect()
}

/// A network the Mac is directly attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Network {
    pub addr: IpAddr,
    pub prefix: u8,
}

/// The subnets of the Mac's own Wi-Fi and Ethernet interfaces. VPN and
/// peer-to-peer interfaces are left out on purpose.
pub(crate) fn local_networks() -> Vec<Network> {
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    interfaces
        .into_iter()
        .filter(|iface| !iface.is_loopback() && !is_vpn(&iface.name) && !is_peer_to_peer(&iface.name))
        .map(|iface| match iface.addr {
            if_addrs::IfAddr::V4(v4) => Network { addr: IpAddr::V4(v4.ip), prefix: v4.prefixlen },
            if_addrs::IfAddr::V6(v6) => Network { addr: IpAddr::V6(v6.ip), prefix: v6.prefixlen },
        })
        .collect()
}

fn same_subnet(a: IpAddr, b: IpAddr, prefix: u8) -> bool {
    match (a, b) {
        (IpAddr::V4(a), IpAddr::V4(b)) if (8..=32).contains(&prefix) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
            u32::from(a) & mask == u32::from(b) & mask
        }
        (IpAddr::V6(a), IpAddr::V6(b)) if (32..=128).contains(&prefix) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0);
            a.to_bits() & mask == b.to_bits() & mask
        }
        // Absurdly wide netmasks would let in the whole internet.
        _ => false,
    }
}

/// Only devices on the same Wi-Fi or Ethernet subnet as the Mac (or the Mac
/// itself) may connect. Anything routed in from elsewhere (a VPN, a port
/// forward that keeps the sender's address) is refused before a byte is read.
///
/// IPv6 is refused outright (the server only listens on IPv4 anyway): link-
/// local addresses look the same whether they arrive over Wi-Fi, AirDrop's
/// `awdl0` or a VPN's `utun`, and the certificate can't name IPv6 addresses.
pub(crate) fn peer_allowed(peer: IpAddr, networks: &[Network]) -> bool {
    let peer = peer.to_canonical();
    if peer.is_loopback() {
        return true;
    }
    if !peer.is_ipv4() || peer.is_unspecified() || peer.is_multicast() {
        return false;
    }
    networks.iter().any(|net| same_subnet(peer, net.addr.to_canonical(), net.prefix))
}

/// Identifies the network the Mac is on: each IPv4 address with its subnet,
/// and each routable IPv6 prefix. IPv6 interface identifiers are left out, so
/// rotating privacy addresses don't count as a change, but a network with the
/// same IPv4 setup and a different IPv6 prefix does.
pub(crate) fn network_fingerprint_of(networks: &[Network]) -> Vec<String> {
    let mut parts: Vec<String> = networks
        .iter()
        .filter_map(|net| match net.addr {
            IpAddr::V4(v4) => Some(format!("{v4}/{}", net.prefix)),
            IpAddr::V6(v6) => {
                let link_local = v6.segments()[0] & 0xffc0 == 0xfe80;
                if link_local || v6.is_loopback() || !(1..=128).contains(&net.prefix) {
                    return None;
                }
                let mask = u128::MAX.checked_shl(128 - u32::from(net.prefix)).unwrap_or(0);
                Some(format!("{}/{}", std::net::Ipv6Addr::from(v6.to_bits() & mask), net.prefix))
            }
        })
        .collect();
    parts.sort();
    parts.dedup();
    parts
}

/// The current [`network_fingerprint_of`] the Mac's Wi-Fi and Ethernet
/// networks. The app turns phone control off when it changes.
#[uniffi::export]
pub fn network_fingerprint() -> Vec<String> {
    network_fingerprint_of(&local_networks())
}

struct Running {
    runtime: tokio::runtime::Runtime,
    shutdown: watch::Sender<bool>,
}

/// The PalmLite host: owns the input engine and the local server.
#[derive(uniffi::Object)]
pub struct CoreHost {
    shared: Arc<Shared>,
    _engine: Option<InputEngine>,
    running: Mutex<Option<Running>>,
}

impl CoreHost {
    pub(crate) fn with_shared(shared: Arc<Shared>, engine: Option<InputEngine>) -> Self {
        Self { shared, _engine: engine, running: Mutex::new(None) }
    }

    fn running(&self) -> MutexGuard<'_, Option<Running>> {
        self.running.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn close_sessions(&self, reason: &str, reconnect: bool) {
        let sessions: Vec<_> = self.shared.state().sessions.values().map(|s| s.tx.clone()).collect();
        for tx in sessions {
            let _ = tx.send(Outgoing::Close { reason: reason.into(), reconnect });
        }
    }

    fn close_device(&self, device_id: &str, reason: &str) {
        let sessions: Vec<_> = self
            .shared
            .state()
            .sessions
            .values()
            .filter(|s| s.info.device_id == device_id)
            .map(|s| s.tx.clone())
            .collect();
        for tx in sessions {
            let _ = tx.send(Outgoing::Close { reason: reason.into(), reconnect: false });
        }
    }
}

type Notify = Box<dyn Fn(Notice) + Send>;
type Permission = Box<dyn Fn() -> bool + Send + Sync>;

impl CoreHost {
    fn build(
        config: HostConfig,
        delegate: Arc<dyn HostDelegate>,
        engine: impl FnOnce(Notify) -> (InputEngine, Permission),
    ) -> Arc<Self> {
        let slot: Arc<OnceLock<Weak<Shared>>> = Arc::new(OnceLock::new());
        let notify_slot = slot.clone();
        let notify: Notify = Box::new(move |notice: Notice| {
            if let Some(shared) = notify_slot.get().and_then(Weak::upgrade) {
                shared.notice(notice);
            }
        });
        let (engine, permission) = engine(notify);
        let shared = Arc::new(Shared::new(config, delegate, &engine, permission));
        let _ = slot.set(Arc::downgrade(&shared));
        Arc::new(Self::with_shared(shared, Some(engine)))
    }

    /// A host that logs input instead of posting it (development and demos).
    pub fn dry_run(config: HostConfig, delegate: Arc<dyn HostDelegate>) -> Arc<Self> {
        Self::build(config, delegate, |notify| {
            (InputEngine::spawn(crate::input::LogSink::default, notify), Box::new(|| true))
        })
    }
}

#[uniffi::export]
impl CoreHost {
    #[uniffi::constructor]
    pub fn new(config: HostConfig, delegate: Arc<dyn HostDelegate>) -> Arc<Self> {
        #[cfg(target_os = "macos")]
        return Self::build(config, delegate, |notify| {
            (
                InputEngine::spawn(crate::input::mac::MacSink::new, notify),
                Box::new(crate::input::mac::has_post_permission),
            )
        });
        #[cfg(not(target_os = "macos"))]
        Self::dry_run(config, delegate)
    }

    /// Start serving. Returns the port in use.
    pub fn start(&self) -> Result<u16, HostError> {
        let mut running = self.running();
        if running.is_some() {
            return Ok(self.shared.port.load(Ordering::Relaxed));
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("palmlite-net")
            .enable_all()
            .build()
            .map_err(|e| {
                let message = format!("could not start the network runtime: {e}");
                self.shared.emit(HostEvent::Failed { message: message.clone() });
                HostError::new(message)
            })?;
        let (shutdown, shutdown_rx) = watch::channel(false);
        let shared = self.shared.clone();
        let (port, taken) = runtime.block_on(server::start(shared, shutdown_rx)).map_err(|e| {
            let message = e.to_string();
            self.shared.emit(HostEvent::Failed { message: message.clone() });
            HostError::new(message)
        })?;
        *running = Some(Running { runtime, shutdown });
        drop(running);
        // A code shown before phone control was last turned off (or before
        // the Mac slept, which stops its clock) must never work again.
        self.shared.state().pairing.rotate(Instant::now());
        self.shared.emit(HostEvent::Started { port, preferred_port_taken: taken });
        Ok(port)
    }

    pub fn stop(&self) {
        let Some(running) = self.running().take() else {
            return;
        };
        self.close_sessions(STOPPED_SHARING, true);
        let _ = running.shutdown.send(true);
        // Give sessions a moment to send their goodbye frames.
        std::thread::sleep(Duration::from_millis(100));
        running.runtime.shutdown_timeout(Duration::from_secs(1));
        // Session tasks may have been dropped mid-flight; release their input.
        let ids: Vec<SessionId> = self.shared.state().sessions.drain().map(|(id, _)| id).collect();
        for id in ids {
            self.shared.interrupts.end(id);
            self.shared.engine(Command::EndSession(id));
        }
        self.shared.emit(HostEvent::Stopped);
        self.shared.emit(HostEvent::SessionsChanged);
    }

    pub fn is_running(&self) -> bool {
        self.running().is_some()
    }

    pub fn update_config(&self, config: HostConfig) {
        let previous = self.shared.config();
        *self.shared.config.write().unwrap_or_else(|p| p.into_inner()) = config.clone();
        if previous.link_host != config.link_host || previous.host_name != config.host_name {
            self.shared.emit(HostEvent::PairingChanged);
        }
    }

    pub fn pairing_info(&self) -> PairingInfo {
        let config = self.shared.config();
        let port = self.shared.port.load(Ordering::Relaxed);
        let addresses = lan_addresses();
        let ip = addresses.first().map(IpAddr::to_string).unwrap_or_else(|| "127.0.0.1".into());
        let host = config.host_name.trim().trim_end_matches('.').to_string();
        let link_host = match config.link_host {
            LinkHost::IpAddress => ip,
            LinkHost::HostName if !host.is_empty() => host,
            LinkHost::HostName => ip,
        };
        let secure_address = format!("https://{link_host}:{port}");
        let mut state = self.shared.state();
        let now = Instant::now();
        state.pairing.refresh(now);
        let info = PairingInfo {
            link: format!("{secure_address}/#pair={}", state.pairing.code()),
            setup_link: format!("http://{link_host}:{port}/"),
            secure_address,
            expires_in_secs: state.pairing.expires_in(now).as_secs() as u32,
            port,
            addresses: addresses.iter().map(IpAddr::to_string).collect(),
            ca_fingerprint: String::new(),
        };
        drop(state);
        let fingerprint = self
            .shared
            .tls
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|id| id.ca_fingerprint.clone())
            .unwrap_or_default();
        PairingInfo { ca_fingerprint: fingerprint, ..info }
    }

    /// Invalidate the current QR code.
    pub fn renew_pairing(&self) {
        self.shared.state().pairing.rotate(Instant::now());
        self.shared.emit(HostEvent::PairingChanged);
    }

    pub fn connected_devices(&self) -> Vec<ConnectedDevice> {
        let mut list: Vec<_> = self.shared.state().sessions.values().map(|s| s.info.clone()).collect();
        list.sort_by_key(|d| d.connected_at);
        list
    }

    pub fn trusted_devices(&self) -> Vec<TrustedDevice> {
        self.shared.prune_trust();
        self.shared
            .state()
            .trust
            .devices()
            .into_iter()
            .map(|d| TrustedDevice { name: auth::visible_name(&d.name), ..d })
            .collect()
    }

    pub fn forget_device(&self, id: String) {
        let removed = self.shared.state().trust.remove(&id);
        self.shared.save_trust();
        self.close_device(&id, "This device was removed on the Mac. Pair again to reconnect.");
        if removed {
            self.shared.emit(HostEvent::DevicesChanged);
        }
    }

    pub fn forget_all_devices(&self) {
        self.shared.state().trust.clear();
        self.shared.save_trust();
        self.close_sessions("All devices were removed on the Mac. Pair again to reconnect.", false);
        self.shared.emit(HostEvent::DevicesChanged);
    }

    pub fn rename_device(&self, id: String, name: String) {
        let renamed = {
            let mut state = self.shared.state();
            let renamed = state.trust.rename(&id, &name);
            if renamed {
                let shown = auth::visible_name(&state.trust.name(&id).unwrap_or_default());
                for session in state.sessions.values_mut().filter(|s| s.info.device_id == id) {
                    session.info.name = shown.clone();
                }
            }
            renamed
        };
        self.shared.save_trust();
        if renamed {
            self.shared.emit(HostEvent::DevicesChanged);
            self.shared.emit(HostEvent::SessionsChanged);
        }
    }

    pub fn disconnect(&self, session: u64) {
        if let Some(live) = self.shared.state().sessions.get(&session) {
            let _ = live.tx.send(Outgoing::Close { reason: "Disconnected from the Mac.".into(), reconnect: false });
        }
    }

    /// Ignore all input from devices until resumed. Held keys are released.
    pub fn set_paused(&self, paused: bool) {
        {
            let mut state = self.shared.state();
            if state.paused == paused {
                return;
            }
            state.paused = paused;
        }
        self.shared.interrupts.set_paused(paused);
        self.shared.engine(Command::SetPaused(paused));
        self.shared.broadcast(ServerMessage::Paused { paused });
    }

    pub fn is_paused(&self) -> bool {
        self.shared.state().paused
    }

    /// The Mac's active keyboard layout changed.
    pub fn set_layout(&self, layout: KeyboardLayout) {
        self.shared.engine(Command::Layout(LayoutMap::from_layout(&layout)));
        self.shared.state().layout = Some(layout.clone());
        self.shared.broadcast(ServerMessage::Layout { layout });
    }

    pub fn set_volume_state(&self, value: f32, muted: bool) {
        let volume = VolumeState { value: value.clamp(0.0, 1.0), muted };
        {
            let mut state = self.shared.state();
            if state.volume == Some(volume) {
                return;
            }
            state.volume = Some(volume);
        }
        self.shared.broadcast(ServerMessage::Volume(volume));
    }

    pub fn clear_volume_state(&self) {
        if self.shared.state().volume.take().is_some() {
            self.shared.broadcast(ServerMessage::VolumeUnavailable);
        }
    }

    pub fn set_input_timing(&self, repeat_delay_ms: u32, repeat_interval_ms: u32, double_click_ms: u32) {
        let defaults = Tuning::default();
        let ms = |v: u32, lo: u64, hi: u64| Duration::from_millis((v as u64).clamp(lo, hi));
        self.shared.engine(Command::Tuning(Tuning {
            key_repeat_delay: ms(repeat_delay_ms, 100, 3_000),
            key_repeat_interval: ms(repeat_interval_ms, 15, 2_000),
            double_click_interval: ms(double_click_ms, 150, 5_000),
            ..defaults
        }));
    }

    /// Accessibility permission was granted or revoked.
    pub fn permission_changed(&self) {
        self.shared.broadcast(ServerMessage::Features { features: self.shared.features() });
    }

    /// The CA certificate (DER) to install on devices for trusted HTTPS.
    pub fn ca_certificate(&self) -> Vec<u8> {
        self.shared
            .tls
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|id| id.ca_der.clone())
            .unwrap_or_default()
    }
}

impl Drop for CoreHost {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(addr: &str, prefix: u8) -> Network {
        Network { addr: addr.parse().unwrap(), prefix }
    }

    #[test]
    fn only_peers_on_the_macs_own_subnets_may_connect() {
        let home = [net("192.168.1.10", 24), net("fe80::1c2:3ff:fe4a:5b6c", 64), net("2001:db8:5:6::10", 64)];
        for ok in ["192.168.1.42", "::ffff:192.168.1.42", "127.0.0.1", "::1"] {
            assert!(peer_allowed(ok.parse().unwrap(), &home), "{ok}");
        }
        for bad in [
            // IPv6 isn't served at all: link-local peers can arrive over
            // AirDrop (awdl0) or a VPN's utun with no way to tell them apart.
            "fe80::aa:bb",
            "2001:db8:5:6::99",
            "192.168.2.42",
            "10.0.0.5",
            "8.8.8.8",
            "100.101.2.3",
            "2001:db8:5:7::99",
            "2a00:1450:4001::1",
            "0.0.0.0",
            "::",
            "224.0.0.1",
        ] {
            assert!(!peer_allowed(bad.parse().unwrap(), &home), "{bad}");
        }
        assert!(!peer_allowed("192.168.1.42".parse().unwrap(), &[]), "no networks, no peers");
    }

    #[test]
    fn absurd_netmasks_never_open_the_door() {
        assert!(!peer_allowed("8.8.8.8".parse().unwrap(), &[net("192.168.1.10", 0)]));
        assert!(!peer_allowed("9.9.9.9".parse().unwrap(), &[net("10.0.0.1", 4)]));
        assert!(!peer_allowed("2a00::1".parse().unwrap(), &[net("2001:db8::1", 0)]));
        assert!(peer_allowed("192.168.1.10".parse().unwrap(), &[net("192.168.1.10", 32)]));
    }

    #[test]
    fn the_network_fingerprint_changes_with_the_network_not_with_privacy_addresses() {
        let home = [net("192.168.1.10", 24), net("2001:db8:5:6::aaaa", 64), net("fe80::1", 64)];
        let rotated = [net("192.168.1.10", 24), net("2001:db8:5:6::bbbb", 64), net("fe80::2", 64)];
        assert_eq!(network_fingerprint_of(&home), ["192.168.1.10/24", "2001:db8:5:6::/64"]);
        assert_eq!(network_fingerprint_of(&home), network_fingerprint_of(&rotated), "IPv6 privacy addresses rotate");
        // Same IPv4 setup, different network: the IPv6 prefix tells them apart.
        let cafe = [net("192.168.1.10", 24), net("2001:db8:99:1::aaaa", 64)];
        assert_ne!(network_fingerprint_of(&home), network_fingerprint_of(&cafe));
        let other_mask = [net("192.168.1.10", 16)];
        assert_ne!(network_fingerprint_of(&home[..1]), network_fingerprint_of(&other_mask));
        assert!(network_fingerprint_of(&[]).is_empty());
    }

    #[test]
    fn vpn_and_peer_to_peer_interfaces_are_not_local_networks() {
        assert!(is_vpn("utun3") && is_vpn("wg0") && is_vpn("ipsec0"));
        assert!(is_peer_to_peer("awdl0") && is_peer_to_peer("llw0"));
        assert!(!is_vpn("en0") && !is_peer_to_peer("en0") && !is_vpn("bridge100"));
    }
}
