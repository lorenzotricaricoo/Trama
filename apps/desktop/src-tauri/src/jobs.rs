//! Bridge between the core's background jobs and the frontend: Tauri commands that wrap
//! the core API, and the `job` event that carries every state change and progress step.

use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use trama_core::jobs::{JobEvent, Runner, SharedLibrary, lock};
use trama_core::storage::{Id, Job, KnowledgeKind, Library, PageSubject, StorageError};

/// A refused job as the frontend reads it: the code of the missing audio, which the
/// meeting page translates, or the error's text as before.
pub(crate) fn job_storage_error(err: trama_core::storage::StorageError) -> String {
    match err {
        trama_core::storage::StorageError::MeetingAudioDeleted => {
            trama_core::transcription::error_code::AUDIO_MISSING.to_owned()
        }
        other => other.to_string(),
    }
}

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

/// Code of a command that needs the library when none could be opened at start.
pub const NO_LIBRARY: &str = "storage";

/// The library and the runner; `storage` if no library could be opened at start, so a
/// command fails with a code instead of a panic.
pub fn core_state<R: Runtime>(app: &AppHandle<R>) -> Result<State<'_, Core>, String> {
    app.try_state::<Core>().ok_or_else(|| NO_LIBRARY.to_owned())
}

/// A job as the frontend sees it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobPayload {
    pub id: String,
    pub kind: &'static str,
    /// The source the job works on; `null` for a pass with no target (`maintain`).
    pub target_id: Option<String>,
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
struct KnowledgeEvent {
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
}

/// Forwards job events to every window.
pub fn event_sink<R: Runtime>(app: AppHandle<R>) -> Arc<dyn trama_core::jobs::EventSink> {
    Arc::new(DesktopEvents(app))
}

fn parse_id(id: &str) -> Result<Id, String> {
    Id::parse_str(id).map_err(|_| format!("invalid job id {id:?}"))
}

/// Tells the frontend to read [`active_jobs`] again: a source went to the trash or came
/// back, and the jobs that wait for it with it are shown or hidden (#171). No job event
/// says so, since the jobs themselves did not change.
pub fn jobs_changed<R: Runtime>(app: &AppHandle<R>) {
    if app.emit(JOBS_CHANGED_EVENT, ()).is_err() {
        trama_core::diagnostic!("WARN", "cannot send a jobs-changed event to the frontend");
    }
}

/// Queued and running jobs, to show progress after the window opens. Jobs that wait
/// for their source in the trash are left out.
#[tauri::command]
pub fn active_jobs(core: State<'_, Core>) -> Result<Vec<JobPayload>, String> {
    let jobs = lock(&core.library)
        .active_jobs_outside_the_trash()
        .map_err(|err| err.to_string())?;
    Ok(jobs.iter().map(|job| JobPayload::new(job, None)).collect())
}

/// Queues a failed or cancelled job again. A transcription whose audio was deleted is
/// refused with `audio_missing`.
#[tauri::command]
pub fn retry_job(core: State<'_, Core>, id: String) -> Result<JobPayload, String> {
    let job = core
        .runner
        .retry(parse_id(&id)?)
        .map_err(job_storage_error)?;
    Ok(JobPayload::new(&job, None))
}

/// What a job works on, as the activity list names it (#200): a source, with the
/// fields its lists use to name it, or the page of a project or a person, with its name.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JobTargetPayload {
    /// The job's `targetId`.
    pub id: String,
    pub source: Option<crate::notes::SourcePayload>,
    pub page: Option<PageTargetPayload>,
}

/// The subject of a page a job writes.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PageTargetPayload {
    /// `project` or `person`.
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
    /// `None` when it is gone: only that may be left out.
    fn found<T>(read: trama_core::storage::Result<T>) -> trama_core::storage::Result<Option<T>> {
        match read {
            Ok(value) => Ok(Some(value)),
            Err(StorageError::NotFound { .. }) => Ok(None),
            Err(err) => Err(err),
        }
    }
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
pub fn job_targets(
    core: State<'_, Core>,
    ids: Vec<String>,
) -> Result<Vec<JobTargetPayload>, String> {
    let ids = ids
        .iter()
        .map(|id| parse_id(id))
        .collect::<Result<Vec<_>, _>>()?;
    job_targets_in(&lock(&core.library), &ids).map_err(|err| err.to_string())
}

/// Cancels a queued or running job. Its last event says it was cancelled: a running one
/// stops at its next check and stores nothing (#200).
#[tauri::command]
pub fn cancel_job(core: State<'_, Core>, id: String) -> Result<JobPayload, String> {
    let job = core
        .runner
        .cancel(parse_id(&id)?)
        .map_err(|err| err.to_string())?;
    Ok(JobPayload::new(&job, None))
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

    #[test]
    fn retry_refusal_for_deleted_audio_keeps_the_transcription_code() {
        let err = trama_core::storage::StorageError::MeetingAudioDeleted;
        assert_eq!(job_storage_error(err), "audio_missing");
    }
}
