//! Files the operating system asks the app to open while it runs or launches: macOS
//! Finder "Open With" / double-click (I-007, ADR 030). The OS side pushes paths here;
//! the app takes them every frame and opens them like any other file.
//!
//! Windows and Linux pass such files on the command line, which `main` already handles,
//! so only macOS has a producer.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use eframe::egui;

static QUEUE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static WAKE: OnceLock<egui::Context> = OnceLock::new();

/// Queues `paths` and wakes the UI (if it is running yet).
pub fn push(paths: impl IntoIterator<Item = PathBuf>) {
    let mut queue = QUEUE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    queue.extend(paths);
    drop(queue);
    if let Some(ctx) = WAKE.get() {
        ctx.request_repaint();
    }
}

/// Every frame: the paths queued since the last call.
pub fn take() -> Vec<PathBuf> {
    let mut queue = QUEUE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::mem::take(&mut *queue)
}

/// Lets [`push`] wake the UI from now on (called once the window exists).
pub fn set_wake(ctx: &egui::Context) {
    let _ = WAKE.set(ctx.clone());
}

/// Starts listening for the OS's open requests (macOS; no-op elsewhere). Call on the main
/// thread before the event loop starts, so files of the launch itself are caught.
pub fn install() {
    #[cfg(target_os = "macos")]
    macos::install();
}

#[cfg(target_os = "macos")]
mod macos {
    //! Finder sends the files as an "open documents" Apple Event, which winit doesn't
    //! forward. On `NSApplicationWillFinishLaunchingNotification` (the point where AppKit
    //! expects custom handlers, before the launch event is dispatched) this installs a
    //! handler for that event and pushes the file paths to the queue.

    use std::path::PathBuf;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObject};
    use objc2::{AllocAnyThread, define_class, msg_send, sel};
    use objc2_foundation::{
        NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter, NSString,
    };

    /// `kCoreEventClass` ('aevt').
    const CORE_EVENT_CLASS: u32 = u32::from_be_bytes(*b"aevt");
    /// `kAEOpenDocuments` ('odoc').
    const OPEN_DOCUMENTS: u32 = u32::from_be_bytes(*b"odoc");
    /// `keyDirectObject` ('----').
    const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");

    define_class!(
        // SAFETY: NSObject has no subclassing requirements. The class has no instance
        // variables and no `Drop` impl; its methods only read their arguments.
        #[unsafe(super(NSObject))]
        #[name = "BracerayOpenHandler"]
        struct OpenHandler;

        impl OpenHandler {
            // SAFETY: the signature matches a notification observer selector
            // (`- (void)willFinishLaunching:(NSNotification *)note`).
            #[unsafe(method(willFinishLaunching:))]
            fn will_finish_launching(&self, _note: &NSNotification) {
                let manager = NSAppleEventManager::sharedAppleEventManager();
                // SAFETY: `self` lives for the rest of the process (leaked in `install`),
                // and the selector names the method below, whose signature is what
                // NSAppleEventManager calls: `(NSAppleEventDescriptor *, NSAppleEventDescriptor *)`.
                unsafe {
                    manager.setEventHandler_andSelector_forEventClass_andEventID(
                        self,
                        sel!(handleOpenDocuments:withReplyEvent:),
                        CORE_EVENT_CLASS,
                        OPEN_DOCUMENTS,
                    );
                }
            }

            // SAFETY: matches the Apple Event handler signature used above.
            #[unsafe(method(handleOpenDocuments:withReplyEvent:))]
            fn handle_open_documents(
                &self,
                event: &NSAppleEventDescriptor,
                _reply: &NSAppleEventDescriptor,
            ) {
                super::push(paths_of(event));
            }
        }
    );

    /// File paths in an "open documents" event (a list of file URLs).
    fn paths_of(event: &NSAppleEventDescriptor) -> Vec<PathBuf> {
        let Some(list) = event.paramDescriptorForKeyword(DIRECT_OBJECT) else {
            return Vec::new();
        };
        // Apple Event lists are 1-based.
        (1..=list.numberOfItems())
            .filter_map(|i| list.descriptorAtIndex(i))
            .filter_map(|d| d.fileURLValue())
            .filter_map(|url| url.path())
            .map(|p| PathBuf::from(p.to_string()))
            .collect()
    }

    pub(super) fn install() {
        // SAFETY: a plain `[[OpenHandler alloc] init]`; the class has no ivars to set up.
        let handler: Retained<OpenHandler> =
            unsafe { msg_send![super(OpenHandler::alloc().set_ivars(())), init] };
        let center = NSNotificationCenter::defaultCenter();
        let name = NSString::from_str("NSApplicationWillFinishLaunchingNotification");
        // SAFETY: the observer stays alive for the rest of the process (leaked below), and
        // the selector names its notification method.
        unsafe {
            center.addObserver_selector_name_object(
                &handler,
                sel!(willFinishLaunching:),
                Some(&name),
                None::<&AnyObject>,
            );
        }
        // The notification center and the Apple Event manager don't retain the handler.
        std::mem::forget(handler);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Builds an "open documents" event by hand and reads it back: covers the
        /// class definition, `paths_of` and the queue.
        #[test]
        fn open_documents_event_gives_paths() {
            let list = NSAppleEventDescriptor::listDescriptor();
            for (i, path) in ["/tmp/a b.json", "/tmp/c.json"].iter().enumerate() {
                let url = objc2_foundation::NSURL::fileURLWithPath(&NSString::from_str(path));
                let item = NSAppleEventDescriptor::descriptorWithFileURL(&url);
                list.insertDescriptor_atIndex(&item, i as isize + 1);
            }
            let event = NSAppleEventDescriptor::recordDescriptor();
            event.setDescriptor_forKeyword(&list, DIRECT_OBJECT);
            assert_eq!(
                paths_of(&event),
                vec![PathBuf::from("/tmp/a b.json"), PathBuf::from("/tmp/c.json")]
            );
            // SAFETY: as in `install`.
            let handler: Retained<OpenHandler> =
                unsafe { msg_send![super(OpenHandler::alloc().set_ivars(())), init] };
            let _ = super::super::take();
            // SAFETY: calls the handler method with the argument types it declares.
            let () = unsafe {
                msg_send![&handler, handleOpenDocuments: &*event, withReplyEvent: &*event]
            };
            assert_eq!(super::super::take().len(), 2);
            install(); // registers the observer; must not crash
        }
    }
}
