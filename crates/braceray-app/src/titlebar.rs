//! macOS: traffic lights centred in the toolbar strip of the Native design (step 12b,
//! ADR 035).
//!
//! With a full-size content view, macOS keeps the traffic lights in its standard 28 pt
//! title strip, about 10 pt above the middle of the 52 pt toolbar. egui and winit can't
//! move them, so [`place_traffic_lights`] does what Electron's `trafficLightPosition`
//! does: it makes the title-bar container as tall as the strip and centres the three
//! buttons in it. (An `NSToolbar` would centre them too, but it swallows every click in
//! the strip, so egui's toolbar widgets stop working.) macOS lays the buttons out again on
//! resize and full screen, so the app calls this every frame; it only touches AppKit when
//! something differs. Other platforms keep the system title bar: it does nothing there.

use raw_window_handle::HasWindowHandle;

/// Centres the traffic lights in a strip `height` points tall at the top of the window,
/// the first button `left` points from the left edge. Call on the main thread. Returns
/// `true` if the buttons are in place; `false` off macOS, off the main thread or for a
/// non-AppKit handle (then they simply stay a bit higher).
pub fn place_traffic_lights(window: &impl HasWindowHandle, height: f64, left: f64) -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::place(window, height, left)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, height, left);
        false
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSView, NSWindow, NSWindowButton};
    use objc2_foundation::{NSPoint, NSRect};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// Gap between the buttons' left edges, as macOS lays them out.
    const STEP: f64 = 20.0;

    fn differs(a: f64, b: f64) -> bool {
        (a - b).abs() > 0.25
    }

    pub(super) fn place(window: &impl HasWindowHandle, height: f64, left: f64) -> bool {
        if MainThreadMarker::new().is_none() {
            return false;
        }
        let Ok(handle) = window.window_handle() else {
            return false;
        };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return false;
        };
        // SAFETY: raw-window-handle guarantees that `ns_view` points to a live `NSView`
        // for as long as `handle` borrows the window, and we only use it in this call, on
        // the main thread (checked above), as AppKit requires.
        let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
        match view.window() {
            Some(w) => place_in(&w, height, left),
            None => false,
        }
    }

    /// Moves the title-bar container and the buttons of `w` (main thread).
    pub(super) fn place_in(w: &NSWindow, height: f64, left: f64) -> bool {
        let Some(close) = w.standardWindowButton(NSWindowButton::CloseButton) else {
            return false;
        };
        // SAFETY: plain view-hierarchy getters on the main thread (the caller holds the
        // window); the button lives in the title-bar view inside the title-bar container.
        let Some(titlebar) = (unsafe { close.superview() }) else {
            return false;
        };
        // SAFETY: as above.
        let Some(container) = (unsafe { titlebar.superview() }) else {
            return false;
        };
        // The container is pinned to the top of the (unflipped) theme frame.
        let window_h = w.frame().size.height;
        let mut c = container.frame();
        if differs(c.size.height, height) || differs(c.origin.y, window_h - height) {
            c.size.height = height;
            c.origin.y = window_h - height;
            container.setFrame(c);
            let mut t: NSRect = titlebar.frame();
            t.origin.y = 0.0;
            t.size.height = height;
            titlebar.setFrame(t);
        }
        let mut x = left;
        for kind in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(b) = w.standardWindowButton(kind) {
                let f = b.frame();
                let y = ((height - f.size.height) / 2.0).round();
                if differs(f.origin.x, x) || differs(f.origin.y, y) {
                    b.setFrameOrigin(NSPoint::new(x, y));
                }
            }
            x += STEP;
        }
        true
    }
}
