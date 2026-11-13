# Wire protocol (PalmLite)

The phone app and the Mac talk over one WebSocket. This page describes
protocol version **2**, the PalmLite subset of CmdPalm's protocol 1: trackpad,
keyboard and media control only. The definitions live in
[`core/src/protocol.rs`](../core/src/protocol.rs) and are mirrored in
[`web/src/lib/protocol.ts`](../web/src/lib/protocol.ts).

Anything outside this subset (deck actions, shell commands, links, apps,
Shortcuts, system actions, clipboard, voice, settings sync, PIN or approval
pairing, paste mode, audio frames) does not parse. The Mac ignores such a
message before any code acts on it.

## Transport

The Mac listens on one IPv4 TCP port (8790 by default, or the next free port
if that one is taken), and only while **Phone control** is on in the menu
bar. IPv6 is not served. Connections from outside the subnets of the Mac's own
non-VPN interfaces are closed before a byte is read; loopback is allowed. The
same port speaks TLS and plain HTTP; the server looks at the first byte to
tell them apart.

**HTTPS** (the app):

| Path | Purpose |
| --- | --- |
| `/` and other paths | The phone app (static files). |
| `/ws` | The WebSocket. The `Origin` header, when present, must be exactly `https://` plus the `Host` value. |
| `/api/info` | `{"name", "protocol", "secure"}`. No authentication. |
| `/palmlite.crt` | The Mac's certificate authority (DER). |

**Plain HTTP** (first-time setup only):

| Path | Purpose |
| --- | --- |
| `/` | A static page, without scripts, explaining how to install the certificate and showing its SHA-256 fingerprint. |
| `/palmlite.crt` | The certificate authority (DER). |
| `/ws` | `403`. The control channel never runs unencrypted. |
| anything else | `404`. |

Only `GET` and `HEAD` without a body are accepted. The `Host` header must be
present and be an IP address, `localhost`, a single-label name, or a name
under `.local`, `.home.arpa` or `.internal`; anything else gets `421`, so a
website can't reach the server through DNS rebinding. `X-Forwarded-*` headers
are never believed. WebSocket messages are limited to 64 KiB; a larger one
closes the connection. The request head, the TLS handshake and the first
WebSocket message each have 5 seconds.

Text frames carry JSON objects with a `t` field naming the message type.
Field names are camelCase. Pointer data uses binary frames.

## Session

```text
phone                          Mac
  │ hello ───────────────────▶ │  checks the token or the QR code
  │ ◀── welcome  (or denied)   │
  │ ping ──▶  ◀── pong         │  every 2 s
  │ input ──▶                  │
  │ ◀── state updates          │
  │ ◀── bye                    │  disconnected, removed, shutting down
```

The first message must be `hello`, within 5 seconds:

```json
{
  "t": "hello",
  "v": 2,
  "device": { "id": "uuid", "name": "Living room iPhone", "model": "iPhone" },
  "auth": { "method": "token", "token": "…" },
  "remember": true
}
```

`device.id` is a stable random ID of up to 128 printable ASCII characters
without spaces. A different `v` or an invalid ID is `denied` as `incompatible`.

| `auth.method` | Fields | Meaning |
| --- | --- | --- |
| `token` | `token` | Reconnect with the token issued at pairing. |
| `pair` | `code` | The single-use code from the QR link (`https://…/#pair=<code>`): 144 random bits, replaced after each use, each time Phone control turns on, and every 10 minutes of awake time. |

The Mac stores only a SHA-256 hash of each token, bound to the device ID. A
device that hasn't connected for 30 days is forgotten and must pair again.

On success the Mac sends `welcome`:

| Field | Meaning |
| --- | --- |
| `v` | Protocol version. |
| `host` | `{name, version, os}`. |
| `token` | Present after a new pairing with `remember: true`. |
| `features` | `{secure, permission}`: the connection is TLS (always true), and the Mac has Accessibility permission. |
| `layout` | The Mac's keyboard layout, if known. |
| `volume` | `{value: 0–1, muted}`, if the output device has a volume control. |
| `capsLock` | Whether Caps Lock is on. |
| `paused` | Input is paused on the Mac. |

Otherwise the Mac sends `denied` and closes the connection:

| `reason` | Meaning |
| --- | --- |
| `unknown` | The token is unknown, expired or was revoked. Pair again. |
| `expiredCode` | The QR code is wrong, expired or already used. |
| `incompatible` | Unsupported protocol version or invalid device info. |

The phone sends `ping` (`{"t":"ping","id":n}`) every two seconds and the Mac
answers `pong` with the same `id`. A connection silent for 8 seconds is
treated as gone, and everything that device was holding is released.

## Phone → Mac

Key codes are macOS virtual key codes (ANSI positions, `kVK_*`). Modifiers are
a bitmask: 1 Command, 2 Shift, 4 Option, 8 Control, 16 Fn, 256 Right Command,
512 Right Shift, 1024 Right Option, 2048 Right Control. The Mac ignores a
message with any other bit.

| Message | Fields | Meaning |
| --- | --- | --- |
| `key` | `code`, `down`, `mods`, `repeat` (default true) | Press or release a key. |
| `tap` | `code`, `mods` | Press and release as one combo. |
| `button` | `button`, `op`, `mods` | Mouse button `left`, `right`, `middle`, `back` or `forward`; `op` is `down`, `up` or `click`. |
| `media` | `key`, `op` | `volumeUp`, `volumeDown`, `mute`, `brightnessUp`, `brightnessDown`, `playPause`, `next`, `previous`, `fastForward`, `rewind`, `illuminationUp`, `illuminationDown`, `illuminationToggle`. |
| `text` | `text`, `mode` | Type up to 4 KiB of text; longer gets a `notice` with code `tooLong`. While 16 KiB of earlier text is still waiting to be typed, more gets a `notice` with code `busy`. `mode` is `unicode` (default) or `keystrokes`. |
| `edit` | `delete`, `insert` | Delete up to 4 096 characters before the caret, then type `insert` (up to 4 KiB). Counts toward the 16 KiB waiting limit like `text`. Used for live typing. |
| `volume` | `value?`, `muted?` | Set the output volume (clamped to 0–1) or mute. |
| `release` | | Release everything this device holds. |

### Binary frames

Little-endian. The first byte is the type. Non-finite floats are ignored.

| Byte | Layout | Meaning |
| --- | --- | --- |
| `0x01` | `dx: f32, dy: f32` | Move the pointer by this many points. |
| `0x02` | `phase: u8, dx: f32, dy: f32` | Scroll by pixels. Phases: 0 none, 1 began, 2 changed, 4 ended, 8 cancelled. |
| `0x03` | `vx: f32, vy: f32` | Fingers lifted while scrolling at this velocity (px/s); momentum follows. |
| `0x04` | | A finger touched the surface; stops momentum. |
| `0x05` | `kind: u8, phase: u8, value: f32` | Gesture: 1 zoom, 2 rotate, 3 smart zoom. |

## Mac → phone

| Message | Fields | Sent when |
| --- | --- | --- |
| `layout` | `layout` | The Mac's input source changed. |
| `volume` | `value`, `muted` | Output volume changed. |
| `volumeUnavailable` | | The output device has no volume control. |
| `paused` | `paused` | Input was paused or resumed on the Mac, by hand or because the screen locked. While paused, input is ignored and `text` gets a `notice` with code `paused`. |
| `capsLock` | `on` | Caps Lock turned on or off. |
| `features` | `features` | Accessibility permission changed. |
| `notice` | `level`, `code`, `message` | E.g. `secureInput` when a password field blocks typing, `tooLong`, `busy`, `paused`, `permission`. |
| `bye` | `reason`, `reconnect?` | The Mac is closing the connection. `reconnect: true` means the server only stopped or restarted. |

### Keyboard layout

```json
{
  "id": "com.apple.keylayout.ABC",
  "name": "ABC",
  "iso": false,
  "keys": [{ "code": 0, "base": "a", "shift": "A", "option": "å", "optionShift": "Å" }]
}
```

`dead` is a bitmask of levels that start a dead-key sequence (bit 0 base,
1 shift, 2 option, 3 option-shift); their labels are for display only.
