//! Pins the payload of every read model the knowledge screens show, on one fixture library
//! with merged, removed, archived, trashed, confident and less certain records (#230).
//!
//! The payloads are compared with `tests/golden/views.json`, ids replaced by names. The
//! file was written by the desktop shell's read models before they moved to the core, and
//! the core's give the same payloads. `TRAMA_UPDATE_GOLDEN=1` writes the file again.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use serde_json::{Value, json};
use trama_core::knowledge::edits;
use trama_core::knowledge::views::{history, home, lists, pages, search, source, trash};
use trama_core::storage::{
    Actor, CatalogEntry, Clock, CurationState, EvidenceRole, Fields, Id, JOB_ERROR_BUDGET_EXCEEDED,
    JOB_ERROR_NO_MODEL, JOB_WAITS_FOR_USER, JobKind, Library, ModelTask, NewChange, NewEvidence,
    NewPageVersion, NewProvider, NewSegment, PageCitation, PageSubject, ProjectFilter, Role,
    TargetKind, Timestamp, Version,
};

/// The fixture's start: every timestamp follows from it.
const T0: Timestamp = 1_800_000_000_000;

/// A clock that moves a minute at each reading: the fixture's timestamps are the same at
/// every run.
struct Ticking(Arc<AtomicI64>);

impl Clock for Ticking {
    fn now(&self) -> Timestamp {
        self.0.fetch_add(60_000, Ordering::SeqCst)
    }
}

fn fields(value: Value) -> Fields {
    match value {
        Value::Object(map) => map,
        _ => panic!("fields are an object"),
    }
}

/// The library and the names of its records.
pub struct Fixture {
    pub _dir: tempfile::TempDir,
    pub library: Library,
    pub names: HashMap<Id, String>,
    pub ids: HashMap<&'static str, Id>,
    pub now: Timestamp,
}

impl Fixture {
    pub fn id(&self, name: &str) -> Id {
        self.ids[name]
    }
}

struct Builder {
    library: Library,
    ids: HashMap<&'static str, Id>,
}

impl Builder {
    fn id(&self, name: &str) -> Id {
        self.ids[name]
    }

    fn name(&mut self, name: &'static str, id: Id) -> Id {
        self.ids.insert(name, id);
        id
    }

    fn create(&mut self, name: &'static str, actor: Actor, kind: TargetKind, values: Value) -> Id {
        let id = self
            .library
            .apply_change(NewChange::create(actor, kind, fields(values)))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        self.name(name, id)
    }

    fn create_with(&mut self, name: &'static str, change: NewChange) -> Id {
        let id = self
            .library
            .apply_change(change)
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        self.name(name, id)
    }

    fn update(&mut self, actor: Actor, kind: TargetKind, id: Id, values: Value) {
        self.library
            .apply_change(NewChange::update(actor, kind, id, fields(values)))
            .unwrap();
    }

    fn remove(&mut self, kind: TargetKind, id: Id) {
        self.library
            .apply_change(NewChange::remove(Actor::User, kind, id))
            .unwrap();
    }

    fn meeting(&mut self, name: &'static str, at: Timestamp, lines: &[&str]) -> Version {
        let source = self.library.create_meeting("en", at).unwrap();
        self.name(name, source.id);
        let segments: Vec<NewSegment> = lines
            .iter()
            .enumerate()
            .map(|(i, text)| NewSegment {
                role: Role::Others,
                start_ms: 60_000 * (i as i64 + 1),
                end_ms: 60_000 * (i as i64 + 1) + 900,
                text: (*text).to_owned(),
            })
            .collect();
        self.library
            .complete_transcription(source.id, "test", &segments)
            .unwrap()
    }

    fn said(&self, version: &Version, line: usize, role: EvidenceRole) -> NewEvidence {
        let segment = &self.library.segments(version.id).unwrap()[line];
        NewEvidence {
            role,
            version_id: version.id,
            segment_id: Some(segment.id),
            recording_note_id: None,
            char_start: None,
            char_end: None,
            quote: segment.text.clone(),
        }
    }
}

/// The fixture library.
pub fn fixture() -> Fixture {
    let dir = tempfile::TempDir::new().unwrap();
    let clock = Ticking(Arc::new(AtomicI64::new(T0)));
    let library = Library::open_with_clock(dir.path(), Box::new(clock)).unwrap();
    let mut b = Builder {
        library,
        ids: HashMap::new(),
    };

    // The user, with a name.
    let me = b.library.me().unwrap().id;
    b.name("me", me);
    edits::update_person(&mut b.library, me, Some("Sara Conti"), None).unwrap();

    // Projects: one live, one merged into it, one archived, one removed, one never used.
    let atlas = b.create(
        "atlas",
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas", "icon": "globe-hemisphere-west", "color": "pc1",
               "aliases": ["Portal"]}),
    );
    let sso = b.create(
        "sso",
        Actor::User,
        TargetKind::Project,
        json!({"name": "SSO login", "aliases": ["Login"]}),
    );
    let old = b.create(
        "old",
        Actor::User,
        TargetKind::Project,
        json!({"name": "Old archive"}),
    );
    b.update(
        Actor::User,
        TargetKind::Project,
        old,
        json!({"archived_at": T0}),
    );
    let gone = b.create(
        "gone",
        Actor::Curator,
        TargetKind::Project,
        json!({"name": "Gone"}),
    );
    b.create(
        "quiet",
        Actor::User,
        TargetKind::Project,
        json!({"name": "Quiet", "color": "pc4"}),
    );

    // Sources: two meetings, a note, a meeting that goes to the trash.
    let kickoff = b.meeting(
        "kickoff",
        T0 + 3_600_000,
        &[
            "Hello everyone",
            "We go with OAuth",
            "Marco sends the keys",
            "Giulia agrees",
        ],
    );
    let note = b
        .library
        .add_recording_note(b.ids["kickoff"], 30_000, "Which budget?")
        .unwrap();
    let review = b.meeting(
        "review",
        T0 + 7_200_000,
        &["G. Rossi objects", "The keys are sent"],
    );
    let trashed = b.meeting(
        "trashed",
        T0 + 10_800_000,
        &["Only here: call the vendor", "Giulia joins"],
    );
    let body = "Roles\n\nNo local passwords: only the company SSO.";
    let roles = b.library.create_note("Roles", body).unwrap().id;
    b.name("roles", roles);
    let roles_version = b.library.seal_current_version(roles).unwrap().unwrap();
    b.library.create_note("", "# Draft\n\nFirst line").unwrap();

    let (kickoff_id, review_id, trashed_id) = (b.ids["kickoff"], b.ids["review"], b.ids["trashed"]);
    for (source, project, confidence) in [
        (kickoff_id, atlas, Some(0.9)),
        (trashed_id, atlas, Some(0.8)),
        (roles, old, Some(0.7)),
        (kickoff_id, gone, Some(0.6)),
    ] {
        b.library
            .apply_change(NewChange::assign(
                Actor::Curator,
                source,
                project,
                confidence,
            ))
            .unwrap();
    }
    edits::assign(&mut b.library, review_id, sso).unwrap();
    b.remove(TargetKind::Project, gone);

    // People: mentioned, merged, removed, never quoted.
    let mention = b.said(&kickoff, 3, EvidenceRole::Mentioned);
    let giulia = b.create_with(
        "giulia",
        NewChange::create(
            Actor::Curator,
            TargetKind::Person,
            fields(json!({"name": "Giulia Rossi", "role": "Acme"})),
        )
        .with_evidence(vec![mention]),
    );
    let mention = b.said(&review, 0, EvidenceRole::Mentioned);
    let g_rossi = b.create_with(
        "g_rossi",
        NewChange::create(
            Actor::Curator,
            TargetKind::Person,
            fields(json!({"name": "G. Rossi"})),
        )
        .with_evidence(vec![mention]),
    );
    let mention = b.said(&kickoff, 2, EvidenceRole::Mentioned);
    let marco = b.create_with(
        "marco",
        NewChange::create(
            Actor::Curator,
            TargetKind::Person,
            fields(json!({"name": "Marco Bassi"})),
        )
        .with_evidence(vec![mention]),
    );
    let mention = b.said(&trashed, 1, EvidenceRole::Mentioned);
    let removed = b.create_with(
        "removed_person",
        NewChange::create(
            Actor::Curator,
            TargetKind::Person,
            fields(json!({"name": "Removed Person"})),
        )
        .with_evidence(vec![mention]),
    );
    b.remove(TargetKind::Person, removed);
    let mention = b.said(&trashed, 1, EvidenceRole::Mentioned);
    b.library
        .apply_change(
            NewChange::update(
                Actor::Curator,
                TargetKind::Person,
                giulia,
                fields(json!({"role": "Acme legal"})),
            )
            .with_evidence(vec![mention]),
        )
        .unwrap();
    b.create(
        "unrelated",
        Actor::User,
        TargetKind::Person,
        json!({"name": "Unrelated"}),
    );

    // Items, from one run of the curator on the kickoff: confident and less certain.
    let run = b
        .library
        .start_curation(kickoff.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    let quote = b.said(&kickoff, 0, EvidenceRole::Opened);
    let d_old = b.create_with(
        "d_old",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(
                json!({"kind": "decision", "text": "Passwords for the portal",
                          "project_id": atlas.to_string()}),
            ),
        )
        .with_evidence(vec![quote])
        .from_curation(run, 0.95),
    );
    let quote = b.said(&kickoff, 1, EvidenceRole::Opened);
    let d_oauth = b.create_with(
        "d_oauth",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "decision", "text": "OAuth for the SSO",
                          "project_id": atlas.to_string(), "decided_on": "2027-01-10"})),
        )
        .with_evidence(vec![quote])
        .from_curation(run, 0.95),
    );
    b.update(
        Actor::Curator,
        TargetKind::Item,
        d_old,
        json!({"state": "replaced", "replaced_by_id": d_oauth.to_string()}),
    );
    let opened = b.said(&kickoff, 2, EvidenceRole::Opened);
    let updated = b.said(&review, 1, EvidenceRole::Updated);
    let a_keys = b.create_with(
        "a_keys",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "action", "text": "Send the keys",
                          "project_id": atlas.to_string(), "owner_id": marco.to_string(),
                          "due_on": "2027-02-01"})),
        )
        .with_evidence(vec![opened, updated])
        .from_curation(run, 0.9),
    );
    let quote = b.said(&trashed, 0, EvidenceRole::Opened);
    let a_vendor = b.create_with(
        "a_vendor",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "action", "text": "Maybe call the vendor",
                          "project_id": atlas.to_string(), "owner_id": g_rossi.to_string()})),
        )
        .with_evidence(vec![quote])
        .from_curation(run, 0.4),
    );
    let passage = "No local passwords: only the company SSO.";
    let start = u32::try_from(body.find(passage).unwrap()).unwrap();
    let end = start + u32::try_from(passage.len()).unwrap();
    b.create_with(
        "r_sso",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(
                json!({"kind": "requirement", "text": "Perhaps company SSO only",
                          "project_id": atlas.to_string()}),
            ),
        )
        .with_evidence(vec![NewEvidence {
            role: EvidenceRole::Opened,
            version_id: roles_version.id,
            segment_id: None,
            recording_note_id: None,
            char_start: Some(start),
            char_end: Some(end),
            quote: passage.to_owned(),
        }])
        .from_curation(run, 0.5),
    );
    b.create_with(
        "q_budget",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(
                json!({"kind": "open_question", "text": "Which budget for the launch?",
                          "project_id": atlas.to_string()}),
            ),
        )
        .with_evidence(vec![NewEvidence {
            role: EvidenceRole::Opened,
            version_id: kickoff.id,
            segment_id: None,
            recording_note_id: Some(note.id),
            char_start: None,
            char_end: None,
            quote: "Which budget?".to_owned(),
        }])
        .from_curation(run, 0.85),
    );
    b.library.finish_curation(run, CurationState::Done).unwrap();
    let removed_item = b.create(
        "removed_item",
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "decision", "text": "A removed decision", "project_id": atlas.to_string()}),
    );
    b.remove(TargetKind::Item, removed_item);
    b.create(
        "r_company",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "requirement", "text": "Company accounts only", "project_id": sso.to_string()}),
    );
    let a_room = b.create(
        "a_room",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "action", "text": "Book the room", "project_id": atlas.to_string(),
               "owner_id": me.to_string()}),
    );
    edits::close_action(&mut b.library, a_room, true).unwrap();
    b.create(
        "a_contract",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "action", "text": "Send the contract", "owner_id": giulia.to_string()}),
    );
    b.create(
        "q_orphan",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "open_question", "text": "Who keeps the keys?"}),
    );

    // Notes to the curator, then the merges.
    let change = edits::add_note(
        &mut b.library,
        TargetKind::Project,
        atlas,
        "Ask about budget",
    )
    .unwrap();
    b.name("note_atlas", change.target_id);
    let change =
        edits::add_note(&mut b.library, TargetKind::Item, a_keys, "Keys for staging").unwrap();
    b.name("note_keys", change.target_id);
    let change =
        edits::add_note(&mut b.library, TargetKind::Person, giulia, "Prefers mail").unwrap();
    b.name("note_giulia", change.target_id);
    edits::merge_project(&mut b.library, sso, atlas).unwrap();
    edits::merge_person(&mut b.library, g_rossi, giulia).unwrap();

    // The overview of Atlas: two versions, the second citing the trashed meeting too.
    let page = b
        .library
        .page_for(PageSubject::Project, atlas)
        .unwrap()
        .unwrap();
    b.name("page_atlas", page.id);
    let keys_quote = b.library.item(a_keys).unwrap().evidence[0].id;
    let first = b
        .library
        .add_page_version(
            page.id,
            &NewPageVersion {
                body: format!(
                    "## state\nKeys pending. [evidence:{keys_quote}]\n\
                     ## goal\nAtlas is a portal. [item:{d_oauth}]\n"
                ),
                language: "en".into(),
                model: "strong".into(),
                prompt_version: "pages-v1".into(),
                sections: Default::default(),
                citations: vec![
                    PageCitation::Item(d_oauth),
                    PageCitation::Evidence(keys_quote),
                ],
            },
        )
        .unwrap();
    b.name("page_v1", first.id);
    let second = b
        .library
        .add_page_version(
            page.id,
            &NewPageVersion {
                body: format!(
                    "## goal\nAtlas is a portal. [item:{d_oauth}]\n\
                     ## actions\nSomeone calls the vendor. [item:{a_vendor}]\n"
                ),
                language: "en".into(),
                model: "strong".into(),
                prompt_version: "pages-v1".into(),
                sections: Default::default(),
                citations: vec![PageCitation::Item(d_oauth), PageCitation::Item(a_vendor)],
            },
        )
        .unwrap();
    b.name("page_v2", second.id);

    // The trash, and a queued read of the review.
    b.library.trash(trashed_id).unwrap();
    b.library.enqueue_job(JobKind::Curate, review_id).unwrap();

    let now = b.library.now();
    let names = b
        .ids
        .iter()
        .map(|(name, id)| (*id, (*name).to_owned()))
        .collect();
    Fixture {
        _dir: dir,
        library: b.library,
        names,
        ids: b.ids,
        now,
    }
}

/// Replaces every id with its name in the fixture, or `#n` in order of appearance.
pub fn named(value: Value, names: &HashMap<Id, String>) -> Value {
    fn walk(value: Value, names: &HashMap<Id, String>, seen: &mut HashMap<Id, String>) -> Value {
        match value {
            Value::String(text) => match Id::parse_str(&text) {
                Ok(id) => {
                    let next = seen.len() + 1;
                    let name = names
                        .get(&id)
                        .cloned()
                        .unwrap_or_else(|| seen.entry(id).or_insert(format!("#{next}")).clone());
                    Value::String(name)
                }
                Err(_) => Value::String(text),
            },
            Value::Array(values) => Value::Array(
                values
                    .into_iter()
                    .map(|value| walk(value, names, seen))
                    .collect(),
            ),
            Value::Object(map) => Value::Object(
                map.into_iter()
                    .map(|(key, value)| (key, walk(value, names, seen)))
                    .collect(),
            ),
            other => other,
        }
    }
    walk(value, names, &mut HashMap::new())
}

/// A payload, or the error the command returns.
pub fn outcome<T: serde::Serialize, E: std::fmt::Display>(result: Result<T, E>) -> Value {
    match result {
        Ok(payload) => serde_json::to_value(payload).unwrap(),
        Err(code) => json!({ "error": code.to_string() }),
    }
}

/// Compares the payloads with the golden file, or writes it.
pub fn check_golden(path: &std::path::Path, payloads: Value) {
    let text = serde_json::to_string_pretty(&payloads).unwrap() + "\n";
    if std::env::var_os("TRAMA_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        return;
    }
    let golden = std::fs::read_to_string(path).expect("the golden file exists");
    let golden: Value = serde_json::from_str(&golden).unwrap();
    for (key, expected) in golden.as_object().unwrap() {
        assert_eq!(&payloads[key], expected, "payload {key}");
    }
    assert_eq!(payloads, golden);
}

#[test]
fn every_payload_the_knowledge_screens_show_is_pinned() {
    let f = fixture();
    let library = &f.library;
    let mut out = serde_json::Map::new();
    let mut put = |key: &str, value: Value| {
        out.insert(key.to_owned(), named(value, &f.names));
    };

    put("projects", outcome(lists::project_rows(library)));
    for name in ["atlas", "sso", "old", "gone", "quiet"] {
        put(
            &format!("project_page:{name}"),
            outcome(pages::project_page(library, f.id(name))),
        );
        put(
            &format!("project_history:{name}"),
            outcome(history::project_history(library, f.id(name))),
        );
    }
    put("people", outcome(lists::person_rows(library)));
    for name in [
        "me",
        "giulia",
        "g_rossi",
        "marco",
        "removed_person",
        "unrelated",
    ] {
        put(
            &format!("person_page:{name}"),
            outcome(pages::person_page(library, f.id(name))),
        );
        put(
            &format!("person_history:{name}"),
            outcome(history::person_history(library, f.id(name))),
        );
    }
    put("home", outcome(home::home(library, T0, f.now)));
    put(
        "home:next_week",
        outcome(home::home(
            library,
            f.now + 1,
            f.now + 8 * 24 * 60 * 60 * 1000,
        )),
    );
    for name in ["kickoff", "review", "trashed", "roles"] {
        put(
            &format!("source_knowledge:{name}"),
            outcome(source::source_knowledge(library, f.id(name))),
        );
    }
    for query in [
        "keys", "rossi", "portal", "budget", "oauth", "company", "who",
    ] {
        let results = library.search_knowledge(query, 10).unwrap();
        put(
            &format!("search:{query}"),
            outcome(search::knowledge_hits(library, &results)),
        );
    }
    put("trash", outcome(trash::trash_list(library)));
    for (name, filter) in [
        ("any", ProjectFilter::Any),
        ("atlas", ProjectFilter::In(f.id("atlas"))),
        ("sso", ProjectFilter::In(f.id("sso"))),
        ("old", ProjectFilter::In(f.id("old"))),
    ] {
        put(
            &format!("source_counts:{name}"),
            outcome(trash::source_counts(library, filter)),
        );
    }
    // The trash counted as the Trash filter lists it.
    assert_eq!(
        trash::source_counts(library, ProjectFilter::Any)
            .unwrap()
            .trash as usize,
        library.list_trash().unwrap().len()
    );
    put(
        "page_versions",
        outcome(pages::page_versions(library, f.id("page_atlas"))),
    );
    for name in ["page_v1", "page_v2"] {
        put(
            &format!("page_version:{name}"),
            outcome(pages::page_version(library, f.id(name))),
        );
    }

    let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/views.json");
    check_golden(&golden, Value::Object(out));
}

/// Opens the fixture's library: a ticking clock from [`T0`].
fn builder(dir: &tempfile::TempDir) -> Builder {
    let clock = Ticking(Arc::new(AtomicI64::new(T0)));
    Builder {
        library: Library::open_with_clock(dir.path(), Box::new(clock)).unwrap(),
        ids: HashMap::new(),
    }
}

/// The fixture with what the first one leaves out: names beyond ASCII, merges of more
/// than one step and into removed records, undone changes, every state of the curator
/// on a source, the overview being written or empty, items the user edited or moved,
/// and Home with more than 100 changes to fold.
pub fn edges() -> Fixture {
    let dir = tempfile::TempDir::new().unwrap();
    let mut b = builder(&dir);
    let me = b.library.me().unwrap().id;
    b.name("me", me);

    // Names beyond ASCII, in both cases.
    for (key, name) in [
        ("emile", "Émile"),
        ("elodie", "élodie"),
        ("zeta", "Zeta"),
        ("offnung", "Öffnung"),
    ] {
        b.create(
            key,
            Actor::User,
            TargetKind::Project,
            json!({ "name": name }),
        );
    }
    let v = b.meeting(
        "call",
        T0 + 1_000,
        &["Örn and öberg talk", "Åsa decides", "Émile ships", "Later"],
    );
    let call = b.id("call");
    for (key, name, line) in [("orn", "Örn", 0), ("oberg", "öberg", 0), ("asa", "Åsa", 1)] {
        let quote = b.said(&v, line, EvidenceRole::Mentioned);
        b.create_with(
            key,
            NewChange::create(
                Actor::Curator,
                TargetKind::Person,
                fields(json!({ "name": name })),
            )
            .with_evidence(vec![quote]),
        );
    }
    for project in ["emile", "elodie"] {
        let project = b.id(project);
        b.library
            .apply_change(NewChange::assign(Actor::User, call, project, None))
            .unwrap();
    }
    let zeta = b.id("zeta");
    b.library
        .apply_change(NewChange::assign(Actor::Curator, call, zeta, Some(0.9)))
        .unwrap();

    // The curator's read of the call: two confident items, then more than a Home page of
    // less certain ones.
    let run = b
        .library
        .start_curation(v.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    let quote = b.said(&v, 2, EvidenceRole::Opened);
    let (emile, orn) = (b.id("emile"), b.id("orn"));
    b.create_with(
        "sure_action",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "action", "text": "Émile ships the build",
                          "project_id": emile.to_string(), "owner_id": orn.to_string()})),
        )
        .with_evidence(vec![quote])
        .from_curation(run, 0.95),
    );
    let quote = b.said(&v, 1, EvidenceRole::Opened);
    let elodie = b.id("elodie");
    b.create_with(
        "sure_decision",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "decision", "text": "Åsa's way",
                          "project_id": elodie.to_string()})),
        )
        .with_evidence(vec![quote])
        .from_curation(run, 0.95),
    );
    for i in 0..105 {
        b.library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(
                        json!({"kind": "open_question", "text": format!("Maybe {i}?"),
                                  "project_id": zeta.to_string()}),
                    ),
                )
                .from_curation(run, 0.3),
            )
            .unwrap();
    }
    b.library.finish_curation(run, CurationState::Done).unwrap();

    // Items the user edited, and moved to another project.
    let sure_action = b.id("sure_action");
    b.update(
        Actor::User,
        TargetKind::Item,
        sure_action,
        json!({"text": "Émile ships the build, edited"}),
    );
    let (sure_decision, offnung) = (b.id("sure_decision"), b.id("offnung"));
    b.update(
        Actor::User,
        TargetKind::Item,
        sure_decision,
        json!({"project_id": offnung.to_string()}),
    );

    // Merges of two steps, for projects and people.
    for key in ["chain_a", "chain_b", "chain_c"] {
        b.create(
            key,
            Actor::User,
            TargetKind::Project,
            json!({ "name": key }),
        );
    }
    let chain_a = b.id("chain_a");
    b.create(
        "chain_item",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "requirement", "text": "Kept through the chain",
               "project_id": chain_a.to_string()}),
    );
    let (chain_b, chain_c) = (b.id("chain_b"), b.id("chain_c"));
    edits::merge_project(&mut b.library, chain_a, chain_b).unwrap();
    edits::merge_project(&mut b.library, chain_b, chain_c).unwrap();
    for key in ["pa", "pb", "pc"] {
        b.create(key, Actor::User, TargetKind::Person, json!({ "name": key }));
    }
    let pa = b.id("pa");
    b.create(
        "pa_action",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "action", "text": "Owned through the chain",
               "owner_id": pa.to_string()}),
    );
    let (pb, pc) = (b.id("pb"), b.id("pc"));
    edits::merge_person(&mut b.library, pa, pb).unwrap();
    edits::merge_person(&mut b.library, pb, pc).unwrap();

    // Merged into a record removed since.
    for key in ["into_gone_from", "into_gone"] {
        b.create(
            key,
            Actor::User,
            TargetKind::Project,
            json!({ "name": key }),
        );
    }
    let (into_gone_from, into_gone) = (b.id("into_gone_from"), b.id("into_gone"));
    edits::merge_project(&mut b.library, into_gone_from, into_gone).unwrap();
    b.remove(TargetKind::Project, into_gone);
    for key in ["q_from", "q_gone"] {
        b.create(key, Actor::User, TargetKind::Person, json!({ "name": key }));
    }
    let (q_from, q_gone) = (b.id("q_from"), b.id("q_gone"));
    edits::merge_person(&mut b.library, q_from, q_gone).unwrap();
    b.remove(TargetKind::Person, q_gone);

    // Undone: an edit of an item, and a merge.
    b.create(
        "undone_item",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "decision", "text": "Before", "project_id": emile.to_string()}),
    );
    let undone_item = b.id("undone_item");
    let edit = b
        .library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            undone_item,
            fields(json!({"text": "After"})),
        ))
        .unwrap()
        .applied()
        .unwrap();
    b.library.undo_change(edit.id).unwrap();
    for key in ["m_from", "m_into"] {
        b.create(
            key,
            Actor::User,
            TargetKind::Project,
            json!({ "name": key }),
        );
    }
    let (m_from, m_into) = (b.id("m_from"), b.id("m_into"));
    let merge = edits::merge_project(&mut b.library, m_from, m_into).unwrap();
    b.library.undo_change(merge.id).unwrap();

    // Every state of the curator on a source.
    let read = |b: &mut Builder, name: &'static str| {
        b.meeting(name, T0 + 2_000, &["Hello"]);
        b.id(name)
    };
    let s = read(&mut b, "st_cancelled");
    let job = b.library.enqueue_job(JobKind::Curate, s).unwrap();
    b.library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    let version = b.library.current_version(s).unwrap().unwrap().id;
    let run = b
        .library
        .start_curation(version, Some(job.id), "model", "curator-v4")
        .unwrap();
    b.library.cancel_job(job.id).unwrap();
    b.library
        .finish_curation(run.id, CurationState::Failed)
        .unwrap();
    let s = read(&mut b, "st_failed");
    let version = b.library.current_version(s).unwrap().unwrap().id;
    let run = b
        .library
        .start_curation(version, None, "model", "curator-v4")
        .unwrap();
    b.library
        .finish_curation(run.id, CurationState::Failed)
        .unwrap();
    let s = read(&mut b, "st_stale");
    let version = b.library.current_version(s).unwrap().unwrap().id;
    let run = b
        .library
        .start_curation(version, None, "model", "curator-v4")
        .unwrap();
    b.library
        .finish_curation(run.id, CurationState::Done)
        .unwrap();
    b.library
        .add_transcription(
            s,
            "again",
            &[NewSegment {
                role: Role::Others,
                start_ms: 0,
                end_ms: 900,
                text: "Hello again".into(),
            }],
        )
        .unwrap();
    for (name, code) in [
        ("st_waiting", JOB_ERROR_NO_MODEL),
        ("st_paused", JOB_ERROR_BUDGET_EXCEEDED),
    ] {
        let s = read(&mut b, name);
        let job = b.library.enqueue_job(JobKind::Curate, s).unwrap();
        let claimed = b.library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        assert_eq!(claimed.id, job.id);
        b.library
            .pause_job(job.id, JOB_WAITS_FOR_USER, code, "waits")
            .unwrap();
    }
    let s = read(&mut b, "st_running");
    let job = b.library.enqueue_job(JobKind::Curate, s).unwrap();
    let claimed = b.library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    assert_eq!(claimed.id, job.id);
    let s = read(&mut b, "st_trashed");
    b.library.trash(s).unwrap();

    // A page writer: the pages waiting to be written say so, the others are empty.
    let provider = b
        .library
        .add_provider(&NewProvider {
            name: "Local".into(),
            base_url: "http://127.0.0.1:9/v1".into(),
            needs_key: false,
        })
        .unwrap();
    b.library
        .replace_catalog(
            provider.id,
            &[CatalogEntry {
                model_id: "strong".into(),
                limits: Default::default(),
            }],
        )
        .unwrap();
    b.library
        .set_task_model(ModelTask::PageWriting, provider.id, "strong")
        .unwrap();
    if let Some(page) = b.library.page_for(PageSubject::Project, offnung).unwrap() {
        b.library.take_page_stale(page.id).unwrap();
    }

    let now = b.library.now();
    let names = b
        .ids
        .iter()
        .map(|(name, id)| (*id, (*name).to_owned()))
        .collect();
    Fixture {
        _dir: dir,
        library: b.library,
        names,
        ids: b.ids,
        now,
    }
}

/// Every payload of the screens, for the projects and people named.
fn payloads(f: &Fixture, projects: &[&str], people: &[&str], sources: &[&str]) -> Value {
    let library = &f.library;
    let mut out = serde_json::Map::new();
    let mut put = |key: &str, value: Value| {
        out.insert(key.to_owned(), named(value, &f.names));
    };
    put("projects", outcome(lists::project_rows(library)));
    for name in projects {
        put(
            &format!("project_page:{name}"),
            outcome(pages::project_page(library, f.id(name))),
        );
        put(
            &format!("project_history:{name}"),
            outcome(history::project_history(library, f.id(name))),
        );
    }
    put("people", outcome(lists::person_rows(library)));
    for name in people {
        put(
            &format!("person_page:{name}"),
            outcome(pages::person_page(library, f.id(name))),
        );
        put(
            &format!("person_history:{name}"),
            outcome(history::person_history(library, f.id(name))),
        );
    }
    put("home", outcome(home::home(library, T0, f.now)));
    for name in sources {
        put(
            &format!("source_knowledge:{name}"),
            outcome(source::source_knowledge(library, f.id(name))),
        );
    }
    for query in ["émile", "orn", "OBERG", "edited", "chain", "maybe"] {
        let results = library.search_knowledge(query, 10).unwrap();
        put(
            &format!("search:{query}"),
            outcome(search::knowledge_hits(library, &results)),
        );
    }
    put("trash", outcome(trash::trash_list(library)));
    Value::Object(out)
}

#[test]
fn the_edge_cases_are_pinned() {
    let f = edges();
    let payloads = payloads(
        &f,
        &[
            "emile",
            "elodie",
            "zeta",
            "offnung",
            "chain_a",
            "chain_b",
            "chain_c",
            "into_gone_from",
            "into_gone",
            "m_from",
            "m_into",
        ],
        &[
            "me", "orn", "oberg", "asa", "pa", "pb", "pc", "q_from", "q_gone",
        ],
        &[
            "call",
            "st_cancelled",
            "st_failed",
            "st_stale",
            "st_waiting",
            "st_paused",
            "st_running",
            "st_trashed",
        ],
    );
    let golden =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/views_edges.json");
    check_golden(&golden, payloads);
}

#[test]
fn an_empty_library_is_pinned() {
    let dir = tempfile::TempDir::new().unwrap();
    let b = builder(&dir);
    let me = b.library.me().unwrap().id;
    let now = b.library.now();
    let f = Fixture {
        names: HashMap::from([(me, "me".to_owned())]),
        ids: HashMap::from([("me", me)]),
        library: b.library,
        _dir: dir,
        now,
    };
    let payloads = payloads(&f, &[], &["me"], &[]);
    let golden =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/views_empty.json");
    check_golden(&golden, payloads);
}
