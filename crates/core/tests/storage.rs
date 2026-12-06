//! Repository tests: a real library on disk, driven headless through the core API.

mod common;

use std::path::PathBuf;

use common::{DAY, MINUTE, ManualClock, library};
use tempfile::TempDir;
use trama_core::storage::*;

fn segment(role: Role, start_ms: i64, text: &str) -> NewSegment {
    NewSegment {
        role,
        start_ms,
        end_ms: start_ms + 2_000,
        text: text.to_owned(),
    }
}

fn track(meeting: Id, role: Role) -> NewTrack {
    let dir = Library::meeting_audio_dir(meeting);
    NewTrack {
        role,
        audio_path: dir.join(format!("{}.wav", role.as_str())),
        timing_path: Some(dir.join(format!("{}.timing", role.as_str()))),
        device: Some("Test device".into()),
    }
}

fn summary(title: &str) -> NewSummary {
    NewSummary {
        title: title.into(),
        body: "Body".into(),
        key_points: vec![KeyPoint::at("One", 1_500), KeyPoint::new("Two \"quoted\"")],
        language: "it".into(),
        model: "test-model".into(),
        prompt_version: "1".into(),
    }
}

/// A meeting with two tracks and a transcription.
fn recorded_meeting(library: &mut Library, segments: &[NewSegment]) -> (Source, Version) {
    let meeting = library.create_meeting("it", ManualClock::START).unwrap();
    library
        .add_track(meeting.id, &track(meeting.id, Role::Me))
        .unwrap();
    library
        .add_track(meeting.id, &track(meeting.id, Role::Others))
        .unwrap();
    let version = library
        .add_transcription(meeting.id, "parakeet-ultra-fp32", segments)
        .unwrap();
    (meeting, version)
}

fn hit_sources(hits: &[SearchHit]) -> Vec<Id> {
    hits.iter().map(|hit| hit.source_id).collect()
}

#[test]
fn creates_the_library_layout() {
    let (dir, _, library) = library();
    assert!(dir.path().join(DATABASE_FILE).is_file());
    assert!(dir.path().join(LOCK_FILE).is_file());
    assert!(dir.path().join(AUDIO_DIR).is_dir());
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
}

#[test]
fn data_survives_reopening() {
    let dir = TempDir::new().unwrap();
    let id = {
        let mut library = Library::open(dir.path()).unwrap();
        library.create_note("Kept", "Text").unwrap().id
    };
    let library = Library::open(dir.path()).unwrap();
    assert_eq!(library.source(id).unwrap().title, "Kept");
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
}

#[test]
fn only_one_process_owns_the_library() {
    let (dir, _, library) = library();
    let err = Library::open(dir.path()).unwrap_err();
    assert!(matches!(err, StorageError::Locked(_)), "{err}");
    drop(library);
    Library::open(dir.path()).unwrap();
}

#[test]
fn refuses_a_library_from_a_newer_version() {
    let dir = TempDir::new().unwrap();
    drop(Library::open(dir.path()).unwrap());
    let conn = rusqlite_connection(&dir.path().join(DATABASE_FILE));
    conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    drop(conn);
    let err = Library::open(dir.path()).unwrap_err();
    assert!(matches!(err, StorageError::NewerSchema { .. }), "{err}");
}

#[test]
fn records_a_meeting_with_tracks_and_a_transcription() {
    let (_dir, clock, mut library) = library();
    let (meeting, version) = recorded_meeting(
        &mut library,
        &[
            segment(Role::Me, 0, "Ciao a tutti"),
            segment(Role::Others, 2_500, "Buongiorno"),
        ],
    );
    assert_eq!(meeting.kind, SourceKind::Meeting);
    assert_eq!(meeting.language.as_deref(), Some("it"));
    assert_eq!(
        library.meeting(meeting.id).unwrap().status,
        MeetingStatus::Recording
    );

    clock.advance(MINUTE);
    let updated = library
        .set_meeting_status(meeting.id, MeetingStatus::Ready, Some(65_000))
        .unwrap();
    assert_eq!(updated.status, MeetingStatus::Ready);
    assert_eq!(updated.duration_ms, Some(65_000));

    let tracks = library.tracks(meeting.id).unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].role, Role::Me);
    assert!(tracks[0].audio_path.starts_with(AUDIO_DIR));

    assert_eq!(version.number, 1);
    assert!(version.is_sealed());
    assert_eq!(version.engine.as_deref(), Some("parakeet-ultra-fp32"));
    let segments = library.segments(version.id).unwrap();
    assert_eq!(
        segments.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
        ["Ciao a tutti", "Buongiorno"]
    );
    assert_eq!(segments[1].role, Role::Others);
    assert_eq!(segments[1].seq, 1);
}

#[test]
fn a_meeting_that_never_recorded_can_be_discarded() {
    let (_dir, _clock, mut library) = library();
    let empty = library.create_meeting("it", ManualClock::START).unwrap();
    library.discard_meeting(empty.id).unwrap();
    assert!(library.source(empty.id).is_err());

    let started = library.create_meeting("it", ManualClock::START).unwrap();
    library
        .add_track(started.id, &track(started.id, Role::Me))
        .unwrap();
    assert!(library.discard_meeting(started.id).is_err());
    assert!(library.source(started.id).is_ok());
}

#[test]
fn one_track_per_role_and_paths_inside_the_library() {
    let (_dir, _, mut library) = library();
    let meeting = library.create_meeting("en", ManualClock::START).unwrap();
    library
        .add_track(meeting.id, &track(meeting.id, Role::Me))
        .unwrap();
    assert!(
        library
            .add_track(meeting.id, &track(meeting.id, Role::Me))
            .is_err()
    );

    let outside = NewTrack {
        audio_path: PathBuf::from("/Users/someone/me.wav"),
        ..track(meeting.id, Role::Others)
    };
    assert!(matches!(
        library.add_track(meeting.id, &outside),
        Err(StorageError::Invalid(_))
    ));
}

#[test]
fn a_new_transcription_becomes_the_current_version() {
    let (_dir, _, mut library) = library();
    let (meeting, first) = recorded_meeting(&mut library, &[segment(Role::Me, 0, "prima bozza")]);
    let second = library
        .add_transcription(
            meeting.id,
            "better-engine",
            &[segment(Role::Me, 0, "seconda versione")],
        )
        .unwrap();
    assert_eq!(second.number, 2);
    assert_eq!(
        library.current_version(meeting.id).unwrap().unwrap().id,
        second.id
    );
    assert_eq!(library.versions(meeting.id).unwrap().len(), 2);
    // The old version stays as it was, for what cites it.
    assert_eq!(library.segments(first.id).unwrap()[0].text, "prima bozza");

    assert!(library.search("bozza", 10).unwrap().is_empty());
    assert_eq!(
        hit_sources(&library.search("seconda", 10).unwrap()),
        [meeting.id]
    );
}

#[test]
fn completing_a_transcription_stores_it_and_marks_the_meeting_ready_together() {
    let (_dir, _, mut library) = library();
    let meeting = library.create_meeting("it", ManualClock::START).unwrap();
    library
        .set_meeting_failed(meeting.id, "model_missing")
        .unwrap();
    let version = library
        .complete_transcription(meeting.id, "engine", &[segment(Role::Me, 0, "fatto")])
        .unwrap();
    assert!(version.is_sealed());
    assert_eq!(library.segments(version.id).unwrap()[0].text, "fatto");
    let state = library.meeting(meeting.id).unwrap();
    assert_eq!(state.status, MeetingStatus::Ready);
    assert_eq!(state.error_code, None);

    // In the trash, nothing at all is written.
    let trashed = library.create_meeting("it", ManualClock::START).unwrap();
    library
        .set_meeting_status(trashed.id, MeetingStatus::Processing, None)
        .unwrap();
    library.trash(trashed.id).unwrap();
    assert!(matches!(
        library.complete_transcription(trashed.id, "engine", &[segment(Role::Me, 0, "no")]),
        Err(StorageError::NotFound { .. })
    ));
    assert!(library.versions(trashed.id).unwrap().is_empty());
    assert_eq!(
        library.meeting(trashed.id).unwrap().status,
        MeetingStatus::Processing
    );
}

#[test]
fn note_autosave_coalesces_edits_into_versions() {
    let (_dir, clock, mut library) = library();
    let note = library.create_note("", "Prima").unwrap();
    assert_eq!(note.title_origin, TitleOrigin::Auto);

    clock.advance(MINUTE);
    let v1 = library.save_note(note.id, "Prima riga").unwrap();
    clock.advance(9 * MINUTE);
    let v1_again = library.save_note(note.id, "Prima riga, ancora").unwrap();
    assert_eq!(v1.id, v1_again.id);
    assert_eq!(v1_again.number, 1);
    assert!(!v1_again.is_sealed());

    // Saving the same text changes nothing.
    clock.advance(30 * MINUTE);
    assert_eq!(
        library.save_note(note.id, "Prima riga, ancora").unwrap().id,
        v1.id
    );

    // After a pause, the next edit starts a new version and seals the old one.
    let v2 = library.save_note(note.id, "Dopo la pausa").unwrap();
    assert_eq!(v2.number, 2);
    let versions = library.versions(note.id).unwrap();
    assert_eq!(versions.len(), 2);
    assert!(versions[0].is_sealed());
    assert_eq!(versions[0].body.as_deref(), Some("Prima riga, ancora"));
    assert_eq!(versions[0].sealed_at, Some(versions[0].edited_at));

    // The curator seals the open version before reading it; edits then start a new one.
    let sealed = library.seal_current_version(note.id).unwrap().unwrap();
    assert_eq!(sealed.id, v2.id);
    assert!(sealed.is_sealed());
    clock.advance(MINUTE);
    assert_eq!(
        library
            .save_note(note.id, "Dopo la lettura")
            .unwrap()
            .number,
        3
    );
}

#[test]
fn sealed_versions_and_segments_never_change() {
    let (dir, _, mut library) = library();
    let (_, version) = recorded_meeting(&mut library, &[segment(Role::Me, 0, "fisso")]);
    let note = library.create_note("N", "testo").unwrap();
    let note_version = library.seal_current_version(note.id).unwrap().unwrap();
    drop(library);

    let conn = rusqlite_connection(&dir.path().join(DATABASE_FILE));
    let edit_note = conn.execute(
        "UPDATE source_version SET body = 'altro' WHERE id = ?1",
        [note_version.id.to_string()],
    );
    assert!(
        edit_note
            .unwrap_err()
            .to_string()
            .contains("sealed version")
    );
    let edit_segment = conn.execute("UPDATE transcript_segment SET text = 'altro'", []);
    assert!(edit_segment.is_err());
    let add_segment = conn.execute(
        "INSERT INTO transcript_segment (version_id, seq, role, start_ms, end_ms, text)
         VALUES (?1, 99, 'me', 0, 1, 'aggiunto')",
        [version.id.to_string()],
    );
    assert!(add_segment.is_err());
}

#[test]
fn summaries_title_the_source_unless_the_user_did() {
    let (_dir, clock, mut library) = library();
    let (meeting, version) = recorded_meeting(&mut library, &[segment(Role::Me, 0, "ok")]);

    let first = library
        .add_summary(version.id, &summary("Titolo automatico"))
        .unwrap();
    assert_eq!(
        first.key_points,
        [KeyPoint::at("One", 1_500), KeyPoint::new("Two \"quoted\"")]
    );
    assert_eq!(
        library.source(meeting.id).unwrap().title,
        "Titolo automatico"
    );

    library
        .set_title(meeting.id, "Mio titolo", TitleOrigin::User)
        .unwrap();
    clock.advance(MINUTE);
    let second = library
        .add_summary(version.id, &summary("Altro titolo"))
        .unwrap();
    assert_eq!(library.source(meeting.id).unwrap().title, "Mio titolo");
    library
        .set_title(meeting.id, "Ignorato", TitleOrigin::Auto)
        .unwrap();
    assert_eq!(library.source(meeting.id).unwrap().title, "Mio titolo");

    assert_eq!(
        library.latest_summary(meeting.id).unwrap().unwrap().id,
        second.id
    );

    // Giving the title back to the summaries takes the newest one.
    let reset = library.reset_title(meeting.id).unwrap();
    assert_eq!(
        (reset.title.as_str(), reset.title_origin),
        ("Altro titolo", TitleOrigin::Auto)
    );
}

#[test]
fn an_edited_summary_keeps_the_generated_one() {
    let (_dir, clock, mut library) = library();
    let (meeting, version) = recorded_meeting(&mut library, &[segment(Role::Me, 0, "ok")]);
    assert!(matches!(
        library.edit_summary(meeting.id, "Nothing yet", &[]),
        Err(StorageError::NotFound { .. })
    ));
    let generated = library.add_summary(version.id, &summary("Titolo")).unwrap();
    clock.advance(MINUTE);
    let edited = library
        .edit_summary(meeting.id, "Corretto", &[KeyPoint::at("Uno", 1_500)])
        .unwrap();
    assert_eq!(edited.version_id, generated.version_id);
    assert_eq!(
        (
            edited.title.as_str(),
            edited.body.as_str(),
            edited.model.as_str()
        ),
        ("Titolo", "Corretto", USER_SUMMARY_MODEL)
    );
    assert_eq!(edited.language, generated.language);
    assert_eq!(library.latest_summary(meeting.id).unwrap().unwrap(), edited);
    assert_eq!(library.source(meeting.id).unwrap().title, "Titolo");
}

#[test]
fn key_points_stored_as_plain_text_are_still_read() {
    let (dir, _clock, mut library) = library();
    let (meeting, version) = recorded_meeting(&mut library, &[segment(Role::Me, 0, "ok")]);
    library.add_summary(version.id, &summary("Titolo")).unwrap();
    drop(library);
    let conn = rusqlite_connection(&dir.path().join(DATABASE_FILE));
    conn.execute("UPDATE summary SET key_points = '[\"Vecchio\"]'", [])
        .unwrap();
    drop(conn);
    let library = Library::open(dir.path()).unwrap();
    let stored = library.latest_summary(meeting.id).unwrap().unwrap();
    assert_eq!(stored.key_points, [KeyPoint::new("Vecchio")]);
}

#[test]
fn the_meeting_language_has_a_default() {
    let (_dir, _clock, mut library) = library();
    assert_eq!(
        library.meeting_language().unwrap(),
        DEFAULT_MEETING_LANGUAGE
    );
    library
        .set_setting(MEETING_LANGUAGE_SETTING, " it ")
        .unwrap();
    assert_eq!(library.meeting_language().unwrap(), "it");
}

#[test]
fn recording_notes_stay_editable() {
    let (_dir, clock, mut library) = library();
    let (meeting, _) = recorded_meeting(&mut library, &[]);
    let late = library
        .add_recording_note(meeting.id, 90_000, "dopo")
        .unwrap();
    let early = library
        .add_recording_note(meeting.id, 5_000, "decisione sul budget")
        .unwrap();
    assert_eq!(
        library
            .recording_notes(meeting.id)
            .unwrap()
            .iter()
            .map(|n| n.id)
            .collect::<Vec<_>>(),
        [early.id, late.id]
    );

    clock.advance(DAY);
    let edited = library
        .update_recording_note(meeting.id, early.id, "decisione sul calendario")
        .unwrap();
    assert_eq!(edited.updated_at, clock.now());
    // The moment it was taken at stays.
    assert_eq!(edited.at_ms, early.at_ms);
    assert_eq!(edited.created_at, early.created_at);
    assert!(library.search("budget", 10).unwrap().is_empty());
    let hits = library.search("calendario", 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        hits[0].target,
        HitTarget::RecordingNote { note_id: early.id }
    );

    // A note is changed or deleted only through its own meeting.
    let other = library.create_meeting("it", clock.now()).unwrap();
    assert!(matches!(
        library.update_recording_note(other.id, early.id, "altrove"),
        Err(StorageError::NotFound { .. })
    ));
    assert!(matches!(
        library.delete_recording_note(other.id, early.id),
        Err(StorageError::NotFound { .. })
    ));

    let deleted = library.delete_recording_note(meeting.id, early.id).unwrap();
    assert_eq!(deleted, edited);
    assert_eq!(
        library.recording_notes(meeting.id).unwrap(),
        std::slice::from_ref(&late)
    );
    assert!(library.search("calendario", 10).unwrap().is_empty());
    assert!(matches!(
        library.delete_recording_note(meeting.id, early.id),
        Err(StorageError::NotFound { .. })
    ));

    // Restored: the same note in the same place, once, and found again.
    library.restore_recording_note(&deleted).unwrap();
    assert_eq!(library.recording_notes(meeting.id).unwrap(), [edited, late]);
    assert_eq!(library.search("calendario", 10).unwrap().len(), 1);
    assert!(library.restore_recording_note(&deleted).is_err());
    assert_eq!(library.recording_notes(meeting.id).unwrap().len(), 2);
}

#[test]
fn search_ignores_case_and_accents_and_matches_prefixes() {
    let (_dir, _, mut library) = library();
    let (meeting, version) = recorded_meeting(
        &mut library,
        &[
            segment(Role::Me, 0, "Parliamo del rilascio"),
            segment(Role::Others, 3_000, "Perché la Città è in ritardo?"),
        ],
    );
    let note = library
        .create_note("", "L'università chiede il rilascio")
        .unwrap();

    let hits = library.search("perche citta", 10).unwrap();
    assert_eq!(hits.len(), 1);
    let segments = library.segments(version.id).unwrap();
    assert_eq!(
        hits[0].target,
        HitTarget::Segment {
            version_id: version.id,
            segment_id: segments[1].id
        }
    );
    assert!(
        hits[0]
            .excerpt
            .contains(&format!("{HIGHLIGHT_START}Perché{HIGHLIGHT_END}"))
    );

    let mut found = hit_sources(&library.search("RILASC", 10).unwrap());
    found.sort();
    let mut expected = vec![meeting.id, note.id];
    expected.sort();
    assert_eq!(found, expected);

    let note_hits = library.search("universita", 10).unwrap();
    let note_version = library.current_version(note.id).unwrap().unwrap();
    assert_eq!(
        note_hits[0].target,
        HitTarget::Note {
            version_id: note_version.id
        }
    );

    assert!(library.search("NEAR(\"", 10).unwrap().is_empty());
    assert!(library.search("   ", 10).unwrap().is_empty());
}

#[test]
fn search_follows_note_edits() {
    let (_dir, clock, mut library) = library();
    let note = library.create_note("", "vecchio testo").unwrap();
    clock.advance(MINUTE);
    library.save_note(note.id, "nuovo testo").unwrap();
    assert!(library.search("vecchio", 10).unwrap().is_empty());

    clock.advance(20 * MINUTE);
    library.save_note(note.id, "testo definitivo").unwrap();
    assert!(
        library.search("nuovo", 10).unwrap().is_empty(),
        "old versions are not searched"
    );
    assert_eq!(
        hit_sources(&library.search("definitivo", 10).unwrap()),
        [note.id]
    );
}

#[test]
fn lists_sources_newest_first_with_paging() {
    let (_dir, clock, mut library) = library();
    let mut ids = Vec::new();
    for title in ["a", "b", "c"] {
        clock.advance(MINUTE);
        ids.push(library.create_note(title, "").unwrap().id);
    }
    let meeting = library.create_meeting("it", clock.now() + MINUTE).unwrap();

    let all = library.list_sources(None, None, 10).unwrap();
    assert_eq!(
        all.iter().map(|s| s.id).collect::<Vec<_>>(),
        [meeting.id, ids[2], ids[1], ids[0]]
    );

    let notes = library
        .list_sources(Some(SourceKind::Note), None, 2)
        .unwrap();
    assert_eq!(
        notes.iter().map(|s| s.id).collect::<Vec<_>>(),
        [ids[2], ids[1]]
    );
    let older = library
        .list_sources(
            Some(SourceKind::Note),
            Some(SourceCursor::after(&notes[1])),
            2,
        )
        .unwrap();
    assert_eq!(older.iter().map(|s| s.id).collect::<Vec<_>>(), [ids[0]]);
}

#[test]
fn paging_keeps_sources_with_the_same_date() {
    let (_dir, _clock, mut library) = library();
    // Five notes created in the same millisecond: the clock does not move.
    let mut ids: Vec<Id> = (0..5)
        .map(|i| library.create_note(&format!("n{i}"), "").unwrap().id)
        .collect();
    ids.sort();
    ids.reverse();

    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = library.list_sources(None, cursor, 2).unwrap();
        let Some(last) = page.last() else { break };
        cursor = Some(SourceCursor::after(last));
        seen.extend(page.iter().map(|s| s.id));
    }
    assert_eq!(
        seen, ids,
        "every source once, in order, across page boundaries"
    );
}

#[test]
fn list_items_carry_the_start_of_the_current_text() {
    let (_dir, clock, mut library) = library();
    let note = library.create_note("", "# First").unwrap();
    clock.advance(MINUTE);
    library.save_note(note.id, "# Second").unwrap();
    let long = library
        .create_note("", &"è".repeat(LIST_TEXT_CHARS as usize + 50))
        .unwrap();
    let empty = library.create_note("", "").unwrap();
    let (meeting, _) = recorded_meeting(&mut library, &[segment(Role::Me, 0, "ciao")]);

    let items = library.list_source_items(None, None, 10).unwrap();
    let text = |id: Id| {
        items
            .iter()
            .find(|item| item.source.id == id)
            .unwrap()
            .text_start
            .clone()
    };
    assert_eq!(text(note.id).as_deref(), Some("# Second"));
    assert_eq!(
        text(long.id).unwrap().chars().count(),
        LIST_TEXT_CHARS as usize
    );
    assert_eq!(text(empty.id), None);
    assert_eq!(text(meeting.id), None);
}

#[test]
fn trash_hides_sources_until_restored() {
    let (_dir, _, mut library) = library();
    let (meeting, _) = recorded_meeting(&mut library, &[segment(Role::Me, 0, "riservato")]);
    let note = library.create_note("Nota", "riservato anche qui").unwrap();

    library
        .set_meeting_status(meeting.id, MeetingStatus::Ready, Some(60_000))
        .unwrap();
    library.trash(meeting.id).unwrap();
    assert_eq!(library.list_sources(None, None, 10).unwrap().len(), 1);
    assert_eq!(
        hit_sources(&library.search("riservato", 10).unwrap()),
        [note.id]
    );
    assert_eq!(library.list_trash().unwrap()[0].id, meeting.id);
    assert!(library.source(meeting.id).unwrap().deleted_at.is_some());
    assert!(matches!(
        library.add_recording_note(meeting.id, 0, "x"),
        Err(StorageError::NotFound { .. })
    ));

    library.restore(meeting.id).unwrap();
    assert_eq!(library.list_sources(None, None, 10).unwrap().len(), 2);
    assert_eq!(library.search("riservato", 10).unwrap().len(), 2);
    assert!(library.list_trash().unwrap().is_empty());
}

#[test]
fn purging_the_trash_removes_everything_and_returns_audio() {
    let (dir, clock, mut library) = library();
    let (meeting, version) =
        recorded_meeting(&mut library, &[segment(Role::Me, 0, "da eliminare")]);
    library
        .add_recording_note(meeting.id, 1_000, "nota da eliminare")
        .unwrap();
    library
        .add_summary(version.id, &summary("Riassunto"))
        .unwrap();
    let recent = library
        .create_note("Recente", "da eliminare più tardi")
        .unwrap();

    library
        .set_meeting_status(meeting.id, MeetingStatus::Ready, Some(60_000))
        .unwrap();
    library.trash(meeting.id).unwrap();
    clock.advance(TRASH_RETENTION_DAYS * DAY);
    library.trash(recent.id).unwrap();

    let purged = library
        .purge_trash(clock.now() - TRASH_RETENTION_DAYS * DAY + 1)
        .unwrap();
    assert_eq!(purged.sources, [meeting.id]);
    let audio_dir = Library::meeting_audio_dir(meeting.id);
    assert_eq!(purged.audio_paths.len(), 5);
    assert!(purged.audio_paths.iter().all(|p| p.starts_with(&audio_dir)));
    assert!(purged.audio_paths.contains(&audio_dir));

    assert!(matches!(
        library.source(meeting.id),
        Err(StorageError::NotFound { .. })
    ));
    assert_eq!(library.list_trash().unwrap()[0].id, recent.id);
    drop(library);

    let conn = rusqlite_connection(&dir.path().join(DATABASE_FILE));
    let count = |sql: &str| -> i64 {
        conn.query_row(sql, [meeting.id.to_string()], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(
        count("SELECT COUNT(*) FROM source_version WHERE source_id = ?1"),
        0
    );
    assert_eq!(
        count("SELECT COUNT(*) FROM meeting WHERE source_id = ?1"),
        0
    );
    assert_eq!(count("SELECT COUNT(*) FROM track WHERE meeting_id = ?1"), 0);
    assert_eq!(
        count("SELECT COUNT(*) FROM recording_note WHERE meeting_id = ?1"),
        0
    );
    // Only the purged meeting had segments and summaries.
    assert_eq!(
        count("SELECT COUNT(*) FROM transcript_segment WHERE ?1 IS NOT NULL"),
        0
    );
    assert_eq!(
        count("SELECT COUNT(*) FROM summary WHERE ?1 IS NOT NULL"),
        0
    );
    let indexed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM segment_search WHERE segment_search MATCH 'eliminare'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(indexed, 0);
    let indexed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM text_search WHERE source_id = ?1",
            [meeting.id.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(indexed, 0);
}

#[test]
fn audio_deletion_is_recorded() {
    let (_dir, clock, mut library) = library();
    let (meeting, _) = recorded_meeting(&mut library, &[]);
    clock.advance(DAY);
    let updated = library.mark_audio_deleted(meeting.id).unwrap();
    assert_eq!(updated.audio_deleted_at, Some(clock.now()));
    clock.advance(DAY);
    assert_eq!(
        library
            .mark_audio_deleted(meeting.id)
            .unwrap()
            .audio_deleted_at,
        updated.audio_deleted_at
    );
}

#[test]
fn settings_round_trip() {
    let (_dir, _, mut library) = library();
    assert_eq!(library.setting("meeting.language").unwrap(), None);
    library.set_setting("meeting.language", "it").unwrap();
    library.set_setting("meeting.language", "en").unwrap();
    assert_eq!(
        library.setting("meeting.language").unwrap().as_deref(),
        Some("en")
    );
}

#[test]
fn backs_up_a_consistent_copy() {
    let (dir, _, mut library) = library();
    let note = library.create_note("Salvata", "nel backup").unwrap();
    let backup_dir = TempDir::new().unwrap();
    library
        .backup_database(backup_dir.path().join(DATABASE_FILE))
        .unwrap();
    drop(library);
    drop(dir);

    let restored = Library::open(backup_dir.path()).unwrap();
    assert_eq!(restored.source(note.id).unwrap().title, "Salvata");
    assert_eq!(
        hit_sources(&restored.search("backup", 10).unwrap()),
        [note.id]
    );
}

#[test]
fn unknown_ids_are_reported() {
    let (_dir, _, mut library) = library();
    let missing = Id::now_v7();
    assert!(matches!(
        library.source(missing),
        Err(StorageError::NotFound { .. })
    ));
    assert!(matches!(
        library.meeting(missing),
        Err(StorageError::NotFound { .. })
    ));
    assert!(matches!(
        library.save_note(missing, "x"),
        Err(StorageError::NotFound { .. })
    ));
    assert!(matches!(
        library.trash(missing),
        Err(StorageError::NotFound { .. })
    ));
    assert!(matches!(
        library.add_transcription(missing, "e", &[]),
        Err(StorageError::NotFound { .. })
    ));
    // A note is not a meeting.
    let note = library.create_note("N", "").unwrap();
    assert!(matches!(
        library.add_recording_note(note.id, 0, "x"),
        Err(StorageError::NotFound { .. })
    ));
}

/// A raw connection, for checks the API deliberately does not allow.
fn rusqlite_connection(path: &std::path::Path) -> rusqlite::Connection {
    rusqlite::Connection::open(path).unwrap()
}

#[test]
fn list_items_carry_meeting_status_and_length_and_counts() {
    let (_dir, clock, mut library) = library();
    let note = library.create_note("Idee", "testo").unwrap();
    clock.advance(MINUTE);
    let meeting = library.create_meeting("it", clock.now()).unwrap();
    library
        .set_meeting_status(meeting.id, MeetingStatus::Processing, Some(48 * MINUTE))
        .unwrap();

    let items = library.list_source_items(None, None, 10).unwrap();
    assert_eq!(
        items[0].meeting,
        Some(MeetingBrief {
            status: MeetingStatus::Processing,
            duration_ms: Some(48 * MINUTE)
        })
    );
    assert_eq!(items[1].source.id, note.id);
    assert_eq!(items[1].meeting, None);

    assert_eq!(
        library.source_counts().unwrap(),
        SourceCounts {
            meetings: 1,
            notes: 1
        }
    );
    library.trash(note.id).unwrap();
    assert_eq!(library.source_counts().unwrap().notes, 0);
    assert_eq!(
        library
            .source_items(&[note.id, meeting.id])
            .unwrap()
            .iter()
            .map(|item| item.source.id)
            .collect::<Vec<_>>(),
        [meeting.id],
        "sources in the trash are left out"
    );
}

#[test]
fn search_sources_groups_hits_with_their_moment() {
    let (_dir, clock, mut library) = library();
    let (meeting, _) = recorded_meeting(
        &mut library,
        &[
            segment(Role::Me, 0, "Parliamo del budget"),
            segment(Role::Others, 65_000, "Il budget è approvato"),
            segment(Role::Me, 90_000, "Budget per il Q3"),
            segment(Role::Others, 120_000, "Ancora il budget"),
        ],
    );
    library
        .add_recording_note(meeting.id, 30_000, "budget da rivedere")
        .unwrap();
    clock.advance(MINUTE);
    let titled = library
        .create_note("Budget 2027", "nessuna parola utile")
        .unwrap();
    let other = library.create_note("", "il budget del marketing").unwrap();

    let results = library.search_sources("budget", None, 10).unwrap();
    assert_eq!(
        results[0].item.source.id, titled.id,
        "a matching title comes first"
    );
    assert_eq!(results[0].hits[0].target, HitTarget::Title);
    assert_eq!(
        results[0].hits[0].excerpt,
        format!("{HIGHLIGHT_START}Budget{HIGHLIGHT_END} 2027")
    );

    let found = results
        .iter()
        .find(|r| r.item.source.id == meeting.id)
        .unwrap();
    assert_eq!(found.hits.len(), HITS_PER_SOURCE);
    assert!(found.hits.iter().all(|hit| hit.at_ms.is_some()));
    assert!(found.item.meeting.is_some());
    let all_moments: Vec<i64> = library
        .search("budget", 50)
        .unwrap()
        .iter()
        .filter(|hit| hit.source_id == meeting.id)
        .filter_map(|hit| hit.at_ms)
        .collect();
    assert!(all_moments.contains(&65_000));
    assert!(
        all_moments.contains(&30_000),
        "a recording note has its moment"
    );
    assert!(results.iter().any(|r| r.item.source.id == other.id));

    let notes = library
        .search_sources("budget", Some(SourceKind::Note), 10)
        .unwrap();
    assert!(notes.iter().all(|r| r.item.source.kind == SourceKind::Note));
    assert_eq!(notes.len(), 2);
    assert_eq!(library.search_sources("budget", None, 1).unwrap().len(), 1);
    assert!(library.search_sources("  ", None, 10).unwrap().is_empty());

    library.trash(titled.id).unwrap();
    assert!(library.search_sources("2027", None, 10).unwrap().is_empty());
}

#[test]
fn search_sources_any_matches_any_word_and_ranks_rare_words_first() {
    let (_dir, clock, mut library) = library();
    let (meeting, _) = recorded_meeting(
        &mut library,
        &[
            segment(Role::Me, 0, "Il budget del marketing"),
            segment(Role::Others, 5_000, "Parliamo dello zafferano"),
        ],
    );
    clock.advance(MINUTE);
    let common: Vec<Id> = (0..3)
        .map(|n| {
            library
                .create_note("", &format!("Il budget numero {n}"))
                .unwrap()
                .id
        })
        .collect();
    let both = library
        .create_note("", "Lo zafferano costa, serve budget")
        .unwrap();
    let titled = library
        .create_note("Zafferano", "nessuna parola utile")
        .unwrap();
    let question = "Qual è il budget dello zafferano?";

    // The search box needs every word: only the note with both.
    let typed = library
        .search_sources("budget zafferano", None, 10)
        .unwrap();
    assert_eq!(typed.len(), 1);
    assert_eq!(typed[0].item.source.id, both.id);

    // Any word finds the others, with the rare word first: the sources with
    // "zafferano" come before those with "budget" only.
    let found = library
        .search_sources_any(question, AnyWord::default(), None, 10)
        .unwrap();
    let ids: Vec<Id> = found.iter().map(|r| r.item.source.id).collect();
    assert_eq!(ids.len(), 5, "{ids:?}");
    assert!(ids[..2].contains(&both.id) && ids[..2].contains(&meeting.id));
    assert!(ids[2..].iter().all(|id| common.contains(id)));
    // The meeting has both words, in two lines: each line is a hit.
    let meeting_hits = &found
        .iter()
        .find(|r| r.item.source.id == meeting.id)
        .unwrap()
        .hits;
    assert_eq!(meeting_hits.len(), 2);
    // Titles are not read unless asked for.
    assert!(!ids.contains(&titled.id));

    let titles_first = AnyWord {
        titles_first: true,
        ..AnyWord::default()
    };
    let found = library
        .search_sources_any(question, titles_first, None, 10)
        .unwrap();
    assert_eq!(found[0].item.source.id, titled.id);
    assert_eq!(found[0].hits[0].target, HitTarget::Title);
    assert_eq!(
        found[0].hits[0].excerpt,
        format!("{HIGHLIGHT_START}Zafferano{HIGHLIGHT_END}")
    );

    let notes = library
        .search_sources_any(question, AnyWord::default(), Some(SourceKind::Note), 10)
        .unwrap();
    assert_eq!(notes.len(), 4);
    assert_eq!(
        library
            .search_sources_any(question, AnyWord::default(), None, 2)
            .unwrap()
            .len(),
        2
    );
    // Stop words alone, or query syntax alone, search for nothing.
    for nothing in ["Qual è il?", "\" ( ) * : ^ -"] {
        assert!(
            library
                .search_sources_any(nothing, AnyWord::default(), None, 10)
                .unwrap()
                .is_empty()
        );
    }
    // Query syntax typed in a question is read as words.
    let found = library
        .search_sources_any("zafferano\" OR NEAR(", AnyWord::default(), None, 10)
        .unwrap();
    assert_eq!(found.len(), 2);

    library.trash(both.id).unwrap();
    let found = library
        .search_sources_any(question, AnyWord::default(), None, 10)
        .unwrap();
    assert!(found.iter().all(|r| r.item.source.id != both.id));
}

/// The sources whose title `search_sources` matched, by title.
fn title_hits(library: &Library, input: &str) -> Vec<String> {
    let mut titles: Vec<String> = library
        .search_sources(input, None, 50)
        .unwrap()
        .into_iter()
        .filter(|r| r.hits.iter().any(|hit| hit.target == HitTarget::Title))
        .map(|r| r.item.source.title)
        .collect();
    titles.sort();
    titles
}

#[test]
fn search_sources_finds_titles_ignoring_case_and_accents() {
    let (_dir, _clock, mut library) = library();
    // The bodies hold none of the words searched: only a title can match.
    for title in [
        "Riunione università",
        "ÈLITE del progetto",
        "Perché la Città?",
        "Attività di marzo",
        "Budget Q3",
        "Straße nach Köln",
        "ΣΠΙΤΙ nuovo",
        "Unicità",
    ] {
        library.create_note(title, "nessuna parola utile").unwrap();
    }

    // As at v0.2.4: every title `title_excerpt` matches, whatever its case and accents.
    let cases: &[(&str, &[&str])] = &[
        ("universita", &["Riunione università"]),
        ("università", &["Riunione università"]),
        ("UNIVERSITÀ", &["Riunione università"]),
        ("elite", &["ÈLITE del progetto"]),
        ("èlite", &["ÈLITE del progetto"]),
        ("citta perch", &["Perché la Città?"]),
        ("Città", &["Perché la Città?"]),
        ("attivita marzo", &["Attività di marzo"]),
        ("unicita", &["Unicità"]),
        ("bud q", &["Budget Q3"]),
        ("strasse", &[]),
        ("straße", &["Straße nach Köln"]),
        ("koln", &["Straße nach Köln"]),
        ("σπιτι", &["ΣΠΙΤΙ nuovo"]),
        ("ità", &[]),
        ("nuovo budget", &[]),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .map(|(input, expected)| (input, expected, title_hits(&library, input)))
        .filter(|(_, expected, found)| found != *expected)
        .map(|(input, expected, found)| format!("{input:?}: {found:?} instead of {expected:?}"))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");

    // The title is the only match, and the hit carries it marked.
    let results = library.search_sources("universita", None, 10).unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].hits.len(), 1);
    assert_eq!(
        results[0].hits[0].excerpt,
        format!("Riunione {HIGHLIGHT_START}università{HIGHLIGHT_END}")
    );
}

/// A transcribed meeting and its versions, the first and a second one transcribed again.
fn transcribed_twice(library: &mut Library) -> (Id, Id, Id) {
    let meeting = library.create_meeting("it", ManualClock::START).unwrap().id;
    let first = library
        .add_transcription(meeting, "engine", &[segment(Role::Others, 0, "Uno.")])
        .unwrap()
        .id;
    let second = library
        .add_transcription(meeting, "engine", &[segment(Role::Others, 0, "Due.")])
        .unwrap()
        .id;
    (meeting, first, second)
}

#[test]
fn curation_replies_are_kept_for_a_retry_of_the_same_version() {
    let (_dir, clock, mut library) = library();
    let (meeting, first, second) = transcribed_twice(&mut library);
    let reply = KeptReply::Reply(r#"{"assignments": []}"#.into());

    let cut_short = library.start_curation(first, None, "m", "v").unwrap();
    library
        .keep_curation_reply(cut_short.id, "assign", &reply)
        .unwrap();
    library
        .keep_curation_reply(cut_short.id, "extract", &KeptReply::CutAt(8192))
        .unwrap();
    library
        .finish_curation(cut_short.id, CurationState::Failed)
        .unwrap();
    // A later run of the same version finds them; another version does not.
    clock.advance(MINUTE);
    let retry = library.start_curation(first, None, "m", "v").unwrap();
    assert_eq!(
        library.kept_curation_reply(first, "assign").unwrap(),
        Some(reply.clone())
    );
    assert_eq!(
        library.kept_curation_reply(first, "extract").unwrap(),
        Some(KeptReply::CutAt(8192))
    );
    assert_eq!(library.kept_curation_reply(second, "assign").unwrap(), None);
    assert_eq!(library.kept_curation_reply(first, "other").unwrap(), None);
    // The latest reply under a key wins.
    let newer = KeptReply::Reply(r#"{"assignments": [1]}"#.into());
    clock.advance(MINUTE);
    library
        .keep_curation_reply(retry.id, "assign", &newer)
        .unwrap();
    assert_eq!(
        library.kept_curation_reply(first, "assign").unwrap(),
        Some(newer)
    );
    assert_eq!(library.kept_curation_replies(meeting).unwrap(), 3);
}

#[test]
fn a_done_run_of_any_version_forgets_the_kept_replies_of_the_source() {
    let (_dir, _clock, mut library) = library();
    let (meeting, first, second) = transcribed_twice(&mut library);
    let reply = KeptReply::Reply("{}".into());
    let old = library.start_curation(first, None, "m", "v").unwrap();
    library.keep_curation_reply(old.id, "a", &reply).unwrap();
    library
        .finish_curation(old.id, CurationState::Failed)
        .unwrap();
    // Another source keeps its own.
    let (other, other_version, _) = transcribed_twice(&mut library);
    let kept = library
        .start_curation(other_version, None, "m", "v")
        .unwrap();
    library.keep_curation_reply(kept.id, "a", &reply).unwrap();

    let run = library.start_curation(second, None, "m", "v").unwrap();
    library.keep_curation_reply(run.id, "b", &reply).unwrap();
    library
        .finish_curation(run.id, CurationState::Done)
        .unwrap();
    assert_eq!(library.kept_curation_replies(meeting).unwrap(), 0);
    assert_eq!(library.kept_curation_reply(first, "a").unwrap(), None);
    assert_eq!(library.kept_curation_replies(other).unwrap(), 1);
}

/// A run of no job that kept a reply on `version`, and another source with a kept reply.
fn earlier_run_and_other_source(library: &mut Library, version: Id) -> Id {
    let earlier = library.start_curation(version, None, "m", "v").unwrap();
    library
        .keep_curation_reply(earlier.id, "earlier", &KeptReply::Reply("{}".into()))
        .unwrap();
    library
        .finish_curation(earlier.id, CurationState::Failed)
        .unwrap();
    let (other, other_version, _) = transcribed_twice(library);
    let kept = library
        .start_curation(other_version, None, "m", "v")
        .unwrap();
    library
        .keep_curation_reply(kept.id, "a", &KeptReply::Reply("{}".into()))
        .unwrap();
    other
}

#[test]
fn a_job_failed_for_good_forgets_the_kept_replies_of_its_source() {
    let (_dir, clock, mut library) = library();
    let (meeting, first, second) = transcribed_twice(&mut library);
    let other = earlier_run_and_other_source(&mut library, second);
    let job = library.enqueue_job(JobKind::Curate, meeting).unwrap();
    let attempt = |library: &mut Library, key: &str| {
        let claimed = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        assert_eq!(claimed.id, job.id);
        let run = library
            .start_curation(first, Some(job.id), "m", "v")
            .unwrap();
        library
            .keep_curation_reply(run.id, key, &KeptReply::Reply("{}".into()))
            .unwrap();
        library
            .finish_curation(run.id, CurationState::Failed)
            .unwrap();
    };
    // A retryable failure keeps them for the retry.
    attempt(&mut library, "a");
    let queued = library.fail_job(job.id, "network", "", true).unwrap();
    assert_eq!(queued.state, JobState::Queued);
    assert_eq!(library.kept_curation_replies(meeting).unwrap(), 2);
    // A failure for good forgets those of every attempt, and those of the runs of other
    // jobs on the source, which a retry would reuse; not those of another source.
    clock.advance(DAY);
    attempt(&mut library, "b");
    assert_eq!(library.kept_curation_replies(meeting).unwrap(), 3);
    let failed = library.fail_job(job.id, "truncated", "", false).unwrap();
    assert_eq!(failed.state, JobState::Failed);
    assert_eq!(library.kept_curation_replies(meeting).unwrap(), 0);
    assert_eq!(library.kept_curation_replies(other).unwrap(), 1);
}

#[test]
fn a_job_interrupted_on_its_last_attempt_forgets_the_kept_replies_of_its_source() {
    let (dir, clock, mut library) = library();
    let (meeting, first, second) = transcribed_twice(&mut library);
    let other = earlier_run_and_other_source(&mut library, second);
    let job = library.enqueue_job(JobKind::Curate, meeting).unwrap();
    for attempt in 1..=job.max_attempts {
        let claimed = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        let run = library
            .start_curation(first, Some(job.id), "m", "v")
            .unwrap();
        library
            .keep_curation_reply(run.id, &format!("k{attempt}"), &KeptReply::CutAt(1))
            .unwrap();
        if attempt < job.max_attempts {
            library
                .finish_curation(run.id, CurationState::Failed)
                .unwrap();
            library.fail_job(claimed.id, "network", "", true).unwrap();
            clock.advance(DAY);
        }
    }
    // The app stops in the middle of the last attempt.
    drop(library);
    let library = Library::open_with_clock(dir.path(), Box::new(clock.clone())).unwrap();
    assert_eq!(library.recovery().failed_jobs, [job.id]);
    assert_eq!(library.kept_curation_replies(meeting).unwrap(), 0);
    assert_eq!(library.kept_curation_replies(other).unwrap(), 1);
}

#[test]
fn opening_the_library_forgets_kept_replies_older_than_a_week_that_no_job_will_use() {
    let (dir, clock, mut library) = library();
    // A source, its curate job, queued or cancelled, and a reply kept by a run of it.
    let kept = |library: &mut Library, cancel: bool| -> Id {
        let (meeting, first, _) = transcribed_twice(library);
        let job = library.enqueue_job(JobKind::Curate, meeting).unwrap();
        let run = library
            .start_curation(first, Some(job.id), "m", "v")
            .unwrap();
        library
            .keep_curation_reply(run.id, "a", &KeptReply::Reply("{}".into()))
            .unwrap();
        library
            .finish_curation(run.id, CurationState::Failed)
            .unwrap();
        if cancel {
            library.cancel_job(job.id).unwrap();
        }
        meeting
    };
    let old_cancelled = kept(&mut library, true);
    let old_queued = kept(&mut library, false);
    // A run of no job (the 0.2.0 reread of the backlog has none).
    let (old_orphan, version, _) = transcribed_twice(&mut library);
    let run = library.start_curation(version, None, "m", "v").unwrap();
    library
        .keep_curation_reply(run.id, "a", &KeptReply::CutAt(1))
        .unwrap();
    clock.advance(8 * DAY);
    let recent_cancelled = kept(&mut library, true);

    drop(library);
    let library = Library::open_with_clock(dir.path(), Box::new(clock.clone())).unwrap();
    assert_eq!(library.kept_curation_replies(old_cancelled).unwrap(), 0);
    assert_eq!(library.kept_curation_replies(old_orphan).unwrap(), 0);
    // The queued job will use its own; a cancelled one may still be retried this week.
    assert_eq!(library.kept_curation_replies(old_queued).unwrap(), 1);
    assert_eq!(library.kept_curation_replies(recent_cancelled).unwrap(), 1);
}

#[test]
fn a_transaction_keeps_all_its_writes_or_none() {
    let (dir, clock, mut library) = library();

    // Kept: a plain write and one of the API's own transactions, inside it.
    let kept = library
        .transaction(|library| {
            library.set_setting("test.kept", "yes")?;
            let meeting = library.create_meeting("it", ManualClock::START)?;
            Ok::<_, StorageError>(meeting.id)
        })
        .unwrap();

    // An error undoes everything the work wrote, the API's own transactions included.
    let mut written = None;
    let err = library
        .transaction(|library| {
            library.set_setting("test.failed", "yes")?;
            written = Some(library.create_meeting("it", ManualClock::START)?.id);
            Err::<(), _>(StorageError::Invalid("the work failed"))
        })
        .unwrap_err();
    assert!(matches!(err, StorageError::Invalid("the work failed")));
    assert_eq!(library.setting("test.failed").unwrap(), None);
    assert!(library.source(written.unwrap()).is_err());

    // A nested call cannot commit early: the outer error undoes it too.
    library
        .transaction(|library| {
            library.transaction(|library| library.set_setting("test.nested", "yes"))?;
            assert_eq!(
                library.setting("test.nested").unwrap().as_deref(),
                Some("yes")
            );
            Err::<(), _>(StorageError::Invalid("the outer work failed"))
        })
        .unwrap_err();
    assert_eq!(library.setting("test.nested").unwrap(), None);

    // A nested call that fails undoes only its own writes when the outer one goes on.
    library
        .transaction(|library| {
            library.set_setting("test.outer", "yes")?;
            let inner = library.transaction(|library| {
                library.set_setting("test.inner", "yes")?;
                Err::<(), _>(StorageError::Invalid("the inner work failed"))
            });
            assert!(inner.is_err());
            Ok::<_, StorageError>(())
        })
        .unwrap();
    assert_eq!(library.setting("test.inner").unwrap(), None);
    assert_eq!(
        library.setting("test.outer").unwrap().as_deref(),
        Some("yes")
    );

    // A panic undoes the writes and goes on; the library stays usable.
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        library.transaction(|library| -> Result<()> {
            library.set_setting("test.panicked", "yes")?;
            library.create_meeting("it", ManualClock::START)?;
            panic!("a bug in the middle of the work");
        })
    }));
    assert!(panicked.is_err());
    assert_eq!(library.setting("test.panicked").unwrap(), None);
    library.set_setting("test.after", "yes").unwrap();

    // What was kept is on disk, and only that.
    drop(library);
    let library = Library::open_with_clock(dir.path(), Box::new(clock)).unwrap();
    assert_eq!(
        library.setting("test.kept").unwrap().as_deref(),
        Some("yes")
    );
    assert_eq!(
        library.setting("test.after").unwrap().as_deref(),
        Some("yes")
    );
    assert_eq!(library.setting("test.panicked").unwrap(), None);
    let sources = library.list_source_items(None, None, 10).unwrap();
    let ids: Vec<Id> = sources.iter().map(|s| s.source.id).collect();
    assert_eq!(ids, [kept]);
}
