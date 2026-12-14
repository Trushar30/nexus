# Nexus

Nexus links your own devices (a MacBook Air M4, an HP Windows 11 laptop, an Android phone
and an Android TV) into one private mesh on your local network: shared clipboard,
notification mirroring, and later an air mouse, Mac↔Windows remote control and "extend to
TV". No cloud, no account, no OS changes. Devices find each other over mDNS, pair once with
a 6-digit code, and then talk over encrypted QUIC with pinned certificates.

## Architecture

A small always-on **daemon** (`nexus-core`, Rust) owns all networking and state. UIs are
**on-demand**: they start, subscribe to the daemon's event bus, render, and exit. Closing
a UI never drops a connection.

```
                       ┌──────────────── one device ────────────────┐
                       │                                             │
 menu bar / tray ──┐   │   ┌──────────────── nexus-core ──────────┐  │
 dashboard window ─┼──►│   │  events (tokio broadcast NexusEvent) │  │
 phone / TV app ───┘   │   │        ▲            ▲           ▲    │  │
   (on-demand UIs,     │   │  ┌─────┴───┐ ┌──────┴─────┐ ┌───┴──┐ │  │
    UniFFI / IPC)      │   │  │clipboard│ │  pairing   │ │store │ │  │
                       │   │  │ engine  │ │SPAKE2 + pin│ │SQLite│ │  │
                       │   │  └────┬────┘ └──────┬─────┘ └──────┘ │  │
                       │   │  ┌────┴─────────────┴──────────────┐ │  │
                       │   │  │ transport: QUIC (quinn+rustls)   │ │  │
                       │   │  │ 1 connection/peer, keepalive 30s │ │  │
                       │   │  │ length-delimited Envelope stream │ │  │
                       │   │  └────────────────┬─────────────────┘ │  │
                       │   │  discovery: mDNS _nexus._udp.local    │  │
                       │   └───────────────────┼───────────────────┘  │
                       └───────────────────────┼──────────────────────┘
                                               │  LAN / Tailscale
                 ┌─────────────────┬───────────┴──────┬────────────────┐
              MacBook          Windows laptop      Android phone     Android TV
```

**Security model.** Each device generates a self-signed certificate on first run; its
device id is the first 16 bytes of the certificate's SHA-256, so ids cannot be spoofed.
Pairing runs SPAKE2 over the 6-digit code (one online guess per attempt, 3 attempts per
code, 5-minute expiry). The derived key MACs both certificate fingerprints as each side's
TLS stack saw them, so a man-in-the-middle fails confirmation. After pairing, every
connection must present the pinned certificate (mutual TLS 1.3); unpaired peers can only
ping and pair.

**Protocol.** `proto/nexus.proto` (package `nexus.v1`). Every frame is one `Envelope`
whose `oneof payload` carries Hello, PairRequest/PairConfirm, Ping/Pong,
ClipboardUpdate, Notification/NotificationAction, InputEvent, FileOffer/FileChunk/FileAck
or Command.

## Repo layout

| Path | What |
|---|---|
| `proto/` | `nexus.proto`, the wire protocol shared by every platform |
| `core/` | `nexus-core` Rust crate: discovery, pairing, transport, clipboard, store, events, FFI stub |
| `core/examples/node.rs` | CLI demo node |
| `core/tests/two_nodes.rs` | end-to-end test over real QUIC on loopback |
| `design/` | Nexus Fusion tokens (`tokens.json`) + generated CSS / Compose / SwiftUI |
| `desktop/src-tauri/` | Tauri 2 desktop app: tray/menu-bar host embedding `nexus-core`, three windows, global shortcut |
| `desktop/ui/` | the web UI (dashboard, island, quick panel) served by the Tauri app; runs on a mock bridge in a browser |
| `android/` | phone + TV apps (later phases) |
| `nex/` | the Nex insight engine (Phase 5) |

## Core API

```rust
let node = Node::start(NodeConfig::new("MacBook Air", DeviceKind::Mac, data_dir)).await?;
let mut events = node.events();                  // broadcast::Receiver<NexusEvent>
let code = node.arm_pairing();                   // show this on the device being paired
node.pair_with(&peer_id, "482913").await?;       // on the other device
node.ping(&peer_id).await?;                      // RTT
node.clipboard_changed("text");                  // platform watcher → all paired peers
node.send(&peer_id, envelope).await?;            // any Envelope to a paired peer
node.paired_devices()?;
```

## Roadmap

| Phase | Scope | Status |
|---|---|---|
| **P1** | core daemon, discovery, pairing, QUIC transport, clipboard sync, notification transport | **this release** |
| P2 | air mouse: phone as pointer/keyboard for Mac, Windows and TV (`InputEvent`) | next |
| P3 | Mac ↔ Windows remote control (screen capture + input injection) | |
| P4 | extend to TV (TV as a wireless second display, `Command::EXTEND_TO_TV`) | |
| P5 | island / widgets / Nex brain: Dynamic-Island-style status, home-screen widgets, insights | |

## Build and run the demo

You need stable Rust (tested with 1.100). `protoc` is **not** needed: the build uses a vendored copy
(`protoc-bin-vendored`). The C parts (SQLite, ring) need a C compiler.

### macOS (Apple Silicon)

```bash
xcode-select --install                     # C compiler, once
curl https://sh.rustup.rs -sSf | sh        # Rust, once
cd nexus/core
cargo build
cargo test
# terminal 1
cargo run --example node -- --name mac --kind mac
# terminal 2 (same machine) or on the Windows laptop
cargo run --example node -- --name win --kind windows
```

macOS asks once to allow incoming network connections for `node`; click Allow.

### Windows 11

```powershell
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
cd nexus\core
cargo build
cargo test
cargo run --example node -- --name win --kind windows
```

Allow `node.exe` through Windows Defender Firewall on **Private** networks when prompted
(UDP; the port is random unless you pass `--port`). Make sure the Wi-Fi network profile is
set to Private, or mDNS will be blocked.

### Using the demo

Each node prints its id, address and a pairing code. Then, in either terminal:

```
/peers                    # 1. a1b2c3d4e5f6  win (Windows) discovered at [192.168.1.20:53011]
/pair win 482913          # the code printed by the *other* node
/ping                     # rtt 1.9 ms
hello from the mac        # any non-/ line is synced as clipboard text
/notify build finished    # test notification
```

Useful flags: `--port 47000` (fixed port for firewalls), `--no-mdns` plus
`/connect <ip:port>` (networks without multicast), `--data DIR` (identity and pairings;
default `<tmp>/nexus-demo/<name>`), `--system-clipboard` (real OS clipboard, build with
`cargo run --features arboard --example node -- ...`). Pairings persist: restart both
nodes and they reconnect by themselves with the pinned certificate.

## Desktop app (Tauri)

`desktop/src-tauri` is a Tauri 2 app that runs the `nexus-core` node in-process and serves
`desktop/ui`. It lives in the menu bar (macOS) / system tray (Windows): **Open**, **Quick
Panel**, **Quit**. Windows are created hidden and only shown on demand: the dashboard opens
at launch (skip it with `--background`), the quick panel opens from the tray, the island
appears when a notification arrives. **Cmd+K** (macOS) / **Ctrl+Space** (Windows) opens the
command palette from anywhere.

Prerequisites: Rust (above) and Node.js 20+.

```bash
cd nexus/desktop/ui
npm install
npm run tauri dev          # dev: Vite on :1420 + the app with hot reload
npm run tauri build        # installers in desktop/src-tauri/target/release/bundle/
```

- **macOS** produces `bundle/macos/Nexus.app` and `bundle/dmg/Nexus_0.1.0_aarch64.dmg`.
  The build is unsigned: on first launch right-click the app → Open (or
  `xattr -dr com.apple.quarantine /Applications/Nexus.app`).
- **Windows** produces `bundle/msi/Nexus_0.1.0_x64_en-US.msi` and
  `bundle/nsis/Nexus_0.1.0_x64-setup.exe` (needs the WebView2 runtime, preinstalled on
  Windows 11). Allow Nexus through the firewall on **Private** networks.
- **Linux** (dev only): `sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev
  librsvg2-dev libxdo-dev libssl-dev` first.

Environment knobs: `NEXUS_PORT=47000` (fixed QUIC port for firewalls/Tailscale),
`NEXUS_NO_MDNS=1` (no multicast), `RUST_LOG=debug`. Identity and pairings live in the OS app
data dir (`~/Library/Application Support/in.charusat.rush.nexus/core`,
`%APPDATA%\in.charusat.rush.nexus\core`). CI (`.github/workflows/build.yml`) builds the
.dmg on `macos-14` and the .msi/.exe on `windows-latest` and uploads them as artifacts.

**UI ↔ core.** Every method of `desktop/ui/src/lib/tauriBridge.ts` is a Rust command and every
`listen()` is a `nexus://<event>` emit (`devices`, `routes`, `stats`, `activity`,
`notification`, `transfer`), all driven by the core's event bus (no polling). Extra commands
for the pairing UI: `this_device`, `list_peers`, `arm_pairing`, `pair_with`, `unpair`,
`connect_addr`, `ping_all`, `push_clipboard`, `show_window`, `hide_window`,
`toggle_panel`; pairing progress is emitted as `nexus://pairing`. Until a pairing screen
exists, pair with the CLI demo node or from the dev tools console:
`await __TAURI__.core.invoke('pair_with', { peer: 'hp', code: '482913' })`.

## Known limits

- **DRM black screen.** Netflix, Prime Video, Disney+ and other HDCP/Widevine-protected
  video capture as black on macOS, Windows and Android. Remote control and TV extend (P3/P4)
  cannot show protected content; this is enforced by the OS, not a bug.
- **Mac secure input.** When a password field or an app with Secure Event Input is
  focused, macOS blocks synthetic keyboard events, so the air mouse / remote keyboard stops
  typing until focus leaves it. Input injection also needs the Accessibility permission.
- **Can't wake a sleeping Mac.** A sleeping MacBook drops Wi-Fi and its QUIC connection;
  Wake-on-LAN does not work over Wi-Fi on Apple Silicon laptops. Nexus reconnects as soon
  as it wakes (lid open / key press).
- **College Wi-Fi AP isolation.** Campus and hotel networks usually block device-to-device
  traffic and multicast, so mDNS finds nothing and direct connections fail. Use
  **Tailscale** on every device and connect by Tailscale IP: `--no-mdns`, then
  `/connect 100.x.y.z:47000` (use a fixed `--port`). After the first connection the address
  is remembered.
- **Desktop app, step 1.** Not yet real: battery levels, frame rate (reported as 0), routes
  (extend / cast / control are P2-P4), Nex insights, and file *bytes* (the app sends a
  `FileOffer` to the peer, no data yet). Local clipboard changes are pushed on demand
  (palette → Clipboard history) until the native watchers land; remote clipboard text is
  written to the OS clipboard. The island window does not yet pass clicks through its
  transparent area. On macOS **Cmd+K is taken globally** while Nexus runs (it shadows Cmd+K
  in other apps).
- **Phase 1 specifics.** Clipboard sync is plain text only. The core receives clipboard
  changes from platform watchers through `clipboard_changed()`; the native watchers
  (NSPasteboard, `AddClipboardFormatListener`, Android `OnPrimaryClipChangedListener`) ship
  with the desktop/mobile shells. All traffic shares one control stream per peer; bulk file
  data will move to dedicated QUIC streams with the file-transfer UI. If both devices dial
  each other at the same instant, one connection is dropped by a deterministic rule and a
  message queued in that millisecond can be lost (pings retry; clipboard is
  last-writer-wins anyway). Android 13+ only lets a foreground app read the clipboard.

## License

MIT, see `LICENSE`.
