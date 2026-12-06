//! macOS: `titlebar::place_traffic_lights` on a real window (it needs the main thread,
//! so this test runs without the libtest harness). Covers the `unsafe` blocks of
//! `braceray_app::titlebar` (CLAUDE.md: every `unsafe` has a test), including
//! `settle_resize` on a `CAMetalLayer` left in transaction mode.

#[cfg(target_os = "macos")]
fn main() {
    use std::ptr::NonNull;

    use braceray_app::titlebar::place_traffic_lights;
    use objc2::{MainThreadMarker, MainThreadOnly as _};
    use objc2_app_kit::{NSBackingStoreType, NSWindow, NSWindowButton, NSWindowStyleMask};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use raw_window_handle::{
        AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle,
    };

    struct Handle(RawWindowHandle);
    impl HasWindowHandle for Handle {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // SAFETY: the window (and its content view) outlives every use of the handle
            // in this test.
            Ok(unsafe { WindowHandle::borrow_raw(self.0) })
        }
    }

    let mtm = MainThreadMarker::new().expect("tests with harness = false run on the main thread");
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable
        | NSWindowStyleMask::FullSizeContentView;
    let rect = NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(900.0, 560.0));
    // SAFETY: a plain window init on the main thread; it is closed at the end.
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            rect,
            style,
            NSBackingStoreType::Buffered,
            true,
        )
    };
    // SAFETY: the test owns the window; released when `window` drops.
    unsafe { window.setReleasedWhenClosed(false) };
    let view = window.contentView().expect("content view");
    let raw = RawWindowHandle::AppKit(AppKitWindowHandle::new(NonNull::from(&*view).cast()));

    assert!(place_traffic_lights(&Handle(raw), 52.0, 18.0));
    let mut x = 18.0;
    for kind in [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ] {
        let b = window.standardWindowButton(kind).expect("button");
        let f = b.frame();
        assert!((f.origin.x - x).abs() < 0.5, "x {} vs {x}", f.origin.x);
        let centre = f.origin.y + f.size.height / 2.0;
        assert!((centre - 26.0).abs() < 1.0, "centre {centre}");
        x += 20.0;
    }
    // Twice is a no-op (it runs every frame).
    assert!(place_traffic_lights(&Handle(raw), 52.0, 18.0));
    // Off the main thread: refused before the handle is even asked for.
    struct Unavailable;
    impl HasWindowHandle for Unavailable {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }
    let ok = std::thread::spawn(|| place_traffic_lights(&Unavailable, 52.0, 18.0))
        .join()
        .unwrap();
    assert!(!ok);

    // A Metal layer left in transaction mode after a resize is released (ADR 050).
    use braceray_app::titlebar::{Resize, settle_resize};
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    assert_eq!(settle_resize(&Handle(raw)), Resize::Idle, "no layer yet");
    let class = AnyClass::get(c"CAMetalLayer").expect("QuartzCore is loaded with AppKit");
    // SAFETY: plain CALayer setup on the main thread; the view and layers live until the
    // window closes.
    let metal: Retained<AnyObject> = unsafe {
        let () = msg_send![&*view, setWantsLayer: true];
        let host: Retained<AnyObject> = msg_send![&*view, layer];
        let metal: Retained<AnyObject> = msg_send![class, new];
        let () = msg_send![&*host, addSublayer: &*metal];
        let () = msg_send![&*metal, setPresentsWithTransaction: true];
        metal
    };
    assert_eq!(settle_resize(&Handle(raw)), Resize::Settled);
    // SAFETY: a BOOL property getter of the CAMetalLayer made above.
    let on: bool = unsafe { msg_send![&*metal, presentsWithTransaction] };
    assert!(!on, "presentsWithTransaction still on");
    assert_eq!(
        settle_resize(&Handle(raw)),
        Resize::Idle,
        "second call is a no-op"
    );
    let off_main = std::thread::spawn(|| settle_resize(&Unavailable))
        .join()
        .unwrap();
    assert_eq!(off_main, Resize::Idle);
    window.close();
    println!("titlebar_macos: ok");
}

#[cfg(not(target_os = "macos"))]
fn main() {}
