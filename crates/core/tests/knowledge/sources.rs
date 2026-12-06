//! Curation runs, and the quotes sources leave on items and people.

use super::*;

#[test]
fn curations_record_the_runs_and_their_changes() {
    let (_dir, _clock, mut library) = library();
    let (source, version) = note(&mut library, "Orion");
    library.seal_current_version(source.id).unwrap();
    let job = library.enqueue_job(JobKind::Curate, source.id).unwrap();
    assert_eq!(job.kind, JobKind::Curate);
    let run = library
        .start_curation(version.id, Some(job.id), "claude-haiku-5-5", "curator-v1")
        .unwrap();
    assert_eq!(run.state, CurationState::Running);
    let change = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({"name": "Anna Verdi", "role": "Acme"})),
                )
                .from_curation(run.id, 0.95),
            )
            .unwrap(),
    );
    assert_eq!(change.curation_id, Some(run.id));
    assert_eq!(change.confidence, Some(0.95));
    let done = library
        .finish_curation(run.id, CurationState::Done)
        .unwrap();
    assert_eq!(done.state, CurationState::Done);
    assert!(done.finished_at.is_some());
    assert!(
        library
            .finish_curation(run.id, CurationState::Running)
            .is_err()
    );
    assert!(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({"name": "Bad"}))
                )
                .from_curation(run.id, 1.5)
            )
            .is_err()
    );
}

#[test]
fn purging_a_source_keeps_the_knowledge_and_drops_its_quotes() {
    let (_dir, clock, mut library) = library();
    let (source, version) = note(&mut library, "Anna will review the contract for Orion.");
    let (atlas, _) = create_project(&mut library, "Atlas");
    let run = library
        .start_curation(version.id, None, "model", "curator-v1")
        .unwrap();
    applied(
        library
            .apply_change(NewChange::assign(
                Actor::Curator,
                source.id,
                atlas.id,
                Some(0.9),
            ))
            .unwrap(),
    );
    let (anna, _) = create_person(&mut library, "Anna Verdi");
    let action = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({
                        "kind": "action",
                        "text": "Review the contract",
                        "owner_id": anna.id.to_string(),
                    })),
                )
                .with_evidence(vec![quote_as(
                    &version,
                    EvidenceRole::Opened,
                    "Anna will review the contract",
                )])
                .from_curation(run.id, 0.9),
            )
            .unwrap(),
    );
    let (doubt, _) = new_project_doubt(&mut library, source.id, &version, Some(run.id));
    let job = library.enqueue_job(JobKind::Curate, source.id).unwrap();

    library.trash(source.id).unwrap();
    clock.advance(31 * DAY);
    let purged = library.purge_trash(clock.now() - 30 * DAY).unwrap();
    assert_eq!(purged.sources, [source.id]);

    let item = library.item(action.target_id).unwrap();
    assert!(item.evidence.is_empty());
    assert_eq!(item.item.text, "Review the contract");
    assert!(library.project_sources(atlas.id).unwrap().is_empty());
    assert!(library.curation(run.id).is_err());
    assert!(library.doubt(doubt.id).is_err());
    assert!(library.job(job.id).is_err());
    let change = library.change(action.id).unwrap();
    assert_eq!(change.curation_id, None);
    // The history can still be undone.
    library.undo_change(action.id).unwrap();
    assert!(live_items(&library, ItemFilter::default()).is_empty());
}

#[test]
fn deleting_a_recording_note_keeps_the_quote() {
    let (_dir, _clock, mut library) = library();
    let meeting = library.create_meeting("it", ManualClock::START).unwrap();
    let recording_note = library
        .add_recording_note(meeting.id, 1_000, "Budget approved")
        .unwrap();
    let version = library
        .add_transcription(
            meeting.id,
            "parakeet-ultra-fp32",
            &[NewSegment {
                role: Role::Others,
                start_ms: 0,
                end_ms: 2_000,
                text: "The budget is approved.".into(),
            }],
        )
        .unwrap();
    let segment = library.segments(version.id).unwrap()[0].id;
    let change = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "decision", "text": "Approve the budget"})),
                )
                .with_evidence(vec![
                    NewEvidence {
                        role: EvidenceRole::Opened,
                        version_id: version.id,
                        segment_id: Some(segment),
                        recording_note_id: None,
                        char_start: None,
                        char_end: None,
                        quote: "The budget is approved.".into(),
                    },
                    NewEvidence {
                        role: EvidenceRole::Mentioned,
                        version_id: version.id,
                        segment_id: None,
                        recording_note_id: Some(recording_note.id),
                        char_start: None,
                        char_end: None,
                        quote: "Budget approved".into(),
                    },
                ]),
            )
            .unwrap(),
    );
    library
        .delete_recording_note(meeting.id, recording_note.id)
        .unwrap();
    let evidence = library.item(change.target_id).unwrap().evidence;
    assert_eq!(evidence.len(), 2);
    assert_eq!(evidence[0].segment_id, Some(segment));
    assert_eq!(evidence[1].recording_note_id, None);
    assert_eq!(evidence[1].quote, "Budget approved");
}

#[test]
fn people_carry_evidence_and_aliases() {
    let (_dir, _clock, mut library) = library();
    let (_, version) = note(&mut library, "Giulia from Acme joined the call.");
    let change = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({
                        "name": "Giulia Bianchi",
                        "role": "Acme",
                        "aliases": ["Giulia", "G. Bianchi"],
                    })),
                )
                .with_evidence(vec![quote_as(
                    &version,
                    EvidenceRole::Mentioned,
                    "Giulia from Acme",
                )]),
            )
            .unwrap(),
    );
    let giulia = library.person(change.target_id).unwrap();
    assert_eq!(giulia.aliases, ["G. Bianchi", "Giulia"]);
    assert_eq!(giulia.role, "Acme");
    let evidence = library.person_evidence(giulia.id).unwrap();
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0].person_id, Some(giulia.id));
    assert_eq!(evidence[0].item_id, None);

    // Projects carry no evidence.
    let (atlas, _) = create_project(&mut library, "Atlas");
    assert!(
        library
            .apply_change(
                NewChange::update(
                    Actor::Curator,
                    TargetKind::Project,
                    atlas.id,
                    fields(json!({"name": "Atlas 2"}))
                )
                .with_evidence(vec![quote_as(
                    &version,
                    EvidenceRole::Mentioned,
                    "Acme"
                )])
            )
            .is_err()
    );
    assert_eq!(library.project(atlas.id).unwrap().name, "Atlas");
}

#[test]
fn quotes_of_a_merged_person_are_read_as_the_other_persons() {
    let (_dir, _clock, mut library) = library();
    let (_, version) = note(
        &mut library,
        "Giulia sends the keys. G. Bianchi owns the budget.",
    );
    let mention = |library: &mut Library, name: &str, text: &str| {
        let change = applied(
            library
                .apply_change(
                    NewChange::create(
                        Actor::Curator,
                        TargetKind::Person,
                        fields(json!({ "name": name })),
                    )
                    .with_evidence(vec![quote_as(
                        &version,
                        EvidenceRole::Mentioned,
                        text,
                    )]),
                )
                .unwrap(),
        );
        change.target_id
    };
    let giulia = mention(&mut library, "Giulia Bianchi", "Giulia sends the keys");
    let duplicate = mention(&mut library, "G. Bianchi", "G. Bianchi owns the budget");
    let merge = applied(
        library
            .apply_change(NewChange::merge(
                Actor::User,
                TargetKind::Person,
                duplicate,
                giulia,
            ))
            .unwrap(),
    );
    let quotes = |library: &Library| -> Vec<String> {
        library
            .person_evidence(giulia)
            .unwrap()
            .into_iter()
            .map(|evidence| evidence.quote)
            .collect()
    };
    assert_eq!(
        quotes(&library),
        ["Giulia sends the keys", "G. Bianchi owns the budget"]
    );
    library.undo_change(merge.id).unwrap();
    assert_eq!(quotes(&library), ["Giulia sends the keys"]);
}
