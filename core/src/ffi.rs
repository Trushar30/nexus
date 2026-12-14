//! FFI surface (feature `uniffi`).
//!
//! This is the exact shape that will be exported to Swift (macOS app, menu bar, widgets) and
//! Kotlin (Android phone + TV) through UniFFI in a later phase. It is written in plain,
//! FFI-friendly Rust today (owned strings, records, a callback trait, blocking calls on an
//! owned runtime) so the bindings become a matter of adding `#[uniffi::export]` /
//! `#[derive(uniffi::Record)]` attributes plus `uniffi::setup_scaffolding!()`, without
//! touching the core. The `uniffi` crate itself is intentionally not a dependency yet.
//!
//! Planned exports:
//! - `FfiNode::start(config: FfiConfig, listener: Box<dyn FfiEventListener>) -> FfiNode`
//! - `FfiNode::arm_pairing() -> String`
//! - `FfiNode::pair_with(peer_id, code) -> FfiDevice`
//! - `FfiNode::paired_devices() -> Vec<FfiDevice>`
//! - `FfiNode::ping_ms(peer_id) -> f64`
//! - `FfiNode::clipboard_changed(text) -> u32`
//! - `FfiNode::send_envelope(peer_id, protobuf_bytes)` (UIs build envelopes from the shared
//!   `nexus.proto` using their native protobuf libraries)
//! - callback `FfiEventListener::on_event(FfiEvent)`

use std::sync::Arc;

use crate::events::NexusEvent;
use crate::proto::DeviceKind;
use crate::{Node, NodeConfig, Result};

/// Record: config handed over from Swift/Kotlin.
#[derive(Debug, Clone)]
pub struct FfiConfig {
    pub name: String,
    /// 1 Mac, 2 Windows, 3 Phone, 4 TV (matches `DeviceKind`).
    pub kind: i32,
    pub data_dir: String,
    pub discovery: bool,
}

/// Record: a paired device.
#[derive(Debug, Clone)]
pub struct FfiDevice {
    pub id: String,
    pub name: String,
    pub kind: i32,
    pub fingerprint_hex: String,
}

/// Flattened event for foreign UIs: a kind tag, the peer id and a human/JSON-ish payload.
#[derive(Debug, Clone)]
pub struct FfiEvent {
    pub kind: String,
    pub peer_id: String,
    pub detail: String,
}

/// Callback interface implemented in Swift/Kotlin.
pub trait FfiEventListener: Send + Sync {
    fn on_event(&self, event: FfiEvent);
}

/// Object: owns a Tokio runtime so foreign callers can use blocking methods.
pub struct FfiNode {
    rt: tokio::runtime::Runtime,
    node: Node,
}

impl FfiNode {
    pub fn start(config: FfiConfig, listener: Arc<dyn FfiEventListener>) -> Result<Arc<Self>> {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
        let kind = DeviceKind::try_from(config.kind).unwrap_or(DeviceKind::Unspecified);
        let mut cfg = NodeConfig::new(config.name, kind, config.data_dir);
        cfg.discovery = config.discovery;
        let node = rt.block_on(Node::start(cfg))?;
        let mut events = node.events();
        rt.spawn(async move {
            while let Ok(ev) = events.recv().await {
                listener.on_event(flatten(ev));
            }
        });
        Ok(Arc::new(Self { rt, node }))
    }

    pub fn arm_pairing(&self) -> String {
        self.node.arm_pairing()
    }

    pub fn pair_with(&self, peer_id: String, code: String) -> Result<FfiDevice> {
        let d = self.rt.block_on(self.node.pair_with(&peer_id, &code))?;
        Ok(FfiDevice { id: d.id, name: d.name, kind: d.kind as i32, fingerprint_hex: hex::encode(d.fingerprint) })
    }

    pub fn paired_devices(&self) -> Result<Vec<FfiDevice>> {
        Ok(self
            .node
            .paired_devices()?
            .into_iter()
            .map(|d| FfiDevice { id: d.id, name: d.name, kind: d.kind as i32, fingerprint_hex: hex::encode(d.fingerprint) })
            .collect())
    }

    pub fn ping_ms(&self, peer_id: String) -> Result<f64> {
        Ok(self.rt.block_on(self.node.ping(&peer_id))?.as_secs_f64() * 1000.0)
    }

    pub fn clipboard_changed(&self, text: String) -> u32 {
        self.node.clipboard_changed(&text) as u32
    }

    pub fn send_envelope(&self, peer_id: String, protobuf_bytes: Vec<u8>) -> Result<()> {
        let env = crate::transport::decode(&protobuf_bytes)?;
        self.rt.block_on(self.node.send(&peer_id, env))
    }
}

fn flatten(ev: NexusEvent) -> FfiEvent {
    let (kind, peer_id, detail) = match ev {
        NexusEvent::Started { id, addr } => ("started", id, addr.to_string()),
        NexusEvent::PeerDiscovered(p) => ("peer_discovered", p.id, p.name),
        NexusEvent::PeerLost { id } => ("peer_lost", id, String::new()),
        NexusEvent::Connected { device, paired, .. } => ("connected", device.id, paired.to_string()),
        NexusEvent::Disconnected { id } => ("disconnected", id, String::new()),
        NexusEvent::PairingCodeArmed { code } => ("pairing_code", String::new(), code),
        NexusEvent::PairingRequested { device } => ("pairing_requested", device.id, device.name),
        NexusEvent::Paired(d) => ("paired", d.id, d.name),
        NexusEvent::PairingFailed { id, reason } => ("pairing_failed", id, reason),
        NexusEvent::Pong { id, rtt } => ("pong", id, format!("{:.2}", rtt.as_secs_f64() * 1000.0)),
        NexusEvent::ClipboardChanged { from, update } => ("clipboard", from, update.text),
        NexusEvent::Notification { from, notification } => ("notification", from, notification.title),
        NexusEvent::NotificationAction { from, action } => ("notification_action", from, action.reply_text),
        NexusEvent::PeerStatus { from, status } => ("peer_status", from, format!("dnd={}", status.dnd)),
        NexusEvent::DndChanged { on, from } => ("dnd", from.unwrap_or_default(), on.to_string()),
        NexusEvent::FileOffered(t) => ("file_offered", t.peer, format!("{}:{}:{}", t.id, t.size, t.name)),
        NexusEvent::FileProgress { id, peer, bytes, total, .. } => ("file_progress", peer, format!("{id}:{bytes}:{total}")),
        NexusEvent::FileInterrupted { id, peer, bytes, .. } => ("file_interrupted", peer, format!("{id}:{bytes}")),
        NexusEvent::FileCompleted { id, peer, path, .. } => (
            "file_completed",
            peer,
            format!("{id}:{}", path.map(|p| p.display().to_string()).unwrap_or_default()),
        ),
        NexusEvent::FileFailed { id, peer, reason, .. } => ("file_failed", peer, format!("{id}:{reason}")),
        NexusEvent::Message { from, .. } => ("message", from, String::new()),
        NexusEvent::Error { message } => ("error", String::new(), message),
    };
    FfiEvent { kind: kind.to_string(), peer_id, detail }
}
