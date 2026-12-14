//! `#[tauri::command]`s: everything `desktop/ui/src/lib/tauriBridge.ts` invokes (dashboard,
//! files, toggles, pairing, windows).
//!
//! Commands return `Result<_, String>` so a failure rejects the JS promise with a readable
//! message. Actions the UI fires and forgets (`run_action`) resolve with a user-facing
//! sentence instead of rejecting, because the UI shows it as a toast.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use nexus_core::proto::{Command, CommandKind};
use nexus_core::{Envelope, Payload};
use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::bridge::*;
use crate::events;
use crate::windows;

type Res<T> = Result<T, String>;
type St<'a> = State<'a, Arc<Nexus>>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn envelope(payload: Payload) -> Envelope {
    Envelope { payload: Some(payload), ..Default::default() }
}

// ---------------------------------------------------------------------------------------
// bridge.ts surface
// ---------------------------------------------------------------------------------------

#[tauri::command]
pub fn get_profile(nx: St) -> Profile {
    nx.profile()
}

#[tauri::command]
pub fn get_devices(nx: St) -> Vec<Device> {
    nx.devices()
}

#[tauri::command]
pub fn get_routes(nx: St) -> Vec<Route> {
    nx.routes()
}

#[tauri::command]
pub fn get_stats(nx: St) -> MeshStats {
    nx.stats()
}

#[tauri::command]
pub fn get_activity(nx: St) -> Vec<ActivityItem> {
    nx.activity(6)
}

#[tauri::command]
pub fn get_insights(nx: St) -> Vec<Insight> {
    let dismissed = lock(&nx.model).dismissed_insights.clone();
    nx.insights().into_iter().filter(|i| !dismissed.contains(&i.id)).collect()
}

#[tauri::command]
pub async fn run_action(app: AppHandle, nx: St<'_>, action: String) -> Res<String> {
    let nx = nx.inner().clone();
    Ok(match action.as_str() {
        "clipboard-history" => push_clipboard_inner(&app, &nx)?,
        "find-phone" => {
            let Some(phone) = nx.resolve("phone").filter(|p| p.paired) else {
                return Ok("No phone is paired yet".into());
            };
            let cmd =
                Command { kind: CommandKind::FindDevice as i32, target_device: phone.id.clone(), ..Default::default() };
            match nx.node.send(&phone.id, envelope(Payload::Command(cmd))).await {
                Ok(()) => {
                    events::activity(&app, &nx, "notify", "Find my phone · ringing".into());
                    // TODO(P2): the phone app handles FIND_DEVICE (rings even on silent).
                    format!("Asked {} to ring", phone.name)
                }
                Err(e) => format!("Couldn't reach {}: {e}", phone.name),
            }
        }
        // TODO(P4): extend to TV (Command::EXTEND_TO_TV + screen stream).
        "extend-mac-tv" | "extend-hp-tv" => "Extend to TV arrives in Phase 4".into(),
        // TODO(P3): Mac <-> Windows remote control.
        "control-hp" => "Remote control arrives in Phase 3".into(),
        // TODO(P2): phone as air mouse (InputEvent).
        "air-mouse" => "Air mouse arrives in Phase 2".into(),
        // UI handles send-file-phone itself (file picker + send_files).
        other => format!("Unknown action: {other}"),
    })
}

#[tauri::command]
pub fn stop_route(route_id: String) -> Res<()> {
    // TODO(P2-P4): no routes exist yet, so there is nothing to stop.
    tracing::debug!(%route_id, "stop_route: no routes in phase 1");
    Ok(())
}

/// Send files (absolute paths from the native picker or a window drop) to a paired device.
/// Each file is its own resumable, SHA-256 verified transfer; progress arrives as
/// `nexus://transfer`. The returned transfers are in state `waiting` (for the peer to accept).
#[tauri::command]
pub async fn send_files(nx: St<'_>, app: AppHandle, to: String, files: Vec<FileMeta>) -> Res<Vec<Transfer>> {
    let nx = nx.inner().clone();
    let slot = parse_slot(&to).ok_or_else(|| format!("unknown device {to}"))?;
    let peer = nx.resolve(slot).filter(|p| p.paired).ok_or_else(|| format!("{} is not paired", short_of(slot)))?;
    let mut out = Vec::new();
    for f in files {
        let Some(path) = f.path.filter(|p| !p.is_empty()) else {
            return Err(format!("{}: no file path (drop the file on the window or use the picker)", f.name));
        };
        let info = nx.node.send_file(&peer.id, PathBuf::from(&path)).await.map_err(err)?;
        let t = Transfer {
            id: info.id,
            name: info.name,
            from: nx.this_slot(),
            to: slot,
            progress: 0.0,
            done: false,
            direction: "out",
            state: "waiting",
            bytes: 0,
            total: info.size,
            error: None,
            path: Some(path),
            peer_name: peer.name.clone(),
        };
        lock(&nx.model).put_transfer(t.clone());
        events::emit_transfer(&app, &t);
        out.push(t);
    }
    Ok(out)
}

/// Native file picker (multi-select). Returns the chosen files with their paths; empty if
/// the user cancelled.
#[tauri::command]
pub async fn pick_files(app: AppHandle) -> Res<Vec<FileMeta>> {
    let picked = app.dialog().file().set_title("Send with Nexus").blocking_pick_files().unwrap_or_default();
    Ok(picked
        .into_iter()
        .filter_map(|fp| fp.into_path().ok())
        .map(|p| FileMeta {
            name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            size: std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0),
            path: Some(p.display().to_string()),
        })
        .collect())
}

/// Metadata for dropped paths (Tauri drag-drop gives paths only).
#[tauri::command]
pub fn stat_paths(paths: Vec<String>) -> Vec<FileMeta> {
    paths
        .into_iter()
        .filter_map(|p| {
            let meta = std::fs::metadata(&p).ok().filter(|m| m.is_file())?;
            let name = PathBuf::from(&p).file_name()?.to_string_lossy().into_owned();
            Some(FileMeta { name, size: meta.len(), path: Some(p) })
        })
        .collect()
}

#[tauri::command]
pub fn accept_file(nx: St, id: String) -> Res<()> {
    nx.node.accept_file(&id).map_err(err)
}

#[tauri::command]
pub fn decline_file(nx: St, id: String) -> Res<()> {
    nx.node.decline_file(&id).map_err(err)
}

#[tauri::command]
pub fn cancel_transfer(nx: St, id: String) -> Res<()> {
    nx.node.cancel_transfer(&id).map_err(err)
}

/// Live and recently finished transfers (for windows that open mid-transfer).
#[tauri::command]
pub fn get_transfers(nx: St) -> Vec<Transfer> {
    lock(&nx.model).transfers.values().cloned().collect()
}

#[tauri::command]
pub fn get_toggles(nx: St) -> HashMap<String, bool> {
    nx.toggles()
}

#[tauri::command]
pub fn set_toggle(app: AppHandle, nx: St, id: String, on: bool) -> Res<()> {
    match id.as_str() {
        "clipboard" => nx.clipboard_on.store(on, Ordering::Release),
        // DND lives in the core and is mirrored to peers that sync it.
        "dnd" => {
            nx.node.set_dnd(on);
            events::emit_toggles(&app, nx.inner());
            return Ok(());
        }
        // TODO(P2-P4): extend / control / airmouse / share drive real engines.
        "extend" | "control" | "airmouse" | "share" => {}
        other => return Err(format!("unknown toggle {other}")),
    }
    lock(&nx.model).toggles.insert(id, on);
    events::emit_toggles(&app, nx.inner());
    Ok(())
}

#[tauri::command]
pub fn dismiss_insight(nx: St, id: String) -> Res<()> {
    lock(&nx.model).dismissed_insights.push(id);
    Ok(())
}

/// Inline reply to a mirrored notification: a `NotificationAction` back to the device
/// that posted it.
#[tauri::command]
pub async fn reply_to_notification(app: AppHandle, nx: St<'_>, id: String, text: String) -> Res<()> {
    let nx = nx.inner().clone();
    let from = lock(&nx.model)
        .notification_from
        .get(&id)
        .cloned()
        .ok_or_else(|| "that notification is no longer available".to_string())?;
    nx.node.reply_to_notification(&from, &id, &text).await.map_err(err)?;
    let preview: String = text.chars().take(24).collect();
    events::activity(&app, &nx, "notify", format!("Replied · “{preview}”"));
    Ok(())
}

/// Nex placeholder: answers from real mesh state.
#[tauri::command]
pub fn ask_nex(nx: St, prompt: String) -> String {
    // TODO(P5): the Nex insight engine.
    let devices = nx.devices();
    let live: Vec<&str> = devices.iter().filter(|d| d.status == "live").map(|d| d.short).collect();
    let paired = nx.node.paired_devices().map(|v| v.len()).unwrap_or(0);
    let stats = nx.stats();
    let p = prompt.to_lowercase();
    if paired == 0 {
        return "No devices are paired yet. Open Nexus on another device and pair with its 6-digit code.".into();
    }
    if let Some(d) = devices.iter().find(|d| p.contains(&d.short.to_lowercase())) {
        return match d.status {
            "live" if d.latency_ms > 0 => format!("{} is connected, {} ms away.", d.name, d.latency_ms),
            "live" => format!("{} is connected.", d.name),
            "idle" => format!("{} is paired but not reachable right now.", d.name),
            "ready" => format!("{} is on the network but not paired yet.", d.name),
            _ => format!("I haven't seen a {} yet.", d.short),
        };
    }
    let lat = if stats.latency_ms > 0 { format!(" Mesh latency is {} ms.", stats.latency_ms) } else { String::new() };
    format!("{} of {} paired devices are live ({}).{}", live.len().saturating_sub(1), paired, live.join(", "), lat)
}

// ---------------------------------------------------------------------------------------
// pairing, peers, clipboard, windows (beyond bridge.ts; for the pairing UI step)
// ---------------------------------------------------------------------------------------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThisDevice {
    id: String,
    name: String,
    slot: &'static str,
    fingerprint: String,
    addr: Option<String>,
}

#[tauri::command]
pub fn this_device(nx: St) -> ThisDevice {
    ThisDevice {
        id: nx.node.id().to_string(),
        name: nx.node.info().name.clone(),
        slot: nx.this_slot(),
        fingerprint: nx.node.fingerprint(),
        addr: nx.node.local_addr().ok().map(|a| a.to_string()),
    }
}

#[tauri::command]
pub fn list_peers(nx: St) -> Vec<PeerInfo> {
    nx.peers()
}

/// Arm a fresh 6-digit code on this device (show it; the other device types it in).
#[tauri::command]
pub fn arm_pairing(nx: St) -> String {
    nx.node.arm_pairing()
}

/// Pair with `peer` (core id or slot) using the code the other device shows.
#[tauri::command]
pub async fn pair_with(nx: St<'_>, peer: String, code: String) -> Res<PeerInfo> {
    let nx = nx.inner().clone();
    let target = nx.resolve(&peer).ok_or_else(|| format!("unknown device {peer}"))?;
    let dev = nx.node.pair_with(&target.id, code.trim()).await.map_err(err)?;
    Ok(nx.resolve(&dev.id).unwrap_or(target))
}

#[tauri::command]
pub fn unpair(app: AppHandle, nx: St, peer: String) -> Res<bool> {
    let target = nx.resolve(&peer).ok_or_else(|| format!("unknown device {peer}"))?;
    let removed = nx.node.unpair(&target.id).map_err(err)?;
    if removed {
        events::activity(&app, nx.inner(), "notify", format!("Unpaired · {}", target.name));
    }
    // The core drops the link without a Disconnected event; refresh the UI and watcher.
    lock(&nx.model).rtt_ms.remove(&target.id);
    if let Some(w) = nx.watcher.get() {
        w.set_active(nx.paired_connected() > 0);
    }
    events::emit_devices(&app, nx.inner());
    Ok(removed)
}

/// Dial an address directly (no mDNS: Tailscale, AP-isolated Wi-Fi). Returns the peer id.
#[tauri::command]
pub async fn connect_addr(nx: St<'_>, addr: String) -> Res<String> {
    let addr: SocketAddr = addr.trim().parse().map_err(|_| format!("not an ip:port address: {addr}"))?;
    nx.inner().node.connect(addr).await.map_err(err)
}

/// Measure RTT to every connected peer now (results arrive as `nexus://stats`/`devices`).
#[tauri::command]
pub fn ping_all(nx: St) {
    events::ping_all(nx.inner());
}

/// Push the current OS clipboard text to all paired peers.
#[tauri::command]
pub fn push_clipboard(app: AppHandle, nx: St) -> Res<String> {
    push_clipboard_inner(&app, nx.inner())
}

fn push_clipboard_inner(app: &AppHandle, nx: &Arc<Nexus>) -> Res<String> {
    if !nx.clipboard_enabled() {
        return Ok("Clipboard sync is off".into());
    }
    let text = nx.clipboard.get_text().map_err(err)?.unwrap_or_default();
    if text.is_empty() {
        return Ok("Clipboard is empty".into());
    }
    let sent = nx.node.clipboard_changed(&text);
    if sent > 0 {
        events::activity(app, nx, "clipboard", format!("Clipboard · {} → {sent} devices", short_of(nx.this_slot())));
    }
    Ok(match sent {
        0 => "Clipboard already in sync (or no device connected)".into(),
        1 => "Clipboard sent to 1 device".into(),
        n => format!("Clipboard sent to {n} devices"),
    })
}

#[tauri::command]
pub fn show_window(app: AppHandle, nx: St, label: String) -> Res<()> {
    windows::show(&app, &label).map_err(err)?;
    if label == windows::MAIN {
        events::ping_all(nx.inner());
    }
    Ok(())
}

#[tauri::command]
pub fn hide_window(app: AppHandle, label: String) -> Res<()> {
    windows::hide(&app, &label).map_err(err)
}

#[tauri::command]
pub fn toggle_panel(app: AppHandle) -> Res<()> {
    windows::toggle_panel(&app, None).map_err(err)
}
