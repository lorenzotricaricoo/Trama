//! The review queue of doubts (ADR 0009, "Doubts"): the cards the Doubts screen shows, the
//! answers, skips and their undo, the count in the sidebar, and the notification when the
//! curator asks new doubts.

use fluent_bundle::FluentArgs;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tauri_plugin_notification::NotificationExt;
use trama_core::i18n::Localizer;
use trama_core::jobs::lock;
use trama_core::knowledge::doubts::{self, DoubtError, OtherAnswerInput, ProjectOverridesInput};
use trama_core::knowledge::views::doubts::{DoubtCardView, cards};
use trama_core::storage::{Job, JobKind, JobState};

use crate::jobs::Core;
use crate::knowledge::{parse_id, storage_error};
use crate::settings::Settings;

/// Sent to the frontend when the doubts waiting change outside its own actions (the
/// curator asked new ones), with how many are waiting.
pub const DOUBTS_EVENT: &str = "doubts";

/// An answer the core refused, as the code the interface translates (`doubt_changed`,
/// `name_taken`, `empty_name`, …; see `trama_core::knowledge::doubts::DoubtError`).
fn doubt_error(err: DoubtError) -> String {
    err.to_string()
}

fn ids(ids: Vec<trama_core::storage::Id>) -> Vec<String> {
    ids.iter().map(ToString::to_string).collect()
}

/// The doubts waiting, as cards.
#[tauri::command]
pub fn list_doubts(core: State<'_, Core>) -> Result<Vec<DoubtCardView>, String> {
    cards(&lock(&core.library)).map_err(storage_error)
}

/// How many doubts are waiting, for the sidebar.
#[tauri::command]
pub fn doubt_count(core: State<'_, Core>) -> Result<u32, String> {
    lock(&core.library)
        .pending_doubt_count()
        .map_err(storage_error)
}

/// Answers a doubt with one of its options; for a new project, maybe with another name,
/// icon or colour. The option `other` names other people or projects (#148). Returns the
/// doubts answered: this one and those answered with it.
#[tauri::command]
pub fn answer_doubt(
    core: State<'_, Core>,
    id: String,
    option: String,
    project: Option<ProjectOverridesInput>,
    other: Option<OtherAnswerInput>,
) -> Result<Vec<String>, String> {
    doubts::answer(
        &mut lock(&core.library),
        parse_id(&id)?,
        &option,
        project,
        other,
    )
    .map(ids)
    .map_err(doubt_error)
}

/// Puts a doubt aside; it keeps waiting.
#[tauri::command]
pub fn skip_doubt(core: State<'_, Core>, id: String) -> Result<(), String> {
    lock(&core.library)
        .skip_doubt(parse_id(&id)?)
        .map_err(storage_error)
        .map(drop)
}

/// Opens a skipped doubt again (undoing a skip, or reviewing the skipped ones).
#[tauri::command]
pub fn reopen_doubt(core: State<'_, Core>, id: String) -> Result<(), String> {
    lock(&core.library)
        .reopen_doubt(parse_id(&id)?)
        .map_err(storage_error)
        .map(drop)
}

/// Takes an answer back: its changes are undone and the doubt is open again. Returns the
/// doubts opened again: this one and those answered with it.
#[tauri::command]
pub fn unanswer_doubt(core: State<'_, Core>, id: String) -> Result<Vec<String>, String> {
    doubts::unanswer(&mut lock(&core.library), parse_id(&id)?)
        .map(ids)
        .map_err(doubt_error)
}

/// The title and body of the new-doubts notification: how many, and from which source.
fn notification_text(l10n: &Localizer, count: u32, title: Option<String>) -> (String, String) {
    let mut args = FluentArgs::new();
    args.set("count", count);
    let heading = l10n.message("doubts-new-title", Some(&args));
    let body = match title {
        Some(title) => {
            let mut args = FluentArgs::new();
            args.set("title", title);
            l10n.message("doubts-new-body-source", Some(&args))
        }
        None => l10n.message("doubts-new-body", None),
    };
    (heading, body)
}

/// Whether a job change may have asked doubts: a run of the curator or a maintenance pass
/// that ended.
fn may_ask(job: &Job) -> bool {
    matches!(job.kind, JobKind::Curate | JobKind::Maintain)
        && matches!(job.state, JobState::Done | JobState::Failed)
}

/// Sends the count of doubts waiting once it is read; a read that failed sends nothing,
/// so whoever shows the count keeps the last one rather than saying there are none.
fn publish_count(waiting: trama_core::storage::Result<u32>, send: impl FnOnce(u32)) {
    match waiting {
        Ok(count) => send(count),
        Err(err) => {
            trama_core::diagnostic!("WARN", "cannot read the doubt count: {}", err.code());
        }
    }
}

/// Called for every job change: when a run of the curator or a maintenance pass ends,
/// tells the frontend how many doubts are waiting and, if a run asked new ones while the
/// window is in the background, shows a notification (unless turned off in Settings).
pub fn on_job<R: Runtime>(app: &AppHandle<R>, job: &Job) {
    if !may_ask(job) {
        return;
    }
    let (job_id, source_id) = (job.id, job.target_id);
    let app = app.clone();
    // Job events may arrive while the runner holds the library: read it from another
    // thread.
    std::thread::spawn(move || {
        let Some(core) = app.try_state::<Core>() else {
            return;
        };
        let (waiting, new, title) = {
            let library = lock(&core.library);
            let waiting = library.pending_doubt_count();
            let new = library.open_doubts_of_job(job_id).unwrap_or(0);
            let title = source_id
                .and_then(|id| library.source(id).ok())
                .map(|source| source.title)
                .filter(|title| !title.is_empty());
            (waiting, new, title)
        };
        publish_count(waiting, |count| {
            if app.emit(DOUBTS_EVENT, count).is_err() {
                trama_core::diagnostic!("WARN", "cannot send the doubt count to the frontend");
            }
        });
        let enabled = app
            .try_state::<Settings>()
            .is_some_and(|settings| settings.config().notify_doubts);
        let focused = app
            .get_webview_window("main")
            .and_then(|window| window.is_focused().ok())
            .unwrap_or(false);
        if new == 0 || !enabled || focused {
            return;
        }
        let Some(l10n) = crate::localizer(&app) else {
            return;
        };
        let (heading, body) = notification_text(&l10n, new, title);
        if app
            .notification()
            .builder()
            .title(heading)
            .body(body)
            .show()
            .is_err()
        {
            trama_core::diagnostic!("WARN", "cannot show the doubts notification");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use trama_core::storage::Id;

    #[test]
    fn a_failed_read_preserves_the_last_published_doubt_count() {
        let mut shown = 3;
        let failed = Err(trama_core::storage::StorageError::Invalid("test error"));
        publish_count(failed, |n| shown = n);
        assert_eq!(shown, 3);
        publish_count(Ok(0), |n| shown = n);
        assert_eq!(shown, 0);
    }

    #[test]
    fn the_count_follows_curations_and_maintenance_passes_that_end() {
        let job = |kind, state, target_id| Job {
            id: Id::now_v7(),
            kind,
            target_id,
            state,
            attempts: 1,
            max_attempts: 3,
            run_after: 0,
            error_code: None,
            error_detail: None,
            created_at: 0,
            updated_at: 0,
            finished_at: None,
        };
        let source = Some(Id::now_v7());
        assert!(may_ask(&job(JobKind::Curate, JobState::Done, source)));
        assert!(may_ask(&job(JobKind::Maintain, JobState::Done, None)));
        assert!(may_ask(&job(JobKind::Maintain, JobState::Failed, None)));
        assert!(!may_ask(&job(JobKind::Maintain, JobState::Running, None)));
        assert!(!may_ask(&job(JobKind::Summarize, JobState::Done, source)));
    }

    #[test]
    fn the_new_doubts_notification_says_how_many_and_where_from() {
        let en = Localizer::new(&["en"], crate::CATALOGS).unwrap();
        let (title, body) = notification_text(&en, 1, Some("Weekly sync".into()));
        assert_eq!(title, "The curator has a doubt");
        assert!(body.contains("Weekly sync"), "{body}");
        let it = Localizer::new(&["it"], crate::CATALOGS).unwrap();
        let (title, body) = notification_text(&it, 3, None);
        assert_eq!(title, "Il curatore ha 3 dubbi");
        assert_eq!(body, "Rispondi in Dubbi, una carta alla volta.");
    }
}
