//! A library written by Windows before #379, whose paths are stored with `\`: once it is
//! opened by this build (the migration that stores them with `/`), its meeting is
//! transcribed, its audio found where the meeting page plays it from, and deleted when it
//! is purged, on whichever platform this runs. That the paths read with either separator
//! on the other platform too is checked by `storage::portable`'s unit tests.

use super::*;

/// The migrations of the schema before #379 (14), as that release ran them: a fixed list,
/// so a later migration does not move it.
const SCHEMA_14: &[&str] = &[
    include_str!("../../src/storage/migrations/0001_initial.sql"),
    include_str!("../../src/storage/migrations/0002_jobs.sql"),
    include_str!("../../src/storage/migrations/0003_providers.sql"),
    include_str!("../../src/storage/migrations/0004_model_usage.sql"),
    include_str!("../../src/storage/migrations/0005_audio_retention.sql"),
    include_str!("../../src/storage/migrations/0006_knowledge.sql"),
    include_str!("../../src/storage/migrations/0007_knowledge_search.sql"),
    include_str!("../../src/storage/migrations/0008_change_source.sql"),
    include_str!("../../src/storage/migrations/0009_maintenance.sql"),
    include_str!("../../src/storage/migrations/0010_page_sections.sql"),
    include_str!("../../src/storage/migrations/0011_curation_replies.sql"),
    include_str!("../../src/storage/migrations/0012_retired_doubts.sql"),
    include_str!("../../src/storage/migrations/0013_change_model.sql"),
    include_str!("../../src/storage/migrations/0014_summary_search.sql"),
];

/// A library folder at schema 14 with a recorded meeting, ready to transcribe, whose
/// tracks are stored as Windows stored them (`audio\<id>\me.wav`), and the audio of a
/// purged meeting still waiting to be deleted, listed the same way. Returns the folder,
/// the meeting and the folder of the purged meeting's audio.
fn written_by_windows() -> (tempfile::TempDir, Id, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let id = Id::now_v7();
    let purged = Id::now_v7();
    let conn = rusqlite::Connection::open(dir.path().join(DATABASE_FILE)).unwrap();
    conn.pragma_update(None, "journal_mode", "WAL").unwrap();
    for (index, script) in SCHEMA_14.iter().enumerate() {
        conn.execute_batch(script).unwrap();
        conn.pragma_update(None, "user_version", index as u32 + 1)
            .unwrap();
    }
    conn.execute(
        "INSERT INTO source (id, kind, language, occurred_at, created_at, updated_at)
         VALUES (?1, 'meeting', 'it', ?2, ?2, ?2)",
        rusqlite::params![id.to_string(), ManualClock::START],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO meeting (source_id, status, duration_ms) VALUES (?1, 'processing', 5500)",
        [id.to_string()],
    )
    .unwrap();
    for (n, role) in ["me", "others"].into_iter().enumerate() {
        conn.execute(
            "INSERT INTO track (id, meeting_id, role, audio_path, timing_path, device)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
            rusqlite::params![
                format!("01900000-0000-7000-8000-00000000000{n}"),
                id.to_string(),
                role,
                format!("audio\\{id}\\{role}.wav"),
                format!("audio\\{id}\\{role}.timing"),
            ],
        )
        .unwrap();
    }
    conn.execute(
        "INSERT INTO setting (key, value) VALUES ('trash.pending_audio', ?1)",
        [serde_json::to_string(&[
            format!("audio\\{purged}\\me.wav"),
            format!("audio\\{purged}"),
        ])
        .unwrap()],
    )
    .unwrap();
    drop(conn);

    // The files, where this platform puts them.
    let audio = dir.path().join(Library::meeting_audio_dir(id));
    std::fs::create_dir_all(&audio).unwrap();
    write_track(
        &audio.join("me.wav"),
        &concat(&[silence(0.5), tone(1.0, 250.0), silence(4.0)]),
    );
    write_track(
        &audio.join("others.wav"),
        &concat(&[silence(2.5), tone(1.0, 500.0), silence(2.0)]),
    );
    for role in ["me", "others"] {
        std::fs::write(audio.join(format!("{role}.timing")), b"").unwrap();
    }
    let purged_audio = dir.path().join(Library::meeting_audio_dir(purged));
    std::fs::create_dir_all(&purged_audio).unwrap();
    std::fs::write(purged_audio.join("me.wav"), b"RIFF").unwrap();
    (dir, id, purged_audio)
}

#[test]
fn a_library_written_by_windows_transcribes_plays_and_purges() {
    let (dir, id, purged_audio) = written_by_windows();
    let library = Library::open_with_clock(dir.path(), Box::new(ManualClock::new())).unwrap();

    // Stored with `/` now, whatever the platform.
    let stored: Vec<String> = {
        let db = rusqlite::Connection::open(dir.path().join(DATABASE_FILE)).unwrap();
        db.prepare("SELECT audio_path FROM track ORDER BY role")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    assert_eq!(
        stored,
        [
            format!("audio/{id}/me.wav"),
            format!("audio/{id}/others.wav")
        ]
    );

    // Plays: the meeting page plays each track from the library folder joined with its
    // path, and finds the file there.
    let tracks = library.tracks(id).unwrap();
    assert_eq!(tracks.len(), 2);
    for track in &tracks {
        assert_eq!(track.audio_path.components().count(), 3);
        assert!(dir.path().join(&track.audio_path).is_file(), "{track:?}");
        let timing = track.timing_path.as_ref().unwrap();
        assert!(dir.path().join(timing).is_file(), "{track:?}");
    }

    // Transcribes.
    let library = Arc::new(Mutex::new(library));
    let (sink, events) = Events::sink_with(PATIENCE);
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Transcribe::new(FakeLoader::default()))],
        sink,
    );
    let job = runner.enqueue(JobKind::Transcribe, id).unwrap();
    let last = events
        .wait_for(|e| e.job.id == job.id && finished(e))
        .pop()
        .unwrap();
    assert_eq!(last.job.state, JobState::Done, "{:?}", last.job);
    drop(runner);
    let mut library = lock(&library);
    let version = library.current_version(id).unwrap().unwrap();
    let words: Vec<String> = library
        .segments(version.id)
        .unwrap()
        .into_iter()
        .map(|s| s.text)
        .collect();
    assert_eq!(words, ["uno", "due"]);

    // Purges: the audio waiting from before goes, and so does this meeting's.
    assert_eq!(
        library.delete_pending_audio().unwrap(),
        Vec::<PathBuf>::new()
    );
    assert!(!purged_audio.exists());
    library.trash(id).unwrap();
    library.delete_for_good(id).unwrap();
    assert_eq!(
        library.delete_pending_audio().unwrap(),
        Vec::<PathBuf>::new()
    );
    assert!(!dir.path().join(Library::meeting_audio_dir(id)).exists());
    assert!(library.pending_audio_deletions().unwrap().is_empty());
}
