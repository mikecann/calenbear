//! Double-click zoom for the window's top bars.
//!
//! AppKit's own `zoom:` decides between zooming in and putting the window
//! back from `isZoomed`, which says no for a zoomed window when the menu bar
//! hides itself, so a second double-click zoomed again instead of putting it
//! back. This remembers the frame it zoomed from and puts that back itself.

use std::cell::Cell;

use gpui_kit::{App, Window};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{msg_send, Encode, Encoding};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[repr(C)]
#[derive(Clone, Copy)]
struct NSPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NSSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct NSRect {
    origin: NSPoint,
    size: NSSize,
}

// SAFETY: NSPoint is repr(C) with two f64 fields, the same layout as CGPoint
// on 64-bit macOS, which is what this encoding says.
unsafe impl Encode for NSPoint {
    const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

// SAFETY: NSSize is repr(C) with two f64 fields, the same layout as CGSize on
// 64-bit macOS, which is what this encoding says.
unsafe impl Encode for NSSize {
    const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}

// SAFETY: NSRect is repr(C) as an NSPoint then an NSSize, the same layout as
// CGRect, and the encoding is built from theirs.
unsafe impl Encode for NSRect {
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[NSPoint::ENCODING, NSSize::ENCODING]);
}

thread_local! {
    /// The frame the window had before it was zoomed. AppKit runs on the
    /// main thread only, as does this.
    static ZOOMED: Cell<Option<NSRect>> = const { Cell::new(None) };
}

/// How far short of the screen a zoomed window can be: a bar along an edge
/// that macOS keeps windows off.
const ZOOM_SLACK: f64 = 80.;

/// Zooms the window to fill its screen, or puts it back if it still fills
/// it.
pub fn toggle_zoom(window: &Window, cx: &mut App) {
    let Some(ns_window) = find_ns_window(window) else {
        window.zoom_window();
        return;
    };
    // Later, as GPUI's own zoom does: the frame change calls back into GPUI,
    // which is busy handling this click until then.
    cx.spawn(async move |_| {
        // SAFETY: `ns_window` is a retained NSWindow, so it's still a live
        // object even if closed, and this runs on the main thread, as
        // AppKit needs. screen, visibleFrame, frame, zoom: and
        // setFrame:display:animate: are NSWindow and NSScreen methods with
        // the types used here; a nil screen returns early.
        unsafe {
            let screen: *mut AnyObject = msg_send![&*ns_window, screen];
            if screen.is_null() {
                return;
            }
            let fill: NSRect = msg_send![screen, visibleFrame];
            let frame: NSRect = msg_send![&*ns_window, frame];
            // Still about the size of the screen: macOS may have nudged it
            // off a bar at the edge since, so it needn't be exactly there.
            let fills = frame.size.width >= fill.size.width - ZOOM_SLACK
                && frame.size.height >= fill.size.height - ZOOM_SLACK;
            match ZOOMED.get() {
                Some(before) if fills => {
                    ZOOMED.set(None);
                    let _: () = msg_send![&*ns_window, setFrame: before, display: Bool::YES, animate: Bool::YES];
                }
                // Zoomed some other way, by the green button say: AppKit's
                // own zoom knows where it was.
                None if fills => {
                    let _: () = msg_send![&*ns_window, zoom: std::ptr::null_mut::<AnyObject>()];
                }
                _ => {
                    ZOOMED.set(Some(frame));
                    let _: () = msg_send![&*ns_window, setFrame: fill, display: Bool::YES, animate: Bool::YES];
                }
            }
        }
    })
    .detach();
}

fn find_ns_window(window: &Window) -> Option<Retained<AnyObject>> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    let view = handle.ns_view.as_ptr().cast::<AnyObject>();
    // SAFETY: GPUI hands us its live content view, on the main thread;
    // -window returns its NSWindow (or nil), which Retained::retain keeps
    // alive for as long as we hold it.
    unsafe {
        let ns_window: *mut AnyObject = msg_send![view, window];
        Retained::retain(ns_window)
    }
}
