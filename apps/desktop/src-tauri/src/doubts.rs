//! The review queue of doubts (ADR 0009, "Doubts"): the cards the Doubts screen shows, the
//! answers, skips and their undo, the count in the sidebar, and the notification when the
//! curator asks new doubts.

use fluent_bundle::FluentArgs;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_notification::NotificationExt;
use trama_core::i18n::Localizer;
use trama_core::jobs::lock;
use trama_core::knowledge::doubts::{self, OtherAnswerInput, ProjectOverridesInput};
use trama_core::knowledge::views::doubts::{DoubtCardView, cards};
use trama_core::storage::{Job, JobKind, JobState, Source};

use crate::command::{CommandResult, found, parse_id, with_library, with_library_then_sweep};
use crate::jobs::Core;
use crate::settings::Settings;

/// Sent to the frontend when the doubts waiting change outside its own actions (the
/// curator asked new ones), with how many are waiting.
pub const DOUBTS_EVENT: &str = "doubts";

fn ids(ids: Vec<trama_core::storage::Id>) -> Vec<String> {
    ids.iter().map(ToString::to_string).collect()
}

/// The doubts waiting, as cards.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn list_doubts(app: AppHandle) -> CommandResult<Vec<DoubtCardView>> {
    with_library(app, |library| Ok(cards(library)?)).await
}

/// How many doubts are waiting, for the sidebar.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn doubt_count(app: AppHandle) -> CommandResult<u32> {
    with_library(app, |library| Ok(library.pending_doubt_count()?)).await
}

/// Answers a doubt with one of its options; for a new project, maybe with another name,
/// icon or colour. The option `other` names other people or projects (#148). Returns the
/// doubts answered: this one and those answered with it. A refusal is the core's code
/// (`doubt_changed`, `name_taken`, `empty_name`, …; see
/// `trama_core::knowledge::doubts::DoubtError`).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn answer_doubt(
    app: AppHandle,
    id: String,
    option: String,
    project: Option<ProjectOverridesInput>,
    other: Option<OtherAnswerInput>,
) -> CommandResult<Vec<String>> {
    let id = parse_id(&id)?;
    // An answer may leave a source with several projects: its items are placed (#335).
    with_library_then_sweep(app, move |library| {
        Ok(ids(doubts::answer(library, id, &option, project, other)?))
    })
    .await
}

/// Puts a doubt aside; it keeps waiting.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn skip_doubt(app: AppHandle, id: String) -> CommandResult<()> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        library.skip_doubt(id)?;
        Ok(())
    })
    .await
}

/// Opens a skipped doubt again (undoing a skip, or reviewing the skipped ones).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn reopen_doubt(app: AppHandle, id: String) -> CommandResult<()> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        library.reopen_doubt(id)?;
        Ok(())
    })
    .await
}

/// Takes an answer back: its changes are undone and the doubt is open again. Returns the
/// doubts opened again: this one and those answered with it.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn unanswer_doubt(app: AppHandle, id: String) -> CommandResult<Vec<String>> {
    let id = parse_id(&id)?;
    with_library(app, move |library| Ok(ids(doubts::unanswer(library, id)?))).await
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

/// How many doubts a run asked and the title of its source, for the notification. A source
/// that is gone, or has no title yet, gives none, and so does a title that could not be
/// read (logged): the notification goes without the name, as the meeting-ready one does. A
/// count that could not be read is returned, so no notification claims a count it does not
/// know.
fn notification_facts(
    asked: trama_core::storage::Result<u32>,
    source: Option<trama_core::storage::Result<Source>>,
) -> trama_core::storage::Result<(u32, Option<String>)> {
    let asked = asked?;
    let title = match source.map(found).transpose() {
        Ok(source) => source.flatten(),
        Err(err) => {
            trama_core::diagnostic!(
                "WARN",
                "cannot read the title of the source with new doubts: {}",
                err.code()
            );
            None
        }
    }
    .map(|source| source.title)
    .filter(|title| !title.is_empty());
    Ok((asked, title))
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
        let (waiting, facts) = {
            let library = lock(&core.library);
            let waiting = library.pending_doubt_count();
            let facts = notification_facts(
                library.open_doubts_of_job(job_id),
                source_id.map(|id| library.source(id)),
            );
            (waiting, facts)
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
        let (new, title) = match facts {
            Ok(facts) => facts,
            Err(err) => {
                trama_core::diagnostic!(
                    "WARN",
                    "cannot read the new doubts to notify: {}",
                    err.code()
                );
                return;
            }
        };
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

    /// A read that fails is not taken for "no new doubts" or "no title": the notification
    /// is not shown, and the failure is logged.
    #[test]
    fn a_failed_read_is_not_a_notification_without_doubts() {
        use trama_core::storage::{SourceKind, StorageError, TitleOrigin};
        let source = |title: &str| Source {
            id: Id::now_v7(),
            kind: SourceKind::Note,
            title: title.into(),
            title_origin: TitleOrigin::User,
            language: None,
            occurred_at: 0,
            created_at: 0,
            updated_at: 0,
            deleted_at: None,
        };
        assert_eq!(
            notification_facts(Ok(2), Some(Ok(source("Weekly sync")))).unwrap(),
            (2, Some("Weekly sync".into()))
        );
        assert_eq!(notification_facts(Ok(1), None).unwrap(), (1, None));
        assert_eq!(
            notification_facts(Ok(1), Some(Ok(source("")))).unwrap(),
            (1, None)
        );
        // A source deleted for good meanwhile: the notification goes without its name.
        let gone = Err(StorageError::NotFound {
            kind: "source",
            id: "x".into(),
        });
        assert_eq!(notification_facts(Ok(1), Some(gone)).unwrap(), (1, None));
        // Before, a failed count read as 0: now it is an error, and nothing is notified.
        assert!(notification_facts(Err(StorageError::Corrupt("x".into())), None).is_err());
        // A title that cannot be read only leaves the name out of the notification.
        let failed = Err(StorageError::Corrupt("x".into()));
        assert_eq!(notification_facts(Ok(1), Some(failed)).unwrap(), (1, None));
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
