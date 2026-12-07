//! Placing the items of a source with several projects (#335): a source that an answer,
//! or the user, leaves with two or more projects has its items without a project read
//! again, and each goes to the project it is about, in silence. The runner, the `curate`
//! job and a fake provider on localhost; synthetic projects and notes only, no real
//! provider is called.

#[path = "../common/mod.rs"]
mod common;
mod full_run;
mod reads;
mod triggers;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::events::Events;
use common::http::{MockServer, Recorded, Reply};
use common::knowledge::{fields, note, proposed, quote, quote_as, user_creates};
use common::llm::{
    MODEL, chat, chat_reply, config, context_window, mock_provider, prompt_id, step, user,
};
use common::{MINUTE, ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::Curate;
use trama_core::jobs::{Runner, SharedLibrary, lock};
use trama_core::knowledge::edits;
use trama_core::providers::MemorySecrets;
use trama_core::storage::*;

const KEY: &str = "sk-test-placement-0123";
const PATIENCE: Duration = Duration::from_secs(15);

/// What the fake model says about an item.
#[derive(Clone, Copy)]
enum Says {
    /// The project called so, by the id the prompt gives it.
    Project(&'static str, f64),
    /// This id, as written.
    Id(&'static str, f64),
    /// None.
    Null(f64),
}

/// A fake model that places the items by their text, after `table`; an item not in it
/// gets no project. Any other request is refused.
fn placer(table: Vec<(&'static str, Says)>) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    move |request| {
        if step(request) != "placement" {
            return Reply::json(500, "{}");
        }
        let items: Value =
            serde_json::from_str(user(request).strip_prefix("ITEMS\n").unwrap()).unwrap();
        let rows: Vec<Value> = items
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                let text = item["text"].as_str().unwrap();
                let says = table
                    .iter()
                    .find(|(t, _)| *t == text)
                    .map_or(Says::Null(0.9), |(_, says)| *says);
                let (project, confidence) = match says {
                    // A project the source no longer has: none.
                    Says::Project(name, c) if !listed_project(request, name) => (Value::Null, c),
                    Says::Project(name, c) => (json!(prompt_id(request, name)), c),
                    Says::Id(id, c) => (json!(id), c),
                    Says::Null(c) => (Value::Null, c),
                };
                json!({"id": item["id"], "project_id": project, "confidence": confidence})
            })
            .collect();
        chat(&json!({ "items": rows }))
    }
}

/// Whether the request lists the project called `name`.
fn listed_project(request: &Recorded, name: &str) -> bool {
    common::llm::system(request)
        .lines()
        .any(|l| l.starts_with("- p") && l.contains(&format!(": {name}")))
}

/// The texts of the items a placement request lists.
fn listed(request: &Recorded) -> Vec<String> {
    let items: Value =
        serde_json::from_str(user(request).strip_prefix("ITEMS\n").unwrap()).unwrap();
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["text"].as_str().unwrap().to_owned())
        .collect()
}

/// A library whose `extraction` task uses the fake model, or has none.
struct Setup {
    _dir: TempDir,
    clock: ManualClock,
    library: SharedLibrary,
    secrets: Arc<MemorySecrets>,
    server: MockServer,
}

impl Setup {
    fn new(server: MockServer) -> Self {
        Self::with(server, true)
    }

    fn with(server: MockServer, with_model: bool) -> Self {
        let (dir, clock, mut library) = library();
        let secrets = Arc::new(MemorySecrets::new());
        if with_model {
            let provider = mock_provider(
                &mut library,
                &secrets,
                &server,
                KEY,
                &[MODEL],
                context_window(100_000),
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
            server,
        }
    }

    fn lib(&self) -> std::sync::MutexGuard<'_, Library> {
        lock(&self.library)
    }

    fn start(&self) -> (Runner, Events) {
        let (sink, events) = Events::sink();
        let handler = Curate::new(self.secrets.clone(), config());
        let runner = Runner::start(Arc::clone(&self.library), vec![Arc::new(handler)], sink);
        (runner, events)
    }

    /// Starts a runner, lets it do what is due, and stops it.
    fn settle(&self) {
        let (runner, _events) = self.start();
        assert!(runner.wait_idle(PATIENCE));
        runner.stop();
    }

    fn requests(&self) -> Vec<Recorded> {
        self.server.requests()
    }

    /// The model recorded on a change, which the library does not read back.
    fn change_model(&self, change: Id) -> Option<String> {
        let database = self.lib().root().join(DATABASE_FILE);
        rusqlite::Connection::open(database)
            .unwrap()
            .query_row(
                "SELECT model FROM change WHERE id = ?1",
                [change.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }
}

fn project(library: &mut Library, name: &str, description: &str) -> Id {
    user_creates(
        library,
        TargetKind::Project,
        json!({"name": name, "description": description}),
    )
}

/// An item first said in `version`, quoting `text`, without a project.
fn item(library: &mut Library, version: &Version, kind: &str, text: &str) -> Id {
    library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": kind, "text": text})),
            )
            .with_evidence(vec![quote_as(version, EvidenceRole::Opened, text)]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

/// Marks the version as read by the curator.
fn read(library: &mut Library, version: &Version) {
    let curation = library
        .start_curation(version.id, None, MODEL, "curator-v6")
        .unwrap();
    library
        .finish_curation(curation.id, CurationState::Done)
        .unwrap();
}

fn project_of(library: &Library, item: Id) -> Option<Id> {
    library.item(item).unwrap().item.project_id
}

/// The change by the curator that gave the item a project.
fn placement(library: &Library, item: Id) -> Change {
    library
        .history(TargetKind::Item, item)
        .unwrap()
        .into_iter()
        .find(|c| {
            c.actor == Actor::Curator
                && c.operation == Operation::Update
                && c.after.contains_key("project_id")
        })
        .expect("the item was placed")
}

/// A note read by the curator, in the projects Orion and Vega, which the user gave it
/// before the items were found (so they did not follow a single project), with an item
/// for each of `texts`, without a project: what a library may hold before the fix.
struct TwoProjects {
    orion: Id,
    vega: Id,
    source: Id,
    items: Vec<Id>,
}

const SLIDES: &str = "Send the slides to the client";
const LOGO: &str = "Draw the new logo";

fn two_projects(library: &mut Library, texts: &[&str]) -> TwoProjects {
    let orion = project(library, "Orion", "The client portal");
    let vega = project(library, "Vega", "The new brand");
    let (source, version) = note(library, &format!("{}.", texts.join(". ")));
    library.assign_source_project_for_test(source.id, orion);
    library.assign_source_project_for_test(source.id, vega);
    let items = texts
        .iter()
        .map(|text| item(library, &version, "action", text))
        .collect();
    read(library, &version);
    TwoProjects {
        orion,
        vega,
        source: source.id,
        items,
    }
}

/// Assigns as the user does from the source's page.
trait AssignForTest {
    fn assign_source_project_for_test(&mut self, source: Id, project: Id) -> Option<Change>;
}

impl AssignForTest for Library {
    fn assign_source_project_for_test(&mut self, source: Id, project: Id) -> Option<Change> {
        edits::assign(self, source, project).unwrap()
    }
}
