//! The cards of the Doubts screen and the answers to them, one kind of doubt at a time
//! (ADR 0009, "Doubts"; moved from the desktop shell with the cards, #230).

use serde_json::{Value, json};
use trama_core::knowledge::doubts::{self, OtherAnswerInput, ProjectOverridesInput};
use trama_core::knowledge::views::doubts::cards;
use trama_core::storage::{
    Actor, Doubt, DoubtKind, DoubtOption, DoubtQuestion, DoubtState, EvidenceRole, Fields, Id,
    Library, NewChange, NewDoubt, NewEvidence, Operation, ProjectColor, ProposedChange, TargetKind,
};

const DOUBT_CHANGED: &str = "doubt_changed";
const NAME_TAKEN: &str = "name_taken";

/// An answer, with the code the interface translates when it is refused.
fn answer(
    library: &mut Library,
    id: Id,
    option: &str,
    project: Option<ProjectOverridesInput>,
    other: Option<OtherAnswerInput>,
) -> Result<Vec<Id>, String> {
    doubts::answer(library, id, option, project, other).map_err(|err| err.to_string())
}

fn fields(value: Value) -> Fields {
    match value {
        Value::Object(map) => map,
        _ => panic!("fields are an object"),
    }
}

fn open() -> (tempfile::TempDir, Library) {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::open(dir.path()).unwrap();
    (dir, library)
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

fn ask(
    library: &mut Library,
    kind: DoubtKind,
    options: Vec<DoubtOption>,
    evidence: Vec<NewEvidence>,
) -> Doubt {
    library
        .add_doubt(NewDoubt {
            kind,
            curation_id: None,
            question: DoubtQuestion {
                proposal: options[0].key.clone(),
                confidence: Some(0.6),
                options,
            },
            evidence,
        })
        .unwrap()
}

fn yes_no(yes: Vec<ProposedChange>) -> Vec<DoubtOption> {
    vec![
        DoubtOption {
            key: "yes".into(),
            changes: yes,
        },
        DoubtOption {
            key: "no".into(),
            changes: vec![],
        },
    ]
}

/// A new project from a note, with the quote that suggested it.
fn new_project(library: &mut Library) -> (Doubt, trama_core::storage::Source) {
    let source = library
        .create_note("Weekly", "We start Orion with the client in January.")
        .unwrap();
    let version = library.current_version(source.id).unwrap().unwrap();
    let project = Id::now_v7();
    let mut assign = proposed(
        Operation::Assign,
        TargetKind::Assignment,
        None,
        json!({"source_id": source.id.to_string(), "project_id": project.to_string()}),
    );
    assign.depends_on = Some(0);
    let doubt = ask(
        library,
        DoubtKind::NewProject,
        yes_no(vec![
            proposed(
                Operation::Create,
                TargetKind::Project,
                Some(project),
                json!({"name": "Orion", "description": "The client portal"}),
            ),
            assign,
        ]),
        vec![NewEvidence {
            role: EvidenceRole::Mentioned,
            version_id: version.id,
            segment_id: None,
            recording_note_id: None,
            char_start: Some(9),
            char_end: Some(14),
            quote: "Orion".into(),
        }],
    );
    (doubt, source)
}

#[test]
fn a_new_project_card_shows_the_proposal_its_source_and_quotes() {
    let (_dir, mut library) = open();
    let (doubt, source) = new_project(&mut library);
    let cards = cards(&library).unwrap();
    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!(card.id, doubt.id.to_string());
    assert_eq!((card.kind, card.state), ("newProject", "open"));
    assert_eq!(card.proposal, "yes");
    assert_eq!(
        card.options
            .iter()
            .map(|o| o.key.as_str())
            .collect::<Vec<_>>(),
        ["yes", "no"]
    );
    let project = card.subject.project.as_ref().unwrap();
    assert_eq!(
        (project.name.as_str(), project.description.as_str()),
        ("Orion", "The client portal")
    );
    assert_eq!(card.source.as_ref().unwrap().id, source.id.to_string());
    assert_eq!(card.quotes[0].quote, "Orion");
    assert_eq!(card.quotes[0].char_start, Some(9));

    let json = serde_json::to_value(card).unwrap();
    assert_eq!(json["subject"]["project"]["name"], "Orion");
    assert_eq!(json["createdAt"], card.created_at);
}

#[test]
fn yes_but_gives_the_new_project_another_name_icon_and_colour() {
    let (_dir, mut library) = open();
    let (doubt, _) = new_project(&mut library);
    let bad = ProjectOverridesInput {
        name: Some("   ".into()),
        ..Default::default()
    };
    assert_eq!(
        answer(&mut library, doubt.id, "yes", Some(bad), None).unwrap_err(),
        "empty_name"
    );
    let bad = ProjectOverridesInput {
        color: Some("teal".into()),
        ..Default::default()
    };
    assert_eq!(
        answer(&mut library, doubt.id, "yes", Some(bad), None).unwrap_err(),
        "invalid_color"
    );

    let but = ProjectOverridesInput {
        name: Some("  Orion  Platform ".into()),
        icon: Some("rocket-launch".into()),
        color: Some("pc4".into()),
    };
    answer(&mut library, doubt.id, "yes", Some(but), None).unwrap();
    let projects = library.projects().unwrap();
    let orion = projects
        .iter()
        .find(|p| p.name == "Orion Platform")
        .unwrap();
    assert_eq!(orion.icon.as_deref(), Some("rocket-launch"));
    assert_eq!(orion.color, Some(ProjectColor::Pc4));
    assert!(cards(&library).unwrap().is_empty());
    assert_eq!(library.pending_doubt_count().unwrap(), 0);
}

#[test]
fn skipping_and_undoing_an_answer_bring_the_card_back() {
    let (_dir, mut library) = open();
    let (doubt, _) = new_project(&mut library);
    library.skip_doubt(doubt.id).unwrap();
    assert_eq!(cards(&library).unwrap()[0].state, "skipped");
    library.reopen_doubt(doubt.id).unwrap();
    answer(&mut library, doubt.id, "yes", None, None).unwrap();
    assert_eq!(library.projects().unwrap().len(), 1);
    library.unanswer_doubt(doubt.id).unwrap();
    assert!(
        library
            .projects()
            .unwrap()
            .iter()
            .all(|p| p.removed_at.is_some() || p.name != "Orion")
    );
    assert_eq!(cards(&library).unwrap()[0].state, "open");
}

#[test]
fn same_person_cards_name_both_people() {
    let (_dir, mut library) = open();
    let mut person = |name: &str| {
        library
            .apply_change(NewChange::create(
                Actor::Curator,
                TargetKind::Person,
                fields(json!({"name": name})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id
    };
    let known = person("Marco Bassi");
    let new = person("Marco B.");
    let doubt = ask(
        &mut library,
        DoubtKind::SamePerson,
        vec![
            DoubtOption {
                key: format!("person:{known}"),
                changes: vec![proposed(
                    Operation::Merge,
                    TargetKind::Person,
                    Some(new),
                    json!({"merged_into_id": known.to_string()}),
                )],
            },
            DoubtOption {
                key: "no".into(),
                changes: vec![],
            },
        ],
        vec![],
    );
    let card = &cards(&library).unwrap()[0];
    assert_eq!(card.kind, "samePerson");
    assert_eq!(card.subject.text.as_deref(), Some("Marco B."));
    assert_eq!(card.subject.other.as_deref(), Some("Marco Bassi"));
    assert_eq!(card.options[0].person.as_deref(), Some("Marco Bassi"));
    assert_eq!(card.options[1].person, None);
    assert!(card.source.is_none());

    let mut excluded = card.subject.excluded.clone();
    excluded.sort();
    let mut both = vec![new.to_string(), known.to_string()];
    both.sort();
    assert_eq!(excluded, both, "the picker leaves out both people");

    answer(
        &mut library,
        doubt.id,
        &format!("person:{known}"),
        None,
        None,
    )
    .unwrap();
    assert_eq!(library.person(new).unwrap().merged_into_id, Some(known));
}

#[test]
fn someone_else_answers_with_another_person_or_a_new_one() {
    let (_dir, mut library) = open();
    let mut person = |name: &str| {
        library
            .apply_change(NewChange::create(
                Actor::Curator,
                TargetKind::Person,
                fields(json!({"name": name})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id
    };
    let known = person("Marco Bassi");
    let new = person("Marco B.");
    let other = person("Marco Rossi");
    let doubt = ask(
        &mut library,
        DoubtKind::SamePerson,
        vec![
            DoubtOption {
                key: format!("person:{known}"),
                changes: vec![proposed(
                    Operation::Merge,
                    TargetKind::Person,
                    Some(new),
                    json!({"merged_into_id": known.to_string()}),
                )],
            },
            DoubtOption {
                key: "no".into(),
                changes: vec![],
            },
        ],
        vec![],
    );
    let blank = OtherAnswerInput {
        ids: vec![],
        new_name: Some("  ".into()),
    };
    assert_eq!(
        answer(&mut library, doubt.id, "other", None, Some(blank)).unwrap_err(),
        "empty_name"
    );
    let bad = OtherAnswerInput {
        ids: vec!["nope".into()],
        new_name: None,
    };
    assert_eq!(
        answer(&mut library, doubt.id, "other", None, Some(bad)).unwrap_err(),
        "invalid_id"
    );
    let rossi = OtherAnswerInput {
        ids: vec![other.to_string()],
        new_name: None,
    };
    answer(&mut library, doubt.id, "other", None, Some(rossi)).unwrap();
    assert_eq!(library.person(new).unwrap().merged_into_id, Some(other));
    assert_eq!(library.person(other).unwrap().aliases, ["Marco B."]);
    assert!(cards(&library).unwrap().is_empty());
}

#[test]
fn an_assignment_card_ticks_the_proposed_project_and_leaves_out_the_sources_own() {
    let (_dir, mut library) = open();
    let mut project = |name: &str| {
        library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                fields(json!({"name": name})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id
    };
    let orion = project("Orion");
    let vega = project("Vega");
    let lyra = project("Lyra");
    let gone = project("Gone");
    let quote = quoted_note(&mut library, vega, "Send the slides to the client.");
    let source = library
        .doubt_source(&Doubt {
            id: Id::nil(),
            kind: DoubtKind::Assignment,
            curation_id: None,
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: None,
                options: vec![],
            },
            evidence: vec![quote.clone()],
            state: DoubtState::Open,
            answer: None,
            created_at: 0,
            answered_at: None,
        })
        .unwrap()
        .unwrap();
    let doubt = ask(
        &mut library,
        DoubtKind::Assignment,
        yes_no(vec![proposed(
            Operation::Assign,
            TargetKind::Assignment,
            None,
            json!({"source_id": source.to_string(), "project_id": orion.to_string()}),
        )]),
        vec![quote],
    );
    let card = &cards(&library).unwrap()[0];
    // The proposed project is offered, ticked: "it belongs to both" is one more tick.
    assert_eq!(card.subject.excluded, vec![vega.to_string()]);
    assert_eq!(card.subject.preselected, vec![orion.to_string()]);

    // A name somebody has is refused with its own code; so is a chosen project gone.
    let taken = OtherAnswerInput {
        ids: vec![],
        new_name: Some("lyra".into()),
    };
    assert_eq!(
        answer(&mut library, doubt.id, "other", None, Some(taken)),
        Err(NAME_TAKEN.to_owned())
    );
    library
        .apply_change(NewChange::remove(Actor::User, TargetKind::Project, gone))
        .unwrap();
    let removed = OtherAnswerInput {
        ids: vec![gone.to_string()],
        new_name: None,
    };
    assert_eq!(
        answer(&mut library, doubt.id, "other", None, Some(removed)),
        Err(DOUBT_CHANGED.to_owned())
    );

    let more = OtherAnswerInput {
        ids: vec![orion.to_string(), lyra.to_string()],
        new_name: Some("Client portal".into()),
    };
    answer(&mut library, doubt.id, "other", None, Some(more)).unwrap();
    let names: Vec<String> = library
        .assignments(source)
        .unwrap()
        .iter()
        .filter(|a| a.removed_at.is_none())
        .map(|a| library.project(a.project_id).unwrap().name)
        .collect();
    assert_eq!(names.len(), 4, "{names:?}");
    assert!(names.contains(&"Orion".to_owned()));
    assert!(names.contains(&"Client portal".to_owned()));
    assert!(names.contains(&"Lyra".to_owned()));
    // Answered: answering again says the card is out of date.
    assert_eq!(
        answer(&mut library, doubt.id, "no", None, None),
        Err(DOUBT_CHANGED.to_owned())
    );
}

/// A note assigned to a project, and a quote of its whole text.
fn quoted_note(library: &mut Library, project: Id, text: &str) -> NewEvidence {
    let source = library.create_note("Weekly", text).unwrap();
    library
        .apply_change(NewChange::assign(Actor::User, source.id, project, None))
        .unwrap();
    let version = library.current_version(source.id).unwrap().unwrap();
    NewEvidence {
        role: EvidenceRole::Opened,
        version_id: version.id,
        segment_id: None,
        recording_note_id: None,
        char_start: Some(0),
        char_end: Some(u32::try_from(text.chars().count()).unwrap()),
        quote: text.into(),
    }
}

#[test]
fn same_project_cards_show_both_projects_with_their_quotes() {
    let (_dir, mut library) = open();
    let mut project = |name: &str, description: &str| {
        library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                fields(json!({"name": name, "description": description, "icon": "compass", "color": "pc3"})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id
    };
    let orsa = project("Orsa", "The mobile app");
    let orsa_app = project("Orsa app", "");
    let first = quoted_note(&mut library, orsa_app, "Orsa app goes to beta in March.");
    let second = quoted_note(&mut library, orsa, "Orsa needs the login screens.");
    let doubt = ask(
        &mut library,
        DoubtKind::SameProject,
        vec![
            DoubtOption {
                key: format!("project:{orsa}"),
                changes: vec![proposed(
                    Operation::Merge,
                    TargetKind::Project,
                    Some(orsa_app),
                    json!({"merged_into_id": orsa.to_string()}),
                )],
            },
            DoubtOption {
                key: "no".into(),
                changes: vec![],
            },
        ],
        vec![first, second],
    );
    let card = &cards(&library).unwrap()[0];
    assert_eq!(card.kind, "sameProject");
    assert_eq!(card.subject.text.as_deref(), Some("Orsa app"));
    assert_eq!(card.subject.other.as_deref(), Some("Orsa"));
    let sides = &card.subject.projects;
    assert_eq!(sides.len(), 2);
    assert_eq!(
        (sides[0].id.as_str(), sides[0].project.name.as_str()),
        (orsa_app.to_string().as_str(), "Orsa app")
    );
    assert_eq!(sides[1].project.description, "The mobile app");
    assert_eq!(sides[1].project.icon.as_deref(), Some("compass"));
    assert_eq!(sides[1].project.color.as_deref(), Some("pc3"));
    assert_eq!(sides[0].quotes[0].quote, "Orsa app goes to beta in March.");
    assert_eq!(sides[1].quotes[0].quote, "Orsa needs the login screens.");
    assert_eq!(card.options[0].project.as_deref(), Some("Orsa"));
    assert_eq!(card.options[1].project, None);
    // The quotes come from two sources: the card knows both.
    assert_eq!(card.sources.len(), 2);
    let json = serde_json::to_value(card).unwrap();
    assert_eq!(json["subject"]["projects"][1]["name"], "Orsa");
    assert_eq!(
        json["subject"]["projects"][1]["quotes"][0]["quote"],
        "Orsa needs the login screens."
    );

    answer(
        &mut library,
        doubt.id,
        &format!("project:{orsa}"),
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        library.project(orsa_app).unwrap().merged_into_id,
        Some(orsa)
    );
}

#[test]
fn a_stale_action_card_asks_whether_it_is_still_open() {
    let (_dir, mut library) = open();
    let project = library
        .apply_change(NewChange::create(
            Actor::User,
            TargetKind::Project,
            fields(json!({"name": "Orsa"})),
        ))
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let action = library
        .apply_change(NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "action", "text": "Send the press kit"})),
        ))
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let quote = quoted_note(&mut library, project, "I'll send the press kit.");
    let close = |state: &str| DoubtOption {
        key: state.into(),
        changes: vec![proposed(
            Operation::Close,
            TargetKind::Item,
            Some(action),
            json!({"state": state}),
        )],
    };
    let doubt = library
        .add_doubt(NewDoubt {
            kind: DoubtKind::CloseAction,
            curation_id: None,
            question: DoubtQuestion {
                proposal: "done".into(),
                confidence: Some(0.5),
                options: vec![
                    DoubtOption {
                        key: "open".into(),
                        changes: vec![],
                    },
                    close("done"),
                    close("dropped"),
                ],
            },
            evidence: vec![quote],
        })
        .unwrap();
    let card = &cards(&library).unwrap()[0];
    assert_eq!(card.kind, "closeAction");
    assert!(card.subject.stale);
    assert_eq!(card.subject.text.as_deref(), Some("Send the press kit"));
    assert_eq!(card.subject.quiet_since, Some(card.sources[0].occurred_at));
    assert_eq!(card.proposal, "done");

    answer(&mut library, doubt.id, "dropped", None, None).unwrap();
    assert_eq!(
        library.item(action).unwrap().item.state,
        trama_core::storage::ItemState::Dropped
    );
}

#[test]
fn item_cards_tell_a_new_item_from_an_update() {
    let (_dir, mut library) = open();
    let decision = library
        .apply_change(NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "decision", "text": "Release in January"})),
        ))
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    ask(
        &mut library,
        DoubtKind::Item,
        yes_no(vec![proposed(
            Operation::Create,
            TargetKind::Item,
            Some(Id::now_v7()),
            json!({"kind": "action", "text": "Send the keys"}),
        )]),
        vec![],
    );
    ask(
        &mut library,
        DoubtKind::Item,
        yes_no(vec![proposed(
            Operation::Update,
            TargetKind::Item,
            Some(decision),
            json!({"text": "Release in February"}),
        )]),
        vec![],
    );
    let cards = cards(&library).unwrap();
    assert_eq!(cards[0].subject.text.as_deref(), Some("Send the keys"));
    assert_eq!(cards[0].subject.item_kind, Some("action"));
    assert!(!cards[0].subject.updates);
    assert!(cards[1].subject.updates);
    assert_eq!(
        cards[1].subject.text.as_deref(),
        Some("Release in February")
    );
    assert_eq!(
        cards[1].subject.other.as_deref(),
        Some("Release in January")
    );
    assert_eq!(cards[1].subject.item_kind, Some("decision"));
}

#[test]
fn an_answer_and_its_undo_return_the_doubts_they_touched() {
    let (_dir, mut library) = open();
    let (first, _) = new_project(&mut library);
    let (second, _) = new_project(&mut library);
    let (third, _) = new_project(&mut library);
    library.skip_doubt(third.id).unwrap();
    let item = ask(
        &mut library,
        DoubtKind::Item,
        yes_no(vec![proposed(
            Operation::Create,
            TargetKind::Item,
            None,
            json!({"kind": "action", "text": "Send the keys"}),
        )]),
        vec![],
    );

    // Each card names the others an answer to it settles, as the answer then does.
    let together = |id: Id| {
        let mut ids = cards(&library)
            .unwrap()
            .into_iter()
            .find(|card| card.id == id.to_string())
            .unwrap()
            .together;
        ids.sort();
        ids
    };
    let mut others = vec![first.id.to_string(), third.id.to_string()];
    others.sort();
    assert_eq!(together(second.id), others);
    assert!(together(item.id).is_empty());

    // The same project proposed for three sources: one answer settles the three, skipped
    // or not, and says so.
    assert_eq!(
        answer(&mut library, second.id, "yes", None, None).unwrap(),
        [second.id, first.id, third.id]
    );
    let left: Vec<String> = cards(&library).unwrap().into_iter().map(|c| c.id).collect();
    assert_eq!(left, [item.id.to_string()]);
    // Another kind of doubt touches only itself.
    assert_eq!(
        answer(&mut library, item.id, "no", None, None).unwrap(),
        [item.id]
    );
    assert_eq!(doubts::unanswer(&mut library, item.id).unwrap(), [item.id]);

    // Taken back from any of them, the three are open again.
    assert_eq!(
        doubts::unanswer(&mut library, first.id).unwrap(),
        [first.id, second.id, third.id]
    );
    let open: Vec<String> = cards(&library).unwrap().into_iter().map(|c| c.id).collect();
    assert_eq!(
        open,
        [first.id, second.id, third.id, item.id].map(|id| id.to_string())
    );
    // Not answered: nothing to take back.
    assert!(doubts::unanswer(&mut library, first.id).is_err());
}
