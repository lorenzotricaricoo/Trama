//! Quitting without losing typing: Quit (⌘Q) and closing the window first ask the frontend
//! to write what it has not saved yet (an editor waiting for a pause in the typing).
//!
//! - Everything saved: the frontend calls [`quit_ready`] and the app exits.
//! - A save failed (disk full, database busy): the frontend calls [`quit_cancelled`], the
//!   app stays open with the text on screen and the error shown. Quitting again soon after
//!   quits anyway (the frontend decides, see `src/notes/flush.ts`).
//! - No answer within [`SAVE_TIMEOUT`] (a stuck frontend): the app exits anyway.
//!
//! While a meeting is being recorded or processed, quitting first asks for confirmation
//! (with the main window shown, since the menu bar item can quit without it).
//!
//! The macOS Dock's Quit and logging out terminate the app without asking; the editor
//! saves within a fraction of a second of the last keystroke, so at most that is lost, and
//! a recording is stopped and kept (see `recording::stop_on_exit`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::activity::{Activity, Busy};
use crate::background;

/// Event sent to the frontend when the user asks to quit.
pub const QUIT_REQUESTED_EVENT: &str = "quit-requested";

/// Id of the Quit item of the native menu.
pub const QUIT_MENU_ID: &str = "quit";

/// How long the frontend has to save before the app exits anyway. Longer than the core's
/// wait for a busy database (5 s), so a slow save can still finish.
const SAVE_TIMEOUT: Duration = Duration::from_secs(6);

/// Where quitting stands.
#[derive(Default)]
pub struct Quit {
    /// The frontend has been asked to save and has not answered yet.
    requested: AtomicBool,
    /// Counts requests, so the timeout of a cancelled request does nothing.
    request: AtomicU64,
    /// The app is exiting: windows close without asking again.
    exiting: AtomicBool,
    /// The confirmation to quit during a recording or processing is on screen.
    confirming: AtomicBool,
}

impl Quit {
    /// Whether a window may close now. Until the app is exiting, closing asks to quit.
    pub fn may_close(&self) -> bool {
        self.exiting.load(Ordering::SeqCst)
    }

    // The decisions of the quit flow, apart from the app so that they can be tested: the
    // mock runtime of the tests cannot exit.

    /// Starts waiting for the frontend to save: the number of this request, or `None` if
    /// one is waiting already.
    fn ask_to_save(&self) -> Option<u64> {
        if self.requested.swap(true, Ordering::SeqCst) {
            return None;
        }
        Some(self.request.fetch_add(1, Ordering::SeqCst) + 1)
    }

    /// Whether `request` is still unanswered once its time is up: not if the frontend
    /// cancelled it, even if a later request waits.
    fn still_waiting(&self, request: u64) -> bool {
        self.requested.load(Ordering::SeqCst) && self.request.load(Ordering::SeqCst) == request
    }

    /// The frontend saved everything: whether to exit. Only after a request: a stray call
    /// must not close the app.
    fn saved(&self) -> bool {
        self.requested.load(Ordering::SeqCst)
    }

    /// A save failed: the app stays open, and the next quit asks again.
    fn save_failed(&self) {
        self.requested.store(false, Ordering::SeqCst);
    }

    /// Whether to show the confirmation: not while it is on screen already.
    fn start_confirming(&self) -> bool {
        !self.confirming.swap(true, Ordering::SeqCst)
    }

    /// The confirmation was answered.
    fn stop_confirming(&self) {
        self.confirming.store(false, Ordering::SeqCst);
    }
}

/// Exits the app, letting windows close.
fn exit<R: Runtime>(app: &AppHandle<R>) {
    app.state::<Quit>().exiting.store(true, Ordering::SeqCst);
    app.exit(0);
}

/// Message ids of the confirmation: title and text.
fn confirmation_ids(busy: Busy) -> (&'static str, &'static str) {
    match busy {
        Busy::Recording => ("quit-recording-title", "quit-recording-body"),
        Busy::Processing => ("quit-processing-title", "quit-processing-body"),
    }
}

/// Quits: asks for confirmation during a recording or processing, then lets the frontend
/// save.
pub fn request<R: Runtime>(app: &AppHandle<R>) {
    let busy = app
        .try_state::<Activity>()
        .and_then(|activity| activity.state().busy());
    let (Some(busy), Some(l10n)) = (busy, crate::localizer(app)) else {
        save_then_exit(app);
        return;
    };
    if !app.state::<Quit>().start_confirming() {
        return;
    }
    background::show_main(app);
    let (title, body) = confirmation_ids(busy);
    let mut dialog = app
        .dialog()
        .message(l10n.message(body, None))
        .title(l10n.message(title, None))
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            l10n.message("quit-confirm", None),
            l10n.message("quit-cancel", None),
        ));
    if let Some(window) = app.get_webview_window(background::MAIN_WINDOW) {
        dialog = dialog.parent(&window);
    }
    let app = app.clone();
    dialog.show(move |confirmed| {
        app.state::<Quit>().stop_confirming();
        if confirmed {
            save_then_exit(&app);
        }
    });
}

/// Asks the frontend to save, then exits when it answers or after [`SAVE_TIMEOUT`].
fn save_then_exit<R: Runtime>(app: &AppHandle<R>) {
    let Some(request) = app.state::<Quit>().ask_to_save() else {
        return;
    };
    if app.emit(QUIT_REQUESTED_EVENT, ()).is_err() {
        trama_core::diagnostic!("WARN", "cannot ask the frontend to save before quitting");
        exit(app);
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(SAVE_TIMEOUT);
        if app.state::<Quit>().still_waiting(request) {
            exit(&app);
        }
    });
}

/// Called by the frontend once everything is saved.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn quit_ready<R: Runtime>(app: AppHandle<R>, quit: State<'_, Quit>) {
    if quit.saved() {
        exit(&app);
    }
}

/// Called by the frontend when a save failed: the app stays open.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn quit_cancelled(quit: State<'_, Quit>) {
    quit.save_failed();
}

#[cfg(test)]
mod tests {
    use super::*;
    use trama_core::i18n::Localizer;

    #[test]
    fn quitting_asks_the_frontend_once_and_exits_when_it_saved() {
        let quit = Quit::default();
        // A stray "saved" before any request does not close the app.
        assert!(!quit.saved());
        let request = quit.ask_to_save().unwrap();
        // Quit pressed again while the frontend saves: no second request.
        assert_eq!(quit.ask_to_save(), None);
        assert!(quit.saved());
        // No answer in time: the app exits anyway.
        assert!(quit.still_waiting(request));
    }

    #[test]
    fn a_failed_save_keeps_the_app_open_and_its_timeout_does_nothing() {
        let quit = Quit::default();
        let first = quit.ask_to_save().unwrap();
        quit.save_failed();
        assert!(!quit.saved(), "a late answer must not close the app");
        assert!(
            !quit.still_waiting(first),
            "the timeout must not close the app"
        );

        // Quitting again asks again; the first request's timeout still does nothing.
        let second = quit.ask_to_save().unwrap();
        assert_ne!(first, second);
        assert!(!quit.still_waiting(first));
        assert!(quit.still_waiting(second));
        assert!(quit.saved());
    }

    #[test]
    fn the_confirmation_is_shown_once_at_a_time() {
        let quit = Quit::default();
        assert!(quit.start_confirming());
        assert!(!quit.start_confirming(), "shown twice");
        quit.stop_confirming();
        assert!(quit.start_confirming());
    }

    #[test]
    fn every_confirmation_is_translated() {
        for locale in ["en", "it"] {
            let l10n = Localizer::new(&[locale], crate::CATALOGS).unwrap();
            for busy in [Busy::Recording, Busy::Processing] {
                let (title, body) = confirmation_ids(busy);
                for id in [title, body, "quit-confirm", "quit-cancel"] {
                    assert_ne!(l10n.message(id, None), id, "{id} is missing in {locale}");
                }
            }
        }
    }
}
