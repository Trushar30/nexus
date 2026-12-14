//! OS clipboard for the core, behind the `clipboard` toggle.
//!
//! Remote → local: the core writes accepted remote text through [`GatedClipboard::set_text`].
//! Local → remote: `push_local` reads the OS clipboard and hands it to
//! `Node::clipboard_changed`, which broadcasts it to paired peers.
//!
//! TODO(clipboard-watcher): automatic local change detection. Windows has an event API
//! (`AddClipboardFormatListener` / `WM_CLIPBOARDUPDATE`); macOS has none (NSPasteboard only
//! exposes `changeCount`), so the watcher there needs a deliberate, very cheap check (e.g. on
//! app activation changes) rather than a polling loop. Until then local copies are pushed
//! on demand (palette "Clipboard history", the `push_clipboard` command).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use nexus_core::clipboard::{ClipboardProvider, MemoryClipboard, SystemClipboard};
use nexus_core::Result;

pub struct GatedClipboard {
    inner: Box<dyn ClipboardProvider>,
    on: Arc<AtomicBool>,
}

impl GatedClipboard {
    /// Real OS clipboard, falling back to an in-memory one (headless Linux, no display).
    pub fn new(on: Arc<AtomicBool>) -> Self {
        let inner: Box<dyn ClipboardProvider> = match SystemClipboard::new() {
            Ok(c) => Box::new(c),
            Err(e) => {
                tracing::warn!("system clipboard unavailable, using in-memory clipboard: {e}");
                Box::new(MemoryClipboard::default())
            }
        };
        Self { inner, on }
    }
}

impl ClipboardProvider for GatedClipboard {
    fn get_text(&self) -> Result<Option<String>> {
        self.inner.get_text()
    }
    fn set_text(&self, text: &str) -> Result<()> {
        if self.on.load(Ordering::Acquire) {
            self.inner.set_text(text)
        } else {
            Ok(())
        }
    }
}
