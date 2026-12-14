//! Clipboard sync engine.
//!
//! Loop prevention, in two layers:
//! 1. **origin/seq**: every update carries the device that produced it and a per-origin
//!    monotonically increasing sequence number. We drop our own echoes and anything not
//!    newer than the last seq seen from that origin (duplicates, reordering, relays).
//! 2. **content hash**: when we write a remote update into the OS clipboard, the OS watcher
//!    fires a "local change" for it. We remember the hash of what we wrote and swallow that
//!    one change so it is not re-broadcast as a new local copy.
//!
//! OS clipboard access sits behind [`ClipboardProvider`]; change *detection* is pushed into
//! the engine by the platform shell (NSPasteboard/AddClipboardFormatListener/Android
//! listener), so the core never polls.

use std::collections::HashMap;
use std::sync::Mutex;

use sha2::{Digest, Sha256};

use crate::error::Result;
use crate::proto::ClipboardUpdate;

pub const MIME_TEXT: &str = "text/plain";

/// Read/write access to a clipboard.
pub trait ClipboardProvider: Send + Sync + 'static {
    fn get_text(&self) -> Result<Option<String>>;
    fn set_text(&self, text: &str) -> Result<()>;
}

/// In-process clipboard (tests, headless daemons, the CLI example).
#[derive(Default)]
pub struct MemoryClipboard(Mutex<Option<String>>);

impl ClipboardProvider for MemoryClipboard {
    fn get_text(&self) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap_or_else(|p| p.into_inner()).clone())
    }
    fn set_text(&self, text: &str) -> Result<()> {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(text.to_owned());
        Ok(())
    }
}

/// The real OS clipboard (macOS, Windows, X11/Wayland) through `arboard`.
#[cfg(feature = "arboard")]
pub struct SystemClipboard(Mutex<arboard::Clipboard>);

#[cfg(feature = "arboard")]
impl SystemClipboard {
    pub fn new() -> Result<Self> {
        arboard::Clipboard::new()
            .map(|c| Self(Mutex::new(c)))
            .map_err(|e| crate::Error::Clipboard(e.to_string()))
    }
}

#[cfg(feature = "arboard")]
impl ClipboardProvider for SystemClipboard {
    fn get_text(&self) -> Result<Option<String>> {
        match self.0.lock().unwrap_or_else(|p| p.into_inner()).get_text() {
            Ok(t) => Ok(Some(t)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(e) => Err(crate::Error::Clipboard(e.to_string())),
        }
    }
    fn set_text(&self, text: &str) -> Result<()> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .set_text(text.to_owned())
            .map_err(|e| crate::Error::Clipboard(e.to_string()))
    }
}

fn digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

#[derive(Default)]
struct State {
    seq: u64,
    last_hash: Option<[u8; 32]>,
    seen: HashMap<String, u64>,
}

/// Pure sync logic, independent of transport and OS.
pub struct ClipboardEngine {
    origin: String,
    state: Mutex<State>,
}

impl ClipboardEngine {
    pub fn new(origin: impl Into<String>) -> Self {
        Self { origin: origin.into(), state: Mutex::new(State::default()) }
    }

    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The local clipboard changed. Returns the update to broadcast, or `None` when the
    /// change is the echo of a remote update we just applied (or is empty/unchanged).
    pub fn local_changed(&self, text: &str) -> Option<ClipboardUpdate> {
        if text.is_empty() {
            return None;
        }
        let h = digest(text);
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if st.last_hash == Some(h) {
            return None;
        }
        st.last_hash = Some(h);
        st.seq += 1;
        Some(ClipboardUpdate {
            text: text.to_owned(),
            mime: MIME_TEXT.into(),
            origin: self.origin.clone(),
            seq: st.seq,
        })
    }

    /// A peer sent an update. Returns the text to write into the local clipboard, or `None`
    /// if it must be ignored (our own echo, duplicate, stale or unsupported type).
    pub fn apply_remote(&self, u: &ClipboardUpdate) -> Option<String> {
        if u.origin == self.origin || u.origin.is_empty() {
            return None;
        }
        if !u.mime.is_empty() && u.mime != MIME_TEXT {
            return None;
        }
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let last = st.seen.get(&u.origin).copied().unwrap_or(0);
        if u.seq <= last {
            return None;
        }
        st.seen.insert(u.origin.clone(), u.seq);
        let h = digest(&u.text);
        if st.last_hash == Some(h) {
            // Already showing this exact content; nothing to write.
            return None;
        }
        st.last_hash = Some(h);
        Some(u.text.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_change_produces_increasing_seq() {
        let e = ClipboardEngine::new("mac");
        let a = e.local_changed("hello").unwrap();
        let b = e.local_changed("world").unwrap();
        assert_eq!((a.seq, b.seq), (1, 2));
        assert_eq!(a.origin, "mac");
        assert!(e.local_changed("world").is_none(), "unchanged content is not re-sent");
        assert!(e.local_changed("").is_none());
    }

    #[test]
    fn remote_apply_does_not_echo_back() {
        let mac = ClipboardEngine::new("mac");
        let win = ClipboardEngine::new("win");

        let u = mac.local_changed("copied on mac").unwrap();
        // Windows applies it to its OS clipboard ...
        assert_eq!(win.apply_remote(&u).as_deref(), Some("copied on mac"));
        // ... whose watcher reports a local change: must NOT be rebroadcast.
        assert!(win.local_changed("copied on mac").is_none());
        // Mac never applies its own update if it is reflected back.
        assert!(mac.apply_remote(&u).is_none());
    }

    #[test]
    fn duplicates_and_stale_updates_are_dropped() {
        let mac = ClipboardEngine::new("mac");
        let win = ClipboardEngine::new("win");
        let u1 = mac.local_changed("one").unwrap();
        let u2 = mac.local_changed("two").unwrap();
        assert!(win.apply_remote(&u2).is_some());
        assert!(win.apply_remote(&u2).is_none(), "duplicate");
        assert!(win.apply_remote(&u1).is_none(), "stale (reordered)");
    }

    #[test]
    fn three_node_mesh_converges_without_loops() {
        let nodes = [ClipboardEngine::new("a"), ClipboardEngine::new("b"), ClipboardEngine::new("c")];
        let mut queue: Vec<(usize, ClipboardUpdate)> = vec![(0, nodes[0].local_changed("x").unwrap())];
        let mut deliveries = 0;
        while let Some((from, u)) = queue.pop() {
            for (i, n) in nodes.iter().enumerate() {
                if i == from {
                    continue;
                }
                deliveries += 1;
                if let Some(text) = n.apply_remote(&u) {
                    // OS watcher fires; any non-None result would be a loop.
                    if let Some(echo) = n.local_changed(&text) {
                        queue.push((i, echo));
                    }
                }
            }
            assert!(deliveries < 10, "clipboard loop detected");
        }
        assert_eq!(deliveries, 2);
    }

    #[test]
    fn memory_provider_roundtrip() {
        let c = MemoryClipboard::default();
        assert_eq!(c.get_text().unwrap(), None);
        c.set_text("hi").unwrap();
        assert_eq!(c.get_text().unwrap().as_deref(), Some("hi"));
    }
}
