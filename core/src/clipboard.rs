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
//!
//! Content is text or a PNG image. Images larger than [`MAX_IMAGE_BYTES`] are not synced
//! (they would not fit the control stream's frame limit and are rarely what people want
//! mirrored); text is capped at [`MAX_TEXT_BYTES`].

use std::collections::HashMap;
use std::sync::Mutex;

use sha2::{Digest, Sha256};

use crate::error::Result;
use crate::proto::ClipboardUpdate;

pub const MIME_TEXT: &str = "text/plain";
pub const MIME_PNG: &str = "image/png";
/// Largest PNG synced (encoded size). Must stay below `transport::MAX_FRAME`.
pub const MAX_IMAGE_BYTES: usize = 3 * 1024 * 1024;
/// Largest text synced.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// One clipboard value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipContent {
    Text(String),
    /// PNG-encoded image.
    Png(Vec<u8>),
}

impl ClipContent {
    pub fn mime(&self) -> &'static str {
        match self {
            ClipContent::Text(_) => MIME_TEXT,
            ClipContent::Png(_) => MIME_PNG,
        }
    }
    pub fn is_empty(&self) -> bool {
        match self {
            ClipContent::Text(t) => t.is_empty(),
            ClipContent::Png(b) => b.is_empty(),
        }
    }
    pub fn len(&self) -> usize {
        match self {
            ClipContent::Text(t) => t.len(),
            ClipContent::Png(b) => b.len(),
        }
    }
    /// Within the sync size limits.
    pub fn within_limits(&self) -> bool {
        match self {
            ClipContent::Text(t) => t.len() <= MAX_TEXT_BYTES,
            ClipContent::Png(b) => b.len() <= MAX_IMAGE_BYTES,
        }
    }
    /// Short human description ("12 chars", "PNG 240 KB").
    pub fn describe(&self) -> String {
        match self {
            ClipContent::Text(t) => format!("{} chars", t.chars().count()),
            ClipContent::Png(b) => format!("image {} KB", b.len().div_ceil(1024)),
        }
    }
}

/// Read/write access to a clipboard. Image support is optional.
pub trait ClipboardProvider: Send + Sync + 'static {
    fn get_text(&self) -> Result<Option<String>>;
    fn set_text(&self, text: &str) -> Result<()>;
    /// Current clipboard image as PNG, if the provider supports images and one is present.
    fn get_png(&self) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
    fn set_png(&self, _png: &[u8]) -> Result<()> {
        Err(crate::Error::Clipboard("images are not supported by this clipboard".into()))
    }
    /// Text if present, else an image.
    fn get(&self) -> Result<Option<ClipContent>> {
        if let Some(t) = self.get_text()?.filter(|t| !t.is_empty()) {
            return Ok(Some(ClipContent::Text(t)));
        }
        Ok(self.get_png()?.map(ClipContent::Png))
    }
    fn set(&self, c: &ClipContent) -> Result<()> {
        match c {
            ClipContent::Text(t) => self.set_text(t),
            ClipContent::Png(p) => self.set_png(p),
        }
    }
}

/// In-process clipboard (tests, headless daemons, the CLI example).
#[derive(Default)]
pub struct MemoryClipboard(Mutex<Option<ClipContent>>);

impl ClipboardProvider for MemoryClipboard {
    fn get_text(&self) -> Result<Option<String>> {
        Ok(match &*self.0.lock().unwrap_or_else(|p| p.into_inner()) {
            Some(ClipContent::Text(t)) => Some(t.clone()),
            _ => None,
        })
    }
    fn set_text(&self, text: &str) -> Result<()> {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(ClipContent::Text(text.to_owned()));
        Ok(())
    }
    fn get_png(&self) -> Result<Option<Vec<u8>>> {
        Ok(match &*self.0.lock().unwrap_or_else(|p| p.into_inner()) {
            Some(ClipContent::Png(b)) => Some(b.clone()),
            _ => None,
        })
    }
    fn set_png(&self, png: &[u8]) -> Result<()> {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(ClipContent::Png(png.to_vec()));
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
    fn get_png(&self) -> Result<Option<Vec<u8>>> {
        let img = match self.0.lock().unwrap_or_else(|p| p.into_inner()).get_image() {
            Ok(i) => i,
            Err(arboard::Error::ContentNotAvailable) => return Ok(None),
            Err(e) => return Err(crate::Error::Clipboard(e.to_string())),
        };
        // Refuse to encode absurdly large bitmaps (a 4K screenshot is ~33 MB of RGBA).
        if img.bytes.len() > 64 * 1024 * 1024 {
            return Ok(None);
        }
        png_codec::encode_rgba(img.width, img.height, &img.bytes).map(Some)
    }
    fn set_png(&self, png: &[u8]) -> Result<()> {
        let (width, height, rgba) = png_codec::decode_rgba(png)?;
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .set_image(arboard::ImageData { width, height, bytes: rgba.into() })
            .map_err(|e| crate::Error::Clipboard(e.to_string()))
    }
}

/// RGBA8 <-> PNG for the OS clipboard (arboard hands out raw RGBA).
#[cfg(feature = "arboard")]
pub mod png_codec {
    use crate::error::{Error, Result};

    pub fn encode_rgba(width: usize, height: usize, rgba: &[u8]) -> Result<Vec<u8>> {
        if rgba.len() != width * height * 4 {
            return Err(Error::Clipboard("image buffer size mismatch".into()));
        }
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, width as u32, height as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut w = enc.write_header().map_err(|e| Error::Clipboard(e.to_string()))?;
        w.write_image_data(rgba).map_err(|e| Error::Clipboard(e.to_string()))?;
        w.finish().map_err(|e| Error::Clipboard(e.to_string()))?;
        Ok(out)
    }

    pub fn decode_rgba(png_bytes: &[u8]) -> Result<(usize, usize, Vec<u8>)> {
        let mut dec = png::Decoder::new(std::io::Cursor::new(png_bytes));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = dec.read_info().map_err(|e| Error::Clipboard(e.to_string()))?;
        let size = reader.output_buffer_size().ok_or_else(|| Error::Clipboard("png too large".into()))?;
        let mut buf = vec![0; size];
        let info = reader.next_frame(&mut buf).map_err(|e| Error::Clipboard(e.to_string()))?;
        buf.truncate(info.buffer_size());
        let (w, h) = (info.width as usize, info.height as usize);
        let rgba = match info.color_type {
            png::ColorType::Rgba => buf,
            png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
            png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
            png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
            png::ColorType::Indexed => return Err(Error::Clipboard("unexpanded palette png".into())),
        };
        Ok((w, h, rgba))
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn png_roundtrip() {
            let rgba: Vec<u8> = (0..4 * 3 * 2).map(|i| i as u8).collect();
            let png = super::encode_rgba(3, 2, &rgba).unwrap();
            assert_eq!(&png[1..4], b"PNG");
            assert_eq!(super::decode_rgba(&png).unwrap(), (3, 2, rgba));
        }
    }
}

fn digest(c: &ClipContent) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(c.mime().as_bytes());
    h.update([0]);
    match c {
        ClipContent::Text(t) => h.update(t.as_bytes()),
        ClipContent::Png(b) => h.update(b),
    }
    h.finalize().into()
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

    /// The local clipboard changed to `text`. Shorthand for [`Self::local_changed_content`].
    pub fn local_changed(&self, text: &str) -> Option<ClipboardUpdate> {
        self.local_changed_content(&ClipContent::Text(text.to_owned()))
    }

    /// The local clipboard changed. Returns the update to broadcast, or `None` when the
    /// change is the echo of a remote update we just applied, is empty/unchanged, or is
    /// over the size limit.
    pub fn local_changed_content(&self, c: &ClipContent) -> Option<ClipboardUpdate> {
        if c.is_empty() || !c.within_limits() {
            return None;
        }
        let h = digest(c);
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if st.last_hash == Some(h) {
            return None;
        }
        st.last_hash = Some(h);
        st.seq += 1;
        let (text, data) = match c {
            ClipContent::Text(t) => (t.clone(), Vec::new()),
            ClipContent::Png(b) => (String::new(), b.clone()),
        };
        Some(ClipboardUpdate { text, mime: c.mime().into(), origin: self.origin.clone(), seq: st.seq, data })
    }

    /// Decode the content an update carries (`None` for unsupported types or bad sizes).
    pub fn content_of(u: &ClipboardUpdate) -> Option<ClipContent> {
        let c = match u.mime.as_str() {
            "" | MIME_TEXT => ClipContent::Text(u.text.clone()),
            MIME_PNG if u.data.starts_with(b"\x89PNG") => ClipContent::Png(u.data.clone()),
            _ => return None,
        };
        (!c.is_empty() && c.within_limits()).then_some(c)
    }

    /// A peer sent an update. Returns the content to write into the local clipboard, or
    /// `None` if it must be ignored (our own echo, duplicate, stale, unsupported type or
    /// over the size limit).
    pub fn apply_remote_content(&self, u: &ClipboardUpdate) -> Option<ClipContent> {
        if u.origin == self.origin || u.origin.is_empty() {
            return None;
        }
        let c = Self::content_of(u)?;
        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let last = st.seen.get(&u.origin).copied().unwrap_or(0);
        if u.seq <= last {
            return None;
        }
        st.seen.insert(u.origin.clone(), u.seq);
        let h = digest(&c);
        if st.last_hash == Some(h) {
            // Already showing this exact content; nothing to write.
            return None;
        }
        st.last_hash = Some(h);
        Some(c)
    }

    /// Text-only view of [`Self::apply_remote_content`] (images are applied but return `None`).
    pub fn apply_remote(&self, u: &ClipboardUpdate) -> Option<String> {
        match self.apply_remote_content(u)? {
            ClipContent::Text(t) => Some(t),
            ClipContent::Png(_) => None,
        }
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
    fn images_sync_with_loop_prevention_and_size_limit() {
        let mac = ClipboardEngine::new("mac");
        let win = ClipboardEngine::new("win");
        let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[1, 2, 3]].concat();
        let u = mac.local_changed_content(&ClipContent::Png(png.clone())).unwrap();
        assert_eq!(u.mime, MIME_PNG);
        assert!(u.text.is_empty());
        assert_eq!(win.apply_remote_content(&u), Some(ClipContent::Png(png.clone())));
        // Windows' watcher sees the image it just wrote: swallowed.
        assert!(win.local_changed_content(&ClipContent::Png(png.clone())).is_none());
        // The same bytes as text are a different value.
        assert!(mac.local_changed("png").is_some());
        // Too large: never sent.
        let huge = ClipContent::Png(vec![0x89; MAX_IMAGE_BYTES + 1]);
        assert!(mac.local_changed_content(&huge).is_none());
        // Not actually a PNG: rejected on receive.
        let mut bad = u.clone();
        bad.seq = 99;
        bad.data = vec![1, 2, 3];
        assert!(win.apply_remote_content(&bad).is_none());
        // Unknown mime: rejected.
        let mut other = u;
        other.seq = 100;
        other.mime = "application/x-foo".into();
        assert!(win.apply_remote_content(&other).is_none());
    }

    #[test]
    fn memory_provider_roundtrip() {
        let c = MemoryClipboard::default();
        assert_eq!(c.get_text().unwrap(), None);
        c.set_text("hi").unwrap();
        assert_eq!(c.get_text().unwrap().as_deref(), Some("hi"));
        assert_eq!(c.get().unwrap(), Some(ClipContent::Text("hi".into())));
        c.set_png(b"\x89PNG").unwrap();
        assert_eq!(c.get_text().unwrap(), None);
        assert_eq!(c.get().unwrap(), Some(ClipContent::Png(b"\x89PNG".to_vec())));
    }
}
