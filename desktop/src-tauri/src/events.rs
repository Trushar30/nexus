//! Core event bus -> `nexus://<event>` emits for every window.
//!
//! One task awaits the core's broadcast channel; each `NexusEvent` updates the derived model
//! and re-emits what changed. Latency is measured with one ping when a paired peer
//! connects and when the dashboard is opened, never on a timer.
//!
//! Notifications: a native OS notification (tauri-plugin-notification) **and** the island
//! (macOS) / toast window (Windows, Linux) with quick reply. Suppressed while DND is on.

use std::sync::Arc;

use nexus_core::proto::{envelope::Payload, CommandKind};
use nexus_core::{Direction, NexusEvent};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::broadcast::error::RecvError;

use crate::bridge::*;
use crate::windows;

fn emit<R: Runtime, S: Serialize + Clone>(app: &AppHandle<R>, event: &str, payload: S) {
    if let Err(e) = app.emit(&format!("nexus://{event}"), payload) {
        tracing::debug!("emit {event} failed: {e}");
    }
}

pub fn emit_devices<R: Runtime>(app: &AppHandle<R>, nx: &Nexus) {
    emit(app, "devices", nx.devices());
}

/// Record and emit one activity item.
pub fn activity<R: Runtime>(app: &AppHandle<R>, nx: &Nexus, kind: &'static str, text: String) {
    let item = lock(&nx.model).push_activity(kind, text);
    emit(app, "activity", item);
}

pub fn emit_transfer<R: Runtime>(app: &AppHandle<R>, t: &Transfer) {
    emit(app, "transfer", t.clone());
}

pub fn emit_toggles<R: Runtime>(app: &AppHandle<R>, nx: &Nexus) {
    emit(app, "toggles", nx.toggles());
}

/// Bring up the platform's transient surface: the island on macOS, the toast window
/// elsewhere.
pub fn show_surface<R: Runtime>(app: &AppHandle<R>) {
    if let Err(e) = windows::show(app, windows::surface()) {
        tracing::debug!("surface show failed: {e}");
    }
}

/// Native OS notification (Notification Center / Windows toast / libnotify).
fn native_notification<R: Runtime>(app: &AppHandle<R>, title: &str, body: &str) {
    if let Err(e) = app.notification().builder().title(title).body(body).show() {
        tracing::debug!("native notification failed: {e}");
    }
}

/// Recompute whether the clipboard watcher should run (any paired peer connected).
fn update_watcher(nx: &Nexus) {
    if let Some(w) = nx.watcher.get() {
        w.set_active(nx.paired_connected() > 0);
    }
}

/// Update a transfer in the model and emit it. Unknown ids are ignored.
fn update_transfer<R: Runtime>(app: &AppHandle<R>, nx: &Nexus, id: &str, f: impl FnOnce(&mut Transfer)) -> Option<Transfer> {
    let t = {
        let mut m = lock(&nx.model);
        let t = m.transfers.get_mut(id)?;
        f(t);
        t.clone()
    };
    emit_transfer(app, &t);
    Some(t)
}

/// Ping every connected paired peer once; Pong events update latency.
pub fn ping_all(nx: &Arc<Nexus>) {
    for (info, paired) in nx.node.connected() {
        if paired {
            ping_one(nx, info.id);
        }
    }
}

fn ping_one(nx: &Arc<Nexus>, id: String) {
    let node = nx.node.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = node.ping(&id).await {
            tracing::debug!(peer = %id, "ping failed: {e}");
        }
    });
}

#[derive(Clone, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
enum PairingEvent {
    Armed { code: String },
    Requested { id: String, name: String },
    Paired { id: String, name: String },
    Failed { id: String, reason: String },
}

/// Forward core events until the node shuts down.
pub async fn forward<R: Runtime>(app: AppHandle<R>, nx: Arc<Nexus>) {
    let mut rx = nx.node.events();
    loop {
        let ev = match rx.recv().await {
            Ok(ev) => ev,
            Err(RecvError::Lagged(n)) => {
                tracing::warn!("ui event forwarder lagged by {n} events; resyncing");
                emit_devices(&app, &nx);
                emit(&app, "stats", nx.stats());
                continue;
            }
            Err(RecvError::Closed) => break,
        };
        handle(&app, &nx, ev);
    }
}

fn handle<R: Runtime>(app: &AppHandle<R>, nx: &Arc<Nexus>, ev: NexusEvent) {
    match ev {
        NexusEvent::Started { id, addr } => {
            tracing::info!(%id, %addr, "core started");
            emit_devices(app, nx);
        }
        NexusEvent::PeerDiscovered(_) | NexusEvent::PeerLost { .. } => emit_devices(app, nx),
        NexusEvent::Connected { device, paired, .. } => {
            if paired {
                ping_one(nx, device.id.clone());
                // Load the (hidden) notification surface once a peer can send us something,
                // so the first notification or file offer is not lost to page load.
                if let Err(e) = windows::ensure(app, windows::surface()) {
                    tracing::debug!("surface preload failed: {e}");
                }
            }
            update_watcher(nx);
            emit_devices(app, nx);
        }
        NexusEvent::Disconnected { id } => {
            lock(&nx.model).rtt_ms.remove(&id);
            update_watcher(nx);
            emit_devices(app, nx);
            emit(app, "stats", nx.stats());
        }
        NexusEvent::PairingCodeArmed { code } => emit(app, "pairing", PairingEvent::Armed { code }),
        NexusEvent::PairingRequested { device } => {
            emit(app, "pairing", PairingEvent::Requested { id: device.id, name: device.name })
        }
        NexusEvent::Paired(dev) => {
            activity(app, nx, "notify", format!("Paired · {}", dev.name));
            emit(app, "pairing", PairingEvent::Paired { id: dev.id.clone(), name: dev.name });
            ping_one(nx, dev.id);
            update_watcher(nx);
            emit_devices(app, nx);
        }
        NexusEvent::PairingFailed { id, reason } => emit(app, "pairing", PairingEvent::Failed { id, reason }),
        NexusEvent::Pong { id, rtt } => {
            let ms = (rtt.as_micros() as f64 / 1000.0).round().max(1.0) as u32;
            lock(&nx.model).push_latency(&id, ms);
            emit(app, "stats", nx.stats());
            emit_devices(app, nx);
        }
        NexusEvent::ClipboardChanged { from, update } => {
            let what = if update.mime == "image/png" { " · image" } else { "" };
            let text = format!("Clipboard · {} → {}{what}", nx.name_of(&from), short_of(nx.this_slot()));
            activity(app, nx, "clipboard", text);
        }
        NexusEvent::Notification { from, notification: n } => {
            lock(&nx.model).notification_from.insert(n.id.clone(), from.clone());
            if nx.dnd() || n.silent {
                return;
            }
            let who = if n.title.is_empty() { nx.name_of(&from) } else { n.title.clone() };
            activity(app, nx, "notify", format!("Notification · {who} → {}", short_of(nx.this_slot())));
            let title = if n.app.is_empty() { who.clone() } else { format!("{} · {who}", n.app) };
            native_notification(app, &title, &n.body);
            emit(app, "notification", PhoneNotification { id: n.id, app: n.app, from: who, text: n.body });
            show_surface(app);
        }
        NexusEvent::NotificationAction { from, action } => {
            // Someone replied to a notification this device mirrored. The desktop does not
            // originate notifications yet (that is the phone app's job), so just log it.
            let preview: String = action.reply_text.chars().take(24).collect();
            activity(app, nx, "notify", format!("Reply from {} · “{preview}”", nx.name_of(&from)));
        }
        NexusEvent::PeerStatus { .. } => emit_devices(app, nx),
        NexusEvent::DndChanged { on, from } => {
            if let Some(from) = from {
                let state = if on { "on" } else { "off" };
                activity(app, nx, "notify", format!("Do Not Disturb {state} · synced from {}", nx.name_of(&from)));
            }
            emit_toggles(app, nx);
        }
        NexusEvent::FileOffered(info) => {
            let peer_slot = nx.resolve(&info.peer).and_then(|p| p.slot).unwrap_or("phone");
            let peer_name = nx.name_of(&info.peer);
            let t = Transfer {
                id: info.id.clone(),
                name: info.name.clone(),
                from: peer_slot,
                to: nx.this_slot(),
                progress: 0.0,
                done: false,
                direction: "in",
                state: "offered",
                bytes: 0,
                total: info.size,
                error: None,
                path: None,
                peer_name: peer_name.clone(),
            };
            lock(&nx.model).put_transfer(t.clone());
            emit_transfer(app, &t);
            activity(app, nx, "file", format!("File offered · {} ← {peer_name}", info.name));
            if !nx.dnd() {
                native_notification(app, &format!("{peer_name} wants to send a file"), &info.name);
            }
            show_surface(app);
        }
        NexusEvent::FileProgress { id, bytes, .. } => {
            update_transfer(app, nx, &id, |t| {
                t.state = "active";
                t.set_bytes(bytes);
            });
        }
        NexusEvent::FileInterrupted { id, .. } => {
            update_transfer(app, nx, &id, |t| t.state = "paused");
        }
        NexusEvent::FileCompleted { id, direction, path, resumed_from, .. } => {
            let t = update_transfer(app, nx, &id, |t| {
                t.set_bytes(t.total);
                t.state = "done";
                t.done = true;
                t.path = path.as_ref().map(|p| p.display().to_string());
            });
            if let Some(t) = t {
                let resumed = if resumed_from > 0 { " · resumed" } else { "" };
                let text = match direction {
                    Direction::Incoming => format!("File saved · {} ← {}{resumed}", t.name, t.peer_name),
                    Direction::Outgoing => format!("File sent · {} → {}{resumed}", t.name, t.peer_name),
                };
                activity(app, nx, "file", text);
                if direction == Direction::Incoming {
                    show_surface(app);
                }
            }
        }
        NexusEvent::FileFailed { id, reason, .. } => {
            let t = update_transfer(app, nx, &id, |t| {
                t.state = "failed";
                t.done = true;
                t.error = Some(reason.clone());
            });
            if let Some(t) = t {
                activity(app, nx, "file", format!("File {} · {}", reason, t.name));
            }
        }
        NexusEvent::Message { from, envelope } => match envelope.payload {
            Some(Payload::Command(c)) if c.kind == CommandKind::FindDevice as i32 => {
                // TODO(P2): play a sound / flash the island.
                activity(app, nx, "notify", format!("{} is looking for this device", nx.name_of(&from)));
            }
            _ => tracing::debug!(%from, "unhandled message"),
        },
        NexusEvent::Error { message } => tracing::warn!("core: {message}"),
    }
}
