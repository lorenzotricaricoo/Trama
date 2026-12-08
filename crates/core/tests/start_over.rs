//! Starting over (#153): what *Clear what the curator knows* and *Delete the library*
//! remove and keep, their refusal while a meeting records or is transcribed, and what a
//! failure in the middle leaves.
//!
//! Every library lives in a temporary folder, and *Delete the library* moves it to a
//! temporary "Trash" of the test's own: nothing here touches the user's Trash.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::events::observe_knowledge;
use common::knowledge::{applied, fields};
use common::{DAY, ManualClock};
use rusqlite::Connection;
use serde_json::json;
use tempfile::TempDir;
use trama_core::storage::*;

/// Every table of the schema, with what clearing the curator's knowledge does to it.
/// A table added by a migration fails [`every_table_is_cleared_or_kept`] until it is
/// listed here and, if the curator makes it, cleared by `clear_curator_knowledge`.
const CLEARED: &[&str] = &[
    "assignment",
    "change",
    "curation",
    "curation_reply",
    "curator_note",
    "doubt",
    "evidence",
    "item",
    "maintenance_check",
    "page",
    "page_citation",
    "page_version",
    "project",
    "project_alias",
];
/// Cleared but for the user's own rows: the person marked as "me" and their other
/// names, and the jobs that are not the curator's. The pieces of the items go with them,
/// with their vectors, and so do the marks of the items still to index; the pieces of the
/// sources, and theirs, stay (#432).
const PARTLY_CLEARED: &[&str] = &[
    "person",
    "person_alias",
    "job",
    "embedding_piece",
    "embedding",
    "embedding_stale",
];
/// Conversations with Trama are the user's: they stay, and a citation of a cleared item
/// keeps its source and minute.
const KEPT: &[&str] = &[
    "conversation",
    "conversation_citation",
    "conversation_sentence",
    "conversation_turn",
    "document",
    "document_page",
    "meeting",
    "model_usage",
    "provider",
    "provider_model",
    "recording_note",
    "setting",
    "source",
    "source_version",
    "summary",
    "task_model",
    "track",
    "transcript_segment",
];

/// The library's folder inside an app data folder that also holds the app's own files,
/// as on a Mac: `settings.json` and the downloaded models must survive.
struct Setup {
    temp: TempDir,
    clock: ManualClock,
    library: Library,
}

impl Setup {
    fn new() -> Self {
        let temp = TempDir::new().unwrap();
        let app_data = temp.path().join("AppData");
        std::fs::create_dir_all(app_data.join("Models/parakeet")).unwrap();
        std::fs::write(app_data.join("settings.json"), b"{\"onboarding\":\"done\"}").unwrap();
        std::fs::write(app_data.join("Models/parakeet/model.onnx"), b"weights").unwrap();
        std::fs::create_dir_all(temp.path().join("Trash")).unwrap();
        let clock = ManualClock::new();
        let library =
            Library::open_with_clock(app_data.join("Library"), Box::new(clock.clone())).unwrap();
        Self {
            temp,
            clock,
            library,
        }
    }

    fn root(&self) -> PathBuf {
        self.temp.path().join("AppData/Library")
    }

    fn trash_dir(&self) -> PathBuf {
        self.temp.path().join("Trash")
    }

    /// A "Trash" in the test's temporary folder: a rename, like the Finder's.
    fn trash(&self) -> impl Fn(&Path) -> std::io::Result<Option<PathBuf>> + use<> {
        let into = self.trash_dir();
        move |path: &Path| {
            assert_temporary(path);
            let to = into.join("Library");
            std::fs::rename(path, &to)?;
            Ok(Some(to))
        }
    }

    /// The app's own files next to the library are untouched.
    fn assert_app_files_intact(&self) {
        let app_data = self.temp.path().join("AppData");
        assert_eq!(
            std::fs::read(app_data.join("settings.json")).unwrap(),
            b"{\"onboarding\":\"done\"}"
        );
        assert_eq!(
            std::fs::read(app_data.join("Models/parakeet/model.onnx")).unwrap(),
            b"weights"
        );
    }
}

/// Every fake Trash here moves only what is in a temporary folder.
#[track_caller]
fn assert_temporary(path: &Path) {
    assert!(
        path.starts_with(std::env::temp_dir().canonicalize().unwrap())
            || path.starts_with(std::env::temp_dir()),
        "only a temporary folder may be trashed here: {}",
        path.display()
    );
}

/// Rows per table, read with a connection of the test's own.
fn row_counts(root: &Path) -> BTreeMap<String, i64> {
    let conn = Connection::open(root.join(DATABASE_FILE)).unwrap();
    let tables: Vec<String> = {
        let mut stmt = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table'
                   AND name NOT LIKE 'sqlite_%'
                   AND sql NOT LIKE 'CREATE VIRTUAL TABLE%'
                   AND name NOT IN (SELECT name || suffix FROM
                       (SELECT name FROM sqlite_master WHERE sql LIKE 'CREATE VIRTUAL TABLE%'),
                       (SELECT '_data' AS suffix UNION SELECT '_idx' UNION SELECT '_content'
                        UNION SELECT '_docsize' UNION SELECT '_config'))
                   -- The tables sqlite-vec keeps the vectors in: a vector goes and stays
                   -- with its row of `embedding` (#432).
                   AND name NOT LIKE 'vec_embedding_%'
                 ORDER BY name",
            )
            .unwrap();
        stmt.query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    tables
        .into_iter()
        .map(|table| {
            let count = conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            (table, count)
        })
        .collect()
}

fn count(root: &Path, sql: &str) -> i64 {
    Connection::open(root.join(DATABASE_FILE))
        .unwrap()
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

/// What the fixture made, to look it up afterwards.
struct Filled {
    meeting: Source,
    note: Source,
    trashed: Source,
    audio: PathBuf,
    /// The kept original of the document, relative to the library (#433).
    original: PathBuf,
    provider: Id,
}

/// A library with something in every table: sources (one in the trash) with audio, a
/// transcript, recording notes and a summary; and everything the curator makes about
/// them, the user's profile, settings, a provider, task models and usage.
fn fill(library: &mut Library, clock: &ManualClock) -> Filled {
    // Settings, a provider with a model for every task, and what it cost.
    let mut settings = library.library_settings().unwrap();
    settings.meeting_language = "it".into();
    settings.audio_retention = AudioRetention::Always;
    settings.usage.currency = "EUR".into();
    settings.usage.monthly_budget_micros = Some(5_000_000);
    settings.usage.enforce_budget = true;
    library.set_library_settings(&settings).unwrap();
    let provider = library
        .add_provider(&NewProvider {
            name: "Mock".into(),
            base_url: "http://127.0.0.1:9/v1".into(),
            needs_key: true,
        })
        .unwrap()
        .id;
    library
        .replace_catalog(
            provider,
            &[CatalogEntry {
                model_id: "mock-model".into(),
                limits: Default::default(),
            }],
        )
        .unwrap();
    library
        .set_model_prices(
            provider,
            "mock-model",
            ModelPrices {
                input_micros: Some(1_000_000),
                output_micros: Some(2_000_000),
            },
        )
        .unwrap();
    for task in ModelTask::ALL {
        library
            .set_task_model(*task, provider, "mock-model")
            .unwrap();
    }
    library
        .record_usage(&UsageRecord {
            provider_id: provider,
            model_id: "mock-model".into(),
            task: Some(ModelTask::Extraction),
            input_tokens: 1_000,
            output_tokens: 500,
        })
        .unwrap();

    // The user's profile.
    let me = library.me().unwrap();
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Person,
            me.id,
            fields(json!({"name": "Giulia Conti", "role": "Product lead", "aliases": ["Giuli"]})),
        ))
        .unwrap();

    // A meeting with audio on disk, a transcript, a recording note and a summary.
    let meeting = library.create_meeting("it", clock.now()).unwrap();
    let dir = Library::meeting_audio_dir(meeting.id);
    let audio = dir.join("me.wav");
    library
        .add_track(
            meeting.id,
            &NewTrack {
                role: Role::Me,
                audio_path: audio.clone(),
                timing_path: None,
                device: None,
            },
        )
        .unwrap();
    std::fs::create_dir_all(library.root().join(&dir)).unwrap();
    std::fs::write(library.root().join(&audio), b"RIFF").unwrap();
    library
        .add_recording_note(meeting.id, 1_000, "Ask about the launch")
        .unwrap();
    library
        .set_meeting_status(meeting.id, MeetingStatus::Processing, Some(60_000))
        .unwrap();
    let meeting_version = library
        .complete_transcription(
            meeting.id,
            "parakeet",
            &[NewSegment {
                role: Role::Me,
                start_ms: 0,
                end_ms: 5_000,
                text: "Marco will send the launch plan by Friday".into(),
            }],
        )
        .unwrap();
    library
        .add_summary(
            meeting_version.id,
            &NewSummary {
                title: "Launch sync".into(),
                body: "The launch plan.".into(),
                key_points: Vec::new(),
                language: "it".into(),
                model: "mock-model".into(),
                prompt_version: "1".into(),
            },
        )
        .unwrap();
    // A summary waiting to run again: not the curator's, so it stays.
    library.enqueue_job(JobKind::Summarize, meeting.id).unwrap();

    clock.advance(DAY);
    let note = library
        .create_note("Atlas", "Atlas ships in March. Marco owns the plan.")
        .unwrap();
    let version = library.current_version(note.id).unwrap().unwrap();
    let trashed = library.create_note("Old", "Something about Atlas").unwrap();

    // A document read from a file, its original kept on disk, with where its pages start
    // (#433).
    let document_id = uuid::Uuid::now_v7();
    let original = original_path(document_id, "pdf");
    std::fs::create_dir_all(library.root().join(Library::document_dir(document_id))).unwrap();
    std::fs::write(library.root().join(&original), b"%PDF-1.7").unwrap();
    let document = library
        .import_document(&NewDocument {
            id: document_id,
            title: "Offerta",
            text: "Pagina uno.\n\nPagina due.",
            format: "pdf",
            file_name: "Offerta.pdf",
            file_bytes: 8,
            sha256: &"ab".repeat(32),
            original_path: Some(&original),
            occurred_at: clock.now(),
        })
        .unwrap()
        .unwrap();
    let document_version = library.current_version(document.id).unwrap().unwrap();
    library
        .set_document_pages(document_version.id, &[0, 13])
        .unwrap();

    // What the curator made from the note.
    let job = library.enqueue_job(JobKind::Curate, note.id).unwrap();
    let curation = library
        .start_curation(version.id, Some(job.id), "mock-model", "1")
        .unwrap();
    library
        .keep_curation_reply(curation.id, "key", &KeptReply::Reply("{}".into()))
        .unwrap();
    let project = applied(
        library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                fields(
                    json!({"name": "Atlas", "color": "pc2", "icon": "rocket", "aliases": ["ATL"]}),
                ),
            ))
            .unwrap(),
    )
    .target_id;
    let quote = |text: &str| {
        let body = version.body.clone().unwrap();
        let start = body.find(text).unwrap() as u32;
        NewEvidence {
            role: EvidenceRole::Mentioned,
            version_id: version.id,
            segment_id: None,
            recording_note_id: None,
            char_start: Some(start),
            char_end: Some(start + text.chars().count() as u32),
            quote: text.to_owned(),
        }
    };
    let marco = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Person,
                    fields(json!({"name": "Marco", "aliases": ["Marco R."]})),
                )
                .from_curation(curation.id, 0.9)
                .with_evidence(vec![quote("Marco owns the plan")]),
            )
            .unwrap(),
    )
    .target_id;
    let item = applied(
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({
                        "kind": "action", "text": "Send the launch plan", "state": "open",
                        "project_id": project.to_string(), "owner_id": marco.to_string(),
                    })),
                )
                .from_curation(curation.id, 0.9)
                .with_evidence(vec![NewEvidence {
                    role: EvidenceRole::Opened,
                    ..quote("Atlas ships in March")
                }]),
            )
            .unwrap(),
    )
    .target_id;
    library
        .apply_change(NewChange::assign(
            Actor::Curator,
            note.id,
            project,
            Some(0.9),
        ))
        .unwrap();
    trama_core::knowledge::edits::add_note(
        library,
        TargetKind::Project,
        project,
        "Atlas is the new app",
    )
    .unwrap();
    library
        .add_doubt(NewDoubt {
            kind: DoubtKind::NewProject,
            curation_id: Some(curation.id),
            question: DoubtQuestion {
                proposal: "yes".into(),
                confidence: Some(0.5),
                options: vec![
                    DoubtOption {
                        key: "yes".into(),
                        changes: Vec::new(),
                    },
                    DoubtOption {
                        key: "no".into(),
                        changes: Vec::new(),
                    },
                ],
            },
            evidence: vec![quote("Atlas ships in March")],
        })
        .unwrap();
    library
        .finish_curation(curation.id, CurationState::Done)
        .unwrap();
    // A second run that did not finish keeps its paid replies.
    let unfinished = library
        .start_curation(version.id, None, "mock-model", "1")
        .unwrap();
    library
        .keep_curation_reply(unfinished.id, "key", &KeptReply::Reply("{}".into()))
        .unwrap();
    library
        .record_maintenance_check("same_person a b", "basis", "mock-model", 0.9)
        .unwrap();
    let page = library
        .mark_page_stale(PageSubject::Project, project)
        .unwrap();
    library
        .add_page_version(
            page.id,
            &NewPageVersion {
                body: format!("Atlas ships in March {}", PageCitation::Item(item).marker()),
                language: "en".into(),
                model: "mock-model".into(),
                prompt_version: "1".into(),
                sections: Default::default(),
                citations: vec![PageCitation::Item(item)],
            },
        )
        .unwrap();
    library.enqueue_job(JobKind::WritePage, page.id).unwrap();
    library.enqueue_pass(JobKind::Maintain).unwrap();
    // A note to the curator about the user: notes to the curator go, the profile stays.
    trama_core::knowledge::edits::add_note(
        library,
        TargetKind::Person,
        me.id,
        "I lead the product team",
    )
    .unwrap();

    // A question asked of the project, answered from the meeting and the item.
    library
        .start_conversation(
            Some(project),
            &NewTurn {
                question: "When does Atlas ship?".into(),
                answered: true,
                sentences: vec![NewTurnSentence {
                    text: "Atlas ships in March.".into(),
                    citations: vec![NewTurnCitation {
                        source_id: meeting.id,
                        at_ms: Some(120_000),
                        char_start: None,
                        char_end: None,
                        item_id: Some(item),
                    }],
                }],
                items_given: 1,
                passages_given: 1,
                provider_id: Some(provider),
                model_id: Some("mock-model".into()),
                prompt_version: Some("answer-v1".into()),
                ..NewTurn::default()
            },
        )
        .unwrap();

    // The pieces of the note and of the item, with the vectors of the embedding model.
    let note_pieces = library
        .replace_pieces(
            PieceOwner::Source(note.id),
            &[NewPiece {
                kind: PieceKind::Note,
                segments: None,
                chars: Some((0, 20)),
                at_ms: None,
                text_hash: "note".into(),
            }],
        )
        .unwrap();
    let item_pieces = library
        .replace_pieces(
            PieceOwner::Item(item),
            &[NewPiece {
                kind: PieceKind::Item,
                segments: None,
                chars: None,
                at_ms: None,
                text_hash: "item".into(),
            }],
        )
        .unwrap();
    library
        .store_vectors(
            &embedding_model(provider),
            &[
                (note_pieces[0], vec![1.0, 0.0, 0.0, 0.0]),
                (item_pieces[0], vec![0.0, 1.0, 0.0, 0.0]),
            ],
        )
        .unwrap();

    library.trash(trashed.id).unwrap();
    library.set_curator_backlog_ready().unwrap();
    Filled {
        meeting,
        note,
        trashed,
        audio,
        original: PathBuf::from(original),
        provider,
    }
}

/// The model the fixture's vectors are said to come from.
fn embedding_model(provider: Id) -> EmbeddingModel {
    EmbeddingModel {
        provider_id: provider,
        model_id: "mock-model".into(),
        dimensions: 4,
    }
}

/// The parts of the library that both ways of starting over keep or carry.
fn assert_settings_kept(library: &Library, provider: Id) {
    let settings = library.library_settings().unwrap();
    assert_eq!(settings.meeting_language, "it");
    assert_eq!(settings.audio_retention, AudioRetention::Always);
    assert_eq!(settings.usage.currency, "EUR");
    assert_eq!(settings.usage.monthly_budget_micros, Some(5_000_000));
    assert!(settings.usage.enforce_budget);
    let providers = library.providers().unwrap();
    assert_eq!(providers.len(), 1);
    assert_eq!(
        providers[0].id, provider,
        "the Keychain key is found by this id"
    );
    assert_eq!(
        providers[0].key_ref.as_deref(),
        Some(format!("{PROVIDER_KEY_SERVICE_PREFIX}{provider}").as_str()),
        "the same Keychain key"
    );
    let model = library.provider_model(provider, "mock-model").unwrap();
    assert_eq!(model.prices.input_micros, Some(1_000_000));
    assert_eq!(library.task_models().unwrap().len(), ModelTask::ALL.len());
    // The month's spend: the budget counts what was already paid.
    let budget = library.budget_status().unwrap();
    assert_eq!(budget.totals.requests, 1);
    assert_eq!(budget.totals.cost_micros, 2_000);
    let me = library.me().unwrap();
    assert_eq!(me.name, "Giulia Conti");
    assert_eq!(me.role, "Product lead");
    assert_eq!(me.aliases, ["Giuli"]);
}

#[test]
fn every_table_is_cleared_or_kept() {
    let setup = Setup::new();
    let counts = row_counts(&setup.root());
    let listed: Vec<&str> = CLEARED
        .iter()
        .chain(PARTLY_CLEARED)
        .chain(KEPT)
        .copied()
        .collect();
    for table in counts.keys() {
        assert!(
            listed.contains(&table.as_str()),
            "the table {table} is new: say whether clearing what the curator knows removes it"
        );
    }
    for table in &listed {
        assert!(counts.contains_key(*table), "{table} is not in the schema");
    }
}

#[test]
fn clearing_what_the_curator_knows_keeps_the_sources_and_reads_them_again() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let before = row_counts(&root);
    for (table, rows) in &before {
        assert!(*rows > 0, "the fixture leaves {table} empty");
    }
    let contents = setup.library.library_contents().unwrap();
    assert_eq!(
        contents,
        LibraryContents {
            sources: 3,
            sources_in_trash: 1,
            projects: 1,
            people: 1,
            items: 1,
            doubts: 1,
        }
    );

    let before_search: BTreeMap<&str, i64> = ["text_search", "segment_search"]
        .into_iter()
        .map(|table| {
            (
                table,
                count(&root, &format!("SELECT COUNT(*) FROM {table}")),
            )
        })
        .collect();
    assert!(before_search.values().all(|rows| *rows > 0));
    let me = setup.library.me().unwrap().id;
    let knowledge_rows = count(
        &root,
        &format!("SELECT COUNT(*) FROM knowledge_search WHERE ref <> '{me}'"),
    );
    assert!(knowledge_rows > 0, "the fixture indexes no knowledge");

    let to_read = setup.library.clear_curator_knowledge().unwrap();
    assert_eq!(to_read, 3);

    let after = row_counts(&root);
    for table in CLEARED {
        assert_eq!(after[*table], 0, "{table} still has rows");
    }
    for table in KEPT {
        // One setting more: the pass after the backlog (#117), with nothing to read.
        let added = i64::from(*table == "setting");
        assert_eq!(after[*table], before[*table] + added, "{table} changed");
    }
    assert_eq!(
        setup
            .library
            .setting(setting_key::CURATOR_BACKLOG_REREAD)
            .unwrap(),
        Some(Id::nil().to_string())
    );
    // The user and their other names stay; nobody else.
    assert_eq!(after["person"], 1);
    assert_eq!(
        count(&root, "SELECT COUNT(*) FROM person WHERE is_me = 1"),
        1
    );
    assert_eq!(after["person_alias"], 1);
    // The item's piece goes with its vector; the note's stays, still found (#432).
    assert_eq!(after["embedding_piece"], 1);
    assert_eq!(after["embedding"], 1);
    assert_eq!(
        count(&root, "SELECT COUNT(*) FROM vec_embedding_4_rowids"),
        1
    );
    let model = embedding_model(filled.provider);
    let near = setup
        .library
        .nearest_pieces(&model, &[0.0, 1.0, 0.0, 0.0], 5)
        .unwrap();
    assert_eq!(near.len(), 1);
    assert_eq!(
        setup
            .library
            .pieces_of(PieceOwner::Source(filled.note.id))
            .unwrap()[0]
            .id,
        near[0].piece
    );
    // The search over the knowledge finds only the user; the search over the sources
    // is as it was.
    assert_eq!(
        count(
            &root,
            "SELECT COUNT(*) FROM knowledge_search
             WHERE NOT (kind = 'person' AND ref = (SELECT id FROM person WHERE is_me = 1))"
        ),
        0
    );
    assert!(count(&root, "SELECT COUNT(*) FROM knowledge_search") > 0);
    for table in ["text_search", "segment_search"] {
        let sql = format!("SELECT COUNT(*) FROM {table}");
        assert_eq!(count(&root, &sql), before_search[table], "{table} changed");
    }
    // The curator's jobs go; the summary waiting to run stays.
    let jobs: Vec<(JobKind, Option<Id>)> = setup
        .library
        .active_jobs()
        .unwrap()
        .into_iter()
        .map(|job| (job.kind, job.target_id))
        .collect();
    assert_eq!(jobs, [(JobKind::Summarize, Some(filled.meeting.id))]);
    assert_eq!(
        count(
            &root,
            "SELECT COUNT(*) FROM job WHERE kind IN ('curate', 'write_page', 'maintain')"
        ),
        0
    );

    // Sources, their audio and their summaries are all there, the trash too; so is the
    // kept original of the document (#433).
    assert!(root.join(&filled.audio).is_file());
    assert!(root.join(&filled.original).is_file());
    assert!(
        setup
            .library
            .latest_summary(filled.meeting.id)
            .unwrap()
            .is_some()
    );
    let trash: Vec<Id> = setup
        .library
        .list_trash()
        .unwrap()
        .iter()
        .map(|source| source.id)
        .collect();
    assert_eq!(trash, [filled.trashed.id]);
    assert_settings_kept(&setup.library, filled.provider);
    assert!(setup.library.projects().unwrap().is_empty());
    assert_eq!(setup.library.people().unwrap().len(), 1);
    assert!(setup.library.open_doubts().unwrap().is_empty());
    assert!(
        setup
            .library
            .recent_changes(Actor::User, 10)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        setup.library.library_contents().unwrap(),
        LibraryContents {
            sources: 3,
            sources_in_trash: 1,
            ..LibraryContents::default()
        }
    );

    // Every live source is read again as the backlog, oldest first, with its progress;
    // the one in the trash waits there.
    let backlog = setup.library.curator_backlog().unwrap();
    assert!(backlog.started);
    assert_eq!(
        (backlog.total, backlog.done, backlog.remaining()),
        (3, 0, 3)
    );
    assert!(!setup.library.needs_curator_welcome().unwrap());
    assert_eq!(
        setup.library.next_backlog_source().unwrap(),
        Some(filled.meeting.id)
    );
    let first = setup
        .library
        .enqueue_job(JobKind::Curate, filled.meeting.id)
        .unwrap();
    assert_eq!(setup.library.next_backlog_source().unwrap(), None);
    let claimed = setup
        .library
        .claim_job(&[JobKind::Curate])
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, first.id);
    setup.library.finish_job(first.id).unwrap();
    assert_eq!(setup.library.curator_backlog().unwrap().done, 1);
    assert_eq!(
        setup.library.next_backlog_source().unwrap(),
        Some(filled.note.id)
    );
    setup.assert_app_files_intact();
}

#[test]
fn the_reading_again_waits_for_the_budget_like_the_backlog() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    setup.library.clear_curator_knowledge().unwrap();
    let job = setup
        .library
        .enqueue_job(JobKind::Curate, filled.meeting.id)
        .unwrap();
    setup.library.claim_job(&[JobKind::Curate]).unwrap();
    let until = setup.clock.now() + 30 * DAY;
    setup
        .library
        .pause_job(job.id, until, JOB_ERROR_BUDGET_EXCEEDED, "budget")
        .unwrap();
    let backlog = setup.library.curator_backlog().unwrap();
    assert_eq!(backlog.paused, Some(BacklogPause::Budget { until }));
    assert_eq!(setup.library.next_backlog_source().unwrap(), None);
}

#[test]
fn a_source_from_the_very_millisecond_of_the_clear_is_read_again() {
    let mut setup = Setup::new();
    fill(&mut setup.library, &setup.clock);
    // Created in the same millisecond as the clear, just before it: the clock does not
    // move in between.
    let last = setup.library.create_note("Last", "Just before").unwrap();
    setup.library.clear_curator_knowledge().unwrap();
    let backlog = setup.library.curator_backlog().unwrap();
    assert_eq!(backlog.total, 4);
    assert!(last.created_at < setup.library.curator_since().unwrap());
}

/// With the system clock: a source created right after the clear, even in the same
/// millisecond, is not in the backlog, so the backlog never queues it: it is left to its
/// own job. (That no pass reads it again once the backlog is over is
/// `no_source_is_read_twice_after_a_clear`.) Done many times, since one try lands in the
/// same millisecond only sometimes.
#[test]
fn a_source_added_right_after_clearing_is_left_to_its_own_job() {
    let temp = TempDir::new().unwrap();
    let mut library = Library::open(temp.path().join("Library")).unwrap();
    let mut earlier = 0;
    for round in 0..30 {
        library.create_note("Before", "Before the clear").unwrap();
        earlier += 1;
        library.clear_curator_knowledge().unwrap();
        let after = library.create_note("After", "After the clear").unwrap();
        let since = library.curator_since().unwrap();
        assert!(
            after.created_at >= since,
            "round {round}: created at {} with the backlog up to {since}",
            after.created_at
        );
        assert_eq!(library.curator_backlog().unwrap().total, earlier);
        // The next round's clear makes it an earlier source too.
        earlier += 1;
    }
    // The backlog queues only the earlier sources, never one created after the clear.
    let mut queued = 0;
    while let Some(source) = library.next_backlog_source().unwrap() {
        let job = library.enqueue_job(JobKind::Curate, source).unwrap();
        library.claim_job(&[JobKind::Curate]).unwrap();
        library.finish_job(job.id).unwrap();
        queued += 1;
    }
    assert_eq!(queued, earlier - 1);
}

/// Reads `source` as its `curate` job would: a curation finished for its current version.
fn curate_by_hand(library: &mut Library, source: Id) {
    let job = library.enqueue_job(JobKind::Curate, source).unwrap();
    let claimed = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    assert_eq!(claimed.id, job.id);
    let version = library.current_version(source).unwrap().unwrap().id;
    let run = library
        .start_curation(version, Some(job.id), "mock-model", "1")
        .unwrap();
    library
        .finish_curation(run.id, CurationState::Done)
        .unwrap();
    library.finish_job(job.id).unwrap();
}

/// How many `curate` jobs read `source`.
fn reads(library: &Library, source: Id) -> usize {
    library
        .jobs_for(source)
        .unwrap()
        .iter()
        .filter(|job| job.kind == JobKind::Curate && job.state == JobState::Done)
        .count()
}

/// After a clear every source is read once: those it had by the backlog, one recorded
/// after it by its own job, even when that job runs while the backlog still does. The
/// pass that follows the first backlog (#117) would read that one again, and charge it
/// twice, once the backlog is over: it does not follow a clear.
#[test]
fn no_source_is_read_twice_after_a_clear() {
    let mut setup = Setup::new();
    let old = setup
        .library
        .create_note("Old", "Before the clear")
        .unwrap();
    curate_by_hand(&mut setup.library, old.id);
    setup.library.clear_curator_knowledge().unwrap();
    setup.clock.advance(DAY);
    let new = setup.library.create_note("New", "After the clear").unwrap();

    // The new note's own job goes first, while the backlog has not read the old one yet.
    curate_by_hand(&mut setup.library, new.id);
    assert_eq!(setup.library.next_backlog_source().unwrap(), Some(old.id));
    curate_by_hand(&mut setup.library, old.id);
    assert!(setup.library.curator_backlog().unwrap().is_finished());

    assert_eq!(setup.library.next_backlog_reread().unwrap(), None);
    assert!(!setup.library.needs_backlog_reread(new.id).unwrap());
    assert_eq!(setup.library.next_backlog_source().unwrap(), None);
    assert_eq!(setup.library.next_cut_short_source().unwrap(), None);
    assert_eq!(reads(&setup.library, new.id), 1);
    // Its read before the clear went with the curator's jobs; the backlog read it once.
    assert_eq!(reads(&setup.library, old.id), 1);
}

#[test]
fn clearing_is_refused_while_a_meeting_records_or_is_transcribed() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let recording = setup
        .library
        .create_meeting("it", setup.clock.now())
        .unwrap();
    let before = row_counts(&root);
    assert!(matches!(
        setup.library.start_over_busy().unwrap(),
        Some(SourceBusy::Recording)
    ));
    assert!(matches!(
        setup.library.clear_curator_knowledge(),
        Err(StorageError::LibraryBusy(SourceBusy::Recording))
    ));
    assert_eq!(row_counts(&root), before);

    // Stopped: its transcription is queued.
    setup
        .library
        .set_meeting_status(recording.id, MeetingStatus::Processing, Some(1_000))
        .unwrap();
    setup
        .library
        .enqueue_job(JobKind::Transcribe, recording.id)
        .unwrap();
    let before = row_counts(&root);
    assert!(matches!(
        setup.library.clear_curator_knowledge(),
        Err(StorageError::LibraryBusy(SourceBusy::Transcribing))
    ));
    assert_eq!(row_counts(&root), before);
    assert_eq!(setup.library.projects().unwrap().len(), 1);
    assert!(setup.library.source(filled.note.id).is_ok());
}

#[test]
fn a_clear_that_fails_in_the_middle_changes_nothing() {
    let mut setup = Setup::new();
    fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let before = row_counts(&root);
    let since = setup.library.curator_since().unwrap();
    // People go after items, doubts and the history: make them fail.
    Connection::open(root.join(DATABASE_FILE))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER test_refuse BEFORE DELETE ON person
             BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
        )
        .unwrap();

    assert!(setup.library.clear_curator_knowledge().is_err());
    assert_eq!(row_counts(&root), before);
    assert_eq!(setup.library.curator_since().unwrap(), since);
    assert_eq!(setup.library.projects().unwrap().len(), 1);
}

#[test]
fn deleting_the_library_moves_it_to_the_trash_and_starts_an_empty_one() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let trash = setup.trash();

    let trashed = setup.library.delete_library(&trash).unwrap().unwrap();
    assert_eq!(trashed, setup.trash_dir().join("Library"));
    assert_eq!(setup.library.root(), root);

    // The new library: nothing in it but what goes across.
    let counts = row_counts(&root);
    for table in CLEARED
        .iter()
        .chain(&["source", "source_version", "document", "document_page"])
        .chain(&["meeting", "track"])
        .chain(&["transcript_segment", "recording_note", "summary", "job"])
        .chain(&["embedding_piece", "embedding"])
    {
        assert_eq!(counts[*table], 0, "{table} has rows in the new library");
    }
    assert_eq!(counts["person"], 1);
    assert!(setup.library.list_trash().unwrap().is_empty());
    assert!(!root.join(&filled.audio).exists());
    assert_eq!(
        std::fs::read_dir(root.join(AUDIO_DIR)).unwrap().count(),
        0,
        "the new library has no audio"
    );
    assert!(
        !root.join(DOCUMENTS_DIR).exists(),
        "the new library has no documents"
    );
    assert_settings_kept(&setup.library, filled.provider);
    assert_eq!(
        setup.library.library_contents().unwrap(),
        LibraryContents::default()
    );
    // Nothing for the curator to catch up on, and no welcome: the first launch is over.
    let backlog = setup.library.curator_backlog().unwrap();
    assert_eq!((backlog.total, backlog.remaining()), (0, 0));
    assert!(!setup.library.needs_curator_welcome().unwrap());
    setup.assert_app_files_intact();

    // The new library works, and is still there when opened again.
    let note = setup.library.create_note("First", "A new start").unwrap();
    drop(setup.library);
    let reopened = Library::open(&root).unwrap();
    assert_eq!(reopened.source(note.id).unwrap().title, "First");
    assert_settings_kept(&reopened, filled.provider);
    drop(reopened);

    // The old library is whole in the Trash: it opens with everything it had.
    let old = Library::open(&trashed).unwrap();
    assert!(old.source(filled.meeting.id).is_ok());
    assert!(old.source(filled.note.id).is_ok());
    assert_eq!(old.list_trash().unwrap().len(), 1);
    assert_eq!(old.projects().unwrap().len(), 1);
    assert_eq!(old.open_doubts().unwrap().len(), 1);
    // With its vectors (#432).
    let model = embedding_model(filled.provider);
    assert_eq!(old.vectors_of(&model).unwrap(), 2);
    assert!(trashed.join(&filled.audio).is_file());
    // The documents' originals went with the library (#433).
    assert!(trashed.join(&filled.original).is_file());
}

/// The library made by *Delete the library* is another library (#379): an identifier of
/// its own, so its backups never count with the old one's, which keeps its identifier in
/// the Trash; and the computer that deleted the old one is its last opener.
#[test]
fn a_library_made_by_deleting_the_old_one_has_a_new_identifier() {
    let setup = Setup::new();
    let root = setup.root();
    let trash = setup.trash();
    let old_id = setup.library.library_id().unwrap();
    drop(setup.library);
    let computer = Id::now_v7();
    let mut library = Library::open_with(
        &root,
        OpenOptions::new()
            .clock(Box::new(setup.clock.clone()))
            .opener(Opener::new(computer, "1.2.3")),
    )
    .unwrap();
    assert_eq!(library.library_id().unwrap(), old_id);
    setup.clock.advance(DAY);

    let trashed = library.delete_library(&trash).unwrap().unwrap();
    let new_id = library.library_id().unwrap();
    assert_ne!(new_id, old_id);
    let opener = library.last_opener().unwrap().unwrap();
    assert_eq!(
        (
            opener.computer_id,
            opener.opened_at,
            opener.app_version.as_str()
        ),
        (computer, setup.clock.now(), "1.2.3")
    );
    drop(library);
    assert_eq!(Library::open(&root).unwrap().library_id().unwrap(), new_id);
    assert_eq!(
        Library::open(&trashed).unwrap().library_id().unwrap(),
        old_id
    );
}

#[test]
fn deleting_is_refused_while_a_meeting_records_or_is_transcribed() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let moved = std::cell::Cell::new(false);
    let trash = |path: &Path| {
        moved.set(true);
        Ok(Some(path.to_path_buf()))
    };
    let recording = setup
        .library
        .create_meeting("it", setup.clock.now())
        .unwrap();
    assert!(matches!(
        setup.library.delete_library(&trash),
        Err(StorageError::LibraryBusy(SourceBusy::Recording))
    ));
    setup
        .library
        .set_meeting_status(recording.id, MeetingStatus::Processing, Some(1_000))
        .unwrap();
    setup
        .library
        .enqueue_job(JobKind::Transcribe, recording.id)
        .unwrap();
    assert!(matches!(
        setup.library.delete_library(&trash),
        Err(StorageError::LibraryBusy(SourceBusy::Transcribing))
    ));
    assert!(!moved.get());
    assert!(setup.library.source(filled.meeting.id).is_ok());
    assert!(root.join(&filled.audio).is_file());
}

#[test]
fn a_folder_with_other_files_is_not_deleted() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    std::fs::write(root.join("thesis.pdf"), b"%PDF").unwrap();
    std::fs::write(root.join("thesis.pdf.bak"), b"%PDF").unwrap();
    let trash = setup.trash();
    let refused = setup.library.delete_library(&trash).unwrap_err();
    assert!(matches!(
        &refused,
        StorageError::OtherFiles { first, count: 2 } if first.starts_with("thesis.pdf")
    ));
    // The log gets the kind, never the names.
    assert_eq!(refused.code(), "other_files");
    assert!(root.join("thesis.pdf").is_file());
    assert!(setup.library.source(filled.note.id).is_ok());
    assert_eq!(std::fs::read_dir(setup.trash_dir()).unwrap().count(), 0);
}

#[test]
fn when_the_move_fails_the_library_stays_open_as_it_was() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let before = row_counts(&root);
    let trash = |_: &Path| -> std::io::Result<Option<PathBuf>> {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "the Trash refused",
        ))
    };

    // The move's own error, and that the library is open again.
    assert!(matches!(
        setup.library.delete_library(&trash),
        Err(StorageError::TrashFailed { reason, reopened: true }) if reason == "the Trash refused"
    ));
    assert_eq!(row_counts(&root), before);
    assert_eq!(setup.library.projects().unwrap().len(), 1);
    // Still open and usable, and still this process's: nobody else can open it.
    setup.library.create_note("After", "Still here").unwrap();
    assert!(matches!(Library::open(&root), Err(StorageError::Locked(_))));
    assert!(root.join(&filled.audio).is_file());
    assert_eq!(std::fs::read_dir(setup.trash_dir()).unwrap().count(), 0);
}

#[test]
fn when_no_new_library_can_be_made_the_old_one_is_whole_in_the_trash() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let into = setup.trash_dir().join("Library");
    // Something takes the folder's place as soon as it moves.
    let trash = |path: &Path| {
        std::fs::rename(path, &into)?;
        std::fs::write(path, b"in the way")?;
        Ok(Some(into.clone()))
    };

    let err = setup.library.delete_library(&trash).unwrap_err();
    assert!(
        matches!(&err, StorageError::NotRecreated { trashed, .. } if trashed.as_deref() == Some(into.as_path())),
        "{err:?}"
    );
    // What took its place is left alone.
    assert_eq!(std::fs::read(&root).unwrap(), b"in the way");
    // The library is closed: it refuses to work rather than write somewhere else.
    assert!(setup.library.create_note("Lost", "Nowhere").is_err());
    drop(setup.library);
    let old = Library::open(&into).unwrap();
    assert!(old.source(filled.meeting.id).is_ok());
    assert_eq!(old.projects().unwrap().len(), 1);
    assert!(into.join(&filled.audio).is_file());
}

/// A folder holding a database took the library's place since the move: it is not
/// Trama's to remove, even with the names of Trama's files, so nothing there is touched
/// and the old library stays whole in the Trash.
#[test]
fn a_folder_that_took_the_place_of_the_library_is_left_alone() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let into = setup.trash_dir().join("Library");
    let trash = |path: &Path| {
        std::fs::rename(path, &into)?;
        std::fs::create_dir(path)?;
        std::fs::write(path.join("trama.db"), b"someone else's")?;
        Ok(Some(into.clone()))
    };

    let err = setup.library.delete_library(&trash).unwrap_err();
    assert!(
        matches!(&err, StorageError::NotRecreated { trashed, .. } if trashed.as_deref() == Some(into.as_path())),
        "{err:?}"
    );
    assert_eq!(
        std::fs::read(root.join("trama.db")).unwrap(),
        b"someone else's"
    );
    drop(setup.library);
    let old = Library::open(&into).unwrap();
    assert!(old.source(filled.meeting.id).is_ok());
}

/// Another Trama opened a library where the old one was, as soon as it moved: that
/// library is its own, and is neither filled nor removed.
#[test]
fn a_library_another_trama_made_in_its_place_is_left_alone() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let into = setup.trash_dir().join("Library");
    let other = std::cell::RefCell::new(None);
    let trash = |path: &Path| {
        std::fs::rename(path, &into)?;
        let mut library = Library::open(path).map_err(std::io::Error::other)?;
        library
            .create_note("Theirs", "Written by the other Trama")
            .map_err(std::io::Error::other)?;
        *other.borrow_mut() = Some(library);
        Ok(Some(into.clone()))
    };

    let err = setup.library.delete_library(&trash).unwrap_err();
    assert!(
        matches!(&err, StorageError::NotRecreated { trashed, .. } if trashed.as_deref() == Some(into.as_path())),
        "{err:?}"
    );
    let other = other.into_inner().expect("the other Trama opened it");
    assert_eq!(other.library_contents().unwrap().sources, 1);
    drop(other);
    let theirs = Library::open(&root).unwrap();
    assert_eq!(theirs.library_contents().unwrap().sources, 1);
    drop(setup.library);
    let old = Library::open(&into).unwrap();
    assert!(old.source(filled.meeting.id).is_ok());
}

#[test]
fn when_the_new_library_cannot_be_written_the_old_one_is_whole_in_the_trash() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let app_data = setup.root().parent().unwrap().to_path_buf();
    let into = setup.trash_dir().join("Library");
    let unplugged = setup.temp.path().join("Unplugged");
    // The folder that holds the library can't be written once it moved: neither a new
    // library nor putting the old one back is possible.
    let trash = |path: &Path| {
        std::fs::rename(path, &into)?;
        if cfg!(windows) {
            // Windows ignores a folder's read-only attribute: the folder goes instead, as
            // with a disk unplugged, which neither allows either.
            std::fs::rename(&app_data, &unplugged)?;
        } else {
            let mut readonly = std::fs::metadata(&app_data)?.permissions();
            readonly.set_readonly(true);
            std::fs::set_permissions(&app_data, readonly)?;
        }
        Ok(Some(into.clone()))
    };
    let err = setup.library.delete_library(&trash);
    if cfg!(windows) {
        std::fs::rename(&unplugged, &app_data).unwrap();
    } else {
        let mut writable = std::fs::metadata(&app_data).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        writable.set_readonly(false);
        std::fs::set_permissions(&app_data, writable).unwrap();
    }

    assert!(
        matches!(&err, Err(StorageError::NotRecreated { trashed, .. }) if trashed.as_deref() == Some(into.as_path())),
        "{err:?}"
    );
    setup.assert_app_files_intact();
    let old = Library::open(&into).unwrap();
    assert!(old.source(filled.note.id).is_ok());
    assert_eq!(old.projects().unwrap().len(), 1);
}

/// The new library is made in the folder, then can't be written: what was made there
/// goes, and the old library is back where it was, open, with everything it had.
#[test]
fn when_the_new_library_cannot_be_written_the_old_one_is_put_back() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    // A model of a task that no provider lists: the old database allows it (the test's
    // connection does not check foreign keys), the new one refuses it once copied.
    Connection::open(root.join(DATABASE_FILE))
        .unwrap()
        .execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO task_model (task, provider_id, model_id, updated_at)
             VALUES ('test_task', 'no-such-provider', 'no-such-model', 0);",
        )
        .unwrap();
    let before = row_counts(&root);
    let made = std::cell::Cell::new(false);
    let trash = setup.trash();
    let trash = |path: &Path| {
        let moved = trash(path);
        made.set(true);
        moved
    };

    let err = setup.library.delete_library(&trash).unwrap_err();
    assert!(made.get(), "the library was not moved");
    assert!(
        matches!(&err, StorageError::PutBack { reopened: true, .. }),
        "{err:?}"
    );
    // Back in place, whole, and open: nothing of the new library is left.
    assert_eq!(std::fs::read_dir(setup.trash_dir()).unwrap().count(), 0);
    assert_eq!(row_counts(&root), before);
    assert!(root.join(&filled.audio).is_file());
    assert_eq!(setup.library.projects().unwrap().len(), 1);
    assert!(setup.library.source(filled.meeting.id).is_ok());
    setup.library.create_note("After", "Still here").unwrap();
    assert!(matches!(Library::open(&root), Err(StorageError::Locked(_))));
    setup.assert_app_files_intact();
    drop(setup.library);
    let reopened = Library::open(&root).unwrap();
    assert!(reopened.source(filled.note.id).is_ok());
    assert_eq!(reopened.open_doubts().unwrap().len(), 1);
}

/// No other Trama can open the library while it moves: the lock is held through the
/// move, and only the new library's lock replaces it.
///
/// Windows can't move a folder that holds an open file, the lock's included: there the
/// lock goes right before the move, and what keeps another Trama out is that the move
/// can't happen while it has the library open.
#[test]
fn the_library_stays_locked_while_it_moves() {
    let mut setup = Setup::new();
    fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let opened_meanwhile = std::cell::Cell::new(None);
    let trash = setup.trash();
    let trash = |path: &Path| {
        if cfg!(windows) {
            // Windows: the library can be opened right before the move, and then it can't
            // move (`a_trama_that_opens_the_library_before_it_moves_keeps_it`).
            let other = Library::open(path).map_err(std::io::Error::other)?;
            let moved = std::fs::rename(path, path.with_file_name("Elsewhere"));
            opened_meanwhile.set(Some(moved.is_err()));
            drop(other);
        } else {
            opened_meanwhile.set(Some(matches!(
                Library::open(path),
                Err(StorageError::Locked(_))
            )));
        }
        trash(path)
    };
    setup.library.delete_library(&trash).unwrap();
    assert_eq!(
        opened_meanwhile.get(),
        Some(true),
        "it could be opened (moved, on Windows) by another Trama"
    );
    // The new library is this process's too.
    assert!(matches!(Library::open(&root), Err(StorageError::Locked(_))));
}

/// Windows: the lock goes right before the move, so another Trama can open the library
/// in that moment. It then keeps it, whole and where it was: the move fails while it has
/// the library open, and this library is closed rather than open twice. (On macOS and
/// Linux the lock is held through the move, so this can't happen:
/// `the_library_stays_locked_while_it_moves`.)
#[cfg(windows)]
#[test]
fn a_trama_that_opens_the_library_before_it_moves_keeps_it() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let other = std::cell::RefCell::new(None);
    let trash = setup.trash();
    let trash = |path: &Path| {
        *other.borrow_mut() = Some(Library::open(path).map_err(std::io::Error::other)?);
        trash(path)
    };

    let err = setup.library.delete_library(&trash).unwrap_err();
    assert!(
        matches!(
            err,
            StorageError::TrashFailed {
                reopened: false,
                ..
            }
        ),
        "{err:?}"
    );
    // Nothing moved, and the other Trama has the whole library.
    assert_eq!(std::fs::read_dir(setup.trash_dir()).unwrap().count(), 0);
    assert!(root.join(&filled.audio).is_file());
    let mut other = other.into_inner().expect("the other Trama opened it");
    assert!(other.source(filled.meeting.id).is_ok());
    assert_eq!(other.projects().unwrap().len(), 1);
    other
        .create_note("Theirs", "Written by the other Trama")
        .unwrap();
    // This one is closed: it writes nowhere.
    assert!(setup.library.create_note("Lost", "Nowhere").is_err());
    drop(other);
    drop(setup.library);
    let reopened = Library::open(&root).unwrap();
    assert_eq!(reopened.library_contents().unwrap().sources, 4);
}

/// The Trash refuses, as the Recycle Bin does on a drive without one or for a folder too
/// large for it: the library is open as it was, and this process's alone again, also on
/// Windows, where its lock went for the move and is taken back.
#[test]
fn when_the_trash_refuses_the_library_is_locked_again() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let locked_meanwhile = std::cell::Cell::new(None);
    let refuse = |path: &Path| -> std::io::Result<Option<PathBuf>> {
        locked_meanwhile.set(Some(matches!(
            Library::open(path),
            Err(StorageError::Locked(_))
        )));
        Err(std::io::Error::other(
            "the Recycle Bin is not available on this drive",
        ))
    };

    assert!(matches!(
        setup.library.delete_library(&refuse),
        Err(StorageError::TrashFailed { reopened: true, .. })
    ));
    // Where the lock goes for the move (Windows), a Trama could open the library then; it
    // closed it again here, so the lock is free to take back.
    assert_eq!(locked_meanwhile.get(), Some(!cfg!(windows)));
    assert!(matches!(Library::open(&root), Err(StorageError::Locked(_))));
    assert!(setup.library.source(filled.meeting.id).is_ok());
    setup.library.create_note("After", "Still here").unwrap();
    assert!(root.join(&filled.audio).is_file());
}

#[cfg(unix)]
#[test]
fn a_library_path_that_is_a_link_is_not_deleted() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    let link = root.with_file_name("Linked");
    std::os::unix::fs::symlink(&root, &link).unwrap();
    let trash = setup.trash();
    let trash_dir = setup.trash_dir();
    let _temp = setup.temp;
    drop(setup.library);
    let mut library = Library::open(&link).unwrap();

    assert!(matches!(
        library.delete_library(&trash),
        Err(StorageError::LibraryIsLink(path, target)) if path == link && target == root
    ));
    // Nothing moved, and the library still works.
    assert_eq!(std::fs::read_dir(&trash_dir).unwrap().count(), 0);
    assert!(link.is_symlink());
    assert!(root.join(&filled.audio).is_file());
    assert!(library.source(filled.note.id).is_ok());
    library.create_note("After", "Still here").unwrap();
}

/// On disks that can't keep a file's metadata (exFAT, FAT, some shares), macOS writes a
/// `._` file beside each file: those of the library's own files go with it.
#[test]
fn the_metadata_files_macos_writes_beside_the_library_do_not_stop_it() {
    let mut setup = Setup::new();
    fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    for name in ["._trama.db", "._audio", ".DS_Store"] {
        std::fs::write(root.join(name), b"metadata").unwrap();
    }
    let trash = setup.trash();
    let trashed = setup.library.delete_library(&trash).unwrap().unwrap();
    assert!(trashed.join("._trama.db").is_file());
    assert!(!root.join("._trama.db").exists());
}

/// The local API's file (and the one it is written through), left by a crash, is
/// Trama's own: it does not stop the deletion.
#[test]
fn a_local_api_file_left_behind_does_not_stop_it() {
    let mut setup = Setup::new();
    fill(&mut setup.library, &setup.clock);
    let root = setup.root();
    for name in [
        trama_core::api::API_FILE,
        trama_core::api::API_FILE_TEMPORARY,
    ] {
        std::fs::write(root.join(name), br#"{"v":1}"#).unwrap();
    }
    let trash = setup.trash();
    let trashed = setup.library.delete_library(&trash).unwrap().unwrap();
    assert!(trashed.join("api.json").is_file());
    assert!(!root.join("api.json").exists());
    assert!(!root.join("api.json.tmp").exists());
}

/// The Trash may not say where the folder went: the library is deleted all the same,
/// and no made-up path is given.
#[test]
fn when_the_trash_does_not_say_where_no_path_is_given() {
    let mut setup = Setup::new();
    let filled = fill(&mut setup.library, &setup.clock);
    let trash = setup.trash();
    let silent = |path: &Path| trash(path).map(|_| None);
    assert_eq!(setup.library.delete_library(&silent).unwrap(), None);
    assert!(setup.library.source(filled.note.id).is_err());
    assert_eq!(
        setup.library.library_contents().unwrap(),
        LibraryContents::default()
    );
}

/// The clear says it changed everything, once, with its commit.
#[test]
fn clearing_tells_every_screen_once() {
    let mut setup = Setup::new();
    fill(&mut setup.library, &setup.clock);
    let seen = observe_knowledge(&mut setup.library);

    setup.library.clear_curator_knowledge().unwrap();

    let seen = seen.lock().unwrap();
    assert_eq!(seen.as_slice(), &[(1, KnowledgeKind::ALL.to_vec())]);
}

#[test]
fn a_clear_that_is_refused_tells_nothing() {
    let mut setup = Setup::new();
    fill(&mut setup.library, &setup.clock);
    setup
        .library
        .create_meeting("it", setup.clock.now())
        .unwrap();
    let seen = observe_knowledge(&mut setup.library);

    assert!(setup.library.clear_curator_knowledge().is_err());
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn deleting_the_library_tells_every_screen_and_the_new_one_is_watched() {
    let mut setup = Setup::new();
    fill(&mut setup.library, &setup.clock);
    let seen = observe_knowledge(&mut setup.library);
    let trash = setup.trash();

    setup.library.delete_library(&trash).unwrap();
    assert_eq!(
        seen.lock().unwrap().as_slice(),
        &[(1, KnowledgeKind::ALL.to_vec())]
    );

    // A write to the new library is reported too, with the next revision.
    setup.library.create_note("First", "A new start").unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[1].0, 2);
    assert!(seen[1].1.contains(&KnowledgeKind::Sources));
}

#[test]
fn a_library_opened_again_after_a_failed_move_is_still_watched() {
    let mut setup = Setup::new();
    fill(&mut setup.library, &setup.clock);
    let seen = observe_knowledge(&mut setup.library);
    let trash =
        |_: &Path| -> std::io::Result<Option<PathBuf>> { Err(std::io::Error::other("refused")) };

    assert!(matches!(
        setup.library.delete_library(&trash),
        Err(StorageError::TrashFailed { reopened: true, .. })
    ));
    setup.library.create_note("After", "Still here").unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[0], (1, KnowledgeKind::ALL.to_vec()));
    assert!(seen[1].1.contains(&KnowledgeKind::Sources));
}
