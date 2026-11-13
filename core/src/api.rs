//! Types shared with Swift through UniFFI.

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct HostConfig {
    /// Preferred TCP port. If it is taken the next free port is used.
    pub port: u16,
    /// Where pairing data and certificates are stored.
    pub data_dir: String,
    /// Directory containing the built web client.
    pub web_root: String,
    /// Bonjour host name, e.g. `Studio.local`.
    pub host_name: String,
    /// The Mac's display name shown on the phone.
    pub computer_name: String,
    pub app_version: String,
    /// Address used in the pairing link.
    pub link_host: LinkHost,
}

/// Which address the pairing link and QR code use.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum LinkHost {
    /// The Bonjour name, which survives IP changes.
    HostName,
    /// The current LAN IP address, for networks without mDNS.
    IpAddress,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PairingInfo {
    /// Step 2 QR code: the HTTPS app with the one-time pairing code in the URL
    /// fragment, so it never reaches server logs.
    pub link: String,
    /// Step 1 QR code: the plain-HTTP page that hands out the certificate.
    pub setup_link: String,
    /// The HTTPS address to type by hand, without the pairing code.
    pub secure_address: String,
    pub expires_in_secs: u32,
    pub port: u16,
    pub addresses: Vec<String>,
    pub ca_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ConnectedDevice {
    pub session: u64,
    pub device_id: String,
    pub name: String,
    pub model: String,
    pub address: String,
    pub connected_at: i64,
    pub remembered: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum HostEvent {
    Started {
        port: u16,
        preferred_port_taken: bool,
    },
    Stopped,
    Failed {
        message: String,
    },
    SessionsChanged,
    DevicesChanged,
    PairingChanged,
    Paired {
        name: String,
    },
    /// Something the person at the Mac should know (e.g. missing permission).
    Notice {
        message: String,
    },
}

/// Implemented in Swift. Called from background threads; implementations
/// must be thread-safe and must not call back into [`crate::host::CoreHost`]
/// synchronously from the main thread while waiting on these calls.
#[uniffi::export(with_foreign)]
pub trait HostDelegate: Send + Sync {
    fn on_event(&self, event: HostEvent);
    fn set_volume(&self, value: Option<f32>, muted: Option<bool>);
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum HostError {
    #[error("{message}")]
    Failed { message: String },
}

impl HostError {
    pub fn new(message: impl Into<String>) -> Self {
        HostError::Failed { message: message.into() }
    }
}
