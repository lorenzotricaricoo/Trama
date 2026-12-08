//! Who has the keyboard around the panel, on macOS.
//!
//! To take the keys (Esc, the arrows) the panel makes Trama the app in front, as a click on
//! a window of it would. A menu gives the keyboard back when it closes with nothing chosen;
//! a window that hides does not, and Trama may have no other window to show. So the panel
//! remembers the app that was in front when it opened and hands the keyboard back to it.
//!
//! This is the only code of the panel that Windows does not build, so it is kept to what
//! AppKit alone can do, with the calls read in `objc2-app-kit` 0.3.2: check them again when
//! the crate moves.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSRunningApplication, NSWorkspace,
};

/// An app that is running.
pub(super) type App = Retained<NSRunningApplication>;

/// The app in front; `None` when it is Trama, which then keeps the keyboard.
pub(super) fn front_app() -> Option<App> {
    if NSRunningApplication::currentApplication().isActive() {
        return None;
    }
    NSWorkspace::sharedWorkspace().frontmostApplication()
}

/// Gives the keyboard back to `app`. Since macOS 14 an app comes in front when the one in
/// front lets it: Trama yields to it, then asks for it to be activated. An app that quit
/// meanwhile, or a refusal of the system, leaves things as they are: the next click
/// anywhere settles who is in front.
pub(super) fn give_back(app: &NSRunningApplication) {
    // The shared application belongs to the main thread, where the panel is closed from.
    if let Some(main_thread) = MainThreadMarker::new() {
        NSApplication::sharedApplication(main_thread).yieldActivationToApplication(app);
    }
    let trama = NSRunningApplication::currentApplication();
    if !app.activateFromApplication_options(&trama, NSApplicationActivationOptions::empty()) {
        trama_core::diagnostic!(
            "WARN",
            "cannot give the keyboard back to the app that had it"
        );
    }
}
