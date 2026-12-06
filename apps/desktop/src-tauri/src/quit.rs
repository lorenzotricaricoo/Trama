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

/// Message ids of the confirmation: title and text.
fn confirmation_ids(busy: Busy) -> (&'static str, &'static str) {
    match busy {
        Busy::Recording => ("quit-recording-title", "quit-recording-body"),
        Busy::Processing => ("quit-processing-title", "quit-processing-body"),
    }
}

/// What the quit flow needs from the app: the native dialog, the event to the frontend,
/// the exit and the timeout. The app in production, a fake in the tests, which have no
/// window, no event loop and a mock runtime that cannot exit.
trait Quitting: Clone + Send + Sync + 'static {
    fn quit(&self) -> &Quit;
    /// What quitting would interrupt, if the confirmation can be shown (it needs the
    /// shell's texts).
    fn busy(&self) -> Option<Busy>;
    /// Shows the main window and the native confirmation over it; calls `answered` with
    /// whether the user chose to quit.
    fn confirm(&self, busy: Busy, answered: impl FnOnce(bool) + Send + 'static);
    /// Asks the frontend to save; false if the event cannot be sent.
    fn ask_frontend_to_save(&self) -> bool;
    /// Calls `expired` once [`SAVE_TIMEOUT`] has passed.
    fn after_save_timeout(&self, expired: impl FnOnce() + Send + 'static);
    /// Ends the app.
    fn end_app(&self);
}

/// The app itself.
struct AppQuit<R: Runtime>(AppHandle<R>);

// Not derived: it would ask `R: Clone`.
impl<R: Runtime> Clone for AppQuit<R> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<R: Runtime> Quitting for AppQuit<R> {
    fn quit(&self) -> &Quit {
        self.0.state::<Quit>().inner()
    }

    fn busy(&self) -> Option<Busy> {
        let busy = self
            .0
            .try_state::<Activity>()
            .and_then(|activity| activity.state().busy())?;
        crate::localizer(&self.0).map(|_| busy)
    }

    fn confirm(&self, busy: Busy, answered: impl FnOnce(bool) + Send + 'static) {
        let app = &self.0;
        let Some(l10n) = crate::localizer(app) else {
            answered(false);
            return;
        };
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
        dialog.show(answered);
    }

    fn ask_frontend_to_save(&self) -> bool {
        self.0.emit(QUIT_REQUESTED_EVENT, ()).is_ok()
    }

    fn after_save_timeout(&self, expired: impl FnOnce() + Send + 'static) {
        std::thread::spawn(move || {
            std::thread::sleep(SAVE_TIMEOUT);
            expired();
        });
    }

    fn end_app(&self) {
        self.0.exit(0);
    }
}

/// Exits the app, letting windows close.
fn exit(app: &impl Quitting) {
    app.quit().exiting.store(true, Ordering::SeqCst);
    app.end_app();
}

/// Quits: asks for confirmation during a recording or processing, then lets the frontend
/// save.
pub fn request<R: Runtime>(app: &AppHandle<R>) {
    request_quit(&AppQuit(app.clone()));
}

fn request_quit(app: &impl Quitting) {
    let Some(busy) = app.busy() else {
        save_then_exit(app);
        return;
    };
    if !app.quit().start_confirming() {
        return;
    }
    let answering = app.clone();
    app.confirm(busy, move |confirmed| {
        answering.quit().stop_confirming();
        if confirmed {
            save_then_exit(&answering);
        }
    });
}

/// Asks the frontend to save, then exits when it answers or after [`SAVE_TIMEOUT`].
fn save_then_exit(app: &impl Quitting) {
    let Some(request) = app.quit().ask_to_save() else {
        return;
    };
    if !app.ask_frontend_to_save() {
        trama_core::diagnostic!("WARN", "cannot ask the frontend to save before quitting");
        exit(app);
        return;
    }
    let waiting = app.clone();
    app.after_save_timeout(move || {
        if waiting.quit().still_waiting(request) {
            exit(&waiting);
        }
    });
}

/// The frontend saved everything: exits, but only after a request.
fn saved(app: &impl Quitting) {
    if app.quit().saved() {
        exit(app);
    }
}

/// Called by the frontend once everything is saved.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn quit_ready<R: Runtime>(app: AppHandle<R>) {
    saved(&AppQuit(app));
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
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tauri::Listener;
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

    /// What the flow did to the app, in order.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Call {
        /// The native confirmation was shown for this activity.
        Confirm(Busy),
        /// The frontend was asked to save.
        AskFrontend,
        /// The app ended, and whether windows were allowed to close by then.
        End { may_close: bool },
    }

    /// How the user answers the confirmation on screen.
    type Answer = Box<dyn FnOnce(bool) + Send>;

    #[derive(Default)]
    struct FakeInner {
        quit: Quit,
        busy: Mutex<Option<Busy>>,
        cannot_ask: Mutex<bool>,
        calls: Mutex<Vec<Call>>,
        dialog: Mutex<Option<Answer>>,
        timeouts: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    }

    /// The app of the tests: nothing is shown or ended, everything is recorded, and the
    /// answer of the dialog and the end of the timeout are given by the test.
    #[derive(Clone, Default)]
    struct FakeApp(Arc<FakeInner>);

    impl Quitting for FakeApp {
        fn quit(&self) -> &Quit {
            &self.0.quit
        }

        fn busy(&self) -> Option<Busy> {
            *self.0.busy.lock().unwrap()
        }

        fn confirm(&self, busy: Busy, answered: impl FnOnce(bool) + Send + 'static) {
            self.0.calls.lock().unwrap().push(Call::Confirm(busy));
            *self.0.dialog.lock().unwrap() = Some(Box::new(answered));
        }

        fn ask_frontend_to_save(&self) -> bool {
            self.0.calls.lock().unwrap().push(Call::AskFrontend);
            !*self.0.cannot_ask.lock().unwrap()
        }

        fn after_save_timeout(&self, expired: impl FnOnce() + Send + 'static) {
            self.0.timeouts.lock().unwrap().push(Box::new(expired));
        }

        fn end_app(&self) {
            let may_close = self.0.quit.may_close();
            self.0.calls.lock().unwrap().push(Call::End { may_close });
        }
    }

    impl FakeApp {
        fn busy_with(busy: Busy) -> Self {
            let app = Self::default();
            *app.0.busy.lock().unwrap() = Some(busy);
            app
        }

        fn calls(&self) -> Vec<Call> {
            self.0.calls.lock().unwrap().clone()
        }

        /// The user answers the confirmation on screen.
        fn answer(&self, confirmed: bool) {
            let answered = self.0.dialog.lock().unwrap().take().expect("no dialog");
            answered(confirmed);
        }

        /// The time of every request waiting for the frontend is up.
        fn time_is_up(&self) {
            let timeouts: Vec<_> = self.0.timeouts.lock().unwrap().drain(..).collect();
            for expired in timeouts {
                expired();
            }
        }

        fn timeouts_waiting(&self) -> usize {
            self.0.timeouts.lock().unwrap().len()
        }
    }

    const ENDED: Call = Call::End { may_close: true };

    #[test]
    fn quitting_while_idle_asks_the_frontend_to_save_without_a_dialog() {
        let app = FakeApp::default();
        request_quit(&app);
        assert_eq!(app.calls(), [Call::AskFrontend]);
        assert!(!app.quit().may_close());
        assert_eq!(
            app.timeouts_waiting(),
            1,
            "the frontend has a time to answer"
        );
    }

    #[test]
    fn during_a_recording_or_processing_the_user_is_asked_first_and_nothing_else_happens() {
        for busy in [Busy::Recording, Busy::Processing] {
            let app = FakeApp::busy_with(busy);
            request_quit(&app);
            assert_eq!(app.calls(), [Call::Confirm(busy)], "{busy:?}");
            assert_eq!(app.timeouts_waiting(), 0);
            assert!(!app.quit().saved(), "the frontend was not asked yet");
        }
    }

    #[test]
    fn quitting_again_while_the_confirmation_is_on_screen_shows_no_second_one() {
        let app = FakeApp::busy_with(Busy::Recording);
        request_quit(&app);
        request_quit(&app);
        assert_eq!(app.calls(), [Call::Confirm(Busy::Recording)]);
    }

    #[test]
    fn confirmed_the_frontend_saves_and_the_app_ends_only_after_it_answers() {
        let app = FakeApp::busy_with(Busy::Recording);
        request_quit(&app);
        app.answer(true);
        assert_eq!(
            app.calls(),
            [Call::Confirm(Busy::Recording), Call::AskFrontend],
            "asked to save, not ended yet"
        );
        assert!(!app.quit().may_close());

        saved(&app);
        assert_eq!(
            app.calls(),
            [Call::Confirm(Busy::Recording), Call::AskFrontend, ENDED],
            "the windows may close once the app ends"
        );
    }

    #[test]
    fn cancelled_nothing_is_saved_stopped_or_ended_and_quitting_works_again() {
        let app = FakeApp::busy_with(Busy::Processing);
        request_quit(&app);
        app.answer(false);
        assert_eq!(app.calls(), [Call::Confirm(Busy::Processing)]);
        assert_eq!(app.timeouts_waiting(), 0);
        assert!(!app.quit().may_close());
        // A stray answer of the frontend does not close the app that stayed.
        saved(&app);
        assert_eq!(app.calls(), [Call::Confirm(Busy::Processing)]);

        // The confirmation is free again: quitting asks again, and this time it goes on.
        request_quit(&app);
        assert_eq!(app.calls().len(), 2);
        app.answer(true);
        saved(&app);
        assert_eq!(
            app.calls(),
            [
                Call::Confirm(Busy::Processing),
                Call::Confirm(Busy::Processing),
                Call::AskFrontend,
                ENDED
            ]
        );
    }

    #[test]
    fn a_stray_saved_before_any_request_does_not_end_the_app() {
        let app = FakeApp::default();
        saved(&app);
        assert_eq!(app.calls(), []);
    }

    #[test]
    fn quit_pressed_while_the_frontend_saves_asks_once() {
        let app = FakeApp::default();
        request_quit(&app);
        request_quit(&app);
        assert_eq!(app.calls(), [Call::AskFrontend]);
        assert_eq!(app.timeouts_waiting(), 1);
    }

    #[test]
    fn when_the_frontend_does_not_answer_in_time_the_app_ends_anyway() {
        let app = FakeApp::default();
        request_quit(&app);
        app.time_is_up();
        assert_eq!(app.calls(), [Call::AskFrontend, ENDED]);
    }

    #[test]
    fn a_failed_save_keeps_the_app_open_and_quitting_again_asks_again() {
        let app = FakeApp::default();
        request_quit(&app);
        // The frontend answers "cancelled" (`quit_cancelled`).
        app.quit().save_failed();
        // Neither a late "saved" nor the first request's timeout closes the app.
        saved(&app);
        app.time_is_up();
        assert_eq!(app.calls(), [Call::AskFrontend]);
        assert!(!app.quit().may_close());

        request_quit(&app);
        assert_eq!(app.calls(), [Call::AskFrontend, Call::AskFrontend]);
        saved(&app);
        assert_eq!(app.calls(), [Call::AskFrontend, Call::AskFrontend, ENDED]);
    }

    #[test]
    fn the_timeout_of_a_cancelled_request_does_not_end_the_next_one() {
        let app = FakeApp::default();
        request_quit(&app);
        app.quit().save_failed();
        request_quit(&app);
        assert_eq!(app.timeouts_waiting(), 2);
        // Both times are up while the second request still waits for the frontend.
        let first = app.0.timeouts.lock().unwrap().remove(0);
        first();
        assert_eq!(app.calls(), [Call::AskFrontend, Call::AskFrontend]);
        app.time_is_up();
        assert_eq!(app.calls(), [Call::AskFrontend, Call::AskFrontend, ENDED]);
    }

    #[test]
    fn if_the_frontend_cannot_be_asked_the_app_ends_without_waiting() {
        let app = FakeApp::default();
        *app.0.cannot_ask.lock().unwrap() = true;
        request_quit(&app);
        assert_eq!(app.calls(), [Call::AskFrontend, ENDED]);
        assert_eq!(app.timeouts_waiting(), 0);
    }

    fn mock_app_with_quit() -> tauri::App<tauri::test::MockRuntime> {
        let app = tauri::test::mock_app();
        app.manage(Quit::default());
        app
    }

    #[test]
    fn the_event_the_frontend_listens_for_is_sent_to_the_app() {
        let app = mock_app_with_quit();
        let (sent, received) = mpsc::channel();
        app.listen(QUIT_REQUESTED_EVENT, move |_| {
            sent.send(()).unwrap();
        });
        assert!(AppQuit(app.handle().clone()).ask_frontend_to_save());
        received
            .recv_timeout(Duration::from_secs(5))
            .expect("the event was not sent");
    }

    #[test]
    fn the_commands_of_the_frontend_do_not_end_an_app_that_did_not_ask() {
        let app = mock_app_with_quit();
        // The mock runtime panics if the app is told to exit.
        quit_ready(app.handle().clone());
        assert!(!app.state::<Quit>().may_close());

        // After a cancel, a late "saved" does not exit either.
        assert!(app.state::<Quit>().ask_to_save().is_some());
        quit_cancelled(app.state());
        quit_ready(app.handle().clone());
        assert!(!app.state::<Quit>().may_close());
        assert!(!app.state::<Quit>().saved());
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
