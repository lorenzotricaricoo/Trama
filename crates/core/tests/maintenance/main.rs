//! The curator's maintenance pass (the `maintain` job) end to end: the runner, the
//! deterministic candidates, the model check against a fake provider on localhost, and
//! the doubts it asks. Synthetic people, projects and meetings only; no real provider
//! is called.

mod asked;
#[path = "../common/mod.rs"]
mod common;
mod failures;
mod pass;

use std::sync::{Arc, Mutex};

use common::events::Events;
use common::events::observe_knowledge;
use common::http::{MockServer, Recorded, Reply};
use common::knowledge::fields;
use common::llm::{MODEL, chat_reply, config, context_window, mock_provider};
use common::{DAY, ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::Maintain;
use trama_core::curator::maintain::{self, MAINTAIN_AFTER_CURATIONS};
use trama_core::jobs::{Runner, SharedLibrary, lock};
use trama_core::providers::{self, MemorySecrets};
use trama_core::storage::*;

const KEY: &str = "sk-test-maintenance-0123";

impl Events {
    /// Waits until the maintenance pass `id` finishes, or is paused by the budget, and
    /// returns it. Other jobs are skipped.
    #[track_caller]
    fn pass_settles(&self, id: Id) -> Job {
        // A pass resumed after a pause is queued with the pause's code until it runs.
        let mut ran = false;
        let seen = self.wait_until("the pass did not finish", |event| {
            ran |= event.job.id == id && event.job.state == JobState::Running;
            let paused = ran
                && event.job.state == JobState::Queued
                && event.job.error_code.as_deref() == Some(JOB_ERROR_BUDGET_EXCEEDED);
            event.job.id == id
                && event.progress.is_none()
                && (paused || matches!(event.job.state, JobState::Done | JobState::Failed))
        });
        seen.last().unwrap().job.clone()
    }
}

/// A library whose `extraction` task uses the mock server, or has no model.
struct Setup {
    _dir: TempDir,
    clock: ManualClock,
    library: SharedLibrary,
    secrets: Arc<MemorySecrets>,
}

impl Setup {
    fn new(server: &MockServer, with_model: bool) -> Self {
        Self::with_context(server, with_model, 100_000)
    }

    /// A library whose model has a context window of `context` tokens.
    fn with_context(server: &MockServer, with_model: bool, context: u32) -> Self {
        let (dir, clock, mut library) = library();
        let secrets = Arc::new(MemorySecrets::new());
        if with_model {
            let provider = mock_provider(
                &mut library,
                &secrets,
                server,
                KEY,
                &[MODEL],
                context_window(context),
            );
            library
                .set_task_model(ModelTask::Extraction, provider.id, MODEL)
                .unwrap();
        }
        Self {
            _dir: dir,
            clock,
            library: Arc::new(Mutex::new(library)),
            secrets,
        }
    }

    fn lib(&self) -> std::sync::MutexGuard<'_, Library> {
        lock(&self.library)
    }

    /// Runs one maintenance pass and returns the job.
    fn pass(&self) -> Job {
        self.pass_with(Maintain::new(self.secrets.clone(), config()))
    }

    fn pass_with(&self, handler: Maintain) -> Job {
        // Queued before the runner starts, so it is the only pass: the sweep finds it
        // already there and queues none of its own. Queuing it after the start would
        // leave it to the thread that goes first, the worker or this one: a pass the
        // worker finishes before this call is followed by a second one (#311).
        let queued = self.lib().enqueue_pass(JobKind::Maintain).unwrap();
        self.settle(handler, queued.id)
    }

    /// Starts a runner and waits for the `paused` pass itself, which the runner picks up
    /// as it starts: the budget settings made it due again. Nothing is queued here.
    fn resume(&self, paused: &Job) -> Job {
        self.settle(Maintain::new(self.secrets.clone(), config()), paused.id)
    }

    /// Starts a runner with `handler` and waits for the pass `id` to finish or pause.
    fn settle(&self, handler: Maintain, id: Id) -> Job {
        let (sink, events) = Events::sink();
        let runner = Runner::start(Arc::clone(&self.library), vec![Arc::new(handler)], sink);
        let job = events.pass_settles(id);
        runner.stop();
        job
    }
}

fn created(library: &mut Library, change: NewChange) -> Id {
    library
        .apply_change(change)
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

fn project(library: &mut Library, name: &str, aliases: &[&str]) -> Id {
    created(
        library,
        NewChange::create(
            Actor::User,
            TargetKind::Project,
            fields(json!({"name": name, "aliases": aliases})),
        ),
    )
}

/// A transcribed meeting with one line, assigned to `project`, and curated.
fn meeting(library: &mut Library, at: Timestamp, line: &str, project: Option<Id>) -> Version {
    let id = library.create_meeting("it", at).unwrap().id;
    let version = library
        .complete_transcription(
            id,
            "fake-engine",
            &[NewSegment {
                role: Role::Others,
                start_ms: 0,
                end_ms: 8_000,
                text: line.into(),
            }],
        )
        .unwrap();
    if let Some(project) = project {
        library
            .apply_change(NewChange::assign(Actor::Curator, id, project, Some(0.95)))
            .unwrap();
    }
    let curation = library
        .start_curation(version.id, None, MODEL, "curator-v2")
        .unwrap();
    library
        .finish_curation(curation.id, CurationState::Done)
        .unwrap();
    version
}

fn quote(version: &Version, role: EvidenceRole, text: &str) -> Vec<NewEvidence> {
    vec![NewEvidence {
        role,
        version_id: version.id,
        segment_id: None,
        recording_note_id: None,
        char_start: None,
        char_end: None,
        quote: text.into(),
    }]
}

/// A person the curator created from a quote of `version`.
fn person(library: &mut Library, name: &str, role: &str, version: &Version, said: &str) -> Id {
    created(
        library,
        NewChange::create(
            Actor::Curator,
            TargetKind::Person,
            fields(json!({"name": name, "role": role})),
        )
        .with_evidence(quote(version, EvidenceRole::Mentioned, said)),
    )
}

/// An item the curator found in `version`.
fn item(
    library: &mut Library,
    kind: ItemKind,
    text: &str,
    project: Id,
    version: &Version,
    said: &str,
) -> Id {
    created(
        library,
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": kind.as_str(), "text": text, "project_id": project.to_string()})),
        )
        .with_evidence(quote(version, EvidenceRole::Opened, said)),
    )
}

/// A chat completion with `content` as JSON. Not the shared `llm::chat`: this file's
/// replies report their own token counts (300 in, 60 out).
fn chat(content: &Value) -> Reply {
    chat_reply("m", &content.to_string(), "stop", 300, 60)
}

/// The candidates of a maintenance request.
fn candidates(request: &Recorded) -> Vec<Value> {
    let user = request.json()["messages"][1]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    let list = user.strip_prefix("CANDIDATES\n").unwrap();
    serde_json::from_str::<Value>(list)
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

/// The fake model: the Espositos are one person, the Orsa projects one project, and the
/// launch dates conflict; nothing else matches.
fn judge(request: &Recorded) -> Reply {
    assert_eq!(
        request.json()["response_format"]["json_schema"]["name"],
        "curator_maintenance"
    );
    let verdicts: Vec<Value> = candidates(request)
        .iter()
        .map(|c| {
            let text = c.to_string();
            let matches = match c["check"].as_str().unwrap() {
                "same_person" => text.contains("Esposito"),
                "same_project" => text.contains("Orsa"),
                _ => text.contains("lancio"),
            };
            json!({"id": c["id"], "match": matches, "confidence": 0.88,
                   "reason": "Stesso nome e stesso progetto."})
        })
        .collect();
    chat(&json!({"verdicts": verdicts}))
}

/// The fake model says no to everything.
fn deny(request: &Recorded) -> Reply {
    let verdicts: Vec<Value> = candidates(request)
        .iter()
        .map(|c| {
            json!({"id": c["id"], "match": false, "confidence": 0.8,
                        "reason": "Sono due persone diverse."})
        })
        .collect();
    chat(&json!({"verdicts": verdicts}))
}

const ROBERTO: &str = "Roberto Esposito porta le misure dello stand.";
const BOB: &str = "Bob Esposito ha confermato le misure.";

/// Roberto Esposito and Bob Esposito, created by two runs on two meetings of Orsa.
fn two_espositos(library: &mut Library) -> (Id, Id) {
    let orsa = project(library, "Orsa", &[]);
    let first = meeting(library, ManualClock::START, ROBERTO, Some(orsa));
    let roberto = person(library, "Roberto Esposito", "", &first, "Roberto Esposito");
    let second = meeting(library, ManualClock::START + DAY, BOB, Some(orsa));
    let bob = person(library, "Bob Esposito", "", &second, "Bob Esposito");
    (roberto, bob)
}
