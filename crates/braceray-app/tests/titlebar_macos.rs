//! macOS: `titlebar::place_traffic_lights` on a real window (it needs the main thread,
//! so this test runs without the libtest harness). Covers the `unsafe` blocks of
//! `braceray_app::titlebar` (CLAUDE.md: every `unsafe` has a test).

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
    window.close();
    println!("titlebar_macos: ok");
}

#[cfg(not(target_os = "macos"))]
fn main() {}
