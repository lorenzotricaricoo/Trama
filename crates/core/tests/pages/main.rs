//! The `write_page` job end to end: changes mark pages stale and queue their writing,
//! the runner writes cited versions with a fake provider on localhost, and the page
//! cases of the evaluation run through the writer. Synthetic data only; no real provider
//! is called.

mod cases;
mod citations;
#[path = "../common/mod.rs"]
mod common;
mod confidence;
mod failures;
mod planning;
mod writing;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::events::{Events, PATIENCE};
use common::http::{MockServer, Recorded, Reply};
use common::knowledge::fields;
use common::llm::{chat_reply, config, context_window, mock_provider};
use common::{MINUTE, ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::pages::{self, PAGE_PROMPT_VERSION, WritePage, parse_body};
use trama_core::jobs::{JobHandler, Runner, SharedLibrary, lock};
use trama_core::providers::{self, MemorySecrets};
use trama_core::storage::*;

const KEY: &str = "sk-test-pages-0123";
const WRITER: &str = "strong-model";

impl Events {
    /// Waits until a `write_page` job is over (done, failed or back in the queue).
    #[track_caller]
    fn page_written(&self) -> Job {
        let seen = self.wait_until("write_page did not finish", |event| {
            event.job.kind == JobKind::WritePage
                && event.progress.is_none()
                && match event.job.state {
                    JobState::Done | JobState::Failed => true,
                    JobState::Queued => event.job.error_code.is_some(),
                    _ => false,
                }
        });
        seen.last().unwrap().job.clone()
    }
}

struct Setup {
    _dir: TempDir,
    clock: ManualClock,
    library: SharedLibrary,
    provider: Id,
    secrets: Arc<MemorySecrets>,
}

impl Setup {
    /// A library with a provider on `server`; the page writer is chosen when `writer`.
    fn new(server: &MockServer, writer: bool) -> Self {
        let (dir, clock, mut library) = library();
        let secrets = Arc::new(MemorySecrets::new());
        let provider = mock_provider(
            &mut library,
            &secrets,
            server,
            KEY,
            &[WRITER],
            context_window(100_000),
        );
        if writer {
            library
                .set_task_model(ModelTask::PageWriting, provider.id, WRITER)
                .unwrap();
        }
        Self {
            _dir: dir,
            clock,
            library: Arc::new(Mutex::new(library)),
            provider: provider.id,
            secrets,
        }
    }

    fn start(&self) -> (Runner, Events) {
        let (sink, events) = Events::sink();
        let handler: Arc<dyn JobHandler> = Arc::new(WritePage::new(
            self.secrets.clone(),
            config(),
            Arc::new(|| "it".to_owned()),
        ));
        let runner = Runner::start(Arc::clone(&self.library), vec![handler], sink);
        (runner, events)
    }

    fn lib(&self) -> std::sync::MutexGuard<'_, Library> {
        lock(&self.library)
    }
}

fn create(library: &mut Library, kind: TargetKind, values: Value) -> Id {
    create_with(library, kind, values, Vec::new())
}

fn create_with(
    library: &mut Library,
    kind: TargetKind,
    values: Value,
    evidence: Vec<NewEvidence>,
) -> Id {
    library
        .apply_change(
            NewChange::create(Actor::Curator, kind, fields(values)).with_evidence(evidence),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

/// A transcribed meeting; returns its version and the id of each segment.
fn meeting(library: &mut Library, lines: &[&str]) -> (Version, Vec<i64>) {
    let at = library.now();
    let id = library.create_meeting("it", at).unwrap().id;
    let segments: Vec<NewSegment> = lines
        .iter()
        .enumerate()
        .map(|(i, text)| NewSegment {
            role: Role::Others,
            start_ms: i as i64 * 60_000,
            end_ms: i as i64 * 60_000 + 50_000,
            text: (*text).into(),
        })
        .collect();
    let version = library
        .add_transcription(id, "fake-engine", &segments)
        .unwrap();
    let ids = library
        .segments(version.id)
        .unwrap()
        .iter()
        .map(|s| s.id)
        .collect();
    (version, ids)
}

fn quote(version: &Version, segment: i64, text: &str) -> NewEvidence {
    NewEvidence {
        role: EvidenceRole::Opened,
        version_id: version.id,
        segment_id: Some(segment),
        recording_note_id: None,
        char_start: None,
        char_end: None,
        quote: text.into(),
    }
}

/// A project with a requirement, a decision and an open action owned by Giulia.
struct Atlas {
    project: Id,
    giulia: Id,
    action: Id,
}

fn atlas(library: &mut Library) -> Atlas {
    let (version, segments) = meeting(
        library,
        &[
            "Il portale si usa solo con l'SSO aziendale",
            "Usiamo OAuth, con SAML come riserva",
            "Giulia manda le chiavi di test entro venerdì",
        ],
    );
    let project = create(
        library,
        TargetKind::Project,
        json!({"name": "Atlas", "description": "Portale clienti"}),
    );
    let giulia = create(
        library,
        TargetKind::Person,
        json!({"name": "Giulia Rossi", "role": "Sviluppatrice"}),
    );
    let p = project.to_string();
    create_with(
        library,
        TargetKind::Item,
        json!({"kind": "requirement", "text": "Accesso solo con l'SSO aziendale", "project_id": p}),
        vec![quote(&version, segments[0], "solo con l'SSO aziendale")],
    );
    create_with(
        library,
        TargetKind::Item,
        json!({"kind": "decision", "text": "OAuth per l'SSO, SAML come riserva", "project_id": p}),
        vec![quote(
            &version,
            segments[1],
            "Usiamo OAuth, con SAML come riserva",
        )],
    );
    let action = create_with(
        library,
        TargetKind::Item,
        json!({"kind": "action", "text": "Mandare le chiavi di test", "project_id": p,
               "owner_id": giulia.to_string(), "due_on": "2026-12-04"}),
        vec![quote(
            &version,
            segments[2],
            "manda le chiavi di test entro venerdì",
        )],
    );
    Atlas {
        project,
        giulia,
        action,
    }
}

/// A chat completion with `content` as JSON. Not the shared `llm::chat`: the page
/// writer's replies name `WRITER` and report their own token counts (900 in, 120 out).
fn chat(content: &Value) -> Reply {
    chat_reply(WRITER, &content.to_string(), "stop", 900, 120)
}

/// The page input a request carries.
fn request_input(request: &Recorded) -> Value {
    let user = request.json()["messages"][1]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    serde_json::from_str(&user).unwrap()
}

fn keys(request: &Recorded) -> Vec<String> {
    request_input(request)["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["key"].as_str().unwrap().to_owned())
        .collect()
}

/// A reply that cites the first fact of each section, plus a sentence without a
/// citation and one with an id that was never given: both must be dropped.
fn good_reply(request: &Recorded) -> Value {
    let input = request_input(request);
    let sections: Vec<Value> = input["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|section| {
            let fact = &section["facts"][0];
            let mut citations = vec![fact["id"].clone()];
            if let Some(quote) = fact["quotes"].get(0) {
                citations.push(quote["id"].clone());
            }
            json!({"key": section["key"], "sentences": [
                {"text": format!("Secondo le fonti: {}.", fact["text"].as_str().unwrap()),
                 "citations": citations},
                {"text": "Il progetto procede molto bene secondo tutti.", "citations": []},
                {"text": "Il cliente ha già approvato il budget annuale.", "citations": ["f999"]}
            ]})
        })
        .collect();
    json!({"sections": sections})
}

/// A person the sources only mention: no item of theirs, a quote in a meeting. Their
/// `role` and `work` are written from the same mentions; there is no `actions`.
fn mentioned_only(library: &mut Library) -> Id {
    let (version, segments) = meeting(library, &["Marco del legale rivede il contratto"]);
    create_with(
        library,
        TargetKind::Person,
        json!({"name": "Marco Bianchi"}),
        vec![NewEvidence {
            role: EvidenceRole::Mentioned,
            ..quote(
                &version,
                segments[0],
                "Marco del legale rivede il contratto",
            )
        }],
    )
}
