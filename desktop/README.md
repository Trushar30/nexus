# desktop

Desktop shells for macOS and Windows. They are on-demand UIs: they subscribe to the
`nexus-core` daemon's event bus and never own networking state.

- `ui/` — the dashboard / island / panel web UI (separate workstream).
- Phase 1 runs through `core/examples/node.rs`; the tray/menu-bar host that embeds
  `nexus-core` (via Tauri on Windows, Swift + UniFFI on macOS) lands with Phase 2.
