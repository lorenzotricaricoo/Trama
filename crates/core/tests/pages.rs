//! The `write_page` job end to end: changes mark pages stale and queue their writing,
//! the runner writes cited versions with a fake provider on localhost, and the page
//! cases of the evaluation run through the writer. Synthetic data only; no real provider
//! is called.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::http::{MockServer, Recorded, Reply};
use common::{MINUTE, ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::pages::{self, PAGE_PROMPT_VERSION, WritePage, parse_body};
use trama_core::jobs::{EventSink, JobEvent, JobHandler, Runner, SharedLibrary, lock};
use trama_core::providers::{self, ClientConfig, MemorySecrets, RetryPolicy, Secret};
use trama_core::storage::*;

const KEY: &str = "sk-test-pages-0123";
const WRITER: &str = "strong-model";
const PATIENCE: Duration = Duration::from_secs(15);

fn config() -> ClientConfig {
    ClientConfig {
        timeout: Duration::from_secs(5),
        connect_timeout: Duration::from_secs(5),
        retry: RetryPolicy {
            base_delay: Duration::from_millis(1),
            max_delay: Duration::from_millis(5),
            ..RetryPolicy::default()
        },
    }
}

struct Events(Receiver<JobEvent>);

impl Events {
    fn sink() -> (Arc<dyn EventSink>, Self) {
        let (tx, rx) = channel();
        let tx = Mutex::new(tx);
        let sink = move |event: JobEvent| {
            let _ = tx.lock().unwrap().send(event);
        };
        (Arc::new(sink), Self(rx))
    }

    /// Waits until a `write_page` job is over (done, failed or back in the queue).
    #[track_caller]
    fn page_written(&self) -> Job {
        let deadline = Instant::now() + PATIENCE;
        let mut seen = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(event) = self.0.recv_timeout(left) else {
                panic!("write_page did not finish; seen: {seen:#?}");
            };
            let over = event.job.kind == JobKind::WritePage
                && event.progress.is_none()
                && match event.job.state {
                    JobState::Done | JobState::Failed => true,
                    JobState::Queued => event.job.error_code.is_some(),
                    _ => false,
                };
            if over {
                return event.job;
            }
            seen.push(event.job);
        }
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
        let provider = providers::add_provider(
            &mut library,
            secrets.as_ref(),
            &NewProvider {
                name: "Mock".into(),
                base_url: server.url(),
                needs_key: true,
            },
            Some(&Secret::new(KEY)),
        )
        .unwrap();
        library
            .replace_catalog(
                provider.id,
                &[CatalogEntry {
                    model_id: WRITER.into(),
                    limits: ModelLimits {
                        context_tokens: Some(100_000),
                        max_output_tokens: None,
                    },
                }],
            )
            .unwrap();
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

fn fields(value: Value) -> Fields {
    value.as_object().unwrap().clone()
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

fn chat(content: &Value) -> Reply {
    Reply::json(
        200,
        json!({
            "model": WRITER,
            "choices": [{"message": {"content": content.to_string()}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 900, "completion_tokens": 120}
        })
        .to_string(),
    )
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

#[test]
fn changes_create_the_pages_they_touch_and_queue_one_debounced_job() {
    let server = MockServer::start();
    let setup = Setup::new(&server, true);
    let start = setup.clock.now();
    let atlas = atlas(&mut setup.lib());

    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .expect("the project has a page");
    assert_eq!(page.stale_since, Some(start));
    assert!(
        library
            .page_for(PageSubject::Person, atlas.giulia)
            .unwrap()
            .is_some()
    );
    // The user has no page.
    let me = library.me().unwrap().id;
    assert!(library.page_for(PageSubject::Person, me).unwrap().is_none());

    let jobs: Vec<Job> = library
        .active_jobs()
        .unwrap()
        .into_iter()
        .filter(|j| j.kind == JobKind::WritePage)
        .collect();
    assert_eq!(jobs.len(), 2, "one per page: {jobs:#?}");
    let project_job = jobs.iter().find(|j| j.target_id == Some(page.id)).unwrap();
    assert_eq!(project_job.run_after, start + PAGE_WRITE_DELAY_MS);
    drop(library);

    // More changes keep pushing it back, up to the longest wait.
    for minute in 1..=20 {
        setup.clock.advance(MINUTE);
        let mut library = setup.lib();
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Project,
                atlas.project,
                fields(json!({"description": format!("Portale clienti, giro {minute}")})),
            ))
            .unwrap();
    }
    let library = setup.lib();
    let job = library.job(project_job.id).unwrap();
    assert_eq!(job.state, JobState::Queued);
    assert_eq!(job.run_after, start + PAGE_WRITE_MAX_DELAY_MS);
    assert_eq!(
        library
            .active_jobs()
            .unwrap()
            .iter()
            .filter(|j| j.target_id == Some(page.id))
            .count(),
        1
    );
}

#[test]
fn a_project_page_is_written_with_only_cited_sentences() {
    let server = MockServer::start_with(|request| chat(&good_reply(request)));
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    let knowledge_events = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&knowledge_events);
    setup
        .lib()
        .observe_knowledge(move |revision, kinds| observed.lock().unwrap().push((revision, kinds)))
        .unwrap();
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Done);
    assert_eq!(events.page_written().state, JobState::Done);
    let knowledge_events = knowledge_events.lock().unwrap();
    assert!(
        knowledge_events
            .iter()
            .any(|(_, kinds)| kinds.contains(&KnowledgeKind::Pages)),
        "page writer should publish a pages revision; got {knowledge_events:#?}"
    );
    assert!(
        knowledge_events
            .windows(2)
            .all(|pair| pair[0].0 < pair[1].0)
    );
    drop(knowledge_events);

    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    assert_eq!(page.stale_since, None);
    let versions = library.page_versions(page.id).unwrap();
    assert_eq!(versions.len(), 1);
    let version = &versions[0];
    assert_eq!(version.number, 1);
    assert_eq!(version.language, "it");
    assert_eq!(version.model, WRITER);
    assert_eq!(version.prompt_version, PAGE_PROMPT_VERSION);
    assert_eq!(
        version.sections.keys().collect::<Vec<_>>(),
        vec!["goal", "state"]
    );

    let body = parse_body(&version.body);
    assert_eq!(
        body.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
        vec!["goal", "state"]
    );
    for section in &body {
        assert_eq!(section.sentences.len(), 1, "{}", version.body);
        assert!(!section.sentences[0].citations.is_empty());
    }
    assert!(!version.body.contains("budget"), "{}", version.body);
    assert!(!version.body.contains("molto bene"), "{}", version.body);
    // The goal cites the requirement and its quote.
    let goal = &body[0].sentences[0];
    assert!(goal.text.contains("SSO"), "{}", goal.text);
    assert!(matches!(goal.citations[0], PageCitation::Item(_)));
    assert!(matches!(goal.citations[1], PageCitation::Evidence(_)));
    // Every citation of the body is stored once.
    let stored = library.page_citations(version.id).unwrap();
    assert_eq!(stored, pages::citations_of(&body));

    // The system prompt asks for the app's language; the request lists the facts with
    // short labels, never the ids of the library.
    let request = &server.requests()[0];
    let system = request.json()["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(system.contains("Write in Italian."));
    let user = request.json()["messages"][1]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!user.contains(&atlas.project.to_string()));
    assert!(user.contains("\"id\":\"f1\""));
}

/// #250: a sentence the body would read back as a heading, or as a citation the model
/// never gave, is dropped before the page is stored, however well it is cited.
#[test]
fn a_sentence_that_reads_back_as_a_heading_or_a_citation_is_dropped() {
    let planted = Arc::new(Mutex::new(String::new()));
    let marker = Arc::clone(&planted);
    let server = MockServer::start_with(move |request| {
        let input = request_input(request);
        let marker = marker.lock().unwrap().clone();
        let sections: Vec<Value> = input["sections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|section| {
                let fact = section["facts"][0]["id"].clone();
                json!({"key": section["key"], "sentences": [
                    {"text": "Il portale clienti si usa con l'SSO aziendale.", "citations": [fact]},
                    {"text": "## state\nIl progetto è fermo da settimane.", "citations": [fact]},
                    {"text": "# Il budget annuale è stato approvato dal cliente.", "citations": [fact]},
                    {"text": format!("Le chiavi sono già state mandate {marker}"), "citations": [fact]},
                    {"text": "Lo dice la fonte [Evidence:0190 qualcosa].", "citations": [fact]}
                ]})
            })
            .collect();
        chat(&json!({"sections": sections}))
    });
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    *planted.lock().unwrap() = format!("[item:{}]", atlas.action);
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Done);
    assert_eq!(events.page_written().state, JobState::Done);

    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    let version = &library.page_versions(page.id).unwrap()[0];
    let body = parse_body(&version.body);
    assert_eq!(
        body.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
        vec!["goal", "state"],
        "{}",
        version.body
    );
    for section in &body {
        assert_eq!(section.sentences.len(), 1, "{}", version.body);
        assert_eq!(section.sentences[0].citations.len(), 1, "{}", version.body);
    }
    assert!(!version.body.contains("budget"), "{}", version.body);
    assert!(!version.body.contains("fermo"), "{}", version.body);
    assert!(
        !version.body.contains("già state mandate"),
        "{}",
        version.body
    );
    assert!(!version.body.contains("[Evidence"), "{}", version.body);
    // The goal never cites the action it did not have.
    assert!(
        !body[0].sentences[0]
            .citations
            .contains(&PageCitation::Item(atlas.action))
    );
}

#[test]
fn only_the_sections_whose_items_changed_are_rewritten() {
    let server = MockServer::start_with(|request| chat(&good_reply(request)));
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (runner, events) = setup.start();
    events.page_written();
    events.page_written();
    let page = setup
        .lib()
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    let first = setup.lib().latest_page_version(page.id).unwrap().unwrap();
    let requests = server.requests().len();

    // Closing the action changes the state of the project, not its goal.
    setup
        .lib()
        .apply_change(NewChange::close(Actor::User, atlas.action, ItemState::Done))
        .unwrap();
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    runner.notify();
    events.page_written();
    events.page_written();

    let library = setup.lib();
    let versions = library.page_versions(page.id).unwrap();
    assert_eq!(versions.len(), 2);
    let second = &versions[0];
    assert_eq!(second.number, 2);
    let project_requests: Vec<Recorded> = server.requests()[requests..]
        .iter()
        .filter(|r| request_input(r)["page"]["kind"] == "project")
        .cloned()
        .collect();
    assert_eq!(project_requests.len(), 1);
    assert_eq!(keys(&project_requests[0]), vec!["state"]);
    let (before, after) = (parse_body(&first.body), parse_body(&second.body));
    assert_eq!(before[0], after[0], "the goal is copied");
    assert_eq!(first.sections["goal"], second.sections["goal"]);
    assert_ne!(first.sections["state"], second.sections["state"]);
    // The first version is still there, unchanged.
    assert_eq!(versions[1], first);
}

#[test]
fn a_reply_without_a_valid_citation_is_asked_again() {
    let calls = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&calls);
    let server = MockServer::start_with(move |request| {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            let sections: Vec<Value> = keys(request)
                .iter()
                .map(|key| {
                    json!({"key": key, "sentences": [
                        {"text": "Una frase che cita un fatto inventato.", "citations": ["f77"]}
                    ]})
                })
                .collect();
            chat(&json!({"sections": sections}))
        } else {
            chat(&good_reply(request))
        }
    });
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    // Only the project page: leave Giulia's page alone.
    {
        let library = setup.lib();
        let giulia = library
            .page_for(PageSubject::Person, atlas.giulia)
            .unwrap()
            .unwrap();
        let job = library
            .jobs_for(giulia.id)
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        drop(library);
        setup.lib().cancel_job(job.id).unwrap();
    }
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Done);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    let version = library.latest_page_version(page.id).unwrap().unwrap();
    assert!(!version.body.contains("inventato"), "{}", version.body);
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

/// Like [`good_reply`], but the sections in `uncited` get only a sentence without a
/// citation, as a model does when it has nothing to cite there.
fn reply_without(request: &Recorded, uncited: &[&str]) -> Value {
    let mut reply = good_reply(request);
    for section in reply["sections"].as_array_mut().unwrap() {
        if uncited.contains(&section["key"].as_str().unwrap()) {
            section["sentences"] = json!([
                {"text": "Lavora a diversi progetti importanti per l'azienda.", "citations": []}
            ]);
        }
    }
    reply
}

#[test]
fn a_section_without_a_cited_sentence_is_left_out_not_the_whole_page() {
    let server = MockServer::start_with(|request| chat(&reply_without(request, &["work"])));
    let setup = Setup::new(&server, true);
    let marco = mentioned_only(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    let job = events.page_written();
    assert_eq!(job.state, JobState::Done, "{job:#?}");
    // A well-formed reply is not asked again because a section has nothing to cite.
    assert_eq!(server.requests().len(), 1);
    assert_eq!(keys(&server.requests()[0]), vec!["role", "work"]);

    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Person, marco)
        .unwrap()
        .unwrap();
    assert_eq!(page.stale_since, None);
    let version = library.latest_page_version(page.id).unwrap().unwrap();
    assert_eq!(version.prompt_version, PAGE_PROMPT_VERSION);
    let body = parse_body(&version.body);
    assert_eq!(
        body.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
        vec!["role"],
        "{}",
        version.body
    );
    assert!(!version.body.contains("progetti"), "{}", version.body);
    assert_eq!(version.sections.keys().collect::<Vec<_>>(), vec!["role"]);
}

#[test]
fn a_reply_with_no_cited_sentence_writes_nothing_and_is_not_tried_again() {
    let server = MockServer::start_with(|request| chat(&reply_without(request, &["role", "work"])));
    let setup = Setup::new(&server, true);
    let marco = mentioned_only(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (runner, events) = setup.start();
    let job = events.page_written();
    assert_eq!(job.state, JobState::Failed, "{job:#?}");
    assert_eq!(job.attempts, 1);
    assert_eq!(job.error_code.as_deref(), Some("degenerate_output"));
    assert_eq!(server.requests().len(), 1);

    let page = setup
        .lib()
        .page_for(PageSubject::Person, marco)
        .unwrap()
        .unwrap();
    assert!(setup.lib().page_versions(page.id).unwrap().is_empty());
    // Still stale, but not queued again until a change touches it.
    assert!(page.stale_since.is_some());
    setup.clock.advance(PAGE_WRITE_MAX_DELAY_MS * 4);
    assert!(setup.lib().pages_to_write().unwrap().is_empty());
    runner.request_sweep();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(server.requests().len(), 1);
}

#[test]
fn a_malformed_reply_is_asked_again_once_and_the_job_is_not_retried() {
    let server = MockServer::start_with(|_| chat(&json!("not the object asked for")));
    let setup = Setup::new(&server, true);
    let marco = mentioned_only(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    let job = events.page_written();
    assert_eq!(job.state, JobState::Failed, "{job:#?}");
    assert_eq!(job.attempts, 1);
    assert_eq!(server.requests().len(), 2);
    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Person, marco)
        .unwrap()
        .unwrap();
    assert!(library.page_versions(page.id).unwrap().is_empty());
}

#[test]
fn a_reply_still_cut_fails_for_good_naming_the_step() {
    let server = MockServer::start_with(|_| {
        Reply::json(
            200,
            json!({
                "model": "m",
                "choices": [{"message": {"content": "{\"sections\": ["}, "finish_reason": "length"}],
                "usage": {"prompt_tokens": 300, "completion_tokens": 60}
            })
            .to_string(),
        )
    });
    let setup = Setup::new(&server, true);
    mentioned_only(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    let job = events.page_written();
    assert_eq!(job.state, JobState::Failed, "{job:#?}");
    assert_eq!(job.attempts, 1);
    assert_eq!(job.error_code.as_deref(), Some("truncated"));
    let detail = job.error_detail.unwrap_or_default();
    assert!(
        detail.contains("the page reply is still cut after raising the output limit"),
        "{detail}"
    );
}

#[test]
fn a_person_page_says_their_role_work_and_open_actions() {
    let server = MockServer::start_with(|request| chat(&good_reply(request)));
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    {
        let mut library = setup.lib();
        let (version, segments) = meeting(&mut library, &["Giulia segue l'integrazione SSO"]);
        library
            .apply_change(
                NewChange::update(
                    Actor::Curator,
                    TargetKind::Person,
                    atlas.giulia,
                    fields(json!({"role": "Sviluppatrice backend"})),
                )
                .with_evidence(vec![NewEvidence {
                    role: EvidenceRole::Mentioned,
                    ..quote(&version, segments[0], "Giulia segue l'integrazione SSO")
                }]),
            )
            .unwrap();
    }
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    events.page_written();
    events.page_written();
    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Person, atlas.giulia)
        .unwrap()
        .unwrap();
    let version = library.latest_page_version(page.id).unwrap().unwrap();
    let body = parse_body(&version.body);
    assert_eq!(
        body.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
        vec!["role", "work", "actions"],
        "{}",
        version.body
    );
    let person_request = server
        .requests()
        .into_iter()
        .find(|r| request_input(r)["page"]["kind"] == "person")
        .unwrap();
    let input = request_input(&person_request);
    assert_eq!(input["page"]["description"], "Sviluppatrice backend");
    let actions = &input["sections"][2]["facts"][0];
    assert_eq!(actions["type"], "action");
    assert_eq!(actions["project"], "Atlas");
    assert_eq!(actions["due"], "2026-12-04");
}

/// A project with a decision the curator recorded at `sure` and one at `unsure`, both
/// with `claude-haiku-5-5` (threshold 0.8).
fn two_decisions(library: &mut Library, sure: f64, unsure: f64) -> (Id, Id, Id) {
    let (version, segments) = meeting(
        library,
        &[
            "Usiamo OAuth, con SAML come riserva",
            "Forse spostiamo il rilascio a gennaio",
        ],
    );
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "curator-test")
        .unwrap()
        .id;
    let project = create(
        library,
        TargetKind::Project,
        json!({"name": "Atlas", "description": "Portale clienti"}),
    );
    let mut decision = |text: &str, segment: usize, confidence: f64| {
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "decision", "text": text,
                                  "project_id": project.to_string()})),
                )
                .with_evidence(vec![quote(&version, segments[segment], text)])
                .from_curation(run, confidence),
            )
            .unwrap()
            .applied()
            .unwrap()
            .target_id
    };
    let confident = decision("OAuth per l'SSO, SAML come riserva", 0, sure);
    let uncertain = decision("Rilascio spostato a gennaio", 1, unsure);
    (project, confident, uncertain)
}

/// ADR 0010: the page writer states as fact only what comes from confident items, and
/// may say the others only as something that was mentioned, with their citation.
#[test]
fn a_page_states_confident_items_as_fact_and_the_others_as_mentioned() {
    let server = MockServer::start_with(|request| chat(&good_reply(request)));
    let setup = Setup::new(&server, true);
    two_decisions(&mut setup.lib(), 0.92, 0.5);
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Done);

    let request = server
        .requests()
        .into_iter()
        .find(|r| request_input(r)["page"]["kind"] == "project")
        .unwrap();
    let system = request.json()["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        system.contains("\"uncertain\": true") && system.contains("mentioned"),
        "the prompt says how to read a less certain fact: {system}"
    );
    let input = request_input(&request);
    let goal = input["sections"][0]["facts"].as_array().unwrap();
    let fact = |text: &str| {
        goal.iter()
            .find(|f| f["text"] == text)
            .unwrap_or_else(|| panic!("{text} is not a fact: {goal:#?}"))
            .clone()
    };
    let sure = fact("OAuth per l'SSO, SAML come riserva");
    let unsure = fact("Rilascio spostato a gennaio");
    // A confident fact reads as before, so the sections it backs keep their fingerprint.
    assert!(sure.get("uncertain").is_none(), "{sure}");
    assert_eq!(unsure["uncertain"], true, "{unsure}");
    // The less certain one keeps its quote, to be cited when it is mentioned.
    assert_eq!(unsure["quotes"].as_array().unwrap().len(), 1);
}

/// A section holds at most `MAX_FACTS`: the confident facts are kept first, so a hundred
/// less certain items from the latest meetings never push out a decision in force.
#[test]
fn a_full_section_keeps_its_confident_facts_before_the_less_certain_ones() {
    let (_dir, _clock, mut library) = library();
    let (project, confident, _) = two_decisions(&mut library, 0.95, 0.4);
    let (version, segments) = meeting(&mut library, &["Domande varie"]);
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "curator-test")
        .unwrap()
        .id;
    for n in 0..pages::input::MAX_FACTS + 5 {
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(
                        json!({"kind": "open_question", "text": format!("Domanda {n}"),
                                  "project_id": project.to_string()}),
                    ),
                )
                .with_evidence(vec![quote(&version, segments[0], "Domande varie")])
                .from_curation(run, 0.5),
            )
            .unwrap();
    }
    let page = library
        .page_for(PageSubject::Project, project)
        .unwrap()
        .unwrap();
    let built = pages::input::build(&library, &page, |_| 0)
        .unwrap()
        .unwrap();
    let state = &built.input.sections[1];
    assert_eq!(state.key, "state");
    assert_eq!(state.facts.len(), pages::input::MAX_FACTS);
    assert!(
        state.facts.iter().any(|f| f.id == confident.to_string()),
        "the confident decision is kept"
    );
    assert_eq!(state.facts.iter().filter(|f| !f.uncertain).count(), 1);
}

/// The work recently done is the latest closed actions, the confident ones first, like
/// every other part of a section (#213 review): five less certain actions closed later
/// do not push out a confident one.
#[test]
fn the_work_recently_done_keeps_its_confident_actions_first() {
    let (_dir, clock, mut library) = library();
    let (project, _, _) = two_decisions(&mut library, 0.95, 0.4);
    let (version, segments) = meeting(&mut library, &["Lavori chiusi"]);
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "curator-test")
        .unwrap()
        .id;
    let closed_action = |library: &mut Library, text: &str, confidence: f64| {
        let id = library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "action", "text": text,
                                  "project_id": project.to_string()})),
                )
                .with_evidence(vec![quote(&version, segments[0], "Lavori chiusi")])
                .from_curation(run, confidence),
            )
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        clock.advance(1000);
        library
            .apply_change(NewChange::close(Actor::Curator, id, ItemState::Done))
            .unwrap();
        id
    };
    let sure = closed_action(&mut library, "Mandare il contratto", 0.95);
    for n in 0..5 {
        closed_action(&mut library, &format!("Lavoro {n}"), 0.4);
    }
    let page = library
        .page_for(PageSubject::Project, project)
        .unwrap()
        .unwrap();
    let built = pages::input::build(&library, &page, |_| 0)
        .unwrap()
        .unwrap();
    let state = &built.input.sections[1];
    assert!(
        state.facts.iter().any(|f| f.id == sure.to_string()),
        "the confident closed action is kept"
    );
    let done = state
        .facts
        .iter()
        .filter(|f| f.state.as_deref() == Some("done"))
        .count();
    assert_eq!(done, 5, "still five closed actions");
}

/// An item that becomes confident, or less certain again, gets its page planned again
/// (#213 review): the page goes stale and the section's fingerprint changes, with the
/// fact's `uncertain` following the item.
#[test]
fn a_page_is_planned_again_when_an_item_becomes_confident_or_not() {
    let (_dir, _clock, mut library) = library();
    let (project, _, _) = two_decisions(&mut library, 0.95, 0.95);
    let (version, segments) = meeting(&mut library, &["Rivedere i testi"]);
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "curator-test")
        .unwrap()
        .id;
    let action = library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": "Rivedere i testi",
                              "project_id": project.to_string()})),
            )
            .with_evidence(vec![quote(&version, segments[0], "Rivedere i testi")])
            .from_curation(run, 0.4),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let page = library
        .page_for(PageSubject::Project, project)
        .unwrap()
        .unwrap();
    // The state section's fingerprint and whether the action reads as uncertain, once the
    // page was marked stale by the step before.
    let read = |library: &mut Library| -> (String, bool) {
        assert!(
            library.take_page_stale(page.id).unwrap().is_some(),
            "the page is stale"
        );
        let built = pages::input::build(library, &page, |_| 0).unwrap().unwrap();
        let state = &built.input.sections[1];
        let fact = state
            .facts
            .iter()
            .find(|f| f.id == action.to_string())
            .unwrap();
        (state.fingerprint(&built.input.page), fact.uncertain)
    };
    let (before, uncertain) = read(&mut library);
    assert!(uncertain);

    let edit = library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            action,
            fields(json!({"text": "Rivedere i testi della home"})),
        ))
        .unwrap()
        .applied()
        .unwrap();
    let (edited, uncertain) = read(&mut library);
    assert!(!uncertain, "the user's edit makes it confident");
    assert_ne!(edited, before);

    library.undo_change(edit.id).unwrap();
    let (undone, uncertain) = read(&mut library);
    assert!(uncertain, "the edit was undone");
    assert_ne!(undone, edited);

    library
        .apply_change(NewChange::close(Actor::User, action, ItemState::Done))
        .unwrap();
    let (closed, uncertain) = read(&mut library);
    assert!(!uncertain, "closing it by hand makes it confident");
    assert_ne!(closed, undone);
}

#[test]
fn without_a_page_writer_the_page_stays_absent_and_nothing_fails() {
    let server = MockServer::start();
    let setup = Setup::new(&server, false);
    let atlas = atlas(&mut setup.lib());
    let page = {
        let library = setup.lib();
        assert!(
            library
                .active_jobs()
                .unwrap()
                .iter()
                .all(|j| j.kind != JobKind::WritePage),
            "nothing is queued without a page writer"
        );
        assert!(library.pages_to_write().unwrap().is_empty());
        library
            .page_for(PageSubject::Project, atlas.project)
            .unwrap()
            .unwrap()
    };
    // A job queued anyway (an older build, a model removed since) ends quietly.
    setup
        .lib()
        .enqueue_job(JobKind::WritePage, page.id)
        .unwrap();
    let (runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Done);
    assert!(server.requests().is_empty());
    {
        let library = setup.lib();
        assert!(library.page_versions(page.id).unwrap().is_empty());
        assert!(library.page(page.id).unwrap().stale_since.is_some());
    }

    // Once a writer is chosen, the sweep finds the stale pages.
    {
        let mut library = setup.lib();
        library
            .set_task_model(ModelTask::PageWriting, setup.provider, WRITER)
            .unwrap();
        setup.clock.advance(PAGE_WRITE_DELAY_MS);
        let due = library.pages_to_write().unwrap();
        assert!(due.contains(&page.id), "{due:?}");
    }
    drop(runner);
}

/// #200: a page write the user cancels while the model writes it stores no version: the
/// page stays stale, its job cancelled; the next page is written as usual.
#[test]
fn a_cancelled_write_stores_no_version() {
    let gate = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicU32::new(0));
    let (open, count) = (Arc::clone(&gate), Arc::clone(&calls));
    // The first request waits until the test has cancelled its job.
    let server = MockServer::start_with(move |request| {
        if count.fetch_add(1, Ordering::SeqCst) == 0 {
            let deadline = Instant::now() + PATIENCE;
            while !open.load(Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        chat(&good_reply(request))
    });
    let setup = Setup::new(&server, true);
    atlas(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (runner, events) = setup.start();
    let running = loop {
        let event = events.0.recv_timeout(PATIENCE).expect("no page job ran");
        if event.job.kind == JobKind::WritePage && event.job.state == JobState::Running {
            break event.job;
        }
    };
    let deadline = Instant::now() + PATIENCE;
    while calls.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "the model was not asked");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        runner.cancel(running.id).unwrap().state,
        JobState::Cancelled
    );
    gate.store(true, Ordering::SeqCst);
    // The worker takes the other page only once the cancelled write has returned.
    let other = events.page_written();
    assert_ne!(other.id, running.id);
    assert_eq!(other.state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    let page = running.target_id.unwrap();
    assert!(library.page_versions(page).unwrap().is_empty());
    assert!(library.page(page).unwrap().stale_since.is_some());
    assert_eq!(library.job(running.id).unwrap().state, JobState::Cancelled);
    let written = other.target_id.unwrap();
    assert_eq!(library.page_versions(written).unwrap().len(), 1);
}

#[test]
fn a_failed_write_leaves_the_page_stale() {
    let server = MockServer::start_with(|_| Reply::json(400, r#"{"error":"bad request"}"#));
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    let job = events.page_written();
    assert_ne!(job.state, JobState::Done);
    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    assert!(page.stale_since.is_some());
    assert!(library.page_versions(page.id).unwrap().is_empty());
}

#[test]
fn a_failed_write_is_not_tried_again_until_the_page_is_touched() {
    let server = MockServer::start_with(|_| Reply::json(400, r#"{"error":"bad request"}"#));
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Failed);
    // Giulia's page fails too.
    assert_eq!(events.page_written().state, JobState::Failed);
    let calls = server.requests().len();
    let page = setup
        .lib()
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();

    // Still stale, but the sweep leaves it alone: no paid retry on every pass.
    setup.clock.advance(PAGE_WRITE_MAX_DELAY_MS * 4);
    assert!(setup.lib().pages_to_write().unwrap().is_empty());
    runner.request_sweep();
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(server.requests().len(), calls);
    let active = |lib: &Library| {
        lib.jobs_for(page.id)
            .unwrap()
            .into_iter()
            .filter(|j| j.state == JobState::Queued)
            .count()
    };
    assert_eq!(active(&setup.lib()), 0);

    // A change to one of its items marks it stale anew and queues it once more.
    {
        let mut library = setup.lib();
        create_with(
            &mut library,
            TargetKind::Item,
            json!({"kind": "requirement", "text": "Ruoli dai gruppi del provider",
                   "project_id": atlas.project.to_string()}),
            Vec::new(),
        );
    }
    let library = setup.lib();
    let stale = library.page(page.id).unwrap().stale_since.unwrap();
    assert!(stale > page.stale_since.unwrap());
    assert_eq!(active(&library), 1);
    drop(library);
    drop(runner);
}

#[test]
fn a_page_whose_facts_are_all_gone_is_written_again_empty() {
    let server = MockServer::start_with(|request| chat(&good_reply(request)));
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (runner, events) = setup.start();
    events.page_written();
    events.page_written();
    let page = setup
        .lib()
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    let first = setup.lib().latest_page_version(page.id).unwrap().unwrap();
    let calls = server.requests().len();

    // The user removes every item of the project: its page has nothing left to say.
    {
        let mut library = setup.lib();
        let items = library
            .items(&ItemFilter {
                project_id: Some(atlas.project),
                ..ItemFilter::default()
            })
            .unwrap();
        assert_eq!(items.len(), 3);
        for item in items {
            library
                .apply_change(NewChange::remove(
                    Actor::User,
                    TargetKind::Item,
                    item.item.id,
                ))
                .unwrap();
        }
    }
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    runner.notify();
    assert_eq!(events.page_written().state, JobState::Done);
    // Giulia's page, whose only action is gone too.
    assert_eq!(events.page_written().state, JobState::Done);

    let library = setup.lib();
    let versions = library.page_versions(page.id).unwrap();
    assert_eq!(versions.len(), 2, "an empty version replaces the last one");
    let empty = &versions[0];
    assert_eq!(empty.number, 2);
    assert!(parse_body(&empty.body).is_empty(), "{}", empty.body);
    assert!(empty.sections.is_empty());
    assert!(library.page_citations(empty.id).unwrap().is_empty());
    // Its history stays, and nothing was asked of the model.
    assert_eq!(versions[1], first);
    assert_eq!(server.requests().len(), calls);
    assert_eq!(library.page(page.id).unwrap().stale_since, None);
    drop(library);

    // Written once: a later change that leaves it empty adds no version.
    setup
        .lib()
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Project,
            atlas.project,
            fields(json!({"description": "Portale clienti, in pausa"})),
        ))
        .unwrap();
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    runner.notify();
    assert_eq!(events.page_written().state, JobState::Done);
    assert_eq!(setup.lib().page_versions(page.id).unwrap().len(), 2);
    assert_eq!(server.requests().len(), calls);
}

#[test]
fn a_page_emptied_by_the_trash_gets_its_sections_back_on_restore_without_the_model() {
    let server = MockServer::start_with(|request| chat(&good_reply(request)));
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (runner, events) = setup.start();
    events.page_written();
    events.page_written();
    let page = setup
        .lib()
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    let first = setup.lib().latest_page_version(page.id).unwrap().unwrap();
    assert!(!parse_body(&first.body).is_empty());
    let calls = server.requests().len();

    // The one meeting behind every item goes to the trash: the page is emptied.
    let meeting = {
        let library = setup.lib();
        let evidence = &library.item(atlas.action).unwrap().evidence[0];
        library.version(evidence.version_id).unwrap().source_id
    };
    {
        let mut library = setup.lib();
        library
            .set_meeting_status(meeting, MeetingStatus::Ready, Some(60_000))
            .unwrap();
        library.trash(meeting).unwrap();
    }
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    runner.notify();
    assert_eq!(events.page_written().state, JobState::Done);
    assert_eq!(events.page_written().state, JobState::Done);
    let emptied = setup.lib().latest_page_version(page.id).unwrap().unwrap();
    assert!(emptied.body.is_empty(), "{}", emptied.body);

    // Restored, the items come back: the page gets its old sections, copied.
    setup.lib().restore(meeting).unwrap();
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    runner.notify();
    assert_eq!(events.page_written().state, JobState::Done);
    assert_eq!(events.page_written().state, JobState::Done);
    let library = setup.lib();
    let versions = library.page_versions(page.id).unwrap();
    assert_eq!(versions.len(), 3, "{versions:#?}");
    let back = &versions[0];
    assert_eq!(back.body, first.body);
    assert_eq!(back.sections, first.sections);
    assert_eq!(
        library.page_citations(back.id).unwrap(),
        library.page_citations(first.id).unwrap()
    );
    assert_eq!(server.requests().len(), calls, "the model was asked");
}

// --- The evaluation's page cases ---

fn page_cases_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/curator/data/pages")
}

/// A fake writer that answers from the ground truth: one sentence per fact the truth
/// says the section must cite, plus an uncited sentence and a citation from another
/// section, which the writer must drop.
fn truth_reply(request: &Recorded, cases: &[Value]) -> Value {
    let input = request_input(request);
    let name = input["page"]["name"].as_str().unwrap();
    let case = cases
        .iter()
        .find(|c| c["input"]["page"]["name"] == name)
        .expect("a case for the page");
    // The request carries labels: map them back through the order of the facts.
    let sections: Vec<Value> = input["sections"]
        .as_array()
        .unwrap()
        .iter()
        .zip(case["input"]["sections"].as_array().unwrap())
        .map(|(asked, truth)| {
            let mut sentences = Vec::new();
            for (labelled, fact) in asked["facts"]
                .as_array()
                .unwrap()
                .iter()
                .zip(truth["facts"].as_array().unwrap())
            {
                let id = fact["id"].as_str().unwrap();
                if case["truth"]["must_cite"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m == id)
                {
                    sentences.push(json!({"text": fact["text"], "citations": [labelled["id"]]}));
                }
            }
            sentences
                .push(json!({"text": "Una frase senza alcuna fonte citata.", "citations": []}));
            json!({"key": asked["key"], "sentences": sentences})
        })
        .collect();
    json!({"sections": sections})
}

#[test]
fn the_page_cases_of_the_evaluation_run_through_the_writer() {
    let dir = page_cases_dir();
    let cases = pages::eval::load_cases(&dir).unwrap();
    assert!(cases.len() >= 6, "{} cases", cases.len());
    let raw: Vec<Value> = cases
        .iter()
        .map(|c| {
            let text = std::fs::read_to_string(dir.join(format!("{}.json", c.id))).unwrap();
            serde_json::from_str(&text).unwrap()
        })
        .collect();
    let server = MockServer::start_with(move |request| chat(&truth_reply(request, &raw)));
    let setup = Setup::new(&server, true);
    let client = providers::task_client(
        &setup.lib(),
        setup.secrets.as_ref(),
        ModelTask::PageWriting,
        config(),
    )
    .unwrap();
    let out = match std::env::var_os("TRAMA_PAGE_EVAL_OUT") {
        Some(dir) => PathBuf::from(dir),
        None => TempDir::new().unwrap().keep(),
    };
    let _ = std::fs::remove_file(out.join("calls.jsonl"));
    let failed = pages::eval::run(&cases, &client, "rust-fake", 1, &out).unwrap();
    assert_eq!(failed, 0);
    let text = std::fs::read_to_string(out.join("calls.jsonl")).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), cases.len());
    for line in &lines {
        assert_eq!(line["ok"], true, "{line}");
        assert!(line["dropped"].as_u64().unwrap() >= 1, "{line}");
        for section in line["parsed"]["sections"].as_array().unwrap() {
            for sentence in section["sentences"].as_array().unwrap() {
                assert!(!sentence["citations"].as_array().unwrap().is_empty());
            }
        }
    }
}

#[test]
fn a_change_keeps_the_page_jobs_retry_deadline() {
    let server = MockServer::start();
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    let mut library = setup.lib();
    let page = library
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    setup.clock.advance(PAGE_WRITE_MAX_DELAY_MS + MINUTE);
    let job = loop {
        let next = library.claim_job(&[JobKind::WritePage]).unwrap().unwrap();
        if next.target_id == Some(page.id) {
            break next;
        }
        library.finish_job(next.id).unwrap();
    };
    let retry = library
        .fail_job(job.id, "network", "private error", true)
        .unwrap();
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Project,
            atlas.project,
            fields(json!({"description":"A changed description"})),
        ))
        .unwrap();
    assert_eq!(library.job(job.id).unwrap().run_after, retry.run_after);
}
