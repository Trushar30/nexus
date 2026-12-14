//! # nexus-core
//!
//! The always-on daemon library behind Nexus: mDNS discovery, SPAKE2 pairing with
//! certificate pinning, one long-lived QUIC connection per peer, a clipboard sync engine
//! and a broadcast event bus that on-demand UIs subscribe to.
//!
//! ```no_run
//! # async fn demo() -> nexus_core::Result<()> {
//! use nexus_core::{Node, NodeConfig, DeviceKind};
//! let node = Node::start(NodeConfig::new("MacBook Air", DeviceKind::Mac, "/tmp/nexus")).await?;
//! let mut events = node.events();
//! while let Ok(ev) = events.recv().await {
//!     println!("{ev:?}");
//! }
//! # Ok(()) }
//! ```

pub mod clipboard;
pub mod discovery;
pub mod error;
pub mod events;
pub mod files;
pub mod node;
pub mod pairing;
pub mod store;
pub mod transport;

#[cfg(feature = "uniffi")]
pub mod ffi;

/// Generated protobuf types (`proto/nexus.proto`, package `nexus.v1`).
pub mod proto {
    include!(concat!(env!("OUT_DIR"), "/nexus.v1.rs"));
}

pub use error::{Error, Result};
pub use clipboard::ClipContent;
pub use events::NexusEvent;
pub use files::{Direction, TransferInfo};
pub use node::{Node, NodeConfig};
pub use proto::{envelope::Payload, DeviceKind, Envelope};
pub use store::PairedDevice;

/// Wire protocol version carried in `Hello`.
pub const PROTOCOL_VERSION: u32 = 1;

/// Current wall clock in unix milliseconds.
pub(crate) fn now_ms() -> u64 {
    now_us() / 1000
}

/// Current wall clock in unix microseconds.
pub(crate) fn now_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}
