//! The three windows. All are created hidden and shown on demand; island and panel are
//! created lazily the first time they are needed, so an idle Nexus runs one webview at most.
//!
//! - `main`   dashboard (`/`), normal decorated window; closing hides it.
//! - `island` Dynamic-Island-style status (`/island`): borderless, transparent,
//!            always-on-top, top-centre, no taskbar entry.
//! - `panel`  quick panel (`/panel`): borderless, transparent, next to the tray icon,
//!            hides when it loses focus.
//! - `toast`  Windows/Linux notification surface (`/toast`): borderless, transparent,
//!            always-on-top stack above the tray corner; notifications with quick reply
//!            and file offers/progress. macOS uses the island for this instead.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, Position, Rect, Runtime, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

pub const MAIN: &str = "main";
pub const ISLAND: &str = "island";
pub const PANEL: &str = "panel";
pub const TOAST: &str = "toast";

/// The transient notification/file surface for this OS.
pub fn surface() -> &'static str {
    if cfg!(target_os = "macos") {
        ISLAND
    } else {
        TOAST
    }
}

/// When the panel last hid itself on focus loss (ms). Clicking the tray icon while the panel
/// is open first blurs it; without this the same click would immediately reopen it.
static PANEL_HIDDEN_AT: AtomicU64 = AtomicU64::new(0);
const PANEL_REOPEN_GUARD_MS: u64 = 250;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

const ISLAND_W: f64 = 520.0;
const ISLAND_H: f64 = 200.0;
const PANEL_W: f64 = 384.0;
const PANEL_H: f64 = 600.0;
const TOAST_W: f64 = 392.0;
const TOAST_H: f64 = 360.0;

/// Gap between the island window's top edge and the top of the screen, in physical px.
/// On a notched MacBook the island pill sits in the notch band, 1 px shy of the screen
/// edge, so the menu bar's hit-testing and the notch cut-out are never covered.
const ISLAND_TOP_PX: i32 = 1;
/// On screens without a notch (Windows, external displays) leave a small margin.
const ISLAND_TOP_MARGIN_LOGICAL: f64 = 8.0;

fn url(path: &str) -> WebviewUrl {
    WebviewUrl::App(path.into())
}

/// Get or create (hidden) the window with `label`.
pub fn ensure<R: Runtime>(app: &AppHandle<R>, label: &str) -> tauri::Result<WebviewWindow<R>> {
    if let Some(w) = app.get_webview_window(label) {
        return Ok(w);
    }
    match label {
        ISLAND => build_island(app),
        PANEL => build_panel(app),
        TOAST => build_toast(app),
        _ => build_main(app, false),
    }
}

/// Build the dashboard. `palette` opens the command palette once the page loads (used when
/// the global shortcut fires before the dashboard exists).
pub fn build_main<R: Runtime>(app: &AppHandle<R>, palette: bool) -> tauri::Result<WebviewWindow<R>> {
    let path = if palette { "index.html?palette=1" } else { "index.html" };
    let w = WebviewWindowBuilder::new(app, MAIN, url(path))
        .title("Nexus")
        .inner_size(1280.0, 820.0)
        .min_inner_size(960.0, 640.0)
        .center()
        .visible(false)
        .build()?;
    let w2 = w.clone();
    w.on_window_event(move |e| {
        // The dashboard is an on-demand UI: closing it hides it, the core keeps running.
        if let WindowEvent::CloseRequested { api, .. } = e {
            api.prevent_close();
            let _ = w2.hide();
        }
    });
    Ok(w)
}

fn build_island<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<WebviewWindow<R>> {
    let w = WebviewWindowBuilder::new(app, ISLAND, url("island"))
        .title("Nexus Island")
        .inner_size(ISLAND_W, ISLAND_H)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .build()?;
    place_island(&w)?;
    raise_above_menu_bar(&w);
    // TODO(island): let clicks pass through the transparent area around the pill
    // (set_ignore_cursor_events toggled from the UI's hover state).
    Ok(w)
}

fn build_panel<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<WebviewWindow<R>> {
    let w = WebviewWindowBuilder::new(app, PANEL, url("panel"))
        .title("Nexus Quick Panel")
        .inner_size(PANEL_W, PANEL_H)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .visible(false)
        .build()?;
    let w2 = w.clone();
    w.on_window_event(move |e| match e {
        // A flyout: clicking anywhere else dismisses it.
        WindowEvent::Focused(false) => {
            PANEL_HIDDEN_AT.store(now_ms(), Ordering::Relaxed);
            let _ = w2.hide();
        }
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            let _ = w2.hide();
        }
        _ => {}
    });
    Ok(w)
}

fn build_toast<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<WebviewWindow<R>> {
    let w = WebviewWindowBuilder::new(app, TOAST, url("toast"))
        .title("Nexus")
        .inner_size(TOAST_W, TOAST_H)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .focused(false)
        .visible(false)
        .build()?;
    place_toast(&w)?;
    let w2 = w.clone();
    w.on_window_event(move |e| {
        if let WindowEvent::CloseRequested { api, .. } = e {
            api.prevent_close();
            let _ = w2.hide();
        }
    });
    Ok(w)
}

/// Bottom-right of the primary monitor's work area (above the taskbar / tray).
fn place_toast<R: Runtime>(w: &WebviewWindow<R>) -> tauri::Result<()> {
    let Some(m) = w.primary_monitor()? else { return Ok(()) };
    let scale = m.scale_factor();
    let wa = m.work_area();
    let (tw, th) = ((TOAST_W * scale).round() as i32, (TOAST_H * scale).round() as i32);
    let margin = (12.0 * scale).round() as i32;
    let x = wa.position.x + wa.size.width as i32 - tw - margin;
    let y = wa.position.y + wa.size.height as i32 - th - margin;
    w.set_position(Position::Physical(PhysicalPosition::new(x, y)))
}

/// Top-centre of the primary monitor.
fn place_island<R: Runtime>(w: &WebviewWindow<R>) -> tauri::Result<()> {
    let Some(m) = w.primary_monitor()? else { return Ok(()) };
    let scale = m.scale_factor();
    let width = (ISLAND_W * scale).round() as i32;
    let x = m.position().x + (m.size().width as i32 - width) / 2;
    let y = if cfg!(target_os = "macos") {
        m.position().y + ISLAND_TOP_PX
    } else {
        m.work_area().position.y + (ISLAND_TOP_MARGIN_LOGICAL * scale).round() as i32
    };
    w.set_position(Position::Physical(PhysicalPosition::new(x, y)))
}

/// macOS keeps floating windows below the menu bar; lift the island one level above
/// `NSMainMenuWindowLevel` (24) so it can sit in the notch band.
#[cfg(target_os = "macos")]
fn raise_above_menu_bar<R: Runtime>(w: &WebviewWindow<R>) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    const NS_MAIN_MENU_WINDOW_LEVEL: isize = 24;
    if let Ok(ptr) = w.ns_window() {
        if ptr.is_null() {
            return;
        }
        let ptr = ptr as usize;
        // AppKit calls must run on the main thread.
        let _ = w.run_on_main_thread(move || unsafe {
            let ns_window: &AnyObject = &*(ptr as *const AnyObject);
            let _: () = msg_send![ns_window, setLevel: NS_MAIN_MENU_WINDOW_LEVEL + 1];
        });
    }
}

#[cfg(not(target_os = "macos"))]
fn raise_above_menu_bar<R: Runtime>(_w: &WebviewWindow<R>) {}

/// Put the panel next to the tray icon: below it on macOS (menu bar at the top), above it
/// on Windows/Linux (taskbar usually at the bottom). Without a tray rect, use the
/// work-area corner nearest the tray.
pub fn place_panel<R: Runtime>(w: &WebviewWindow<R>, tray: Option<Rect>) -> tauri::Result<()> {
    let Some(m) = w.current_monitor()?.or(w.primary_monitor()?) else { return Ok(()) };
    let scale = m.scale_factor();
    let size = w.outer_size().unwrap_or_else(|_| LogicalSize::new(PANEL_W, PANEL_H).to_physical(scale));
    let (pw, ph) = (size.width as i32, size.height as i32);
    let wa = m.work_area();
    let (wx, wy) = (wa.position.x, wa.position.y);
    let (ww, wh) = (wa.size.width as i32, wa.size.height as i32);
    let margin = (8.0 * scale).round() as i32;

    let (mut x, mut y) = match tray {
        Some(r) => {
            let p: PhysicalPosition<i32> = r.position.to_physical(scale);
            let s: tauri::PhysicalSize<i32> = r.size.to_physical(scale);
            let x = p.x + s.width / 2 - pw / 2;
            // Tray in the top half of the screen -> drop down, otherwise pop up.
            let y = if p.y < wy + wh / 2 { p.y + s.height + margin } else { p.y - ph - margin };
            (x, y)
        }
        None if cfg!(target_os = "macos") => (wx + ww - pw - margin, wy + margin),
        None => (wx + ww - pw - margin, wy + wh - ph - margin),
    };
    x = x.clamp(wx + margin, (wx + ww - pw - margin).max(wx + margin));
    y = y.clamp(wy, (wy + wh - ph).max(wy));
    w.set_position(Position::Physical(PhysicalPosition::new(x, y)))
}

pub fn show<R: Runtime>(app: &AppHandle<R>, label: &str) -> tauri::Result<()> {
    let w = ensure(app, label)?;
    w.show()?;
    // Transient surfaces must not steal focus from what the user is typing in.
    if label != ISLAND && label != TOAST {
        w.set_focus()?;
    }
    Ok(())
}

pub fn hide<R: Runtime>(app: &AppHandle<R>, label: &str) -> tauri::Result<()> {
    if let Some(w) = app.get_webview_window(label) {
        w.hide()?;
    }
    Ok(())
}

/// Open the dashboard (from the tray "Open" item or the dock).
pub fn open_main<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let w = ensure(app, MAIN)?;
    w.unminimize()?;
    w.show()?;
    w.set_focus()
}

/// Toggle the quick panel, anchored to the tray icon when we know where it is.
pub fn toggle_panel<R: Runtime>(app: &AppHandle<R>, tray: Option<Rect>) -> tauri::Result<()> {
    let w = ensure(app, PANEL)?;
    if w.is_visible()? {
        return w.hide();
    }
    if tray.is_some() && now_ms().saturating_sub(PANEL_HIDDEN_AT.load(Ordering::Relaxed)) < PANEL_REOPEN_GUARD_MS {
        return Ok(()); // this click is the one that just dismissed it
    }
    place_panel(&w, tray)?;
    w.show()?;
    w.set_focus()
}

/// Global shortcut: bring up the dashboard with the command palette, or toggle the
/// palette when the dashboard is already in front.
pub fn toggle_palette<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let Some(w) = app.get_webview_window(MAIN) else {
        let w = build_main(app, true)?;
        w.show()?;
        return w.set_focus();
    };
    let in_front = w.is_visible()? && w.is_focused()? && !w.is_minimized()?;
    if in_front {
        w.emit_to(MAIN, "nexus://palette", "toggle")?;
    } else {
        w.unminimize()?;
        w.show()?;
        w.set_focus()?;
        w.emit_to(MAIN, "nexus://palette", "open")?;
    }
    Ok(())
}
