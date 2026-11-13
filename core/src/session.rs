//! One WebSocket connection from a device: authentication, then the control
//! loop that turns messages into input.

use std::collections::VecDeque;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};
use std::time::{Duration, Instant};

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::api::{ConnectedDevice, HostEvent};
use crate::auth::{self, Verdict};
use crate::host::{LiveSession, Outgoing, STOPPED_SHARING, Shared};
use crate::input::{Command, GestureKind, Input, SessionId, TypeMode};
use crate::keycodes::{MAX_KEYCODE, mods};
use crate::protocol::{
    AuthRequest, ClientMessage, DenyReason, DeviceInfo, HostInfo, NoticeLevel, PROTOCOL_VERSION, ServerMessage,
    TextMode, binary,
};

const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// Clients ping every two seconds; a connection silent this long is dead
/// (e.g. the phone locked or left Wi-Fi without closing the socket).
const DEAD_AFTER: Duration = Duration::from_secs(8);
/// Text typed from the phone in one message. Typing is key by key, so more
/// than this would only queue up minutes of typing on the Mac.
pub(crate) const MAX_TEXT: usize = 4 * 1024;
/// Text a device may have waiting to be typed. Typing key by key is slow, so
/// without this a phone could queue text faster than the Mac types it, using
/// memory and typing on long after it stopped sending.
pub(crate) const MAX_QUEUED_TEXT: usize = 16 * 1024;
const MAX_IN_FLIGHT: usize = 4;
/// A device that stops reading would otherwise block the session loop, and
/// with it heartbeats, Disconnect and shutdown.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

type WsSink<S> = SplitSink<WebSocketStream<S>, Message>;
type WsStream<S> = SplitStream<WebSocketStream<S>>;

async fn send<S: AsyncRead + AsyncWrite + Unpin>(sink: &mut WsSink<S>, message: &ServerMessage) -> bool {
    match serde_json::to_string(message) {
        Ok(json) => matches!(timeout(SEND_TIMEOUT, sink.send(Message::text(json))).await, Ok(Ok(()))),
        Err(_) => true,
    }
}

async fn close<S: AsyncRead + AsyncWrite + Unpin>(sink: &mut WsSink<S>, message: ServerMessage) {
    if send(sink, &message).await {
        let _ = timeout(SEND_TIMEOUT, sink.close()).await;
    }
}

/// The next text message, answering transport-level pings on the way.
async fn next_message<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut WsStream<S>,
) -> Option<Result<ClientMessage, ()>> {
    loop {
        match stream.next().await? {
            Ok(Message::Text(text)) => return Some(serde_json::from_str(&text).map_err(|_| ())),
            Ok(Message::Close(_)) | Err(_) => return None,
            Ok(_) => continue,
        }
    }
}

struct Authorized {
    token: Option<String>,
    remembered: bool,
    newly_paired: bool,
    name: String,
}

fn deny(reason: DenyReason) -> ServerMessage {
    ServerMessage::Denied { reason }
}

pub(crate) async fn run<S>(
    shared: Arc<Shared>,
    ws: WebSocketStream<S>,
    peer: IpAddr,
    mut shutdown: watch::Receiver<bool>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sink, mut stream) = ws.split();
    let hello = match timeout(HELLO_TIMEOUT, next_message(&mut stream)).await {
        Ok(Some(Ok(message))) => message,
        _ => return close(&mut sink, bye("Expected a hello message.", false)).await,
    };
    let ClientMessage::Hello { v, device, auth, remember } = hello else {
        return close(&mut sink, bye("Expected a hello message.", false)).await;
    };
    if v != PROTOCOL_VERSION || !valid_device_id(&device.id) {
        return close(&mut sink, deny(DenyReason::Incompatible)).await;
    }

    let authorized = match authenticate(&shared, &device, auth, remember, peer).await {
        Ok(authorized) => authorized,
        Err(reason) => return close(&mut sink, deny(reason)).await,
    };

    let id = shared.next_id();
    let (tx, mut outgoing) = mpsc::unbounded_channel();
    let config = shared.config();
    let welcome = 'welcome: {
        let mut state = shared.state();
        // Checked under the same lock as the insert, so a device removed on
        // the Mac since it authenticated can't slip in unseen by the removal.
        if authorized.remembered && !state.trust.contains(&device.id) {
            break 'welcome None;
        }
        state.sessions.insert(
            id,
            LiveSession {
                info: ConnectedDevice {
                    session: id,
                    device_id: device.id.clone(),
                    name: authorized.name.clone(),
                    model: auth::clean(&device.model, 64),
                    address: peer.to_string(),
                    connected_at: auth::unix_now(),
                    remembered: authorized.remembered,
                },
                tx,
            },
        );
        // Read once the session is listed, so a permission change that misses
        // this read still sends it the new features.
        let features = shared.features();
        Some(ServerMessage::Welcome {
            v: PROTOCOL_VERSION,
            host: HostInfo {
                name: config.computer_name.clone(),
                version: config.app_version.clone(),
                os: "macOS".into(),
            },
            token: authorized.token,
            features,
            layout: state.layout.clone(),
            volume: state.volume,
            paused: state.paused,
            caps_lock: state.caps_lock,
        })
    };
    let Some(welcome) = welcome else {
        return close(&mut sink, deny(DenyReason::Unknown)).await;
    };
    if authorized.newly_paired {
        shared.emit(HostEvent::Paired { name: authorized.name.clone() });
        if authorized.remembered {
            shared.emit(HostEvent::DevicesChanged);
        }
    }
    shared.emit(HostEvent::SessionsChanged);
    tracing::info!(session = id, device = %authorized.name, %peer, "device connected");

    let (typed_tx, typed_rx) = std::sync::mpsc::channel();
    let mut conn = Connection {
        shared: shared.clone(),
        id,
        last_heard: Instant::now(),
        in_flight: Arc::default(),
        typed_tx,
        typed_rx,
        queued: VecDeque::new(),
        queued_bytes: 0,
    };

    if send(&mut sink, &welcome).await {
        let mut heartbeat = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                incoming = stream.next() => {
                    let Some(Ok(message)) = incoming else { break };
                    conn.last_heard = Instant::now();
                    let reply = match message {
                        Message::Text(text) => conn.text(&text),
                        Message::Binary(data) => { conn.binary(&data); None }
                        Message::Close(_) => break,
                        _ => { shared.engine(Command::Alive(id)); None }
                    };
                    if let Some(reply) = reply && !send(&mut sink, &reply).await {
                        break;
                    }
                }
                out = outgoing.recv() => match out {
                    Some(Outgoing::Message(message)) => if !send(&mut sink, &message).await { break },
                    Some(Outgoing::Close { reason, reconnect }) => {
                        let reason = if reason.trim().is_empty() { "Disconnected." } else { reason.as_str() };
                        close(&mut sink, bye(reason, reconnect)).await;
                        break;
                    }
                    None => break,
                },
                _ = heartbeat.tick() => {
                    if conn.last_heard.elapsed() > DEAD_AFTER {
                        tracing::info!(session = id, "device stopped responding");
                        break;
                    }
                }
                _ = shutdown.changed() => {
                    close(&mut sink, bye(STOPPED_SHARING, true)).await;
                    break;
                }
            }
        }
    }

    // Stop typing before releasing held input.
    shared.interrupts.end(id);
    shared.state().sessions.remove(&id);
    shared.engine(Command::EndSession(id));
    shared.emit(HostEvent::SessionsChanged);
    tracing::info!(session = id, "device disconnected");
}

async fn authenticate(
    shared: &Arc<Shared>,
    device: &DeviceInfo,
    request: AuthRequest,
    remember: bool,
    peer: IpAddr,
) -> Result<Authorized, DenyReason> {
    let result = authorize(shared, device, request, remember, peer);
    // Pairing and reconnecting change the trusted devices. Saving them syncs
    // to disk, so it runs off the network threads.
    let saving = shared.clone();
    let _ = tokio::task::spawn_blocking(move || saving.save_trust()).await;
    result
}

fn authorize(
    shared: &Arc<Shared>,
    device: &DeviceInfo,
    request: AuthRequest,
    remember: bool,
    peer: IpAddr,
) -> Result<Authorized, DenyReason> {
    match request {
        AuthRequest::Token { token } => {
            let found = shared.state().trust.verify(device, &token, peer);
            match found {
                Some(trusted) => Ok(Authorized {
                    token: None,
                    remembered: true,
                    newly_paired: false,
                    name: auth::visible_name(&trusted.name),
                }),
                None => Err(DenyReason::Unknown),
            }
        }
        AuthRequest::Pair { code } => {
            let verdict = shared.state().pairing.check_code(&code, Instant::now());
            match verdict {
                Verdict::Accepted => {
                    shared.emit(HostEvent::PairingChanged);
                    let name = auth::clean(&device.name, 64);
                    let name = if name.is_empty() { "Unnamed device".to_string() } else { name };
                    let token = remember.then(|| shared.state().trust.issue(device, peer));
                    Ok(Authorized { token, remembered: remember, newly_paired: true, name })
                }
                Verdict::Rejected => Err(DenyReason::ExpiredCode),
            }
        }
    }
}

struct Connection {
    shared: Arc<Shared>,
    id: SessionId,
    last_heard: Instant,
    in_flight: Arc<AtomicUsize>,
    /// The engine answers here, in order, once each queued text is typed.
    typed_tx: std::sync::mpsc::Sender<()>,
    typed_rx: std::sync::mpsc::Receiver<()>,
    /// Sizes of the texts not yet typed, oldest first.
    queued: VecDeque<usize>,
    queued_bytes: usize,
}

/// Device IDs are compared byte for byte when a remembered device returns,
/// so accept only IDs that survive storage unchanged.
fn valid_device_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_graphic())
}

fn bye(reason: &str, reconnect: bool) -> ServerMessage {
    ServerMessage::Bye { reason: reason.into(), reconnect }
}

fn valid_key(code: u16, m: u16) -> bool {
    code <= MAX_KEYCODE && m & !mods::ALL_SIDES == 0
}

fn f32_at(data: &[u8], at: usize) -> Option<f64> {
    let bytes: [u8; 4] = data.get(at..at + 4)?.try_into().ok()?;
    let value = f32::from_le_bytes(bytes);
    value.is_finite().then_some(value as f64)
}

fn too_long() -> ServerMessage {
    notice(NoticeLevel::Warning, "tooLong", "That text is too long to send at once.")
}

impl Connection {
    fn input(&self, input: Input) {
        self.shared.engine(Command::Input { session: self.id, input });
    }

    /// Queue text for typing unless too much is still waiting. `bytes` is
    /// what it costs against [`MAX_QUEUED_TEXT`].
    fn queue_text(&mut self, bytes: usize, input: Input) -> Option<ServerMessage> {
        while self.typed_rx.try_recv().is_ok() {
            if let Some(done) = self.queued.pop_front() {
                self.queued_bytes -= done;
            }
        }
        if self.queued_bytes + bytes > MAX_QUEUED_TEXT {
            return Some(notice(NoticeLevel::Warning, "busy", "Still typing the earlier text. Try again in a moment."));
        }
        self.input(input);
        // Answered once the text before it is typed (or dropped by a pause).
        self.shared.engine(Command::Flush(self.typed_tx.clone()));
        self.queued.push_back(bytes);
        self.queued_bytes += bytes;
        None
    }

    /// Run work that may block on macOS (setting the volume). A device can
    /// only keep a few such jobs in flight, so a flood of requests can't pile
    /// up threads.
    fn blocking<F: FnOnce(&Shared) + Send + 'static>(&self, work: F) {
        if self.in_flight.fetch_add(1, AtomicOrdering::SeqCst) >= MAX_IN_FLIGHT {
            self.in_flight.fetch_sub(1, AtomicOrdering::SeqCst);
            return;
        }
        // Released even if the work panics.
        struct Done(Arc<AtomicUsize>);
        impl Drop for Done {
            fn drop(&mut self) {
                self.0.fetch_sub(1, AtomicOrdering::SeqCst);
            }
        }
        let shared = self.shared.clone();
        let done = Done(self.in_flight.clone());
        tokio::task::spawn_blocking(move || {
            let _done = done;
            work(&shared);
        });
    }

    fn text(&mut self, text: &str) -> Option<ServerMessage> {
        let Ok(message) = serde_json::from_str::<ClientMessage>(text) else {
            // Includes every removed feature: they no longer parse.
            self.shared.engine(Command::Alive(self.id));
            tracing::debug!(session = self.id, "ignoring unreadable message");
            return None;
        };
        if self.shared.interrupts.paused()
            && let Some(reply) = paused_reply(&message)
        {
            self.shared.engine(Command::Alive(self.id));
            return reply;
        }
        match message {
            ClientMessage::Hello { .. } => None,
            ClientMessage::Ping { id } => {
                self.shared.engine(Command::Alive(self.id));
                Some(ServerMessage::Pong { id })
            }
            ClientMessage::Key { code, down, mods, repeat } => {
                if valid_key(code, mods) {
                    self.input(Input::Key { code, down, mods, repeat });
                }
                None
            }
            ClientMessage::Tap { code, mods } => {
                if valid_key(code, mods) {
                    self.input(Input::Tap { code, mods });
                }
                None
            }
            ClientMessage::Button { button, op, mods } => {
                if mods & !mods::ALL_SIDES == 0 {
                    self.input(Input::Button { button, op, mods });
                }
                None
            }
            ClientMessage::Media { key, op } => {
                self.input(Input::Media { key, op });
                None
            }
            ClientMessage::Text { text, mode } => {
                if text.len() > MAX_TEXT {
                    return Some(too_long());
                }
                let mode = match mode {
                    TextMode::Unicode => TypeMode::Unicode,
                    TextMode::Keystrokes => TypeMode::Keystrokes,
                };
                self.queue_text(text.len(), Input::Text { text, mode })
            }
            ClientMessage::Edit { delete, insert } => {
                if insert.len() > MAX_TEXT || delete as usize > MAX_TEXT {
                    return Some(too_long());
                }
                // Each backspace is a key press, so it counts like a byte.
                self.queue_text(insert.len() + delete as usize, Input::Edit { delete, insert })
            }
            ClientMessage::Release => {
                self.input(Input::ReleaseAll);
                None
            }
            ClientMessage::Volume { value, muted } => {
                let value = value.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
                self.blocking(move |shared| shared.delegate.set_volume(value, muted));
                None
            }
        }
    }

    fn binary(&mut self, data: &[u8]) {
        let Some(&op) = data.first() else { return };
        let input = match (op, data.len()) {
            (binary::MOVE, 9) => f32_at(data, 1).zip(f32_at(data, 5)).map(|(dx, dy)| Input::Move { dx, dy }),
            (binary::SCROLL, 10) => {
                f32_at(data, 2).zip(f32_at(data, 6)).map(|(dx, dy)| Input::Scroll { phase: data[1], dx, dy })
            }
            (binary::FLING, 9) => f32_at(data, 1).zip(f32_at(data, 5)).map(|(vx, vy)| Input::Fling { vx, vy }),
            (binary::TOUCH, 1) => Some(Input::Touch),
            (binary::GESTURE, 7) => GestureKind::from_wire(data[1])
                .zip(f32_at(data, 3))
                .map(|(kind, value)| Input::Gesture { kind, phase: data[2], value }),
            _ => None,
        };
        match input {
            Some(input) => self.input(input),
            None => self.shared.engine(Command::Alive(self.id)),
        }
    }
}

const PAUSED: &str = "Control is paused on the Mac.";

/// While paused, everything that acts on the Mac is refused. `None` means the
/// message is still allowed; `Some(reply)` means it was refused.
fn paused_reply(message: &ClientMessage) -> Option<Option<ServerMessage>> {
    match message {
        ClientMessage::Hello { .. } | ClientMessage::Ping { .. } | ClientMessage::Release => None,
        ClientMessage::Text { .. } => Some(Some(notice(NoticeLevel::Warning, "paused", PAUSED))),
        ClientMessage::Key { .. }
        | ClientMessage::Tap { .. }
        | ClientMessage::Button { .. }
        | ClientMessage::Media { .. }
        | ClientMessage::Edit { .. }
        | ClientMessage::Volume { .. } => Some(None),
    }
}

fn notice(level: NoticeLevel, code: &str, message: &str) -> ServerMessage {
    ServerMessage::Notice { level, code: code.into(), message: message.into() }
}
