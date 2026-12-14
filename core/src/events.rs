//! Event bus. The daemon owns a single `tokio::sync::broadcast` channel; every UI
//! (menu bar, tray, phone app, TV app) subscribes with [`crate::Node::events`].

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use crate::files::{Direction, TransferInfo};
use crate::proto::{ClipboardUpdate, DeviceInfo, DeviceStatus, Envelope, Notification, NotificationAction};
use crate::store::PairedDevice;

/// Capacity of the broadcast channel. Slow subscribers get `RecvError::Lagged`.
pub const EVENT_CAPACITY: usize = 256;

/// A peer seen on the LAN via mDNS.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscoveredPeer {
    pub id: String,
    pub name: String,
    pub kind: crate::proto::DeviceKind,
    pub addrs: Vec<SocketAddr>,
}

#[derive(Debug, Clone)]
pub enum NexusEvent {
    /// The node is listening and announcing itself.
    Started { id: String, addr: SocketAddr },
    PeerDiscovered(DiscoveredPeer),
    PeerLost { id: String },
    Connected { device: DeviceInfo, paired: bool, addr: SocketAddr },
    Disconnected { id: String },
    /// A pairing code is armed; show it to the user.
    PairingCodeArmed { code: String },
    /// A remote device started pairing with us.
    PairingRequested { device: DeviceInfo },
    Paired(PairedDevice),
    PairingFailed { id: String, reason: String },
    Pong { id: String, rtt: Duration },
    /// A remote clipboard change was accepted (and written to the local clipboard provider).
    ClipboardChanged { from: String, update: ClipboardUpdate },
    /// A paired device mirrored a notification to us (never delivered on a TV).
    Notification { from: String, notification: Notification },
    /// A peer acted on a notification we mirrored to it (inline reply, dismiss, action).
    NotificationAction { from: String, action: NotificationAction },
    /// A peer's status (DND, ...) as it last reported it.
    PeerStatus { from: String, status: DeviceStatus },
    /// This device's Do Not Disturb changed: locally (`from = None`) or mirrored from a peer.
    DndChanged { on: bool, from: Option<String> },
    /// A peer offers us a file; answer with `Node::accept_file` / `Node::decline_file`.
    FileOffered(TransferInfo),
    /// Bytes confirmed so far (receiver: written to disk; sender: acknowledged by receiver).
    /// Throttled to roughly 10 per second per transfer.
    FileProgress { id: String, peer: String, direction: Direction, bytes: u64, total: u64 },
    /// The connection dropped mid-transfer; it resumes from `bytes` when the peer is back.
    FileInterrupted { id: String, peer: String, direction: Direction, bytes: u64 },
    /// Done and SHA-256 verified. `path` is where an incoming file was saved.
    /// `resumed_from` > 0 when the transfer survived at least one reconnect.
    FileCompleted { id: String, peer: String, direction: Direction, path: Option<PathBuf>, resumed_from: u64 },
    /// Declined, cancelled, checksum mismatch or an I/O error.
    FileFailed { id: String, peer: String, direction: Direction, reason: String },
    /// Any other payload from a paired peer (input, commands, ...).
    Message { from: String, envelope: Envelope },
    Error { message: String },
}
