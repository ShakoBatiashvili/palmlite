# PalmLite

Use your phone as a trackpad and keyboard for your Mac, for example to control
a movie from the couch. No phone app and no account: the phone opens a web
page served by the Mac, over your own Wi-Fi only.

PalmLite is a **modified version of [CmdPalm](https://github.com/rahatsagor/CmdPalm)**
by Rahat Sagor, forked from v0.8.0 (commit `f2d757c`) and reduced to the
trackpad, keyboard and media keys, with fewer risks. Like CmdPalm it is
licensed under the GNU AGPL v3 (see [LICENSE](LICENSE)). It is built locally
and not distributed.

## What it does

- **Trackpad:** move, tap to click, right-click, drag, scroll with momentum,
  pinch and rotate.
- **Keyboard:** an on-screen Mac keyboard with modifiers and shortcuts, plus
  typing with the phone's own keyboard (live, or a line at a time).
- **Media:** play/pause, next/previous, volume slider and mute, brightness.

## What changed from CmdPalm

| | CmdPalm 0.8.0 | PalmLite |
| --- | --- | --- |
| Features | Trackpad, keyboard, Stream-Deck-style buttons, shell commands, links, app launcher, Shortcuts, clipboard, voice typing, settings sync, backups | Trackpad, keyboard, media keys |
| Listening | Whenever the app runs, IPv4 and IPv6 | Only while **Phone control** is on; off at launch, after sleep, and when the network changes; IPv4 only |
| Who may connect | Anyone who can reach the port | Only devices on the Mac's own subnet |
| Control channel | HTTP by default, HTTPS optional | HTTPS only; plain HTTP serves just the certificate setup page |
| Pairing | QR code, 6-digit PIN, or approval prompt | QR code only, new code each time it turns on |
| Paired devices | Kept until removed | Forgotten after 30 days unused |
| Screen locked | Input continues | Input pauses until unlocked |
| Updates | Sparkle auto-update from GitHub | None; build from source |
| Signing | Self-signed release, Gatekeeper bypass with `xattr` | Built and ad-hoc signed on your Mac |
| Entitlements | Apple Events, library validation off | None |

[SECURITY.md](SECURITY.md) has the full security model and its limits.
[docs/LITE-DECISIONS.md](docs/LITE-DECISIONS.md) records why each choice
was made.

## Build

Needs an Apple silicon Mac with macOS 15 or later, Xcode 27, and:

```sh
brew install rust xcodegen
scripts/fetch-bun.sh      # pinned, checksum-verified Bun in .tools/ (doesn't touch any other Bun)
scripts/build-app.sh      # → build/Release/PalmLite.app
```

Copy `build/Release/PalmLite.app` to `/Applications` and open it. It lives in
the menu bar.

## First-time setup

1. Allow PalmLite in **System Settings → Privacy & Security → Accessibility**
   (needed to move the pointer and type). After every rebuild, macOS asks
   again: remove the old entry and add the new app.
2. Turn **Phone control** on in the menu bar.
3. **Install the certificate (once).** Scan the first QR code with the phone
   camera and follow the page:
   - iPhone/iPad: install the downloaded profile in Settings → General → VPN &
     Device Management, then enable full trust in Settings → General → About →
     Certificate Trust Settings.
   - Android: Settings → Security → Encryption & credentials → Install a
     certificate → CA certificate.
   - Check that the fingerprint matches the one shown in PalmLite.
4. **Pair.** Scan the second QR code. Optionally add the page to the home
   screen.

## Everyday use

Turn Phone control on, open PalmLite on the phone, and it reconnects with its
saved token. Turn it off when you are done. Pause stops all input at once.

## Development

```sh
CC=/usr/bin/cc cargo test --locked -p cmdpalm-core          # Rust core
(cd web && PATH="$PWD/../.tools/bin:$PATH" bun install --frozen-lockfile --ignore-scripts \
  && bun run test && bun run lint && bun run build)         # phone client
(cd apple && xcodegen generate) && CMDPALM_SKIP_WEB=1 xcodebuild test \
  -project apple/CmdPalm.xcodeproj -scheme CmdPalm -destination "platform=macOS,arch=arm64"
```

The wire protocol is in [docs/PROTOCOL.md](docs/PROTOCOL.md). Internal names
(crate `cmdpalm-core`, Xcode project `CmdPalm`) are kept from upstream to keep
the diff against v0.8.0 readable: `git diff v0.8.0` shows every change.
