//! OS clipboard for the core, behind the `clipboard` toggle, plus the automatic watcher.
//!
//! Remote → local: the core writes accepted remote content (text or PNG) through
//! [`GatedClipboard`]. Local → remote: [`watch`] detects local copies and hands them to
//! `Node::clipboard_changed_content`, which broadcasts to paired peers. Loop prevention is
//! the core's: the content hash of what it just wrote is swallowed when the watcher reports
//! it back.
//!
//! ## Change detection (no busy polling)
//!
//! | OS | trigger | idle cost |
//! |---|---|---|
//! | Windows | `AddClipboardFormatListener` on a message-only window; a dedicated thread blocks in `GetMessageW` and the OS posts `WM_CLIPBOARDUPDATE` | zero wakeups |
//! | macOS | `NSPasteboard.changeCount` (an integer read; content is only read when it moved), checked when a Nexus window gains/loses focus **and** by a 1 s timer that only exists while at least one paired peer is connected | no timer when nothing is connected |
//! | Linux | `arboard` text read + hash, same triggers as macOS (images on focus checks only) | no timer when nothing is connected |
//!
//! macOS has no clipboard-change notification, so a slow `changeCount` check is the
//! documented best practice. The timer starts on the first paired `Connected` event and
//! stops on the last `Disconnected` (a `watch` channel, not a poll).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use nexus_core::clipboard::{ClipboardProvider, MemoryClipboard, SystemClipboard};
use nexus_core::{ClipContent, Result};
use tauri::{AppHandle, Runtime};
use tokio::sync::{mpsc, watch};

use crate::bridge::{short_of, Nexus};
use crate::events;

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
    fn get_png(&self) -> Result<Option<Vec<u8>>> {
        self.inner.get_png()
    }
    fn set_png(&self, png: &[u8]) -> Result<()> {
        if self.on.load(Ordering::Acquire) {
            self.inner.set_png(png)
        } else {
            Ok(())
        }
    }
}

/// Why a check runs; decides how much is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kick {
    /// The OS said the clipboard changed (Windows listener).
    Changed,
    /// A Nexus window gained or lost focus.
    Focus,
    /// The 1 s while-connected timer (macOS / Linux only).
    Tick,
}

/// Handle for feeding the watcher.
#[derive(Clone)]
pub struct Watcher {
    kick: mpsc::UnboundedSender<Kick>,
    /// Whether any paired peer is connected (gates the timer and all checks).
    active: Arc<watch::Sender<bool>>,
}

impl Watcher {
    pub fn kick(&self, k: Kick) {
        let _ = self.kick.send(k);
    }

    /// Called from the event forwarder whenever connections change.
    pub fn set_active(&self, on: bool) {
        self.active.send_if_modified(|v| std::mem::replace(v, on) != on);
    }
}

/// Start the platform watcher. Returns the handle the rest of the app uses.
pub fn watch<R: Runtime>(app: AppHandle<R>, nx: Arc<Nexus>) -> Watcher {
    let (kick_tx, kick_rx) = mpsc::unbounded_channel();
    let (active_tx, active_rx) = watch::channel(false);
    let w = Watcher { kick: kick_tx, active: Arc::new(active_tx) };

    #[cfg(target_os = "windows")]
    win::spawn_listener(w.kick.clone());
    #[cfg(not(target_os = "windows"))]
    tauri::async_runtime::spawn(ticker(active_rx.clone(), w.kick.clone()));

    tauri::async_runtime::spawn(checker(app, nx, kick_rx, active_rx));
    w
}

/// The 1 s timer, alive only while `active` is true. With no paired peer connected this
/// task is parked on `changed()` and never wakes.
#[cfg_attr(target_os = "windows", allow(dead_code))]
async fn ticker(mut active: watch::Receiver<bool>, kick: mpsc::UnboundedSender<Kick>) {
    const EVERY: Duration = Duration::from_secs(1);
    loop {
        while !*active.borrow_and_update() {
            if active.changed().await.is_err() {
                return;
            }
        }
        let mut t = tokio::time::interval(EVERY);
        t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = t.tick() => { if kick.send(Kick::Tick).is_err() { return; } }
                r = active.changed() => {
                    if r.is_err() { return; }
                    if !*active.borrow() { break; }
                }
            }
        }
    }
}

/// What the last check saw, to skip reading content that did not move.
#[derive(Default)]
struct Seen {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    change_count: Option<isize>,
}

async fn checker<R: Runtime>(
    app: AppHandle<R>,
    nx: Arc<Nexus>,
    mut rx: mpsc::UnboundedReceiver<Kick>,
    active: watch::Receiver<bool>,
) {
    let mut seen = Seen::default();
    while let Some(mut k) = rx.recv().await {
        // Coalesce bursts (Windows fires several updates per copy; the writer may still
        // hold the clipboard for a few ms).
        if k == Kick::Changed {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        while let Ok(more) = rx.try_recv() {
            if more == Kick::Changed || k == Kick::Tick {
                k = more;
            }
        }
        if !*active.borrow() || !nx.clipboard_enabled() {
            continue;
        }
        if !content_may_have_changed(&mut seen, k) {
            continue;
        }
        let read_images = k != Kick::Tick || cfg!(target_os = "macos");
        let nx2 = nx.clone();
        let content = tauri::async_runtime::spawn_blocking(move || read(&nx2, read_images)).await.ok().flatten();
        let Some(content) = content else { continue };
        let sent = nx.node.clipboard_changed_content(&content);
        if sent > 0 {
            let text =
                format!("Clipboard · {} → {sent} device{} · {}", short_of(nx.this_slot()), if sent == 1 { "" } else { "s" }, content.describe());
            events::activity(&app, &nx, "clipboard", text);
        }
    }
}

/// macOS: compare `changeCount`, read nothing when it did not move. Elsewhere: always read
/// (Windows only checks when the OS said so; Linux compares content hashes in the core).
fn content_may_have_changed(seen: &mut Seen, _k: Kick) -> bool {
    #[cfg(target_os = "macos")]
    {
        let now = mac::change_count();
        if now >= 0 && seen.change_count == Some(now) {
            return false;
        }
        seen.change_count = Some(now);
    }
    let _ = seen;
    true
}

fn read(nx: &Nexus, images: bool) -> Option<ClipContent> {
    match nx.clipboard.get_text() {
        Ok(Some(t)) if !t.is_empty() => return Some(ClipContent::Text(t)),
        Ok(_) => {}
        Err(e) => tracing::debug!("clipboard text read failed: {e}"),
    }
    if !images {
        return None;
    }
    match nx.clipboard.get_png() {
        Ok(Some(png)) => Some(ClipContent::Png(png)),
        Ok(None) => None,
        Err(e) => {
            tracing::debug!("clipboard image read failed: {e}");
            None
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    /// `[[NSPasteboard generalPasteboard] changeCount]`, or -1 if unavailable.
    pub fn change_count() -> isize {
        let Some(cls) = AnyClass::get(c"NSPasteboard") else { return -1 };
        unsafe {
            let pb: *mut AnyObject = msg_send![cls, generalPasteboard];
            if pb.is_null() {
                return -1;
            }
            msg_send![pb, changeCount]
        }
    }
}

#[cfg(target_os = "windows")]
mod win {
    //! `AddClipboardFormatListener` on a message-only window. The thread sleeps in
    //! `GetMessageW` until Windows sends `WM_CLIPBOARDUPDATE`.

    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;

    use tokio::sync::mpsc::UnboundedSender;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::DataExchange::AddClipboardFormatListener;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW, TranslateMessage,
        HWND_MESSAGE, MSG, WM_CLIPBOARDUPDATE, WNDCLASSW,
    };

    use super::Kick;

    static TX: OnceLock<UnboundedSender<Kick>> = OnceLock::new();

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if msg == WM_CLIPBOARDUPDATE {
            if let Some(tx) = TX.get() {
                let _ = tx.send(Kick::Changed);
            }
            return 0;
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn spawn_listener(tx: UnboundedSender<Kick>) {
        if TX.set(tx).is_err() {
            return; // already running
        }
        let spawned = std::thread::Builder::new().name("nexus-clipboard".into()).spawn(|| unsafe {
            let class = wide("NexusClipboardListener");
            let hinstance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(wndproc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: null_mut(),
                hCursor: null_mut(),
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: class.as_ptr(),
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                hinstance,
                null(),
            );
            if hwnd.is_null() || AddClipboardFormatListener(hwnd) == 0 {
                tracing::warn!("clipboard listener unavailable; use Clipboard history to push manually");
                return;
            }
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
        if let Err(e) = spawned {
            tracing::warn!("clipboard listener thread failed: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The 1 s timer must not exist while nothing is connected (near-0% idle CPU), must
    /// tick while a paired peer is connected, and must stop again afterwards.
    #[tokio::test(start_paused = true)]
    async fn ticker_runs_only_while_active() {
        let (active_tx, active_rx) = watch::channel(false);
        let (kick_tx, mut kick_rx) = mpsc::unbounded_channel();
        tokio::spawn(ticker(active_rx, kick_tx));

        tokio::time::sleep(Duration::from_secs(10)).await;
        assert!(kick_rx.try_recv().is_err(), "no ticks while idle");

        active_tx.send(true).unwrap();
        tokio::time::sleep(Duration::from_millis(3500)).await;
        let mut ticks = 0;
        while kick_rx.try_recv().is_ok() {
            ticks += 1;
        }
        assert!((3..=5).contains(&ticks), "about one tick per second while active, got {ticks}");

        active_tx.send(false).unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
        while kick_rx.try_recv().is_ok() {}
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert!(kick_rx.try_recv().is_err(), "timer stops when the last peer disconnects");
    }
}
