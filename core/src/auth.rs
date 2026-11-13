//! Pairing and trusted devices.
//!
//! PalmLite: a device proves itself once, with the single-use code in the QR
//! shown on the Mac, and receives a random token. Only a SHA-256 hash of each
//! token is stored. The code has 144 bits of randomness, so guessing it is not
//! a concern and there is nothing to rate limit. A device that hasn't
//! connected for [`DEVICE_EXPIRY`] is forgotten and has to pair again.

use std::net::{IpAddr, Ipv6Addr};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngExt as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::protocol::DeviceInfo;
use crate::store::{self, Loaded};

pub const CODE_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// Trusted devices that haven't connected for this long must pair again.
pub const DEVICE_EXPIRY: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const MAX_DEVICES: usize = 16;
const LAST_SEEN_SAVE_INTERVAL: i64 = 60 * 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct TrustedDevice {
    pub id: String,
    pub name: String,
    pub model: String,
    /// Unix seconds.
    pub paired_at: i64,
    pub last_seen: i64,
    pub last_address: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredDevice {
    #[serde(flatten)]
    device: TrustedDevice,
    token_hash: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct TrustFile {
    version: u32,
    devices: Vec<StoredDevice>,
}

pub struct TrustStore {
    path: Option<PathBuf>,
    devices: Vec<StoredDevice>,
    /// Bumped by every change. The store lives under the state lock, so the
    /// file is written later, by whoever made the change, once it is released.
    revision: u64,
    taken: u64,
    /// False when the file was there but couldn't be read or parsed.
    intact: bool,
}

/// A copy of the trusted devices, to write once the state lock is released.
pub struct TrustSave {
    path: PathBuf,
    revision: u64,
    file: TrustFile,
}

impl TrustSave {
    /// Writes the copy unless a newer one was written first; `written` holds
    /// the revision written last and keeps writers one at a time. Returns
    /// false when the write failed.
    pub fn write(self, written: &Mutex<u64>) -> bool {
        let mut last = written.lock().unwrap_or_else(|p| p.into_inner());
        if self.revision <= *last {
            return true;
        }
        match store::save(&self.path, &self.file) {
            Ok(()) => {
                *last = self.revision;
                true
            }
            Err(err) => {
                tracing::error!(%err, "could not save trusted devices");
                false
            }
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }
}

pub fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Compare without short-circuiting so timing does not reveal a prefix match.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rng().fill(&mut buf[..]);
    URL_SAFE_NO_PAD.encode(buf)
}

/// Invisible formatting characters (zero-width, bidi overrides) would let a
/// device name or model look like something else on the Mac.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}')
}

/// Text from a device, safe to show on the Mac.
pub(crate) fn clean(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control() && !is_invisible(*c)).take(max).collect::<String>().trim().to_string()
}

fn expired(device: &TrustedDevice, now: i64) -> bool {
    now.saturating_sub(device.last_seen) > DEVICE_EXPIRY.as_secs() as i64
}

impl TrustStore {
    pub fn load(path: Option<PathBuf>) -> Self {
        let (devices, intact) = match path.as_deref().map(store::try_load::<TrustFile>) {
            Some(Loaded::Found(file)) => (file.devices, true),
            Some(Loaded::Unusable) => (Vec::new(), false),
            Some(Loaded::Missing) | None => (Vec::new(), true),
        };
        let mut store = Self { path, devices, revision: 0, taken: 0, intact };
        store.prune_expired(unix_now());
        store
    }

    /// Whether the saved list loaded, or there was none yet. An empty list
    /// from an unreadable file says nothing about which devices are paired.
    pub fn intact(&self) -> bool {
        self.intact
    }

    fn save(&mut self) {
        self.revision += 1;
    }

    /// Forget devices unused for longer than [`DEVICE_EXPIRY`]. Returns
    /// whether any were removed.
    pub fn prune_expired(&mut self, now: i64) -> bool {
        let before = self.devices.len();
        self.devices.retain(|d| !expired(&d.device, now));
        let removed = self.devices.len() != before;
        if removed {
            self.save();
        }
        removed
    }

    /// The changes made since the last call, to write with [`TrustSave::write`].
    pub fn pending_save(&mut self) -> Option<TrustSave> {
        if self.taken == self.revision {
            return None;
        }
        self.taken = self.revision;
        let path = self.path.clone()?;
        Some(TrustSave { path, revision: self.revision, file: TrustFile { version: 1, devices: self.devices.clone() } })
    }

    /// The write of `revision` failed: offer the changes again.
    pub fn save_failed(&mut self, revision: u64) {
        if self.taken == revision {
            self.taken = revision.saturating_sub(1);
        }
    }

    /// Whether some change hasn't been handed out to be written yet.
    pub fn unsaved(&self) -> bool {
        self.taken != self.revision
    }

    pub fn contains(&self, id: &str) -> bool {
        self.devices.iter().any(|d| d.device.id == id)
    }

    pub fn devices(&self) -> Vec<TrustedDevice> {
        let mut list: Vec<_> = self.devices.iter().map(|d| d.device.clone()).collect();
        list.sort_by_key(|d| std::cmp::Reverse(d.last_seen));
        list
    }

    /// Trust `info` and return its new token. Re-pairing a known device
    /// replaces its old token.
    pub fn issue(&mut self, info: &DeviceInfo, address: IpAddr) -> String {
        let token = random_token(32);
        let now = unix_now();
        self.devices.retain(|d| d.device.id != info.id);
        if self.devices.len() >= MAX_DEVICES
            && let Some(oldest) =
                self.devices.iter().enumerate().min_by_key(|(_, d)| d.device.last_seen).map(|(i, _)| i)
        {
            self.devices.remove(oldest);
        }
        self.devices.push(StoredDevice {
            device: TrustedDevice {
                id: clean(&info.id, 128),
                name: display_name(info),
                model: clean(&info.model, 64),
                paired_at: now,
                last_seen: now,
                last_address: address.to_string(),
            },
            token_hash: hash_token(&token),
        });
        self.save();
        token
    }

    /// Check a reconnecting device's token and refresh its details. A device
    /// unused for too long is forgotten instead.
    pub fn verify(&mut self, info: &DeviceInfo, token: &str, address: IpAddr) -> Option<TrustedDevice> {
        let now = unix_now();
        self.prune_expired(now);
        let hash = hash_token(token);
        let device = self
            .devices
            .iter_mut()
            .find(|d| constant_time_eq(d.token_hash.as_bytes(), hash.as_bytes()) && d.device.id == info.id)?;
        let address = address.to_string();
        // Saving syncs to disk, which can take a while; skip it when only the
        // last-seen time moved a little. The in-memory value stays current.
        let mut changed =
            now - device.device.last_seen >= LAST_SEEN_SAVE_INTERVAL || device.device.last_address != address;
        device.device.last_seen = now;
        device.device.last_address = address;
        let name = display_name(info);
        if !name.is_empty() && device.device.name != name && !device_was_renamed(&device.device) {
            device.device.name = name;
            changed = true;
        }
        let found = device.device.clone();
        if changed {
            self.save();
        }
        Some(found)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.devices.len();
        self.devices.retain(|d| d.device.id != id);
        let removed = self.devices.len() != before;
        if removed {
            self.save();
        }
        removed
    }

    pub fn rename(&mut self, id: &str, name: &str) -> bool {
        let Some(device) = self.devices.iter_mut().find(|d| d.device.id == id) else {
            return false;
        };
        device.device.name = format!("{RENAMED_MARK}{}", clean(name, 64));
        self.save();
        true
    }

    pub fn clear(&mut self) {
        self.devices.clear();
        self.save();
    }

    /// The stored name, including the mark of a name set on the Mac.
    pub fn name(&self, id: &str) -> Option<String> {
        self.devices.iter().find(|d| d.device.id == id).map(|d| d.device.name.clone())
    }
}

/// Names set on the Mac are marked so the device's own name never overrides
/// them. The mark is stripped before display.
const RENAMED_MARK: &str = "\u{200B}";

fn device_was_renamed(device: &TrustedDevice) -> bool {
    device.name.starts_with(RENAMED_MARK)
}

pub fn visible_name(name: &str) -> String {
    name.trim_start_matches(RENAMED_MARK).to_string()
}

fn display_name(info: &DeviceInfo) -> String {
    let name = clean(&info.name, 64);
    if name.is_empty() { "Unnamed device".into() } else { name }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Accepted,
    Rejected,
}

/// One machine can hold any number of IPv6 addresses in its /64, so
/// connections are counted per /64 there.
pub(crate) fn throttle_key(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(Ipv6Addr::from(v6.to_bits() & !((1u128 << 64) - 1))),
        },
        v4 => v4,
    }
}

/// The one-time pairing code shown in the QR code.
pub struct Pairing {
    code: String,
    issued: Instant,
}

impl Pairing {
    pub fn new(now: Instant) -> Self {
        let mut pairing = Self { code: String::new(), issued: now };
        pairing.rotate(now);
        pairing
    }

    pub fn rotate(&mut self, now: Instant) {
        self.code = random_token(18);
        self.issued = now;
    }

    /// Rotate if the current code expired. Returns true when it changed.
    pub fn refresh(&mut self, now: Instant) -> bool {
        if now.duration_since(self.issued) >= CODE_LIFETIME {
            self.rotate(now);
            return true;
        }
        false
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn expires_in(&self, now: Instant) -> Duration {
        CODE_LIFETIME.saturating_sub(now.duration_since(self.issued))
    }

    /// Single use: a correct code is replaced at once.
    pub fn check_code(&mut self, code: &str, now: Instant) -> Verdict {
        self.refresh(now);
        if !code.is_empty() && constant_time_eq(code.as_bytes(), self.code.as_bytes()) {
            self.rotate(now);
            return Verdict::Accepted;
        }
        Verdict::Rejected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn device(id: &str) -> DeviceInfo {
        DeviceInfo { id: id.into(), name: "Alex’s iPhone".into(), model: "iPhone".into() }
    }

    const PHONE: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));

    #[test]
    fn tokens_are_hashed_and_verified_per_device() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.json");
        let mut trust = TrustStore::load(Some(path.clone()));
        let token = trust.issue(&device("a"), PHONE);
        assert!(!path.exists(), "written once the state lock is released, not inside it");
        trust.pending_save().unwrap().write(&Mutex::new(0));
        assert!(trust.pending_save().is_none());
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains(&token), "raw tokens must never be stored");

        let mut trust = TrustStore::load(Some(path));
        assert!(trust.verify(&device("a"), &token, PHONE).is_some());
        assert!(trust.verify(&device("b"), &token, PHONE).is_none(), "token is bound to its device");
        assert!(trust.verify(&device("a"), "nope", PHONE).is_none());

        let second = trust.issue(&device("a"), PHONE);
        assert!(trust.verify(&device("a"), &token, PHONE).is_none(), "re-pairing revokes the old token");
        assert!(trust.verify(&device("a"), &second, PHONE).is_some());

        assert!(trust.remove("a"));
        assert!(trust.verify(&device("a"), &second, PHONE).is_none());
    }

    #[test]
    fn an_older_copy_of_the_trusted_devices_never_replaces_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.json");
        let mut trust = TrustStore::load(Some(path.clone()));
        trust.issue(&device("a"), PHONE);
        let older = trust.pending_save().unwrap();
        trust.issue(&device("b"), PHONE);
        let newer = trust.pending_save().unwrap();
        let written = Mutex::new(0);
        newer.write(&written);
        older.write(&written);
        let saved = TrustStore::load(Some(path));
        assert!(saved.contains("a") && saved.contains("b"));
    }

    #[test]
    fn a_failed_write_is_offered_again() {
        let dir = tempfile::tempdir().unwrap();
        // A file where the folder should be, so nothing can be written there.
        std::fs::write(dir.path().join("blocked"), b"").unwrap();
        let mut trust = TrustStore::load(Some(dir.path().join("blocked/devices.json")));
        trust.issue(&device("a"), PHONE);
        let save = trust.pending_save().unwrap();
        let revision = save.revision();
        assert!(!save.write(&Mutex::new(0)));
        assert!(!trust.unsaved(), "handed out, so not offered twice at once");
        trust.save_failed(revision);
        assert!(trust.unsaved());
        assert_eq!(trust.pending_save().map(|s| s.revision()), Some(revision));
    }

    #[test]
    fn tells_an_unreadable_list_from_a_missing_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.json");
        assert!(TrustStore::load(Some(path.clone())).intact());
        std::fs::write(&path, b"{not json").unwrap();
        assert!(!TrustStore::load(Some(path)).intact());
    }

    #[test]
    fn renamed_devices_keep_their_mac_side_name() {
        let mut trust = TrustStore::load(None);
        let token = trust.issue(&device("a"), PHONE);
        trust.rename("a", "Kitchen iPad");
        let found = trust.verify(&device("a"), &token, PHONE).unwrap();
        assert_eq!(visible_name(&found.name), "Kitchen iPad");
    }

    #[test]
    fn codes_are_single_use() {
        let now = Instant::now();
        let mut pairing = Pairing::new(now);
        let code = pairing.code().to_string();
        assert_eq!(pairing.check_code("", now), Verdict::Rejected);
        assert_eq!(pairing.check_code("wrong", now), Verdict::Rejected);
        assert_eq!(pairing.check_code(&code, now), Verdict::Accepted);
        assert_eq!(pairing.check_code(&code, now), Verdict::Rejected);
    }

    #[test]
    fn expired_codes_are_rejected() {
        let now = Instant::now();
        let mut pairing = Pairing::new(now);
        let code = pairing.code().to_string();
        let later = now + CODE_LIFETIME + Duration::from_secs(1);
        assert_eq!(pairing.check_code(&code, later), Verdict::Rejected);
    }

    #[test]
    fn codes_carry_144_bits() {
        let pairing = Pairing::new(Instant::now());
        // 18 random bytes, base64url without padding.
        assert_eq!(pairing.code().len(), 24);
    }

    #[test]
    fn device_text_drops_invisible_characters() {
        assert_eq!(clean("Al\u{202E}ex\u{200B}’s\nPhone\u{FEFF}", 64), "Alex’sPhone");
        assert_eq!(clean("  \u{200D} ", 64), "");
    }

    /// A device not used for 30 days must pair again with a fresh QR code.
    #[test]
    fn unused_devices_expire() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.json");
        let mut trust = TrustStore::load(Some(path.clone()));
        let token = trust.issue(&device("old"), PHONE);
        let fresh = trust.issue(&device("new"), PHONE);
        trust.pending_save().unwrap().write(&Mutex::new(0));
        // Age the first device past the limit on disk.
        let raw = std::fs::read_to_string(&path).unwrap();
        let mut file: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let stale = unix_now() - 31 * 24 * 60 * 60;
        for d in file["devices"].as_array_mut().unwrap() {
            if d["id"] == "old" {
                d["lastSeen"] = stale.into();
            }
        }
        std::fs::write(&path, file.to_string()).unwrap();

        let mut trust = TrustStore::load(Some(path));
        assert!(!trust.contains("old"), "forgotten as soon as the list loads");
        assert!(trust.unsaved(), "and the removal is written back");
        assert!(trust.verify(&device("old"), &token, PHONE).is_none(), "its token is refused");
        assert!(trust.verify(&device("new"), &fresh, PHONE).is_some(), "recent devices still work");
    }

    #[test]
    fn devices_expire_while_the_mac_stays_on() {
        let mut trust = TrustStore::load(None);
        let token = trust.issue(&device("a"), PHONE);
        let month_later = unix_now() + DEVICE_EXPIRY.as_secs() as i64 + 1;
        assert!(trust.prune_expired(month_later));
        assert!(trust.verify(&device("a"), &token, PHONE).is_none());
    }
}
