//! Nexus desktop: a tray/menu-bar app that embeds the `nexus-core` daemon and serves the
//! `desktop/ui` web UI in three on-demand windows (dashboard, island, quick panel).

// No console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bridge;
mod clipboard;
mod commands;
mod events;
mod tray;
mod windows;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use nexus_core::{DeviceKind, Node, NodeConfig};
use tauri::Manager;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

use crate::bridge::{Model, Nexus};

fn this_kind() -> DeviceKind {
    if cfg!(target_os = "macos") {
        DeviceKind::Mac
    } else if cfg!(target_os = "windows") {
        DeviceKind::Windows
    } else {
        // Linux desktops are dev machines for now; they take the laptop slot.
        // TODO: a dedicated Linux slot in the UI.
        DeviceKind::Windows
    }
}

fn device_name() -> String {
    let host = gethostname::gethostname().to_string_lossy().trim().to_string();
    let host = host.strip_suffix(".local").unwrap_or(&host).to_string();
    // "(none)" / "localhost": containers and unconfigured hosts.
    if host.is_empty() || host == "(none)" || host.eq_ignore_ascii_case("localhost") {
        match this_kind() {
            DeviceKind::Mac => "Mac".into(),
            _ => "PC".into(),
        }
    } else {
        host
    }
}

fn user_name() -> String {
    std::env::var("NEXUS_USER")
        .or_else(|_| std::env::var("USER"))
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|s| !s.is_empty())
        .map(|s| {
            let mut c = s.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .unwrap_or_else(|| "there".into())
}

/// Cmd+K on macOS, Ctrl+Space on Windows/Linux.
fn palette_shortcut() -> Shortcut {
    if cfg!(target_os = "macos") {
        Shortcut::new(Some(Modifiers::SUPER), Code::KeyK)
    } else {
        Shortcut::new(Some(Modifiers::CONTROL), Code::Space)
    }
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,nexus_core=info,nexus_desktop=info".into()),
        )
        .init();

    // `--background` (autostart): start in the tray without opening the dashboard.
    let background = std::env::args().any(|a| a == "--background" || a == "--hidden");
    let shortcut = palette_shortcut();

    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, sc, event| {
                    if event.state() == ShortcutState::Pressed && sc == &shortcut {
                        if let Err(e) = windows::toggle_palette(app) {
                            tracing::warn!("palette toggle failed: {e}");
                        }
                    }
                })
                .build(),
        )
        .setup(move |app| {
            let handle = app.handle().clone();

            // ---- core node ----
            let data_dir = app.path().app_data_dir()?;
            let clipboard_on = Arc::new(AtomicBool::new(true));
            let clipboard = Arc::new(clipboard::GatedClipboard::new(clipboard_on.clone()));
            let mut config = NodeConfig::new(device_name(), this_kind(), data_dir.join("core"));
            config.clipboard = Some(clipboard.clone());
            if let Ok(port) = std::env::var("NEXUS_PORT") {
                // Fixed port for firewall rules / Tailscale (`NEXUS_PORT=47000`).
                let port: u16 = port.trim().parse().map_err(|e| format!("NEXUS_PORT: {e}"))?;
                config.listen.set_port(port);
            }
            if std::env::var("NEXUS_NO_MDNS").is_ok() {
                config.discovery = false;
            }
            // Node::start binds a socket and opens SQLite: fast, so block on it here and
            // have every command see a ready node.
            let node = tauri::async_runtime::block_on(Node::start(config))?;
            let nx = Arc::new(Nexus {
                node,
                model: Mutex::new(Model::default()),
                clipboard_on,
                clipboard,
                user_name: user_name(),
                watcher: Default::default(),
            });
            app.manage(nx.clone());
            // Subscribe before anything can connect, then start the clipboard watcher.
            tauri::async_runtime::spawn(events::forward(handle.clone(), nx.clone()));
            let _ = nx.watcher.set(clipboard::watch(handle.clone(), nx.clone()));
            if let Some(w) = nx.watcher.get() {
                w.set_active(nx.paired_connected() > 0);
            }

            // ---- tray + shortcut ----
            tray::install(&handle)?;
            if let Err(e) = handle.global_shortcut().register(shortcut) {
                // Another app owns the combo; the in-window ⌘K/Ctrl+K still works.
                tracing::warn!("global shortcut {shortcut:?} unavailable: {e}");
            }

            // ---- windows: dashboard created hidden, shown unless started in background ----
            let main = windows::build_main(&handle, false)?;
            if !background {
                main.show()?;
                main.set_focus()?;
            }
            Ok(())
        })
        // Focus changes are the cheap moment to look at the clipboard (macOS/Linux).
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Focused(_) = event {
                if let Some(nx) = window.app_handle().try_state::<Arc<Nexus>>() {
                    if let Some(w) = nx.watcher.get() {
                        w.kick(clipboard::Kick::Focus);
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_profile,
            commands::get_devices,
            commands::get_routes,
            commands::get_stats,
            commands::get_activity,
            commands::get_insights,
            commands::run_action,
            commands::stop_route,
            commands::send_files,
            commands::pick_files,
            commands::stat_paths,
            commands::accept_file,
            commands::decline_file,
            commands::cancel_transfer,
            commands::get_transfers,
            commands::get_toggles,
            commands::set_toggle,
            commands::dismiss_insight,
            commands::reply_to_notification,
            commands::ask_nex,
            commands::this_device,
            commands::list_peers,
            commands::arm_pairing,
            commands::pair_with,
            commands::unpair,
            commands::connect_addr,
            commands::ping_all,
            commands::push_clipboard,
            commands::show_window,
            commands::hide_window,
            commands::toggle_panel,
        ])
        .build(tauri::generate_context!())
        .expect("failed to build Nexus")
        .run(|app, event| match event {
            // Tray app: closing every window must not quit.
            tauri::RunEvent::ExitRequested { api, code: None, .. } => api.prevent_exit(),
            tauri::RunEvent::Exit => {
                if let Some(nx) = app.try_state::<Arc<Nexus>>() {
                    nx.node.shutdown();
                }
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => {
                let _ = windows::open_main(app);
            }
            _ => {}
        });
}
