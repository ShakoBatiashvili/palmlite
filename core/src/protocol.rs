//! Wire protocol between the web client and the Mac.
//!
//! Text frames carry JSON objects tagged by `t`. High-frequency pointer data
//! uses compact binary frames (see [`binary`]). `docs/PROTOCOL.md` documents
//! the format and `web/src/lib/protocol.ts` mirrors these types; keep all three
//! in sync and bump [`PROTOCOL_VERSION`] for incompatible changes.
//!
//! PalmLite: only trackpad, keyboard and media control exist on the wire.
//! Anything else (deck actions, shell, apps, clipboard, voice, settings sync,
//! PIN or approval pairing) fails to parse, so the Mac refuses it before any
//! code runs.

use serde::{Deserialize, Serialize};

/// 2: the PalmLite subset of CmdPalm's protocol 1.
pub const PROTOCOL_VERSION: u32 = 2;

/// Binary frame layouts (little-endian).
pub mod binary {
    /// `[op, dx: f32, dy: f32]` relative pointer motion in points.
    pub const MOVE: u8 = 0x01;
    /// `[op, phase: u8, dx: f32, dy: f32]` continuous scroll in pixels.
    pub const SCROLL: u8 = 0x02;
    /// `[op, vx: f32, vy: f32]` release velocity (px/s) that starts momentum.
    pub const FLING: u8 = 0x03;
    /// `[op]` a finger touched the surface; stops momentum like a real trackpad.
    pub const TOUCH: u8 = 0x04;
    /// `[op, kind: u8, phase: u8, value: f32]` a trackpad gesture. Kinds:
    /// 1 zoom (`value` is the change in magnification, as a fraction), 2
    /// rotate (degrees, counterclockwise), 3 smart zoom (phase and value
    /// unused). Phases as for [`SCROLL`].
    pub const GESTURE: u8 = 0x05;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "camelCase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PressOp {
    Down,
    Up,
    Click,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "camelCase")]
pub enum MediaKey {
    VolumeUp,
    VolumeDown,
    Mute,
    BrightnessUp,
    BrightnessDown,
    PlayPause,
    Next,
    Previous,
    FastForward,
    Rewind,
    IlluminationUp,
    IlluminationDown,
    IlluminationToggle,
}

impl MediaKey {
    /// `NX_KEYTYPE_*` value from IOKit `ev_keymap.h`.
    pub fn nx_keytype(self) -> i32 {
        match self {
            MediaKey::VolumeUp => 0,
            MediaKey::VolumeDown => 1,
            MediaKey::BrightnessUp => 2,
            MediaKey::BrightnessDown => 3,
            MediaKey::Mute => 7,
            MediaKey::PlayPause => 16,
            MediaKey::Next => 17,
            MediaKey::Previous => 18,
            MediaKey::FastForward => 19,
            MediaKey::Rewind => 20,
            MediaKey::IlluminationUp => 21,
            MediaKey::IlluminationDown => 22,
            MediaKey::IlluminationToggle => 23,
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TextMode {
    /// Unicode text events; independent of the Mac's keyboard layout.
    #[default]
    Unicode,
    /// Real key presses resolved through the Mac layout; works in apps that
    /// ignore Unicode events (games, VMs, remote desktops).
    Keystrokes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "camelCase")]
pub enum AuthRequest {
    /// Reconnect with the token issued at pairing.
    Token { token: String },
    /// One-time code embedded in the pairing QR code.
    Pair { code: String },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ClientMessage {
    Hello {
        v: u32,
        device: DeviceInfo,
        auth: AuthRequest,
        #[serde(default = "yes")]
        remember: bool,
    },
    Ping {
        #[serde(default)]
        id: u32,
    },
    /// Press or release a key. Modifiers in `mods` are held only for this key
    /// (one-shot "sticky" modifiers from the client).
    Key {
        code: u16,
        down: bool,
        #[serde(default)]
        mods: u16,
        #[serde(default = "yes")]
        repeat: bool,
    },
    /// Press and release a key with modifiers as one atomic combo.
    Tap {
        code: u16,
        #[serde(default)]
        mods: u16,
    },
    Button {
        button: MouseButton,
        op: PressOp,
        #[serde(default)]
        mods: u16,
    },
    Media {
        key: MediaKey,
        op: PressOp,
    },
    Text {
        text: String,
        #[serde(default)]
        mode: TextMode,
    },
    /// Live typing correction: delete `delete` characters before the caret,
    /// then insert `insert`.
    Edit {
        delete: u32,
        insert: String,
    },
    /// Release every key and button this device holds.
    Release,
    Volume {
        #[serde(default)]
        value: Option<f32>,
        #[serde(default)]
        muted: Option<bool>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInfo {
    pub name: String,
    pub version: String,
    pub os: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Features {
    pub secure: bool,
    pub permission: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct KeyCap {
    pub code: u16,
    pub base: String,
    pub shift: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub option: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub option_shift: String,
    /// Levels that start a dead-key sequence instead of typing: bit 0 base,
    /// 1 shift, 2 option, 3 option-shift. Their labels are for display only.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dead: u8,
}

fn is_zero(value: &u8) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct KeyboardLayout {
    pub id: String,
    pub name: String,
    /// True when the layout uses ISO geometry (extra key left of Z).
    pub iso: bool,
    pub keys: Vec<KeyCap>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DenyReason {
    /// The trust token is unknown, expired or was revoked; pair again.
    Unknown,
    /// The QR code expired or was already used.
    ExpiredCode,
    Incompatible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NoticeLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ServerMessage {
    Welcome {
        v: u32,
        host: HostInfo,
        #[serde(skip_serializing_if = "Option::is_none")]
        token: Option<String>,
        features: Features,
        #[serde(skip_serializing_if = "Option::is_none")]
        layout: Option<KeyboardLayout>,
        #[serde(skip_serializing_if = "Option::is_none")]
        volume: Option<VolumeState>,
        paused: bool,
        caps_lock: bool,
    },
    Denied {
        reason: DenyReason,
    },
    Pong {
        id: u32,
    },
    Layout {
        layout: KeyboardLayout,
    },
    Volume(VolumeState),
    /// The current output device has no software volume (e.g. HDMI).
    VolumeUnavailable,
    Paused {
        paused: bool,
    },
    CapsLock {
        on: bool,
    },
    Features {
        features: Features,
    },
    Notice {
        level: NoticeLevel,
        code: String,
        message: String,
    },
    Bye {
        reason: String,
        /// The Mac is only restarting its server, so the device should come
        /// back on its own. Otherwise it stays disconnected until the person
        /// using it reconnects.
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        reconnect: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, uniffi::Record)]
#[serde(rename_all = "camelCase")]
pub struct VolumeState {
    pub value: f32,
    pub muted: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_client_messages() {
        let hello: ClientMessage = serde_json::from_str(
            r#"{"t":"hello","v":2,"device":{"id":"abc","name":"iPhone"},"auth":{"method":"pair","code":"xyz"}}"#,
        )
        .unwrap();
        assert!(matches!(hello, ClientMessage::Hello { remember: true, auth: AuthRequest::Pair { .. }, .. }));

        let key: ClientMessage = serde_json::from_str(r#"{"t":"key","code":0,"down":true}"#).unwrap();
        assert!(matches!(key, ClientMessage::Key { code: 0, down: true, mods: 0, repeat: true }));

        let edit: ClientMessage = serde_json::from_str(r#"{"t":"edit","delete":2,"insert":"hé"}"#).unwrap();
        assert!(matches!(edit, ClientMessage::Edit { delete: 2, .. }));

        let text: ClientMessage = serde_json::from_str(r#"{"t":"text","text":"hi","mode":"keystrokes"}"#).unwrap();
        assert!(matches!(text, ClientMessage::Text { mode: TextMode::Keystrokes, .. }));
    }

    #[test]
    fn rejects_unknown_messages() {
        assert!(serde_json::from_str::<ClientMessage>(r#"{"t":"rm -rf"}"#).is_err());
    }

    #[test]
    fn serializes_server_messages_with_camel_case_fields() {
        let json = serde_json::to_string(&ServerMessage::Denied { reason: DenyReason::ExpiredCode }).unwrap();
        assert_eq!(json, r#"{"t":"denied","reason":"expiredCode"}"#);

        let json = serde_json::to_string(&ServerMessage::Volume(VolumeState { value: 0.5, muted: false })).unwrap();
        assert_eq!(json, r#"{"t":"volume","value":0.5,"muted":false}"#);
        assert_eq!(serde_json::to_string(&ServerMessage::VolumeUnavailable).unwrap(), r#"{"t":"volumeUnavailable"}"#);
        assert_eq!(
            serde_json::to_string(&ServerMessage::CapsLock { on: true }).unwrap(),
            r#"{"t":"capsLock","on":true}"#
        );

        let json = serde_json::to_string(&ServerMessage::Bye { reason: "x".into(), reconnect: false }).unwrap();
        assert_eq!(json, r#"{"t":"bye","reason":"x"}"#);
        let json = serde_json::to_string(&ServerMessage::Bye { reason: "x".into(), reconnect: true }).unwrap();
        assert_eq!(json, r#"{"t":"bye","reason":"x","reconnect":true}"#);
    }

    /// Everything but trackpad, keyboard and media is gone from the wire: the
    /// Mac refuses these before any code runs.
    #[test]
    fn removed_features_do_not_parse() {
        for removed in [
            r#"{"t":"action","action":{"kind":"shell","command":"true"}}"#,
            r#"{"t":"action","action":{"kind":"url","url":"https://example.com"}}"#,
            r#"{"t":"apps"}"#,
            r#"{"t":"appAction","id":"com.apple.Safari","op":"open"}"#,
            r#"{"t":"deckSave","deck":{"version":1,"pages":[]}}"#,
            r#"{"t":"clipboardGet"}"#,
            r#"{"t":"clipboardSet","text":"x"}"#,
            r#"{"t":"voiceStart"}"#,
            r#"{"t":"voiceStop"}"#,
            r#"{"t":"settingsSave","settings":{},"updatedAt":1}"#,
            r#"{"t":"settingsList"}"#,
            r#"{"t":"settingsCopy","from":"x"}"#,
            r#"{"t":"text","text":"x","mode":"paste"}"#,
            r#"{"t":"hello","v":2,"device":{"id":"a","name":"b"},"auth":{"method":"pin","pin":"123456"}}"#,
            r#"{"t":"hello","v":2,"device":{"id":"a","name":"b"},"auth":{"method":"approve"}}"#,
        ] {
            assert!(serde_json::from_str::<ClientMessage>(removed).is_err(), "{removed}");
        }
    }
}
