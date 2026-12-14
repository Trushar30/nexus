//! `#[tauri::command]`s. The first block is exactly what `desktop/ui/src/lib/tauriBridge.ts`
//! invokes; the second block is the pairing/window surface the next UI step will use.
//!
//! Commands return `Result<_, String>` so a failure rejects the JS promise with a readable
//! message. Actions the UI fires and forgets (`run_action`) resolve with a user-facing
//! sentence instead of rejecting, because the UI shows it as a toast.

use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use nexus_core::proto::{Command, CommandKind, FileOffer, NotificationAction};
use nexus_core::{Envelope, Payload};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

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

/// Offer files to a paired device. Phase 1 sends the `FileOffer` metadata over the real
/// QUIC link; the byte stream (dedicated QUIC streams + FileChunk/FileAck) is TODO, and the
/// UI only gives us names and sizes, not paths.
#[tauri::command]
pub async fn send_files(app: AppHandle, nx: St<'_>, to: String, files: Vec<FileMeta>) -> Res<Transfer> {
    let nx = nx.inner().clone();
    let slot = parse_slot(&to).ok_or_else(|| format!("unknown device {to}"))?;
    let peer = nx.resolve(slot).filter(|p| p.paired).ok_or_else(|| format!("{} is not paired", short_of(slot)))?;
    let name = match files.as_slice() {
        [one] => one.name.clone(),
        many => format!("{} files", many.len()),
    };
    let transfer =
        Transfer { id: uid(), name: name.clone(), from: nx.this_slot(), to: slot, progress: 0.0, done: false };
    let t = transfer.clone();
    // Send after the command returns so the UI's "Sending" toast exists before "done" lands.
    tauri::async_runtime::spawn(async move {
        let mut ok = true;
        for f in files {
            let offer = FileOffer {
                transfer_id: format!("{}-{}", t.id, uid()),
                name: f.name,
                size: f.size,
                mime: String::new(),
                sha256: Vec::new(),
            };
            if let Err(e) = nx.node.send(&peer.id, envelope(Payload::FileOffer(offer))).await {
                tracing::warn!("file offer to {} failed: {e}", peer.id);
                ok = false;
                break;
            }
        }
        let text = if ok {
            format!("File offered · {} → {}", t.name, short_of(t.to))
        } else {
            format!("File offer failed · {} → {}", t.name, short_of(t.to))
        };
        events::activity(&app, &nx, "file", text);
        // TODO(files): real progress from FileAck.received_bytes once bytes are streamed.
        let _ = app.emit("nexus://transfer", Transfer { progress: if ok { 1.0 } else { 0.0 }, done: true, ..t });
    });
    Ok(transfer)
}

#[tauri::command]
pub fn set_toggle(nx: St, id: String, on: bool) -> Res<()> {
    match id.as_str() {
        "clipboard" => nx.clipboard_on.store(on, Ordering::Release),
        "dnd" => {}
        // TODO(P2-P4): extend / control / airmouse / share drive real engines.
        "extend" | "control" | "airmouse" | "share" => {}
        other => return Err(format!("unknown toggle {other}")),
    }
    lock(&nx.model).toggles.insert(id, on);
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
    let action = NotificationAction { notification_id: id, action_id: "reply".into(), reply_text: text.clone() };
    nx.node.send(&from, envelope(Payload::NotificationAction(action))).await.map_err(err)?;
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
pub fn unpair(nx: St, peer: String) -> Res<bool> {
    let target = nx.resolve(&peer).ok_or_else(|| format!("unknown device {peer}"))?;
    nx.node.unpair(&target.id).map_err(err)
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
