# Security (PalmLite)

PalmLite lets a paired phone type and click on your Mac. It is a hardened,
reduced fork of [CmdPalm](https://github.com/rahatsagor/CmdPalm) v0.8.0
(commit `f2d757c`), built locally for one person's use. This page says what it
protects against and what it does not. Every claim here was checked against
the code by an independent review; the limits it found are listed below.

## What a paired phone can do

Move and click the pointer, scroll and pinch, press keys and shortcuts, type
up to 4 KiB of text per message (with at most 16 KiB waiting to be typed),
press media keys and set the volume. That is equivalent to someone using the
Mac's keyboard and trackpad: **pairing a phone gives it that much control.**
Nothing else exists on the wire. Shell commands, links, app launching,
Shortcuts, system actions, the clipboard, voice, settings sync, and PIN or
approval pairing were removed, and messages asking for them fail to parse
before any code runs (see `docs/PROTOCOL.md`).

## How it is protected

- **Off by default.** The server only listens while **Phone control** is on
  in the menu bar. It is off at every launch. It turns itself off whenever the
  Mac wakes from sleep, and whenever the network fingerprint changes (each
  IPv4 address with its subnet, and each routable IPv6 prefix, of the Wi-Fi
  and Ethernet interfaces).
- **Same network, IPv4 only.** The server listens on IPv4 only, and accepts
  only peers inside the subnet of one of the Mac's own non-VPN interfaces (plus
  loopback). IPv6, including AirDrop's link-local network, is never served.
  VPN interfaces are recognised by name (`utun`, `ipsec`, `ppp`, `tun`, `tap`,
  `wg`, `zt`, `feth`); peer-to-peer links (`awdl`, `llw`) are excluded too.
  Refused connections are logged at most once a minute, with a count.
- **Encrypted control channel only.** The WebSocket that carries input works
  only over TLS. Plain HTTP serves nothing but a static setup page without
  scripts and the certificate. The certificate authority is created on the
  Mac and its key never leaves it. Name constraints limit it to `.local`,
  `localhost` and the IPv4 ranges 10/8, 172.16/12, 192.168/16, 100.64/10
  (carrier-grade NAT), 169.254/16 and 127/8, so it can't vouch for public
  websites even if stolen. Compare the SHA-256 fingerprint on the phone with
  the one in PalmLite.
- **QR-code pairing only.** The code has 144 random bits and works once. A new
  code is issued every time Phone control turns on, and every 10 minutes of
  awake time after that. There is no PIN to guess and no approval prompt, so
  another device on the network can't make anything appear on the Mac.
- **Tokens.** A paired phone gets a random 256-bit token. The Mac stores only
  its SHA-256 hash, bound to the device ID, and compares in constant time.
  Removing a device revokes it at once; a device unused for 30 days is
  forgotten and must pair again.
- **Pause.** Input pauses automatically while the screen is locked (checked
  when Phone control turns on, and on every lock and unlock), and can be
  paused by hand at any time.
- **Other web pages** can't drive PalmLite from a browser: the WebSocket
  `Origin`, when sent, must be exactly `https://` plus the host and port, and
  only local host names are answered, which blocks DNS rebinding.
  `X-Forwarded-*` headers are never believed.
- **Limits.** 64 KiB per WebSocket message, 4 KiB of text per message, 16 KiB
  of text waiting to be typed per phone, 128 connections (16 per address),
  and 5-second deadlines for the request head, the TLS handshake and the
  first message.

## The app itself

- **No updates, no network calls of its own.** Sparkle was removed. PalmLite
  contacts nothing on the internet; new versions are built from this
  repository by hand.
- **No entitlements.** The hardened runtime is on, with no exceptions (no
  Apple Events, no disabled library validation). The app is not sandboxed,
  because posting input events requires Accessibility permission.
- **Ad-hoc signed, built locally.** No signing key exists anywhere. macOS
  ties the Accessibility permission to this exact build, so after a rebuild
  you grant it again (System Settings → Privacy & Security → Accessibility).
  Because the app is built on your Mac, it carries no quarantine flag and
  Gatekeeper's checks never need to be bypassed.
- **Build-time supply chain.** Rust crates come from crates.io pinned by
  `Cargo.lock` (`cargo build --locked`); `cargo audit` reports no known
  vulnerabilities (one unmaintained build-time crate, `basic-toml`, used by
  the UniFFI binding generator). The phone client's npm packages are pinned
  by `bun.lock` and installed with `--ignore-scripts`, so no package runs code
  during install. Bun is pinned by version and by the SHA-256 of both its
  download and its binary (`scripts/fetch-bun.sh`); the build scripts refuse
  to run with any other copy. Build tools still execute when you build, and
  Xcode's script sandbox is off for the core and web build phases.

## What it does not protect against

- **A stolen or compromised paired phone** controls the Mac while Phone
  control is on and the screen is unlocked. Remove the device in Settings →
  Devices, or turn Phone control off.
- **Software already running on the Mac** as your user can read the token
  hashes and the CA key in `~/Library/Application Support/PalmLite`, post
  input events itself if it has Accessibility permission, or relay traffic
  through loopback (an `ssh -R` tunnel or a local proxy counts as local).
- **Networks that look identical.** A different network with the same IPv4
  address, subnet and IPv6 prefixes (for example two IPv6-less routers with
  factory settings) isn't detected as a change unless the Mac slept in
  between. A pairing code or token is still required there.
- **A VPN with an unusual interface name**, or a router that rewrites
  forwarded traffic to its own LAN address, would count as the local network.
  Pairing is still required.
- **Denial of service on the LAN.** Someone on the same network can occupy
  the connection slots and keep new phones from connecting while they do.
- **First-time setup over plain HTTP.** Someone actively intercepting your
  Wi-Fi during setup could swap the certificate. Compare the fingerprint
  before trusting it, or send the certificate from the Mac with AirDrop
  (Settings → Phone Setup → Share…).
- **Bugs in this code.** It was reviewed and tested, not formally audited.

Logs in `~/Library/Logs/PalmLite` record connections and errors, never typed
text.
