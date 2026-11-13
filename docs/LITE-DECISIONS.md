# PalmLite decision log

Use case: pair a phone and control the Mac's trackpad and keyboard while
watching a movie, without getting up. No voice, no deck. Starting point:
CmdPalm v0.8.0, commit `f2d757c`, whose release build was verified against
its GitHub build attestation before forking. Each decision below came from
challenging the plan against the code.

## Scope

1. **Features:** trackpad, keyboard (keys, shortcuts, typed and live text) and
   media keys with volume. Media and volume are kept for the movie use case;
   they go through the same input engine and add no new capability.
2. **Removed:** deck, shell commands, links, Shortcuts, app launcher and
   icons, system actions, clipboard and paste mode, voice, settings sync and
   copying, backups, custom keyboards. Each was one protocol message type, so
   they were removed at the parser: the Mac refuses them before any code runs.

## Trust

3. **Fork, not rewrite.** The upstream code is careful (constant-time token
   checks, DNS-rebinding defence, smuggling guards, many tests). The risks were
   surface area and the update path, not code quality, so stripping beats
   rewriting and keeps `git diff v0.8.0` reviewable. Internal names stay; the
   app is renamed PalmLite with its own bundle ID so it never shares
   permissions or data with CmdPalm.
4. **No updates.** Sparkle removed. That also removed the only reason for the
   `disable-library-validation` entitlement; Apple Events went with the deck.
   The app has no entitlements.
5. **Ad-hoc signing** instead of a self-signed identity. A code-signing key in
   the keychain would let anything that obtained it sign a binary that
   inherits PalmLite's Accessibility permission. Ad-hoc ties the permission to
   one exact build; the cost is granting it again after a rebuild.

## Network

6. **TLS-only control channel.** Plain HTTP serves only a static setup page
   and the certificate. Limit: the certificate is fetched over plain HTTP
   once, so the fingerprint must be compared (or the file sent by AirDrop).
7. **Off by default, off when the network changes.** An idle timeout was
   rejected: the phone's screen locks during a film and the user would have to
   get up. A network change is the event that matters (a laptop moving to a
   café).
8. **Same-subnet peers only**, checked on every connection; VPN and AirDrop
   interfaces don't count. Binding to one interface was rejected: the filter
   gives the same protection without certificate churn.
9. **Reverse-proxy support and custom addresses removed.** They only exist to
   reach the Mac from beyond the LAN.
10. **Kept the hand-written HTTP parser.** The earlier idea of replacing it
    with hyper was reversed after reading it: about 40 lines, GET/HEAD only,
    no bodies, duplicate-header and size guards. Hyper's dependency tree would
    add more risk than it removes. A no-panic fuzz test was added instead.

## Pairing and devices

11. **QR code only.** PIN and approval removed: no PIN to guess, and no device
    on the network can make a prompt appear on the Mac.
12. **Devices expire after 30 days unused.**
13. **Skipped:** device-held keys (over TLS the token can't be sniffed, and a
    stolen phone holds the key anyway) and per-device permission scopes (one
    user, one scope).

## Input

14. **Auto-pause while the screen is locked;** resume on unlock only if the
    lock caused the pause.
15. **Limits:** 4 KiB of text per message (was 64 KiB), 64 KiB per WebSocket
    message (was 1 MiB).

## Process

Tests were written first for each security property and seen to fail on the
upstream code before the change. Builds use `cargo --locked`,
`bun install --frozen-lockfile --ignore-scripts`, and a checksum-pinned Bun.

## After the independent review

An independent review of the finished fork found nothing critical or high,
and these lower-severity gaps, all fixed with tests:

16. **IPv4 only.** IPv6 link-local peers arriving over AirDrop (`awdl0`) or a
    VPN's `utun` looked like Wi-Fi peers once accepted. The certificate never
    covered IPv6 anyway; phones fall back to IPv4 at once.
17. **Network change = fingerprint or sleep.** Comparing only IPv4 addresses
    missed a different network with the same address. The fingerprint now
    includes subnets and IPv6 prefixes, and waking from sleep always turns
    Phone control off (it costs nothing mid-film: a sleeping Mac isn't
    playing one).
18. **A new pairing code each time Phone control turns on,** because the
    10-minute clock stops while the Mac sleeps.
19. **Queued text capped at 16 KiB per phone,** so a flood of messages can't
    pile up hours of typing or unbounded memory.
20. **Regressions undone:** the connection limit is back to 128 (pre-auth
    deadlines cut to 5 s), and refused connections are logged once a minute
    instead of each one.
21. **Exact WebSocket Origin** (`https://host:port`), lock state checked when
    Phone control turns on, and the build scripts refuse any Bun but the
    hash-pinned one.

Known and accepted: identical-looking networks between which the Mac didn't
sleep, VPNs with unusual interface names, LAN denial of service, and Xcode's
script sandbox being off for the build phases (see SECURITY.md).
