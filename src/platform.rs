//! Showing, hiding and placing the panel window with the native window APIs.
//!
//! The panel is hidden and shown from the tray icon's click handler. That has to work
//! while egui is not drawing (a hidden window gets no frames), so it talks to the
//! window directly instead of going through egui viewport commands.
#![cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// The native window: an `NSView*` on macOS, an `HWND` on Windows.
static HANDLE: AtomicUsize = AtomicUsize::new(0);
static VISIBLE: AtomicBool = AtomicBool::new(true);
/// A pinned panel stays open when it loses focus, and reopens where it was left.
pub static PINNED: AtomicBool = AtomicBool::new(false);
/// When the panel was last hidden. Clicking the tray icon first takes focus away from
/// the panel, which hides it; without this the same click would reopen it at once.
static LAST_HIDE: Mutex<Option<Instant>> = Mutex::new(None);

/// Tray icon position and size in physical pixels, origin at the top left of the screen.
#[derive(Clone, Copy, Debug)]
pub struct Anchor {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub fn init(window: &impl HasWindowHandle) {
    let Ok(handle) = window.window_handle() else { return };
    let raw = match handle.as_raw() {
        RawWindowHandle::AppKit(h) => h.ns_view.as_ptr() as usize,
        RawWindowHandle::Win32(h) => h.hwnd.get() as usize,
        _ => 0,
    };
    HANDLE.store(raw, Ordering::Relaxed);
}

pub fn visible() -> bool {
    VISIBLE.load(Ordering::Relaxed)
}

pub fn hide() {
    if native::hide(HANDLE.load(Ordering::Relaxed)) {
        VISIBLE.store(false, Ordering::Relaxed);
        *LAST_HIDE.lock().unwrap() = Some(Instant::now());
    }
}

/// Tray icon click: hide the panel if it is open, otherwise show it next to the icon.
pub fn toggle(anchor: Anchor) {
    if visible() {
        hide();
        return;
    }
    let just_hidden = LAST_HIDE
        .lock()
        .unwrap()
        .is_some_and(|t| t.elapsed() < Duration::from_millis(300));
    if just_hidden {
        return;
    }
    let place = (!PINNED.load(Ordering::Relaxed)).then_some(anchor);
    if native::show(HANDLE.load(Ordering::Relaxed), place) {
        VISIBLE.store(true, Ordering::Relaxed);
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::Anchor;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSScreen, NSView, NSWindow};
    use objc2_foundation::NSPoint;
    use objc2::rc::Retained;

    fn window(handle: usize) -> Option<Retained<NSWindow>> {
        if handle == 0 {
            return None;
        }
        MainThreadMarker::new()?; // AppKit may only be used from the main thread
        // SAFETY: the handle is the NSView eframe created for our window, which lives
        // as long as the app, and we are on the main thread.
        let view: &NSView = unsafe { &*(handle as *const NSView) };
        view.window()
    }

    pub fn hide(handle: usize) -> bool {
        let Some(window) = window(handle) else { return false };
        window.orderOut(None);
        true
    }

    pub fn show(handle: usize, anchor: Option<Anchor>) -> bool {
        let Some(window) = window(handle) else { return false };
        let Some(mtm) = MainThreadMarker::new() else { return false };
        if let (Some(a), Some(screen)) = (anchor, NSScreen::mainScreen(mtm)) {
            // The anchor is in physical pixels from the top left; AppKit uses points
            // from the bottom left of the main screen.
            let scale = screen.backingScaleFactor();
            let screen_frame = screen.frame();
            let width = window.frame().size.width;
            let (x, top, w, h) = (a.x / scale, a.y / scale, a.w / scale, a.h / scale);
            let left = (x + w / 2.0 - width / 2.0)
                .min(screen_frame.size.width - width - 8.0)
                .max(8.0);
            let y = screen_frame.size.height - (top + h) - 4.0;
            window.setFrameTopLeftPoint(NSPoint::new(left, y));
        }
        window.makeKeyAndOrderFront(None);
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        true
    }
}

#[cfg(target_os = "windows")]
mod native {
    use super::Anchor;
    use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, SetForegroundWindow, SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOSIZE, SWP_SHOWWINDOW,
        SW_HIDE, SW_SHOW,
    };

    pub fn hide(handle: usize) -> bool {
        if handle == 0 {
            return false;
        }
        unsafe { ShowWindow(handle as HWND, SW_HIDE) };
        true
    }

    pub fn show(handle: usize, anchor: Option<Anchor>) -> bool {
        if handle == 0 {
            return false;
        }
        let hwnd = handle as HWND;
        unsafe {
            if let Some(a) = anchor {
                let mut rect: RECT = std::mem::zeroed();
                GetWindowRect(hwnd, &mut rect);
                let (w, h) = ((rect.right - rect.left) as f64, (rect.bottom - rect.top) as f64);
                let point = POINT { x: a.x as i32, y: a.y as i32 };
                let mut info: MONITORINFO = std::mem::zeroed();
                info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                GetMonitorInfoW(MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST), &mut info);
                let work = info.rcWork;
                // Above the icon (taskbar at the bottom), or below it (taskbar at the top).
                let mut y = a.y - h - 8.0;
                if y < work.top as f64 {
                    y = a.y + a.h + 8.0;
                }
                let x = (a.x + a.w / 2.0 - w / 2.0)
                    .min(work.right as f64 - w - 8.0)
                    .max(work.left as f64 + 8.0);
                SetWindowPos(hwnd, HWND_TOPMOST, x as i32, y as i32, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
            }
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
        }
        true
    }
}

/// Other platforms (only used for development): the panel is never hidden.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod native {
    use super::Anchor;

    pub fn hide(_: usize) -> bool {
        false
    }

    pub fn show(_: usize, _: Option<Anchor>) -> bool {
        true
    }
}
