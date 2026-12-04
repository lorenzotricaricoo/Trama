//! Pins the cards of the Doubts screen on one fixture library with every kind of doubt,
//! skipped ones, merged, removed and unknown records, quotes from a meeting, a note and a
//! source in the trash, and doubts without quotes (#230).
//!
//! The payloads are compared with `tests/golden/views_doubts.json`, ids replaced by names.
//! The file was written by the desktop shell's cards before they moved to the core, and
//! the core's give the same payloads. `TRAMA_UPDATE_GOLDEN=1` writes the file again.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use serde_json::{Value, json};
use trama_core::knowledge::views::doubts;
use trama_core::storage::{
    Actor, Clock, DoubtAnswer, DoubtKind, DoubtOption, DoubtQuestion, EvidenceRole, Fields, Id,
    Library, NewChange, NewDoubt, NewEvidence, NewSegment, Operation, ProposedChange, Role,
    TargetKind, Timestamp, Version,
};

const T0: Timestamp = 1_800_000_000_000;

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

fn proposed(
    operation: Operation,
    kind: TargetKind,
    id: Option<Id>,
    after: Value,
) -> ProposedChange {
    ProposedChange {
        operation,
        target_kind: kind,
        target_id: id,
        after: fields(after),
        evidence: vec![],
        depends_on: None,
        depends_on_id: None,
    }
}

fn option(key: &str, changes: Vec<ProposedChange>) -> DoubtOption {
    DoubtOption {
        key: key.to_owned(),
        changes,
    }
}

struct Builder {
    library: Library,
    ids: HashMap<String, Id>,
}

impl Builder {
    fn name(&mut self, name: &str, id: Id) -> Id {
        self.ids.insert(name.to_owned(), id);
        id
    }

    fn create(&mut self, name: &str, actor: Actor, kind: TargetKind, values: Value) -> Id {
        let id = self
            .library
            .apply_change(NewChange::create(actor, kind, fields(values)))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        self.name(name, id)
    }

    fn change(&mut self, change: NewChange) {
        self.library.apply_change(change).unwrap();
    }

    fn meeting(&mut self, name: &str, at: Timestamp, lines: &[&str]) -> Version {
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

    fn note(&mut self, name: &str, title: &str, body: &str) -> Version {
        let source = self.library.create_note(title, body).unwrap();
        self.name(name, source.id);
        self.library
            .seal_current_version(source.id)
            .unwrap()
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

    fn written(version: &Version, start: u32, end: u32, quote: &str) -> NewEvidence {
        NewEvidence {
            role: EvidenceRole::Mentioned,
            version_id: version.id,
            segment_id: None,
            recording_note_id: None,
            char_start: Some(start),
            char_end: Some(end),
            quote: quote.to_owned(),
        }
    }

    fn ask(
        &mut self,
        name: &str,
        kind: DoubtKind,
        curation_id: Option<Id>,
        options: Vec<DoubtOption>,
        evidence: Vec<NewEvidence>,
    ) -> Id {
        let id = self
            .library
            .add_doubt(NewDoubt {
                kind,
                curation_id,
                question: DoubtQuestion {
                    proposal: options[0].key.clone(),
                    confidence: Some(0.6),
                    options,
                },
                evidence,
            })
            .unwrap()
            .id;
        self.name(name, id)
    }
}

pub struct Fixture {
    pub _dir: tempfile::TempDir,
    pub library: Library,
    pub names: HashMap<Id, String>,
    pub ids: HashMap<String, Id>,
}

impl Fixture {
    pub fn id(&self, name: &str) -> Id {
        self.ids[name]
    }
}

/// The fixture: one doubt of every kind, and the cases around each.
pub fn fixture() -> Fixture {
    let dir = tempfile::TempDir::new().unwrap();
    let clock = Ticking(Arc::new(AtomicI64::new(T0)));
    let mut b = Builder {
        library: Library::open_with_clock(dir.path(), Box::new(clock)).unwrap(),
        ids: HashMap::new(),
    };
    let me = b.library.me().unwrap().id;
    b.name("me", me);

    // Projects: live, merged (two steps), removed, beyond ASCII.
    let vega = b.create("vega", Actor::User, TargetKind::Project, json!({"name": "Vega", "description": "The client portal", "icon": "rocket", "color": "pc2"}));
    let lyra = b.create(
        "lyra",
        Actor::Curator,
        TargetKind::Project,
        json!({"name": "Lyra"}),
    );
    let elan = b.create(
        "elan",
        Actor::User,
        TargetKind::Project,
        json!({"name": "Élan"}),
    );
    let old = b.create(
        "old",
        Actor::Curator,
        TargetKind::Project,
        json!({"name": "Old"}),
    );
    let older = b.create(
        "older",
        Actor::Curator,
        TargetKind::Project,
        json!({"name": "Older"}),
    );
    let gone = b.create(
        "gone",
        Actor::Curator,
        TargetKind::Project,
        json!({"name": "Gone"}),
    );
    b.change(NewChange::merge(
        Actor::User,
        TargetKind::Project,
        older,
        old,
    ));
    b.change(NewChange::merge(
        Actor::User,
        TargetKind::Project,
        old,
        vega,
    ));
    b.change(NewChange::remove(Actor::User, TargetKind::Project, gone));

    // People: live, merged, removed.
    let marco = b.create(
        "marco",
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Marco Bassi"}),
    );
    let marco_b = b.create(
        "marco_b",
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Marco B."}),
    );
    let giulia = b.create(
        "giulia",
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Giulia Rossi"}),
    );
    let g_rossi = b.create(
        "g_rossi",
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "G. Rossi"}),
    );
    let ex = b.create(
        "ex",
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Ex Colleague"}),
    );
    b.change(NewChange::merge(
        Actor::User,
        TargetKind::Person,
        g_rossi,
        giulia,
    ));
    b.change(NewChange::remove(Actor::User, TargetKind::Person, ex));

    // Sources: a meeting, two notes, a note that goes to the trash.
    let kickoff = b.meeting(
        "kickoff",
        T0 + 3_600_000,
        &[
            "We start Nova with the client",
            "Marco sends the keys",
            "The portal goes live",
        ],
    );
    let weekly = b.note(
        "weekly",
        "Weekly",
        "We start Nova with the client in January.",
    );
    let roadmap = b.note("roadmap", "", "Roadmap\n\nNova and Lyra share the login.");
    let trashed = b.note("trashed", "Scratch", "Nova, maybe.");
    for (source, project) in [
        (b.ids["kickoff"], lyra),
        (b.ids["weekly"], vega),
        (b.ids["roadmap"], older),
        (b.ids["roadmap"], elan),
        (b.ids["roadmap"], gone),
    ] {
        b.change(NewChange::assign(
            Actor::Curator,
            source,
            project,
            Some(0.7),
        ));
    }
    let run = b
        .library
        .start_curation(kickoff.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    b.name("run", run);

    // Items.
    let keys = b.create(
        "keys",
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "action", "text": "Marco sends the keys", "owner_id": marco.to_string()}),
    );
    let portal = b.create(
        "portal",
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "decision", "text": "The portal goes live in March"}),
    );
    let portal_new = b.create(
        "portal_new",
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "decision", "text": "The portal goes live in April"}),
    );
    let budget = b.create(
        "budget",
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "open_question", "text": "Which budget?"}),
    );
    let removed_item = b.create(
        "removed_item",
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "requirement", "text": "Only SSO"}),
    );
    b.change(NewChange::remove(
        Actor::User,
        TargetKind::Item,
        removed_item,
    ));

    // A new project, proposed for two sources (the same name), from quotes.
    let nova = Id::now_v7();
    b.name("nova", nova);
    let new_project = |source: Id, icon: Option<&str>| {
        let mut assign = proposed(
            Operation::Assign,
            TargetKind::Assignment,
            None,
            json!({"source_id": source.to_string(), "project_id": nova.to_string()}),
        );
        assign.depends_on = Some(0);
        let mut project = json!({"name": "Nova", "description": "The new client"});
        if let Some(icon) = icon {
            project["icon"] = json!(icon);
            project["color"] = json!("pc5");
        }
        vec![
            option(
                "yes",
                vec![
                    proposed(Operation::Create, TargetKind::Project, Some(nova), project),
                    assign,
                ],
            ),
            option("no", vec![]),
        ]
    };
    let options = new_project(b.ids["weekly"], None);
    b.ask(
        "d_new_project",
        DoubtKind::NewProject,
        Some(run),
        options,
        vec![Builder::written(&weekly, 9, 13, "Nova")],
    );
    let options = new_project(b.ids["roadmap"], Some("star"));
    let quote = Builder::written(&roadmap, 9, 13, "Nova");
    b.ask(
        "d_new_project_roadmap",
        DoubtKind::NewProject,
        None,
        options,
        vec![quote],
    );
    // From the trash: the quote's source is left out.
    let options = new_project(b.ids["trashed"], None);
    let quote = Builder::written(&trashed, 0, 4, "Nova");
    b.ask(
        "d_new_project_trashed",
        DoubtKind::NewProject,
        None,
        options,
        vec![quote],
    );
    // Without quotes: the source is the one the curator was reading.
    let options = new_project(b.ids["kickoff"], None);
    b.ask(
        "d_new_project_run",
        DoubtKind::NewProject,
        Some(run),
        options,
        vec![],
    );

    // Assignments: to a merged project, to a removed one, with another project offered.
    let assign = |source: Id, project: Id| {
        proposed(
            Operation::Assign,
            TargetKind::Assignment,
            None,
            json!({"source_id": source.to_string(), "project_id": project.to_string()}),
        )
    };
    let roadmap_id = b.ids["roadmap"];
    let kickoff_id = b.ids["kickoff"];
    let quote = Builder::written(&roadmap, 18, 22, "Lyra");
    b.ask(
        "d_assignment",
        DoubtKind::Assignment,
        None,
        vec![
            option("yes", vec![assign(roadmap_id, lyra)]),
            option(&format!("project:{elan}"), vec![assign(roadmap_id, elan)]),
            option(&format!("project:{gone}"), vec![assign(roadmap_id, gone)]),
            option("no", vec![]),
        ],
        vec![quote],
    );
    let quote = b.said(&kickoff, 0, EvidenceRole::Mentioned);
    b.ask(
        "d_assignment_merged",
        DoubtKind::Assignment,
        None,
        vec![
            option("yes", vec![assign(kickoff_id, older)]),
            option("no", vec![]),
        ],
        vec![quote],
    );
    b.ask(
        "d_assignment_gone",
        DoubtKind::Assignment,
        Some(run),
        vec![
            option("yes", vec![assign(kickoff_id, gone)]),
            option("no", vec![]),
        ],
        vec![],
    );

    // The same person: live, merged, removed, unknown.
    let merge = |kind: TargetKind, from: Id, into: Id| {
        proposed(
            Operation::Merge,
            kind,
            Some(from),
            json!({"merged_into_id": into.to_string()}),
        )
    };
    let quote = b.said(&kickoff, 1, EvidenceRole::Mentioned);
    b.ask(
        "d_same_person",
        DoubtKind::SamePerson,
        None,
        vec![
            option(
                &format!("person:{marco}"),
                vec![merge(TargetKind::Person, marco_b, marco)],
            ),
            option(
                &format!("person:{g_rossi}"),
                vec![merge(TargetKind::Person, marco_b, g_rossi)],
            ),
            option("no", vec![]),
        ],
        vec![quote],
    );
    let unknown = Id::now_v7();
    b.name("unknown", unknown);
    b.ask(
        "d_same_person_gone",
        DoubtKind::SamePerson,
        None,
        vec![
            option(
                &format!("person:{ex}"),
                vec![merge(TargetKind::Person, unknown, ex)],
            ),
            option(&format!("person:{unknown}"), vec![]),
            option("no", vec![]),
        ],
        vec![],
    );

    // The same project, with quotes from the sources of each, one from neither.
    let quote_lyra = b.said(&kickoff, 2, EvidenceRole::Mentioned);
    let quote_vega = Builder::written(&weekly, 0, 8, "We start");
    let quote_elan = Builder::written(&roadmap, 0, 7, "Roadmap");
    b.ask(
        "d_same_project",
        DoubtKind::SameProject,
        None,
        vec![
            option(
                &format!("project:{vega}"),
                vec![merge(TargetKind::Project, lyra, vega)],
            ),
            option("no", vec![]),
        ],
        vec![quote_lyra, quote_vega, quote_elan],
    );
    // One side merged, the other removed: no sides.
    b.ask(
        "d_same_project_gone",
        DoubtKind::SameProject,
        None,
        vec![
            option(
                &format!("project:{gone}"),
                vec![merge(TargetKind::Project, older, gone)],
            ),
            option("no", vec![]),
        ],
        vec![],
    );

    // Unknown ids next to merge chains: the library refuses a merge into a record it does
    // not have, so they come only in proposals, beside records merged once or twice.
    let lost = b.create(
        "lost",
        Actor::Curator,
        TargetKind::Project,
        json!({"name": "Lost"}),
    );
    let nowhere = Id::now_v7();
    b.name("nowhere", nowhere);
    b.change(NewChange::merge(
        Actor::User,
        TargetKind::Project,
        lost,
        older,
    ));
    let lost_person = b.create(
        "lost_person",
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Lost Person"}),
    );
    let no_one = Id::now_v7();
    b.name("no_one", no_one);
    b.change(NewChange::merge(
        Actor::User,
        TargetKind::Person,
        lost_person,
        g_rossi,
    ));
    let quote = b.said(&kickoff, 0, EvidenceRole::Mentioned);
    b.ask(
        "d_assignment_lost",
        DoubtKind::Assignment,
        None,
        vec![
            option("yes", vec![assign(kickoff_id, lost)]),
            option(
                &format!("project:{nowhere}"),
                vec![assign(kickoff_id, nowhere)],
            ),
            option(&format!("project:{elan}"), vec![assign(kickoff_id, elan)]),
            option("no", vec![]),
        ],
        vec![quote],
    );
    b.ask(
        "d_same_project_lost",
        DoubtKind::SameProject,
        None,
        vec![
            option(
                &format!("project:{nowhere}"),
                vec![merge(TargetKind::Project, lost, nowhere)],
            ),
            option(
                &format!("project:{lost}"),
                vec![merge(TargetKind::Project, nowhere, lost)],
            ),
            option("no", vec![]),
        ],
        vec![],
    );
    b.ask(
        "d_same_person_lost",
        DoubtKind::SamePerson,
        None,
        vec![
            option(
                &format!("person:{no_one}"),
                vec![merge(TargetKind::Person, lost_person, no_one)],
            ),
            option(
                &format!("person:{lost_person}"),
                vec![merge(TargetKind::Person, no_one, lost_person)],
            ),
            option("no", vec![]),
        ],
        vec![],
    );

    // Items: a new one, an update, an update of a removed one, an update without text.
    let quote = b.said(&kickoff, 2, EvidenceRole::Opened);
    b.ask(
        "d_item_new",
        DoubtKind::Item,
        Some(run),
        vec![
            option(
                "yes",
                vec![proposed(
                    Operation::Create,
                    TargetKind::Item,
                    None,
                    json!({"kind": "open_question", "text": "When does the portal go live?"}),
                )],
            ),
            option("no", vec![]),
        ],
        vec![quote],
    );
    let quote = b.said(&kickoff, 2, EvidenceRole::Updated);
    b.ask(
        "d_item_update",
        DoubtKind::Item,
        Some(run),
        vec![
            option(
                "yes",
                vec![proposed(
                    Operation::Update,
                    TargetKind::Item,
                    Some(portal),
                    json!({"text": "The portal goes live in May"}),
                )],
            ),
            option(
                "no",
                vec![proposed(
                    Operation::Create,
                    TargetKind::Item,
                    None,
                    json!({"kind": "decision", "text": "A second portal"}),
                )],
            ),
        ],
        vec![quote],
    );
    let quote = Builder::written(&roadmap, 9, 40, "Nova and Lyra share the login.");
    b.ask(
        "d_item_update_removed",
        DoubtKind::Item,
        None,
        vec![
            option(
                "yes",
                vec![proposed(
                    Operation::Update,
                    TargetKind::Item,
                    Some(removed_item),
                    json!({}),
                )],
            ),
            option(
                "no",
                vec![proposed(
                    Operation::Create,
                    TargetKind::Item,
                    None,
                    json!({"kind": "requirement", "text": "Shared login"}),
                )],
            ),
        ],
        vec![quote],
    );
    let quote = Builder::written(&weekly, 0, 8, "We start");
    b.ask(
        "d_item_update_bare",
        DoubtKind::Item,
        None,
        vec![
            option(
                "yes",
                vec![proposed(
                    Operation::Update,
                    TargetKind::Item,
                    Some(budget),
                    json!({}),
                )],
            ),
            option("no", vec![]),
        ],
        vec![quote],
    );

    // Closing an action: from a source, and stale (from the maintenance pass).
    let quote = b.said(&kickoff, 1, EvidenceRole::Closed);
    b.ask(
        "d_close_action",
        DoubtKind::CloseAction,
        Some(run),
        vec![
            option(
                "yes",
                vec![proposed(
                    Operation::Update,
                    TargetKind::Item,
                    Some(keys),
                    json!({"state": "done"}),
                )],
            ),
            option(
                "no",
                vec![proposed(
                    Operation::Create,
                    TargetKind::Item,
                    None,
                    json!({"kind": "action", "text": "Marco resends the keys"}),
                )],
            ),
        ],
        vec![quote],
    );
    let old_quote = b.said(&kickoff, 1, EvidenceRole::Opened);
    let new_quote = Builder::written(&weekly, 0, 8, "We start");
    b.ask(
        "d_close_action_stale",
        DoubtKind::CloseAction,
        None,
        vec![
            option(
                "done",
                vec![proposed(
                    Operation::Update,
                    TargetKind::Item,
                    Some(keys),
                    json!({"state": "done"}),
                )],
            ),
            option("open", vec![]),
            option(
                "dropped",
                vec![proposed(
                    Operation::Update,
                    TargetKind::Item,
                    Some(keys),
                    json!({"state": "dropped"}),
                )],
            ),
        ],
        vec![old_quote, new_quote],
    );

    // Replacing a decision: by a known one, by a new one (the quote stands for it).
    let quote = b.said(&kickoff, 2, EvidenceRole::Updated);
    b.ask(
        "d_replace",
        DoubtKind::ReplaceDecision,
        Some(run),
        vec![
            option(
                "yes",
                vec![proposed(
                    Operation::Update,
                    TargetKind::Item,
                    Some(portal),
                    json!({"replaced_by_id": portal_new.to_string()}),
                )],
            ),
            option("no", vec![]),
        ],
        vec![quote],
    );
    let quote = b.said(&kickoff, 2, EvidenceRole::Updated);
    b.ask(
        "d_replace_new",
        DoubtKind::ReplaceDecision,
        None,
        vec![
            option(
                "yes",
                vec![proposed(
                    Operation::Update,
                    TargetKind::Item,
                    Some(portal),
                    json!({"replaced_by_id": Id::now_v7().to_string()}),
                )],
            ),
            option("no", vec![]),
        ],
        vec![quote],
    );

    // A proposal that is none of the options, and a doubt with no options to read.
    b.ask(
        "d_no_proposal",
        DoubtKind::Item,
        None,
        vec![option("no", vec![])],
        vec![],
    );

    // A skipped doubt, an answered one (not shown).
    let skipped = b.ids["d_assignment_merged"];
    b.library.skip_doubt(skipped).unwrap();
    let answered = b.ask(
        "d_answered",
        DoubtKind::Item,
        None,
        vec![option("no", vec![])],
        vec![],
    );
    b.library
        .answer_doubt(
            answered,
            DoubtAnswer {
                option: "no".into(),
                project: None,
                other: None,
            },
        )
        .unwrap();

    b.library.trash(b.ids["trashed"]).unwrap();
    let _ = (portal_new, budget);

    let names = b.ids.iter().map(|(name, id)| (*id, name.clone())).collect();
    Fixture {
        _dir: dir,
        library: b.library,
        names,
        ids: b.ids,
    }
}

/// Replaces every id with its name in the fixture, or `#n` in order of appearance.
fn named(value: Value, names: &HashMap<Id, String>) -> Value {
    fn walk(value: Value, names: &HashMap<Id, String>, seen: &mut HashMap<Id, String>) -> Value {
        match value {
            Value::String(text) => {
                let (prefix, id) = match text.split_once(':') {
                    Some((prefix, id)) => (Some(prefix), id),
                    None => (None, text.as_str()),
                };
                match Id::parse_str(id) {
                    Ok(id) => {
                        let next = seen.len() + 1;
                        let name = names.get(&id).cloned().unwrap_or_else(|| {
                            seen.entry(id).or_insert(format!("#{next}")).clone()
                        });
                        Value::String(match prefix {
                            Some(prefix) => format!("{prefix}:{name}"),
                            None => name,
                        })
                    }
                    Err(_) => Value::String(text),
                }
            }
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

/// Compares the payloads with the golden file, or writes it.
fn check_golden(path: &std::path::Path, payloads: Value) {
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
fn every_card_the_doubts_screen_shows_is_pinned() {
    let f = fixture();
    let cards = serde_json::to_value(doubts::cards(&f.library).unwrap()).unwrap();
    let mut out = serde_json::Map::new();
    for card in cards.as_array().unwrap() {
        let card = named(card.clone(), &f.names);
        out.insert(card["id"].as_str().unwrap().to_owned(), card);
    }
    out.insert(
        "order".to_owned(),
        named(
            Value::Array(
                cards
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|card| card["id"].clone())
                    .collect(),
            ),
            &f.names,
        ),
    );
    let golden =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/views_doubts.json");
    check_golden(&golden, Value::Object(out));
}
