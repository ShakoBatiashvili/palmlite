# Working on PalmLite

PalmLite is a personal, locally built fork of
[CmdPalm](https://github.com/rahatsagor/CmdPalm). Please don't report
PalmLite problems to the CmdPalm project.

Build and test commands are in the [README](README.md#development). Before
changing anything security-relevant, read [SECURITY.md](SECURITY.md) and
[docs/LITE-DECISIONS.md](docs/LITE-DECISIONS.md), and add a test that fails
without the change.

## Layout

| Path | What it is |
| --- | --- |
| `core/` | Rust library: input engine, server, pairing. Exposed to Swift with [UniFFI](https://mozilla.github.io/uniffi-rs/). |
| `core/src/input/` | Turns phone input into macOS events: key state, repeat, gestures, scroll phases and momentum. |
| `apple/` | The Mac menu-bar app (SwiftUI and AppKit). `project.yml` is the source of truth for the Xcode project. |
| `web/` | The phone app (Vue, TypeScript, Tailwind). The Mac serves the built files from inside the app bundle. |
| `scripts/` | Build tooling, including the pinned Bun fetcher. |
| `docs/` | The [wire protocol](docs/PROTOCOL.md) and the decision log. |

The Rust core owns what a device may do, how input is posted, and how
sessions start and end. Swift handles what needs macOS frameworks (audio
volume, keyboard layouts, permissions, the menu-bar UI) and talks to the core
through `HostDelegate`, whose calls arrive on core threads.

Keep `core/src/protocol.rs`, `web/src/lib/protocol.ts` and
`docs/PROTOCOL.md` in sync, and bump `PROTOCOL_VERSION` for incompatible
changes.
