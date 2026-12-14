//! Event bus. The daemon owns a single `tokio::sync::broadcast` channel; every UI
//! (menu bar, tray, phone app, TV app) subscribes with [`crate::Node::events`].

use std::net::SocketAddr;
use std::time::Duration;

use crate::proto::{ClipboardUpdate, DeviceInfo, Envelope, Notification};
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
    Notification { from: String, notification: Notification },
    /// Any other payload from a paired peer (input, files, commands, actions).
    Message { from: String, envelope: Envelope },
    Error { message: String },
}
