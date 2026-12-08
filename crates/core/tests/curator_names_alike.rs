//! A name the transcription spells otherwise (#374): read in a meeting, a name close to
//! one known person's is a new person and a `same_person` doubt, answered like any other;
//! a name close to nobody's, or to several, or at the limit for someone of no project of
//! the meeting, is a new person and no question. Synthetic meetings and invented names
//! against a fake provider on localhost; no real provider is called.

mod common;

use std::sync::{Arc, Mutex};

use common::events::Events;
use common::http::{MockServer, Recorded, Reply};
use common::knowledge::user_creates;
use common::llm::{
    MODEL, chat, config, context_window, keep_all, links, mock_provider, person, prompt_id, step,
    summary,
};
use common::{DAY, ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::Curate;
use trama_core::jobs::{JobHandler, Runner, SharedLibrary, lock};
use trama_core::providers::MemorySecrets;
use trama_core::storage::*;
use trama_core::summary::Summarize;

const KEY: &str = "sk-test-curator-names-alike-0123";

/// What the fake model reads in the next meeting.
#[derive(Default)]
struct Reading {
    /// The people it names.
    people: Vec<Value>,
    /// The actions it finds.
    actions: Vec<Value>,
    /// The project it assigns the meeting to, surely.
    project: Option<&'static str>,
}

struct Setup {
    _dir: TempDir,
    library: SharedLibrary,
    runner: Runner,
    events: Events,
    reading: Arc<Mutex<Reading>>,
    week: Mutex<i64>,
}

fn fake_model(reading: &Arc<Mutex<Reading>>) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    let reading = Arc::clone(reading);
    move |request: &Recorded| {
        let reading = reading.lock().unwrap();
        match step(request).as_str() {
            "meeting_summary" => summary(),
            "assignment" => {
                let rows: Vec<Value> = reading
                    .project
                    .map(|name| {
                        json!({"project_id": prompt_id(request, name), "confidence": 0.97,
                               "reason": "Il progetto è citato in modo esplicito."})
                    })
                    .into_iter()
                    .collect();
                chat(&json!({"assignments": rows, "decision_confidence": 0.9, "new_project": null}))
            }
            "extraction" => chat(&json!({
                "people": reading.people,
                "decisions": [],
                "actions": reading.actions,
                "requirements": [],
                "open_questions": []
            })),
            "filter" => keep_all(request),
            "linking" => links(&[]),
            other => panic!("unexpected request {other}"),
        }
    }
}

impl Setup {
    fn new() -> (MockServer, Self) {
        let reading = Arc::new(Mutex::new(Reading::default()));
        let server = MockServer::start_with(fake_model(&reading));
        let (dir, _clock, mut library) = library();
        let secrets = Arc::new(MemorySecrets::new());
        let provider = mock_provider(
            &mut library,
            &secrets,
            &server,
            KEY,
            &[MODEL],
            context_window(100_000),
        );
        for task in [ModelTask::Summary, ModelTask::Extraction] {
            library.set_task_model(task, provider.id, MODEL).unwrap();
        }
        let library = Arc::new(Mutex::new(library));
        let handlers: Vec<Arc<dyn JobHandler>> = vec![
            Arc::new(Summarize::new(secrets.clone(), config())),
            Arc::new(Curate::new(secrets, config()).with_utc_offset(|_| 60)),
        ];
        let (sink, events) = Events::sink();
        let runner = Runner::start(Arc::clone(&library), handlers, sink);
        let setup = Self {
            _dir: dir,
            library,
            runner,
            events,
            reading,
            week: Mutex::new(0),
        };
        (server, setup)
    }

    fn lib(&self) -> std::sync::MutexGuard<'_, Library> {
        lock(&self.library)
    }

    /// A new meeting of these lines, read with what `reading` says; its id.
    #[track_caller]
    fn read(&self, lines: &[&str], reading: Reading) -> Id {
        *self.reading.lock().unwrap() = reading;
        let id = {
            let mut week = self.week.lock().unwrap();
            *week += 1;
            let mut library = self.lib();
            let id = library
                .create_meeting("it", ManualClock::START + *week * 7 * DAY)
                .unwrap()
                .id;
            let segments: Vec<NewSegment> = lines
                .iter()
                .enumerate()
                .map(|(i, text)| NewSegment {
                    role: Role::Others,
                    start_ms: i as i64 * 10_000,
                    end_ms: i as i64 * 10_000 + 8_000,
                    text: (*text).into(),
                })
                .collect();
            library
                .add_transcription(id, "fake-engine", &segments)
                .unwrap();
            id
        };
        self.runner.enqueue(JobKind::Summarize, id).unwrap();
        assert_eq!(self.events.curation_settles().state, JobState::Done);
        id
    }
}

fn known(library: &mut Library, name: &str) -> Id {
    user_creates(library, TargetKind::Person, json!({ "name": name }))
}

/// A known person who owns an action of `project`: someone of that project.
fn known_in(library: &mut Library, name: &str, project: Id) -> Id {
    let id = known(library, name);
    user_creates(
        library,
        TargetKind::Item,
        json!({"kind": "action", "text": format!("Rivedere il piano con {name}"),
               "state": "open", "project_id": project.to_string(), "owner_id": id.to_string()}),
    );
    id
}

fn project(library: &mut Library, name: &str) -> Id {
    user_creates(library, TargetKind::Project, json!({ "name": name }))
}

fn action(text: &str, owner: &str, evidence: &str) -> Value {
    json!({"text": text, "owner": owner, "status": "open", "due_on": null, "evidence": evidence,
           "confidence": 0.95, "project": null})
}

fn same_person(library: &Library) -> Vec<Doubt> {
    library
        .open_doubts()
        .unwrap()
        .into_iter()
        .filter(|d| d.kind == DoubtKind::SamePerson)
        .collect()
}

fn named(library: &Library, name: &str) -> Vec<Person> {
    library
        .people()
        .unwrap()
        .into_iter()
        .filter(|p| p.name == name)
        .collect()
}

const MARKO: &str = "Marko Bellini prepara la stima per il pilota entro venerdì.";

/// "Marko Bellini" is Marco Bellini heard otherwise: a new person, whose action stays
/// theirs, and a doubt with the quote. Yes merges them, and a later meeting that says the
/// name finds Marco Bellini, with no question.
#[test]
fn a_name_heard_otherwise_asks_whether_it_is_the_known_person() {
    let (_server, setup) = Setup::new();
    let marco = known(&mut setup.lib(), "Marco Bellini");
    let reading = || Reading {
        people: vec![person("Marko Bellini", "Marko Bellini prepara la stima")],
        actions: vec![action(
            "Preparare la stima per il pilota",
            "Marko Bellini",
            "prepara la stima per il pilota",
        )],
        project: None,
    };
    setup.read(&[MARKO], reading());

    let doubt = {
        let library = setup.lib();
        let marko = named(&library, "Marko Bellini");
        assert_eq!(marko.len(), 1);
        let doubts = same_person(&library);
        assert_eq!(doubts.len(), 1, "{doubts:#?}");
        let doubt = &doubts[0];
        assert_eq!(doubt.question.proposal, format!("person:{marco}"));
        let keys: Vec<&str> = doubt
            .question
            .options
            .iter()
            .map(|o| o.key.as_str())
            .collect();
        assert_eq!(keys, [format!("person:{marco}").as_str(), "no"]);
        assert_eq!(doubt.evidence[0].quote, "Marko Bellini prepara la stima");
        let change = &doubt.question.options[0].changes[0];
        assert_eq!(change.operation, Operation::Merge);
        assert_eq!(change.target_id, Some(marko[0].id));
        // What the meeting says is kept, with the new person: the answer places it.
        let actions = library
            .items(&ItemFilter {
                kind: Some(ItemKind::Action),
                ..ItemFilter::default()
            })
            .unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].item.owner_id, Some(marko[0].id));
        doubt.id
    };

    setup
        .lib()
        .answer_doubt(doubt, DoubtAnswer::choose(format!("person:{marco}")))
        .unwrap();
    assert!(named(&setup.lib(), "Marko Bellini").is_empty());

    let later = setup.read(&[MARKO], reading());
    let library = setup.lib();
    assert!(same_person(&library).is_empty());
    assert!(named(&library, "Marko Bellini").is_empty());
    assert_eq!(library.source_people(later).unwrap(), vec![marco]);
}

/// A first name alone is asked about only for a known person of a project of the
/// meeting: "Federica" for Federico Neri of Orsa, in an Orsa meeting; not in a meeting of
/// no project.
#[test]
fn a_first_name_alone_is_asked_about_for_someone_of_the_same_project() {
    for (project, asked) in [(None, false), (Some("Orsa"), true)] {
        let (_server, setup) = Setup::new();
        let federico = {
            let mut library = setup.lib();
            let orsa = self::project(&mut library, "Orsa");
            known_in(&mut library, "Federico Neri", orsa)
        };
        setup.read(
            &["Federica dice che il fornitore conferma la data."],
            Reading {
                people: vec![person("Federica", "Federica dice")],
                actions: vec![],
                project,
            },
        );
        let library = setup.lib();
        assert_eq!(named(&library, "Federica").len(), 1);
        let doubts = same_person(&library);
        assert_eq!(doubts.len(), usize::from(asked), "{project:?}: {doubts:#?}");
        if asked {
            assert_eq!(doubts[0].question.proposal, format!("person:{federico}"));
        }
    }
}

/// Close but not asked: another first name with the same surname, a word only spelled
/// alike for someone of no project of the meeting, a name close to two people, and two
/// names alike said in the same meeting.
#[test]
fn names_close_but_not_one_known_persons_are_not_asked_about() {
    let (_server, setup) = Setup::new();
    {
        let mut library = setup.lib();
        known(&mut library, "Marco Rossi");
        known(&mut library, "Luca Galli");
        known(&mut library, "Chiara Villa");
        known(&mut library, "Chiara Vela");
    }
    setup.read(
        &["Marta Rossi, Luca Gallo e Chiara Vila; Marina Rossetti e Martina Rosati sono nuove."],
        Reading {
            people: vec![
                person("Marta Rossi", "Marta Rossi"),
                person("Luca Gallo", "Luca Gallo"),
                person("Chiara Vila", "Chiara Vila"),
                person("Marina Rossetti", "Marina Rossetti"),
                person("Martina Rosati", "Martina Rosati"),
            ],
            actions: vec![],
            project: None,
        },
    );
    let library = setup.lib();
    assert!(
        same_person(&library).is_empty(),
        "{:#?}",
        same_person(&library)
    );
    for name in [
        "Marta Rossi",
        "Luca Gallo",
        "Chiara Vila",
        "Marina Rossetti",
        "Martina Rosati",
    ] {
        assert_eq!(named(&library, name).len(), 1, "{name}");
    }
}

/// The user said "Marko Bellini" is not Marco Bellini, then removed that person: a later
/// meeting that says the name again makes a new person, and does not ask again.
#[test]
fn a_name_the_user_said_is_someone_else_is_not_asked_about_again() {
    let (_server, setup) = Setup::new();
    known(&mut setup.lib(), "Marco Bellini");
    let reading = || Reading {
        people: vec![person("Marko Bellini", "Marko Bellini prepara la stima")],
        actions: vec![],
        project: None,
    };
    setup.read(&[MARKO], reading());
    {
        let mut library = setup.lib();
        let doubts = same_person(&library);
        assert_eq!(doubts.len(), 1);
        library
            .answer_doubt(doubts[0].id, DoubtAnswer::choose("no"))
            .unwrap();
        // "No" keeps both.
        let marko = named(&library, "Marko Bellini");
        assert_eq!(marko.len(), 1);
        library
            .apply_change(NewChange::remove(
                Actor::User,
                TargetKind::Person,
                marko[0].id,
            ))
            .unwrap();
    }

    setup.read(&[MARKO], reading());
    let library = setup.lib();
    assert!(same_person(&library).is_empty());
    assert_eq!(named(&library, "Marko Bellini").len(), 1);
}
