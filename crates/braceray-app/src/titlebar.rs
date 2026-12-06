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
//!
//! [`settle_resize`] works around a stale frame after a zoom (ADR 050): egui-wgpu turns
//! on the Metal layer's `presentsWithTransaction` on every resize event and only turns
//! it off at the next window event of another kind. After a zoom with the mouse still,
//! that event doesn't come, and the window keeps showing the old frame scaled up until
//! some later repaint.

use eframe::egui;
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

/// Keeps painting for a moment after the window changes size or enters / leaves full
/// screen. macOS animates those with a snapshot, and a frame painted while it runs can
/// be the last one until the next input: the window then shows the scaled snapshot.
#[derive(Debug, Default)]
pub struct ResizeRepaint {
    last: Option<(egui::Rect, bool)>,
    until: Option<std::time::Instant>,
}

impl ResizeRepaint {
    /// How long to keep painting after the last change (longer than macOS's animations).
    pub const SETTLE: std::time::Duration = std::time::Duration::from_millis(1500);

    /// Call every frame. Returns `true` while it keeps the app repainting.
    pub fn frame(&mut self, ctx: &egui::Context) -> bool {
        let now = ctx.input(|i| {
            let v = i.viewport();
            (
                v.outer_rect.unwrap_or_else(|| i.content_rect()),
                v.fullscreen.unwrap_or(false),
            )
        });
        if self.last.is_some_and(|l| l != now) {
            self.until = Some(std::time::Instant::now() + Self::SETTLE);
        }
        self.last = Some(now);
        match self.until {
            Some(t) if std::time::Instant::now() < t => {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                true
            }
            _ => {
                self.until = None;
                false
            }
        }
    }
}

/// What [`settle_resize`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resize {
    /// Nothing to do (or not macOS).
    Idle,
    /// A live resize (the user drags an edge) holds the layer in transaction mode: call
    /// again soon, so it is released once the drag ends.
    Live,
    /// The layer was left in transaction mode after a resize; it presents normally again.
    Settled,
}

/// Turns off `presentsWithTransaction` on the window's Metal layers when no live resize is
/// running, so the frame drawn after a zoom (maximise) shows at once. Call every frame on
/// the main thread, before painting.
pub fn settle_resize(window: &impl HasWindowHandle) -> Resize {
    #[cfg(target_os = "macos")]
    {
        macos::settle(window)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = window;
        Resize::Idle
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::MainThreadMarker;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_app_kit::{NSView, NSWindow, NSWindowButton, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// Gap between the buttons' left edges, as macOS lays them out.
    const STEP: f64 = 20.0;

    fn differs(a: f64, b: f64) -> bool {
        (a - b).abs() > 0.25
    }

    /// Runs `f` with the content view behind `window`, on the main thread only.
    fn with_view<T>(window: &impl HasWindowHandle, f: impl FnOnce(&NSView) -> T) -> Option<T> {
        MainThreadMarker::new()?;
        let handle = window.window_handle().ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        // SAFETY: raw-window-handle guarantees that `ns_view` points to a live `NSView`
        // for as long as `handle` borrows the window, and we only use it in this call, on
        // the main thread (checked above), as AppKit requires.
        let view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
        Some(f(view))
    }

    pub(super) fn place(window: &impl HasWindowHandle, height: f64, left: f64) -> bool {
        with_view(window, |view| match view.window() {
            Some(w) => place_in(&w, height, left),
            None => false,
        })
        .unwrap_or(false)
    }

    pub(super) fn settle(window: &impl HasWindowHandle) -> super::Resize {
        with_view(window, settle_view).unwrap_or(super::Resize::Idle)
    }

    /// The Metal layers wgpu draws into: the view's own layer or one of its sublayers
    /// (raw-window-metal adds a sublayer when the view's layer isn't a `CAMetalLayer`).
    fn metal_layers(view: &NSView) -> Vec<Retained<AnyObject>> {
        let Some(class) = AnyClass::get(c"CAMetalLayer") else {
            return Vec::new();
        };
        let is_metal = |l: &AnyObject| -> bool {
            // SAFETY: `isKindOfClass:` is an `NSObject` method every `CALayer` has.
            unsafe { msg_send![l, isKindOfClass: class] }
        };
        // SAFETY: `-[NSView layer]` returns the backing `CALayer` or nil (main thread).
        let layer: Option<Retained<AnyObject>> = unsafe { msg_send![view, layer] };
        let Some(layer) = layer else {
            return Vec::new();
        };
        let mut found = Vec::new();
        if is_metal(&layer) {
            found.push(Retained::clone(&layer));
        }
        // SAFETY: `-[CALayer sublayers]` returns an `NSArray<CALayer *>` or nil.
        let subs: Option<Retained<AnyObject>> = unsafe { msg_send![&*layer, sublayers] };
        if let Some(subs) = subs {
            // SAFETY: `count` and `objectAtIndex:` of an `NSArray`, index in range.
            let n: usize = unsafe { msg_send![&*subs, count] };
            for i in 0..n {
                // SAFETY: as above.
                let l: Retained<AnyObject> = unsafe { msg_send![&*subs, objectAtIndex: i] };
                if is_metal(&l) {
                    found.push(l);
                }
            }
        }
        found
    }

    /// [`super::settle_resize`] for a content view (main thread).
    pub(super) fn settle_view(view: &NSView) -> super::Resize {
        let live = view.inLiveResize();
        let mut state = super::Resize::Idle;
        for layer in metal_layers(view) {
            // SAFETY: `presentsWithTransaction` is a `BOOL` property of `CAMetalLayer`
            // (`metal_layers` checked the class); set on the main thread, between frames.
            let on: bool = unsafe { msg_send![&*layer, presentsWithTransaction] };
            if !on {
                continue;
            }
            if live {
                state = super::Resize::Live;
            } else {
                // SAFETY: as above.
                let () = unsafe { msg_send![&*layer, setPresentsWithTransaction: false] };
                state = super::Resize::Settled;
            }
        }
        state
    }

    /// Moves the title-bar container and the buttons of `w` (main thread). Not in full
    /// screen: there the title bar lives in a separate window macOS slides down on hover,
    /// and moving it would push the buttons out of sight.
    pub(super) fn place_in(w: &NSWindow, height: f64, left: f64) -> bool {
        if w.styleMask().contains(NSWindowStyleMask::FullScreen) {
            return false;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &egui::Context, watch: &mut ResizeRepaint, w: f32) -> bool {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(w, 600.0),
            )),
            ..Default::default()
        };
        ctx.begin_pass(raw);
        let busy = watch.frame(ctx);
        ctx.end_pass().textures_delta.clear();
        busy
    }

    #[test]
    fn repaints_only_after_a_size_change() {
        let ctx = egui::Context::default();
        let mut watch = ResizeRepaint::default();
        assert!(!frame(&ctx, &mut watch, 800.0), "first frame is no change");
        assert!(!frame(&ctx, &mut watch, 800.0));
        assert!(frame(&ctx, &mut watch, 1400.0), "the window grew");
        assert!(
            frame(&ctx, &mut watch, 1400.0),
            "keeps painting while it settles"
        );
        watch.until = Some(std::time::Instant::now());
        assert!(!frame(&ctx, &mut watch, 1400.0), "stops after SETTLE");
    }
}
