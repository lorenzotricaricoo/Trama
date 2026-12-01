//! The curator's maintenance pass (the `maintain` job) end to end: the runner, the
//! deterministic candidates, the model check against a fake provider on localhost, and
//! the doubts it asks. Synthetic people, projects and meetings only; no real provider
//! is called.

mod common;

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::http::{MockServer, Recorded, Reply};
use common::{DAY, ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::Maintain;
use trama_core::curator::maintain::{self, MAINTAIN_AFTER_CURATIONS};
use trama_core::jobs::{EventSink, JobEvent, Runner, SharedLibrary, lock};
use trama_core::providers::{self, ClientConfig, MemorySecrets, RetryPolicy, Secret};
use trama_core::storage::*;

const KEY: &str = "sk-test-maintenance-0123";
const MODEL: &str = "cheap-model";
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

    /// Waits until the maintenance pass `id` finishes, or is paused by the budget, and
    /// returns it. Other passes are skipped: the runner's first sweep may queue and finish
    /// one of its own first.
    #[track_caller]
    fn pass_settles(&self, id: Id) -> Job {
        let deadline = Instant::now() + PATIENCE;
        let mut seen = Vec::new();
        // A pass resumed after a pause is queued with the pause's code until it runs.
        let mut ran = false;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Ok(event) = self.0.recv_timeout(left) else {
                panic!("the pass did not finish; seen: {seen:#?}");
            };
            ran |= event.job.id == id && event.job.state == JobState::Running;
            let paused = ran
                && event.job.state == JobState::Queued
                && event.job.error_code.as_deref() == Some(JOB_ERROR_BUDGET_EXCEEDED);
            let done = event.job.id == id
                && event.progress.is_none()
                && (paused || matches!(event.job.state, JobState::Done | JobState::Failed));
            if done {
                return event.job;
            }
            seen.push(event);
        }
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
                        model_id: MODEL.into(),
                        limits: ModelLimits {
                            context_tokens: Some(context),
                            max_output_tokens: None,
                        },
                    }],
                )
                .unwrap();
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
        let (sink, events) = Events::sink();
        let runner = Runner::start(Arc::clone(&self.library), vec![Arc::new(handler)], sink);
        // The same pass as the sweep's while that one is queued or running; a new one
        // when it has already finished. Waiting for any pass could stop the runner in
        // the middle of this one and leave it queued, so the library would look busy.
        let queued = runner.enqueue_pass(JobKind::Maintain).unwrap();
        let job = events.pass_settles(queued.id);
        runner.stop();
        job
    }
}

fn fields(value: Value) -> Fields {
    value.as_object().unwrap().clone()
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

fn chat(content: &Value) -> Reply {
    Reply::json(
        200,
        json!({
            "model": "m",
            "choices": [{"message": {"content": content.to_string()}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 300, "completion_tokens": 60}
        })
        .to_string(),
    )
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

#[test]
fn two_people_created_separately_are_proposed_for_merging_with_the_evidence() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    let (roberto, bob) = two_espositos(&mut setup.lib());

    assert_eq!(setup.pass().state, JobState::Done);

    let requests = server.requests();
    assert_eq!(requests.len(), 1, "one call for the candidates");
    let sent = candidates(&requests[0]);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["check"], "same_person");
    assert!(sent[0].to_string().contains("Orsa"), "{sent:?}");

    let library = setup.lib();
    let doubts = library.open_doubts().unwrap();
    assert_eq!(doubts.len(), 1, "{doubts:#?}");
    let doubt = &doubts[0];
    assert_eq!(doubt.kind, DoubtKind::SamePerson);
    assert_eq!(doubt.curation_id, None);
    assert_eq!(doubt.question.confidence, Some(0.88));
    // Bob, newer, would go into Roberto, known first.
    assert_eq!(doubt.question.proposal, format!("person:{roberto}"));
    let merge = &doubt.question.options[0].changes[0];
    assert_eq!(merge.operation, Operation::Merge);
    assert_eq!(merge.target_id, Some(bob));
    assert_eq!(merge.after["merged_into_id"], json!(roberto.to_string()));
    assert_eq!(doubt.question.options[1].key, "no");
    // The evidence of both people.
    let quotes: Vec<&str> = doubt.evidence.iter().map(|e| e.quote.as_str()).collect();
    assert_eq!(quotes, ["Bob Esposito", "Roberto Esposito"]);
}

#[test]
fn a_merge_refused_or_undone_is_never_proposed_again() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    let (roberto, bob) = two_espositos(&mut setup.lib());
    setup.pass();
    let doubt = setup.lib().open_doubts().unwrap()[0].id;

    // "No": they are two people. The next pass asks nothing, and calls nothing.
    setup
        .lib()
        .answer_doubt(doubt, DoubtAnswer::choose("no"))
        .unwrap();
    setup.clock.advance(2 * DAY);
    setup.pass();
    assert!(setup.lib().open_doubts().unwrap().is_empty());
    assert_eq!(server.requests().len(), 1);

    // Another library: the user merged them by hand, then undid it. Neither direction is
    // proposed, and the model is not asked.
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    let (roberto2, bob2) = two_espositos(&mut setup.lib());
    assert_ne!((roberto, bob), (roberto2, bob2));
    let merge = setup
        .lib()
        .apply_change(NewChange::merge(
            Actor::User,
            TargetKind::Person,
            roberto2,
            bob2,
        ))
        .unwrap()
        .applied()
        .unwrap();
    setup.lib().undo_change(merge.id).unwrap();
    assert_eq!(setup.lib().person(roberto2).unwrap().merged_into_id, None);
    setup.pass();
    assert!(setup.lib().open_doubts().unwrap().is_empty());
    assert!(server.requests().is_empty());
}

#[test]
fn a_candidate_the_model_dismissed_is_not_checked_again_until_it_changes() {
    let server = MockServer::start_with(deny);
    let setup = Setup::new(&server, true);
    let (_, bob) = two_espositos(&mut setup.lib());
    setup.pass();
    assert!(setup.lib().open_doubts().unwrap().is_empty());
    assert_eq!(server.requests().len(), 1);

    setup.clock.advance(2 * DAY);
    setup.pass();
    assert_eq!(server.requests().len(), 1, "nothing changed: no new call");

    // Bob gets a role: the model reads something new and is asked again.
    setup
        .lib()
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Person,
            bob,
            fields(json!({"role": "Allestimenti"})),
        ))
        .unwrap();
    setup.pass();
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn candidates_the_model_dismissed_leave_room_for_the_others() {
    const SURNAMES: [&str; 10] = [
        "Rossi", "Bianchi", "Ferrari", "Romano", "Colombo", "Ricci", "Marino", "Greco", "Bruno",
        "Gallo",
    ];
    const FIRST: [&str; 20] = [
        "Anna", "Bea", "Carlo", "Dario", "Elio", "Fabio", "Gino", "Ivo", "Lia", "Mara", "Nina",
        "Olga", "Piero", "Rita", "Sara", "Teo", "Ugo", "Vera", "Zeno", "Ada",
    ];
    let server = MockServer::start_with(deny);
    let setup = Setup::new(&server, true);
    {
        // Ten pairs who share a surname and a project, each person from their own meeting:
        // more than a pass looks at.
        let mut library = setup.lib();
        let orsa = project(&mut library, "Orsa", &[]);
        for (index, surname) in SURNAMES.iter().enumerate() {
            for first in &FIRST[index * 2..index * 2 + 2] {
                let name = format!("{first} {surname}");
                let at = library.now();
                let said = format!("{name} porta le misure.");
                let version = meeting(&mut library, at, &said, Some(orsa));
                person(&mut library, &name, "", &version, &name);
            }
        }
    }
    let sent = |request: &Recorded| -> Vec<String> {
        candidates(request)
            .iter()
            .map(|c| c["a"]["name"].as_str().unwrap().to_owned())
            .collect()
    };

    setup.pass();
    let first = sent(&server.requests()[0]);
    assert_eq!(first.len(), maintain::MAX_PEOPLE_CANDIDATES);

    // The next pass checks the two pairs the first had no room for, and only those.
    setup.clock.advance(2 * DAY);
    setup.pass();
    let requests = server.requests();
    assert_eq!(requests.len(), 2, "the pairs left out are checked");
    let second = sent(&requests[1]);
    assert_eq!(
        second.len(),
        SURNAMES.len() - maintain::MAX_PEOPLE_CANDIDATES
    );
    assert!(
        second.iter().all(|name| !first.contains(name)),
        "{second:?}"
    );

    // Every pair dismissed with what the model read: nothing more to ask.
    setup.clock.advance(2 * DAY);
    setup.pass();
    assert_eq!(server.requests().len(), 2);
    assert!(setup.lib().open_doubts().unwrap().is_empty());
}

#[test]
fn without_a_model_only_what_needs_none_is_asked() {
    let server = MockServer::start();
    let setup = Setup::new(&server, false);
    let (sara, other_sara) = {
        let mut library = setup.lib();
        two_espositos(&mut library);
        let faro = project(&mut library, "Faro", &[]);
        let first = meeting(
            &mut library,
            ManualClock::START,
            "Sara Conti apre.",
            Some(faro),
        );
        let sara = person(&mut library, "Sara Conti", "Acme", &first, "Sara Conti");
        let second = meeting(
            &mut library,
            ManualClock::START + DAY,
            "Sara Conti chiude.",
            None,
        );
        let other = person(&mut library, "Sara Conti", "Acme", &second, "Sara Conti");
        (sara, other)
    };

    assert_eq!(setup.pass().state, JobState::Done);
    assert!(server.requests().is_empty());
    let doubts = setup.lib().open_doubts().unwrap();
    // The same name is asked about; the Espositos wait for a model.
    assert_eq!(doubts.len(), 1, "{doubts:#?}");
    assert_eq!(doubts[0].kind, DoubtKind::SamePerson);
    let merge = &doubts[0].question.options[0].changes[0];
    assert_eq!(merge.target_id, Some(other_sara));
    assert_eq!(merge.after["merged_into_id"], json!(sara.to_string()));
}

/// Two projects that may be the same are asked about; two decisions that may conflict
/// are not, and the model is not asked about them (ADR 0010).
#[test]
fn duplicate_projects_become_doubts_and_conflicting_decisions_do_not() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    let (orsa, orsa_app, old, new) = {
        let mut library = setup.lib();
        let orsa = project(&mut library, "Orsa", &[]);
        let orsa_app = project(&mut library, "Orsa app", &[]);
        // An alias that is another project's name: the same project, no model needed.
        let marea = project(&mut library, "Marea", &[]);
        let dwh = project(&mut library, "Data warehouse", &["Marea"]);
        let first = meeting(
            &mut library,
            ManualClock::START,
            "Il lancio di Orsa è fissato al 12 maggio.",
            Some(orsa),
        );
        let old = item(
            &mut library,
            ItemKind::Decision,
            "Il lancio di Orsa è il 12 maggio",
            orsa,
            &first,
            "fissato al 12 maggio",
        );
        let second = meeting(
            &mut library,
            ManualClock::START + DAY,
            "Il lancio di Orsa slitta al 19 maggio.",
            Some(orsa),
        );
        let new = item(
            &mut library,
            ItemKind::Decision,
            "Il lancio di Orsa slitta al 19 maggio",
            orsa,
            &second,
            "slitta al 19 maggio",
        );
        meeting(
            &mut library,
            ManualClock::START,
            "App di Orsa.",
            Some(orsa_app),
        );
        let _ = (marea, dwh);
        (orsa, orsa_app, old, new)
    };

    assert_eq!(setup.pass().state, JobState::Done);
    let library = setup.lib();
    let doubts = library.open_doubts().unwrap();
    let kinds: Vec<DoubtKind> = doubts.iter().map(|d| d.kind).collect();
    assert_eq!(
        kinds,
        [DoubtKind::SameProject, DoubtKind::SameProject],
        "{doubts:#?}"
    );
    let merged: Vec<(Option<Id>, Value)> = doubts
        .iter()
        .map(|d| {
            let change = &d.question.options[0].changes[0];
            (change.target_id, change.after["merged_into_id"].clone())
        })
        .collect();
    // Orsa, with more sources, stays.
    assert!(
        merged.contains(&(Some(orsa_app), json!(orsa.to_string()))),
        "{merged:?}"
    );
    // The decisions were not sent to the model, and nothing changed them.
    let checks: Vec<Value> = server
        .requests()
        .iter()
        .flat_map(candidates)
        .map(|c| c["check"].clone())
        .collect();
    assert_eq!(checks, [json!("same_project")], "{checks:?}");
    for decision in [old, new] {
        assert_eq!(
            library.item(decision).unwrap().item.state,
            ItemState::Active
        );
    }
}

/// An action nobody mentions any more, while its project goes on, is not asked about:
/// its state is the curator's to keep, from what sources say (ADR 0010).
#[test]
fn an_action_never_mentioned_again_is_not_asked_about() {
    let server = MockServer::start_with(deny);
    let setup = Setup::new(&server, true);
    let action = {
        let mut library = setup.lib();
        let orsa = project(&mut library, "Orsa", &[]);
        let first = meeting(
            &mut library,
            ManualClock::START,
            "Preparo io il piano di comunicazione.",
            Some(orsa),
        );
        item(
            &mut library,
            ItemKind::Action,
            "Preparare il piano di comunicazione",
            orsa,
            &first,
            "Preparo io il piano di comunicazione",
        )
    };
    // Two months of silence about it, while the project goes on.
    setup.clock.advance(60 * DAY);
    {
        let mut library = setup.lib();
        let orsa = library.projects().unwrap()[0].id;
        let now = setup.clock.now();
        meeting(&mut library, now, "Parliamo del budget.", Some(orsa));
    }
    assert_eq!(setup.pass().state, JobState::Done);
    let library = setup.lib();
    assert!(library.open_doubts().unwrap().is_empty());
    assert!(server.requests().is_empty());
    assert_eq!(library.item(action).unwrap().item.state, ItemState::Open);
}

#[test]
fn the_candidates_sent_together_fit_the_context_of_the_model() {
    let server = MockServer::start_with(deny);
    // A model with a small window: 4,000 tokens, a quarter of them for the reply.
    let setup = Setup::with_context(&server, true, 4_000);
    {
        let mut library = setup.lib();
        let orsa = project(&mut library, "Orsa", &[]);
        // Four Espositos, each from a meeting of their own, all quoted at length: six
        // pairs the model must check.
        for (day, first) in ["Roberto", "Bob", "Carla", "Dario"].iter().enumerate() {
            let line = format!(
                "{first} Esposito racconta per filo e per segno come sono andate le misure \
                 dello stand, cosa manca ancora al progetto, chi deve portare i pannelli, \
                 quando arrivano i materiali dal fornitore e perché il budget non basta \
                 per tutto quello che il cliente ha chiesto nella riunione di lunedì."
            );
            let at = ManualClock::START + day as i64 * DAY;
            let version = meeting(&mut library, at, &line, Some(orsa));
            person(
                &mut library,
                &format!("{first} Esposito"),
                "",
                &version,
                &line,
            );
        }
    }

    assert_eq!(setup.pass().state, JobState::Done);

    let requests = server.requests();
    let sent: Vec<usize> = requests.iter().map(|r| candidates(r).len()).collect();
    assert_eq!(sent.iter().sum::<usize>(), 6, "{sent:?}");
    assert!(
        sent.len() > 1,
        "six long candidates in one request: {sent:?}"
    );
    for request in &requests {
        let tokens = providers::estimate_tokens(&request.json()["messages"].to_string());
        // The window, less the reply asked for.
        assert!(tokens <= 3_000, "{tokens} tokens sent");
    }
}

#[test]
fn a_doubt_that_no_longer_applies_becomes_obsolete() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    let (roberto, bob) = two_espositos(&mut setup.lib());
    setup.pass();
    assert_eq!(setup.lib().open_doubts().unwrap().len(), 1);
    // The user merges them by hand.
    setup
        .lib()
        .apply_change(NewChange::merge(
            Actor::User,
            TargetKind::Person,
            bob,
            roberto,
        ))
        .unwrap();
    setup.pass();
    assert!(setup.lib().open_doubts().unwrap().is_empty());
}

#[test]
fn a_pass_is_due_once_a_day_after_new_curations_and_only_when_idle() {
    let server = MockServer::start();
    let setup = Setup::new(&server, false);
    // Nothing curated yet: nothing to look at.
    assert!(!maintain::pass_due(&setup.lib()).unwrap());
    let orsa = project(&mut setup.lib(), "Orsa", &[]);
    let source = {
        let mut library = setup.lib();
        let version = meeting(&mut library, ManualClock::START, "Ciao.", Some(orsa));
        version.source_id
    };
    assert!(maintain::pass_due(&setup.lib()).unwrap());
    // Busy: a job due.
    let job = setup.lib().enqueue_job(JobKind::Summarize, source).unwrap();
    assert!(!maintain::pass_due(&setup.lib()).unwrap());
    setup.lib().cancel_job(job.id).unwrap();
    assert!(maintain::pass_due(&setup.lib()).unwrap());
    // Never two at once.
    let first = setup.lib().enqueue_pass(JobKind::Maintain).unwrap();
    let second = setup.lib().enqueue_pass(JobKind::Maintain).unwrap();
    assert_eq!(first.id, second.id);
    assert!(setup.lib().enqueue_job(JobKind::Maintain, source).is_err());
    setup.lib().cancel_job(first.id).unwrap();

    setup.pass();
    // Just ran: not again today, nor without anything new.
    assert!(!maintain::pass_due(&setup.lib()).unwrap());
    setup.clock.advance(DAY + 1);
    assert!(!maintain::pass_due(&setup.lib()).unwrap());
    {
        let mut library = setup.lib();
        let now = setup.clock.now();
        meeting(&mut library, now, "Di nuovo.", Some(orsa));
    }
    setup.clock.advance(1);
    assert!(maintain::pass_due(&setup.lib()).unwrap());

    // Many curations bring it forward.
    setup.pass();
    assert!(!maintain::pass_due(&setup.lib()).unwrap());
    setup.clock.advance(1);
    for i in 0..MAINTAIN_AFTER_CURATIONS {
        let mut library = setup.lib();
        let now = setup.clock.now();
        meeting(&mut library, now, &format!("Riunione {i}."), Some(orsa));
    }
    setup.clock.advance(1);
    assert!(maintain::pass_due(&setup.lib()).unwrap());
}

/// The fake model of [`judge`], whose reply is cut at any limit while it has more than
/// one candidate to judge.
fn judge_one_at_a_time(request: &Recorded) -> Reply {
    if candidates(request).len() > 1 {
        return Reply::json(
            200,
            json!({
                "model": "m",
                "choices": [{"message": {"content": "{\"verdicts\": ["}, "finish_reason": "length"}],
                "usage": {"prompt_tokens": 300, "completion_tokens": 60}
            })
            .to_string(),
        );
    }
    judge(request)
}

#[test]
fn a_maintenance_reply_still_cut_is_asked_again_in_halves() {
    let server = MockServer::start_with(judge_one_at_a_time);
    let setup = Setup::new(&server, true);
    {
        let mut library = setup.lib();
        two_espositos(&mut library);
        let orsa_app = project(&mut library, "Orsa app", &[]);
        meeting(
            &mut library,
            ManualClock::START,
            "App di Orsa.",
            Some(orsa_app),
        );
    }

    assert_eq!(setup.pass().state, JobState::Done);

    // Cut at every raise, then the two halves at the limit it was cut at.
    let requests = server.requests();
    let limits: Vec<u64> = requests
        .iter()
        .map(|r| r.json()["max_tokens"].as_u64().unwrap())
        .collect();
    let first = u64::from(maintain::MAINTENANCE_OUTPUT_TOKENS);
    assert_eq!(limits, [first, first * 2, first * 4, first * 4, first * 4]);
    assert_eq!(candidates(&requests[0]).len(), 2);
    let checks: Vec<String> = requests[3..]
        .iter()
        .map(|r| {
            let sent = candidates(r);
            assert_eq!(sent.len(), 1);
            sent[0]["check"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(checks, ["same_person", "same_project"]);

    // Both become doubts.
    let kinds: Vec<DoubtKind> = setup
        .lib()
        .open_doubts()
        .unwrap()
        .iter()
        .map(|d| d.kind)
        .collect();
    assert_eq!(kinds, [DoubtKind::SamePerson, DoubtKind::SameProject]);
}

#[test]
fn a_missing_key_is_reported_by_the_maintenance_job() {
    let server = MockServer::start();
    let setup = Setup::new(&server, true);
    let job = setup.pass_with(Maintain::new(Arc::new(MemorySecrets::new()), config()));
    assert_eq!(job.error_code.as_deref(), Some("missing_key"));
}

/// The Espositos, who need the model, and Marea, a project that is another's alias: an
/// exact duplicate that needs none.
fn duplicates_with_and_without_a_model(library: &mut Library) {
    two_espositos(library);
    project(library, "Marea", &[]);
    project(library, "Data warehouse", &["Marea"]);
}

/// The kinds of the open doubts, sorted.
fn open_kinds(library: &Library) -> Vec<String> {
    let mut kinds: Vec<String> = library
        .open_doubts()
        .unwrap()
        .iter()
        .map(|d| format!("{:?}", d.kind))
        .collect();
    kinds.sort();
    kinds
}

/// Without the key the pass still asks what needs no model, then fails with
/// `missing_key`; its retries and later passes do not ask it again (CU-15).
#[test]
fn without_the_key_what_needs_no_model_is_asked_once_and_the_pass_fails() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    duplicates_with_and_without_a_model(&mut setup.lib());
    let no_key = || Maintain::new(Arc::new(MemorySecrets::new()), config());

    let job = setup.pass_with(no_key());
    assert_eq!(job.state, JobState::Failed);
    assert_eq!(job.error_code.as_deref(), Some("missing_key"));
    assert!(server.requests().is_empty());
    assert_eq!(open_kinds(&setup.lib()), ["SameProject"]);

    // Again without the key: the same doubt, not a second one.
    assert_eq!(
        setup.pass_with(no_key()).error_code.as_deref(),
        Some("missing_key")
    );
    assert_eq!(open_kinds(&setup.lib()), ["SameProject"]);

    // With the key, the model is asked about the Espositos only.
    assert_eq!(setup.pass().state, JobState::Done);
    assert!(!server.requests().is_empty());
    assert_eq!(open_kinds(&setup.lib()), ["SamePerson", "SameProject"]);
}

/// Over the budget the pass still asks what needs no model, then waits for the budget
/// without calling the model; once the budget allows it, the same pass goes on without
/// asking it again (CU-15).
#[test]
fn over_the_budget_what_needs_no_model_is_asked_and_the_pass_waits() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    {
        let mut library = setup.lib();
        duplicates_with_and_without_a_model(&mut library);
        let provider = library.providers().unwrap()[0].id;
        library
            .set_model_prices(
                provider,
                MODEL,
                ModelPrices {
                    input_micros: Some(1_000_000),
                    output_micros: Some(1_000_000),
                },
            )
            .unwrap();
        // A million tokens cost 1, over a budget of 0.5.
        library
            .record_usage(&UsageRecord {
                provider_id: provider,
                model_id: MODEL.into(),
                task: Some(ModelTask::Extraction),
                input_tokens: 1_000_000,
                output_tokens: 0,
            })
            .unwrap();
        let mut settings = library.library_settings().unwrap();
        settings.usage.monthly_budget_micros = Some(500_000);
        settings.usage.enforce_budget = true;
        library.set_library_settings(&settings).unwrap();
    }

    let paused = setup.pass();
    assert_eq!(paused.state, JobState::Queued);
    assert_eq!(
        paused.error_code.as_deref(),
        Some(JOB_ERROR_BUDGET_EXCEEDED)
    );
    assert!(server.requests().is_empty(), "no call over the budget");
    assert_eq!(open_kinds(&setup.lib()), ["SameProject"]);

    // Raising the budget lets the same pass run again.
    {
        let mut library = setup.lib();
        let mut settings = library.library_settings().unwrap();
        settings.usage.monthly_budget_micros = Some(50_000_000);
        library.set_library_settings(&settings).unwrap();
    }
    let resumed = setup.pass();
    assert_eq!(resumed.id, paused.id);
    assert_eq!(resumed.state, JobState::Done);
    assert!(!server.requests().is_empty());
    assert_eq!(open_kinds(&setup.lib()), ["SamePerson", "SameProject"]);
}

#[test]
fn diagnostics_do_not_contain_provider_or_source_data() {
    const TEST: &str = "diagnostics_do_not_contain_provider_or_source_data";
    const CHILD: &str = "TRAMA_TEST_DIAGNOSTICS_CHILD";
    const SOURCE: &str = "private-source-body-for-diagnostics";
    const QUOTE: &str = "private-evidence-quote-for-diagnostics";
    const RESPONSE: &str = "private-provider-response-for-diagnostics";

    if std::env::var_os(CHILD).is_some() {
        let server = MockServer::start_with(|_: &Recorded| {
            Reply::json(400, json!({"error": {"message": RESPONSE}}).to_string())
        });
        let setup = Setup::new(&server, true);
        {
            let mut library = setup.lib();
            let project = project(&mut library, "Diagnostics", &[]);
            let first = meeting(&mut library, ManualClock::START, SOURCE, Some(project));
            let second = meeting(
                &mut library,
                ManualClock::START + DAY,
                SOURCE,
                Some(project),
            );
            person(&mut library, "Roberto Esposito", "", &first, QUOTE);
            person(&mut library, "Bob Esposito", "", &second, QUOTE);
        }
        let job = setup.pass();
        assert_eq!(job.state, JobState::Failed);
        assert!(!server.requests().is_empty());
        return;
    }

    // The logger resolves the override once per process.
    let logs = tempfile::tempdir().unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", TEST])
        .env("TRAMA_LOGS", logs.path())
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stdout)
    );
    let contents = std::fs::read_dir(logs.path())
        .unwrap()
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(contents.contains("(maintain) failed:"), "{contents}");
    common::assert_no_fixture_words(
        &contents,
        &[
            SOURCE,
            QUOTE,
            KEY,
            RESPONSE,
            "Diagnostics",
            "Roberto Esposito",
            "Bob Esposito",
        ],
        // The key's word that the log uses on its own, in the pass's report line.
        &["maintenance"],
    );
}

/// What the library reports to the `knowledge` event of the app, in order.
type Seen = Arc<Mutex<Vec<(u64, Vec<KnowledgeKind>)>>>;

/// The maintenance pass tells the screens about the doubts it asks (#197).
#[test]
fn the_pass_tells_the_screens_about_its_doubts() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    two_espositos(&mut setup.lib());
    let seen: Seen = Arc::default();
    let sink = Arc::clone(&seen);
    setup
        .lib()
        .observe_knowledge(move |revision, kinds| sink.lock().unwrap().push((revision, kinds)))
        .unwrap();

    assert_eq!(setup.pass().state, JobState::Done);

    let seen = seen.lock().unwrap();
    assert!(
        seen.iter()
            .any(|(_, kinds)| kinds.contains(&KnowledgeKind::Doubts)),
        "{seen:#?}"
    );
}
