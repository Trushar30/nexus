# desktop

Desktop shells for macOS and Windows. They are on-demand UIs: they subscribe to the
`nexus-core` event bus and never own networking state.

- `src-tauri/` — Tauri 2 app embedding `nexus-core` (path dependency `../../core`):
  tray / menu-bar icon (Open, Quick Panel, Quit), windows `main` (dashboard), `island`
  (borderless, transparent, always-on-top, top-centre) and `panel` (flyout next to the
  tray), global shortcut Cmd+K (macOS) / Ctrl+Space (Windows) for the command palette.
  - `src/bridge.rs` UI model: maps core peers to the UI's four device slots
    (mac / hp / phone / tv) and keeps latency + activity derived from core events.
  - `src/commands.rs` every command `ui/src/lib/tauriBridge.ts` invokes, plus pairing.
  - `src/events.rs` core `NexusEvent` → `nexus://<event>` emits.
  - `src/windows.rs`, `src/tray.rs`, `src/clipboard.rs`.
  - `icons/gen_icons.py` regenerates the 16 px tray glyph and the app icons (Pillow).
- `ui/` — the dashboard / island / panel web UI. In a browser it runs on a mock bridge.

Run: `cd ui && npm install && npm run tauri dev`. See the root README for builds.
