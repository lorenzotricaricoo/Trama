//! Bridge between the core's background jobs and the frontend: Tauri commands that wrap
//! the core API, and the `job` event that carries every state change and progress step.

use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Runtime};
use trama_core::jobs::{JobEvent, Runner, SharedLibrary};
use trama_core::storage::{Id, Job, KnowledgeKind, Library, PageSubject};

use crate::command::{CommandResult, found, parse_id, with_core, with_library};

/// Name of the event sent to the frontend for every job change.
pub const JOB_EVENT: &str = "job";

/// Name of the event that asks the frontend to read the active jobs again
/// ([`jobs_changed`]).
pub const JOBS_CHANGED_EVENT: &str = "jobs-changed";

/// The library and the job runner, owned by the app for its whole life.
pub struct Core {
    pub library: SharedLibrary,
    pub runner: Runner,
}

/// A job as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct JobPayload {
    pub id: String,
    #[cfg_attr(test, specta(type = crate::bindings::unions::JobKind))]
    pub kind: &'static str,
    /// The source the job works on; `null` for a pass with no target (`maintain`).
    pub target_id: Option<String>,
    #[cfg_attr(test, specta(type = crate::bindings::unions::JobState))]
    pub state: &'static str,
    pub attempts: u32,
    pub max_attempts: u32,
    /// Error code for the interface to translate.
    pub error_code: Option<String>,
    /// Progress of a running job, from 0 to 1, when known.
    pub progress: Option<f32>,
}

impl JobPayload {
    pub fn new(job: &Job, progress: Option<f32>) -> Self {
        Self {
            id: job.id.to_string(),
            kind: job.kind.as_str(),
            target_id: job.target_id.map(|id| id.to_string()),
            state: job.state.as_str(),
            attempts: job.attempts,
            max_attempts: job.max_attempts,
            error_code: job.error_code.clone(),
            progress,
        }
    }
}

/// Name of the event sent to every window when the knowledge changes.
pub const KNOWLEDGE_EVENT: &str = "knowledge";

/// The payload of [`KNOWLEDGE_EVENT`]: the revision, which only grows while the app
/// runs, and the read models that changed.
#[derive(Clone, Serialize)]
#[cfg_attr(test, derive(specta::Type))]
pub(crate) struct KnowledgeEvent {
    revision: u64,
    kinds: Vec<KnowledgeKind>,
}

/// The only producer of [`KNOWLEDGE_EVENT`], for commands, jobs, the purge and starting
/// over alike: the core reports every commit that changed the knowledge.
pub fn observe_knowledge<R: Runtime>(
    library: &mut Library,
    app: AppHandle<R>,
) -> trama_core::storage::Result<()> {
    let forward = knowledge_forwarder(move |revision, kinds| {
        if app
            .emit(KNOWLEDGE_EVENT, KnowledgeEvent { revision, kinds })
            .is_err()
        {
            trama_core::diagnostic!("WARN", "cannot send a knowledge event to the frontend");
        }
    })?;
    library.observe_knowledge(forward)
}

/// The core calls its observer inside the commit, with the library locked, and `emit`
/// may wait for the main thread, which may be waiting for the library. So the observer
/// only queues what changed, and one thread of its own sends it, in order. The thread
/// ends when the library, and with it the queue, is dropped.
fn knowledge_forwarder(
    emit: impl Fn(u64, Vec<KnowledgeKind>) + Send + 'static,
) -> std::io::Result<impl FnMut(u64, Vec<KnowledgeKind>) + Send + 'static> {
    let (queue, changes) = std::sync::mpsc::channel::<(u64, Vec<KnowledgeKind>)>();
    std::thread::Builder::new()
        .name("trama-knowledge".into())
        .spawn(move || {
            for (revision, kinds) in changes {
                emit(revision, kinds);
            }
        })?;
    // An unbounded queue: sending never blocks nor locks, and fails only once the
    // thread is gone.
    Ok(move |revision, kinds| {
        let _ = queue.send((revision, kinds));
    })
}

struct DesktopEvents<R: Runtime>(AppHandle<R>);

impl<R: Runtime> trama_core::jobs::EventSink for DesktopEvents<R> {
    fn send(&self, event: JobEvent) {
        let app = &self.0;
        if app
            .emit(JOB_EVENT, JobPayload::new(&event.job, event.progress))
            .is_err()
        {
            trama_core::diagnostic!("WARN", "cannot send a job event to the frontend");
        }
        crate::recording::on_job(app, &event.job);
        crate::activity::on_job(app, &event.job, event.progress);
        crate::doubts::on_job(app, &event.job);
    }

    fn idle_day(&self, library: &SharedLibrary) -> bool {
        crate::trash::run_purge(&self.0, library)
    }

    fn idle_sweep(&self, library: &SharedLibrary) {
        crate::backup::run_daily(&self.0, library);
    }
}

/// Forwards job events to every window.
pub fn event_sink<R: Runtime>(app: AppHandle<R>) -> Arc<dyn trama_core::jobs::EventSink> {
    Arc::new(DesktopEvents(app))
}

/// Tells the frontend to read [`active_jobs`] again: a source went to the trash or came
/// back, and the jobs that wait for it with it are shown or hidden (#171). No job event
/// says so, since the jobs themselves did not change.
pub fn jobs_changed<R: Runtime>(app: &AppHandle<R>) {
    if app.emit(JOBS_CHANGED_EVENT, ()).is_err() {
        trama_core::diagnostic!("WARN", "cannot send a jobs-changed event to the frontend");
    }
}

/// Queued and running jobs, to show progress after the window opens, then the failures
/// still worth trying again, also those of earlier runs of the app (#380,
/// `Library::recent_failed_jobs`): the pages and the pill offer the same message and *Try
/// again* after a restart as before it. Jobs that wait for their source in the trash, and
/// failures on a source in the trash, are left out.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn active_jobs(app: AppHandle) -> CommandResult<Vec<JobPayload>> {
    with_library(app, |library| Ok(jobs_to_show(library)?)).await
}

/// What [`active_jobs`] answers.
fn jobs_to_show(library: &Library) -> trama_core::storage::Result<Vec<JobPayload>> {
    let active = library.active_jobs_outside_the_trash()?;
    let failed = library.recent_failed_jobs()?;
    Ok(active
        .iter()
        .chain(&failed)
        .map(|job| JobPayload::new(job, None))
        .collect())
}

/// Queues a failed or cancelled job again. A transcription whose audio was deleted is
/// refused with `audio_missing`.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn retry_job(app: AppHandle, id: String) -> CommandResult<JobPayload> {
    let id = parse_id(&id)?;
    with_core(app, move |_, core| {
        let job = core.runner.retry(id)?;
        Ok(JobPayload::new(&job, None))
    })
    .await
}

/// What a job works on, as the activity list names it (#200): a source, with the
/// fields its lists use to name it, or the page of a project or a person, with its name.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct JobTargetPayload {
    /// The job's `targetId`.
    pub id: String,
    pub source: Option<crate::notes::SourcePayload>,
    pub page: Option<PageTargetPayload>,
}

/// The subject of a page a job writes.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct PageTargetPayload {
    /// `project` or `person`.
    #[cfg_attr(test, specta(type = crate::bindings::unions::PageSubject))]
    pub subject: &'static str,
    pub subject_id: String,
    /// The project's or the person's name; empty for the user without one.
    pub name: String,
}

/// What each of `ids` is: a source or a page. Ids that are neither (gone meanwhile, or a
/// source in the trash) are left out; any other error is returned, so that the list says
/// its read failed instead of showing rows that name nothing (#200).
pub fn job_targets_in(
    library: &Library,
    ids: &[Id],
) -> trama_core::storage::Result<Vec<JobTargetPayload>> {
    // `found`: `None` when it is gone; only that may be left out.
    let mut targets = Vec::with_capacity(ids.len());
    for &id in ids {
        if let Some(item) = library.source_items(&[id])?.first() {
            targets.push(JobTargetPayload {
                id: id.to_string(),
                source: Some(crate::notes::source_payload(item)),
                page: None,
            });
            continue;
        }
        let Some(page) = found(library.page(id))? else {
            continue;
        };
        let name = match page.subject_kind {
            PageSubject::Project => found(library.project(page.subject_id))?.map(|p| p.name),
            PageSubject::Person => found(library.person(page.subject_id))?.map(|p| p.name),
        };
        let Some(name) = name else {
            continue;
        };
        targets.push(JobTargetPayload {
            id: id.to_string(),
            source: None,
            page: Some(PageTargetPayload {
                subject: page.subject_kind.as_str(),
                subject_id: page.subject_id.to_string(),
                name,
            }),
        });
    }
    Ok(targets)
}

/// What the jobs of `ids` (their `targetId`) work on, for the activity list (#200).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn job_targets(app: AppHandle, ids: Vec<String>) -> CommandResult<Vec<JobTargetPayload>> {
    let ids = ids
        .iter()
        .map(|id| parse_id(id))
        .collect::<CommandResult<Vec<_>>>()?;
    with_library(app, move |library| Ok(job_targets_in(library, &ids)?)).await
}

/// Cancels a queued or running job. Its last event says it was cancelled: a running one
/// stops at its next check and stores nothing (#200).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn cancel_job(app: AppHandle, id: String) -> CommandResult<JobPayload> {
    let id = parse_id(&id)?;
    with_core(app, move |_, core| {
        let job = core.runner.cancel(id)?;
        Ok(JobPayload::new(&job, None))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::channel;
    use std::time::Duration;
    use trama_core::storage::{JobKind, JobState};

    /// The forwarding thread sends every event, in order, and loses none when starting
    /// over replaces the library's database.
    #[test]
    fn knowledge_events_go_out_in_order_across_a_start_over() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Library");
        let trash_dir = dir.path().join("Trash");
        std::fs::create_dir_all(&trash_dir).unwrap();
        let mut library = Library::open(&root).unwrap();
        let (sent, received) = channel();
        let forward = knowledge_forwarder(move |revision, kinds| {
            sent.send((revision, kinds)).unwrap();
        })
        .unwrap();
        library.observe_knowledge(forward).unwrap();

        for n in 0..20 {
            library.create_note(&format!("Note {n}"), "Text").unwrap();
        }
        // A "Trash" in the test's own temporary folder: nothing reaches the real one.
        let trash = move |path: &Path| -> std::io::Result<Option<PathBuf>> {
            let to = trash_dir.join("Library");
            std::fs::rename(path, &to)?;
            Ok(Some(to))
        };
        library.delete_library(&trash).unwrap();
        library.create_note("After", "A new start").unwrap();
        drop(library);

        let seen: Vec<(u64, Vec<KnowledgeKind>)> =
            std::iter::from_fn(|| received.recv_timeout(Duration::from_secs(5)).ok()).collect();
        let revisions: Vec<u64> = seen.iter().map(|(revision, _)| *revision).collect();
        assert_eq!(revisions, (1..=22).collect::<Vec<u64>>());
        assert_eq!(seen[20].1, KnowledgeKind::ALL.to_vec());
        assert!(seen[21].1.contains(&KnowledgeKind::Sources));
    }

    #[test]
    fn payload_uses_the_frontend_names() {
        let job = Job {
            id: Id::now_v7(),
            kind: JobKind::Transcribe,
            target_id: Some(Id::now_v7()),
            state: JobState::Running,
            attempts: 1,
            max_attempts: 5,
            run_after: 0,
            error_code: None,
            error_detail: Some("not sent".into()),
            created_at: 0,
            updated_at: 0,
            finished_at: None,
        };
        let json = serde_json::to_value(JobPayload::new(&job, Some(0.62))).unwrap();
        assert_eq!(json["kind"], "transcribe");
        assert_eq!(json["state"], "running");
        assert_eq!(json["targetId"], job.target_id.unwrap().to_string());
        assert_eq!(json["maxAttempts"], 5);
        assert!((json["progress"].as_f64().unwrap() - 0.62).abs() < 1e-6);
        assert!(json.get("errorDetail").is_none());
    }

    /// #200: the activity list names a job's source, or the subject of its page; a
    /// source in the trash or an unknown id is left out.
    #[test]
    fn job_targets_name_sources_and_pages() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path().join("Library")).unwrap();
        let note = library.create_note("Kickoff", "Some words").unwrap();
        let trashed = library.create_note("Old", "Gone").unwrap();
        library.trash(trashed.id).unwrap();
        let person = library
            .apply_change(trama_core::storage::NewChange::create(
                trama_core::storage::Actor::User,
                trama_core::storage::TargetKind::Person,
                serde_json::json!({"name": "Giulia Rossi"})
                    .as_object()
                    .unwrap()
                    .clone(),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        let page = library
            .mark_page_stale(PageSubject::Person, person)
            .unwrap();

        let targets =
            job_targets_in(&library, &[note.id, trashed.id, page.id, Id::now_v7()]).unwrap();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].id, note.id.to_string());
        assert_eq!(targets[0].source.as_ref().unwrap().title, "Kickoff");
        assert_eq!(targets[0].page, None);
        let json = serde_json::to_value(&targets[1]).unwrap();
        assert_eq!(json["page"]["subject"], "person");
        assert_eq!(json["page"]["subjectId"], person.to_string());
        assert_eq!(json["page"]["name"], "Giulia Rossi");
        assert!(json["source"].is_null());
    }

    /// #380: after a restart the interface reads the failures still worth trying again with
    /// the active jobs, so a page and the pill say why and offer *Try again* as before.
    #[test]
    fn the_jobs_shown_after_a_restart_keep_the_failures_still_open() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Library");
        let (failed, superseded, waiting) = {
            let mut library = Library::open(&root).unwrap();
            let fail = |library: &mut Library, kind: JobKind, target: Id, code: &str| {
                let job = library.enqueue_job(kind, target).unwrap();
                library.claim_job(&[kind]).unwrap().unwrap();
                library.fail_job(job.id, code, "detail", false).unwrap()
            };
            let note = library.create_note("Kickoff", "Some words").unwrap().id;
            let failed = fail(&mut library, JobKind::Curate, note, "auth_failed");
            // A failed summary tried again since, and done: nothing to show.
            let other = library.create_note("Later", "More words").unwrap().id;
            let superseded = fail(&mut library, JobKind::Summarize, other, "network");
            let again = library.enqueue_job(JobKind::Summarize, other).unwrap();
            library.claim_job(&[JobKind::Summarize]).unwrap().unwrap();
            library.finish_job(again.id).unwrap();
            // A failure on a source in the trash is not shown either.
            let trashed = library.create_note("Old", "Gone").unwrap().id;
            fail(&mut library, JobKind::Curate, trashed, "auth_failed");
            library.trash(trashed).unwrap();
            let waiting = library.enqueue_job(JobKind::Curate, other).unwrap();
            (failed, superseded, waiting)
        };

        let library = Library::open(&root).unwrap();
        let shown = jobs_to_show(&library).unwrap();
        let ids: Vec<&str> = shown.iter().map(|job| job.id.as_str()).collect();
        assert_eq!(
            ids,
            [waiting.id.to_string(), failed.id.to_string()],
            "{shown:#?}"
        );
        assert!(!ids.contains(&superseded.id.to_string().as_str()));
        assert_eq!(shown[1].state, "failed");
        assert_eq!(shown[1].error_code.as_deref(), Some("auth_failed"));
    }

    #[test]
    fn retry_refusal_for_deleted_audio_keeps_the_transcription_code() {
        let err = trama_core::storage::StorageError::MeetingAudioDeleted;
        assert_eq!(
            crate::command::CommandError::from(err).code(),
            "audio_missing"
        );
    }
}
