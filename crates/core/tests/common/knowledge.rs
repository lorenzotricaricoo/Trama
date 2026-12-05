//! Knowledge written by hand: sources, changes, evidence, doubts, and lines said about
//! Orsa.

use serde_json::{Value, json};
use trama_core::storage::{
    Actor, Change, ChangeOutcome, Doubt, DoubtKind, DoubtOption, DoubtQuestion, EvidenceRole,
    Fields, Id, Library, NewChange, NewDoubt, NewEvidence, NewSegment, Operation, ProposedChange,
    Role, Source, TargetKind, Version,
};

/// What `actor` creates: a target of `kind` with `values`.
pub fn create(library: &mut Library, actor: Actor, kind: TargetKind, values: Value) -> Id {
    library
        .apply_change(NewChange::create(actor, kind, fields(values)))
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

/// What the user creates: a target of `kind` with `value`.
pub fn user_creates(library: &mut Library, kind: TargetKind, value: Value) -> Id {
    create(library, Actor::User, kind, value)
}

/// A meeting transcribed into the given lines, a minute apart, with its version.
pub fn meeting(library: &mut Library, lines: &[&str]) -> (Id, Version) {
    let source = library.create_meeting("en", 1_000).unwrap();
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
    let version = library
        .complete_transcription(source.id, "test", &segments)
        .unwrap();
    (source.id, version)
}

/// A note called "Weekly" with `body`, and its version.
pub fn note(library: &mut Library, body: &str) -> (Source, Version) {
    let source = library.create_note("Weekly", body).unwrap();
    let version = library.current_version(source.id).unwrap().unwrap();
    (source, version)
}

/// `text` quoted from a note's version, as a mention.
pub fn quote(version: &Version, text: &str) -> NewEvidence {
    quote_as(version, EvidenceRole::Mentioned, text)
}

/// `text` quoted from `version` in the given role.
pub fn quote_as(version: &Version, role: EvidenceRole, text: &str) -> NewEvidence {
    let body = version.body.as_deref().unwrap_or_default();
    let start = body.find(text).expect("quote is in the note") as u32;
    NewEvidence {
        role,
        version_id: version.id,
        segment_id: None,
        recording_note_id: None,
        char_start: Some(start),
        char_end: Some(start + text.chars().count() as u32),
        quote: text.to_owned(),
    }
}

/// The fields of a change, from a JSON object.
pub fn fields(value: Value) -> Fields {
    match value {
        Value::Object(map) => map,
        _ => panic!("fields are an object"),
    }
}

/// The change an outcome applied; fails when it was skipped.
pub fn applied(outcome: ChangeOutcome) -> Change {
    match outcome {
        ChangeOutcome::Applied(change) => *change,
        ChangeOutcome::Skipped(reason) => panic!("change skipped: {reason:?}"),
    }
}

/// A project the user created.
pub fn user_project(library: &mut Library, name: &str, description: &str) -> Id {
    library
        .apply_change(NewChange::create(
            Actor::User,
            TargetKind::Project,
            fields(json!({"name": name, "description": description})),
        ))
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

/// A project the user creates with only a name.
pub fn named_project(library: &mut Library, name: &str) -> Id {
    user_creates(library, TargetKind::Project, json!({"name": name}))
}

/// A change the curator proposes, without evidence.
pub fn proposed(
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

/// What line `line` of `version` says, as evidence of `role`.
pub fn said(library: &Library, version: &Version, line: usize, role: EvidenceRole) -> NewEvidence {
    let segment = &library.segments(version.id).unwrap()[line];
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

/// A person created by the curator with a quote that mentions them.
pub fn mentioned(library: &mut Library, name: &str, quote: NewEvidence) -> Id {
    library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Person,
                fields(json!({ "name": name })),
            )
            .with_evidence(vec![quote]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

/// A doubt of `kind` that proposes its first option, at 0.6.
pub fn ask(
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

/// The quotes of a person's evidence.
pub fn quotes_of(library: &Library, person: Id) -> Vec<String> {
    library
        .person_evidence(person)
        .unwrap()
        .into_iter()
        .map(|e| e.quote)
        .collect()
}

/// Paola takes on Orsa's communication plan.
pub const PLAN: &str =
    "Sono Paola Neri, preparo io il piano di comunicazione di Orsa entro venerdì.";
/// Orsa's launch date.
pub const DATE: &str = "Il lancio di Orsa è fissato al 12 maggio.";
/// The plan is done.
pub const PLAN_DONE: &str = "Paola: il piano di comunicazione di Orsa è pronto, l'ho mandato ieri.";
/// The launch moves.
pub const NEW_DATE: &str = "Il lancio di Orsa slitta al 19 maggio per il collaudo.";
/// The plan grows to the press.
pub const PLAN_WIDER: &str =
    "Paola: il piano di comunicazione di Orsa va esteso anche alla stampa.";
/// The plan's action once it grew to the press.
pub const PLAN_PRINT: &str = "Preparare il piano di comunicazione di Orsa anche per la stampa";
