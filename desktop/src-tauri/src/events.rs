//! Core event bus -> `nexus://<event>` emits for every window.
//!
//! One task awaits the core's broadcast channel; each `NexusEvent` updates the derived model
//! and re-emits what changed. Latency is measured with one ping when a paired peer
//! connects and when the dashboard is opened, never on a timer.

use std::sync::Arc;

use nexus_core::proto::{envelope::Payload, CommandKind};
use nexus_core::NexusEvent;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};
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
            }
            emit_devices(app, nx);
        }
        NexusEvent::Disconnected { id } => {
            lock(&nx.model).rtt_ms.remove(&id);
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
            emit_devices(app, nx);
        }
        NexusEvent::PairingFailed { id, reason } => emit(app, "pairing", PairingEvent::Failed { id, reason }),
        NexusEvent::Pong { id, rtt } => {
            let ms = (rtt.as_micros() as f64 / 1000.0).round().max(1.0) as u32;
            lock(&nx.model).push_latency(&id, ms);
            emit(app, "stats", nx.stats());
            emit_devices(app, nx);
        }
        NexusEvent::ClipboardChanged { from, .. } => {
            let text = format!("Clipboard · {} → {}", nx.name_of(&from), short_of(nx.this_slot()));
            activity(app, nx, "clipboard", text);
        }
        NexusEvent::Notification { from, notification: n } => {
            lock(&nx.model).notification_from.insert(n.id.clone(), from.clone());
            if nx.dnd() {
                return;
            }
            let who = if n.title.is_empty() { nx.name_of(&from) } else { n.title.clone() };
            activity(app, nx, "notify", format!("Notification · {who} → {}", short_of(nx.this_slot())));
            emit(app, "notification", PhoneNotification { id: n.id, app: n.app, from: who, text: n.body });
            // The island is the notification surface: show it on demand.
            if let Err(e) = windows::show(app, windows::ISLAND) {
                tracing::debug!("island show failed: {e}");
            }
        }
        NexusEvent::Message { from, envelope } => match envelope.payload {
            Some(Payload::FileOffer(offer)) => {
                // TODO(files): accept/decline UI + receiving the byte stream.
                activity(app, nx, "file", format!("File offered · {} ← {}", offer.name, nx.name_of(&from)));
            }
            Some(Payload::Command(c)) if c.kind == CommandKind::FindDevice as i32 => {
                // TODO(P2): play a sound / flash the island.
                activity(app, nx, "notify", format!("{} is looking for this device", nx.name_of(&from)));
            }
            _ => tracing::debug!(%from, "unhandled message"),
        },
        NexusEvent::Error { message } => tracing::warn!("core: {message}"),
    }
}
