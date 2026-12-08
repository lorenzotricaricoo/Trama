//! Vectors (#432): pieces and the vectors each model made of them, kept by sqlite-vec in
//! the library's own file. The nearest pieces of a model only, what a piece changed, the
//! trash, a purge, a provider removed, a backup and its restore, and what a connection
//! without the extension can and cannot do with the file. The vectors are invented: four
//! numbers, no model is called.

mod common;

use std::path::Path;

use common::{MINUTE, ManualClock};
use rusqlite::Connection;
use tempfile::TempDir;
use trama_core::storage::*;

/// A library with backups, a provider and a note of three pieces.
struct Setup {
    dir: TempDir,
    backups: TempDir,
    clock: ManualClock,
    library: Library,
    note: Id,
    pieces: Vec<PieceId>,
    model: EmbeddingModel,
}

fn piece(start: u32, end: u32, hash: &str) -> NewPiece {
    NewPiece {
        kind: PieceKind::Note,
        segments: None,
        chars: Some((start, end)),
        at_ms: None,
        text_hash: hash.to_owned(),
    }
}

fn setup() -> Setup {
    let dir = TempDir::new().unwrap();
    let backups = TempDir::new().unwrap();
    let clock = ManualClock::new();
    let mut library = Library::open_with(
        dir.path(),
        OpenOptions::new()
            .clock(Box::new(clock.clone()))
            .backups(backups.path()),
    )
    .unwrap();
    let provider = library
        .add_provider(&NewProvider {
            name: "Local".into(),
            base_url: "http://127.0.0.1:9/v1".into(),
            needs_key: false,
        })
        .unwrap()
        .id;
    let note = library
        .create_note(
            "Weekly",
            "The launch moves to May. Marco owns the plan. Lunch.",
        )
        .unwrap()
        .id;
    let pieces = library
        .replace_pieces(
            PieceOwner::Source(note),
            &[
                piece(0, 24, "h-launch"),
                piece(25, 45, "h-owner"),
                piece(46, 52, "h-lunch"),
            ],
        )
        .unwrap();
    let model = EmbeddingModel {
        provider_id: provider,
        model_id: "embed-small".into(),
        dimensions: 4,
    };
    library
        .store_vectors(
            &model,
            &[
                (pieces[0], vec![1.0, 0.0, 0.0, 0.0]),
                (pieces[1], vec![0.0, 1.0, 0.0, 0.0]),
                (pieces[2], vec![0.9, 0.1, 0.0, 0.0]),
            ],
        )
        .unwrap();
    Setup {
        dir,
        backups,
        clock,
        library,
        note,
        pieces,
        model,
    }
}

fn nearest(library: &Library, model: &EmbeddingModel, query: [f32; 4], k: u32) -> Vec<PieceId> {
    library
        .nearest_pieces(model, &query, k)
        .unwrap()
        .into_iter()
        .map(|near| near.piece)
        .collect()
}

/// Rows of a table, read with a connection of the test's own, without sqlite-vec: the
/// tables a virtual table of sqlite-vec keeps its rows in are ordinary ones.
fn rows(root: &Path, table: &str) -> i64 {
    let conn = Connection::open(root.join(DATABASE_FILE)).unwrap();
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .unwrap()
}

#[test]
fn the_nearest_pieces_of_a_model_come_first_and_only_its_own() {
    let mut s = setup();
    assert_eq!(
        nearest(&s.library, &s.model, [1.0, 0.05, 0.0, 0.0], 2),
        [s.pieces[0], s.pieces[2]]
    );
    let near = s
        .library
        .nearest_pieces(&s.model, &[0.0, 2.0, 0.0, 0.0], 1)
        .unwrap();
    assert_eq!(near[0].piece, s.pieces[1]);
    assert!(near[0].distance.abs() < 1e-6, "{near:?}");

    // Another model of the same length: its vectors are never compared with the first's.
    let other = EmbeddingModel {
        model_id: "embed-other".into(),
        ..s.model.clone()
    };
    s.library
        .store_vectors(&other, &[(s.pieces[1], vec![1.0, 0.0, 0.0, 0.0])])
        .unwrap();
    assert_eq!(
        nearest(&s.library, &other, [1.0, 0.0, 0.0, 0.0], 3),
        [s.pieces[1]]
    );
    assert_eq!(
        nearest(&s.library, &s.model, [1.0, 0.0, 0.0, 0.0], 1),
        [s.pieces[0]]
    );
    assert_eq!(s.library.vectors_of(&s.model).unwrap(), 3);
    assert_eq!(s.library.vectors_of(&other).unwrap(), 1);

    // Another length has a table of its own; a model with no vectors finds nothing.
    let longer = EmbeddingModel {
        model_id: "embed-long".into(),
        dimensions: 6,
        ..s.model.clone()
    };
    assert!(nearest_6(&s.library, &longer).is_empty());
    s.library
        .store_vectors(
            &longer,
            &[(s.pieces[2], vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0])],
        )
        .unwrap();
    assert_eq!(nearest_6(&s.library, &longer), [s.pieces[2]]);

    // A vector stored again replaces the one before.
    s.library
        .store_vectors(&s.model, &[(s.pieces[2], vec![0.0, 0.0, 1.0, 0.0])])
        .unwrap();
    assert_eq!(s.library.vectors_of(&s.model).unwrap(), 3);
    assert_eq!(
        nearest(&s.library, &s.model, [0.0, 0.0, 1.0, 0.0], 1),
        [s.pieces[2]]
    );
    assert_eq!(rows(s.dir.path(), "vec_embedding_4_rowids"), 4);
}

fn nearest_6(library: &Library, model: &EmbeddingModel) -> Vec<PieceId> {
    library
        .nearest_pieces(model, &[0.0, 0.0, 0.0, 0.0, 0.0, 1.0], 5)
        .unwrap()
        .into_iter()
        .map(|near| near.piece)
        .collect()
}

#[test]
fn a_vector_that_is_not_its_models_is_refused_and_nothing_is_stored() {
    let mut s = setup();
    for vector in [
        vec![1.0, 0.0, 0.0],
        vec![0.0, 0.0, 0.0, 0.0],
        vec![f32::NAN, 1.0, 0.0, 0.0],
    ] {
        let err = s
            .library
            .store_vectors(
                &s.model,
                &[
                    (s.pieces[0], vec![0.5, 0.5, 0.0, 0.0]),
                    (s.pieces[1], vector),
                ],
            )
            .unwrap_err();
        assert!(matches!(err, StorageError::Invalid(_)), "{err:?}");
    }
    // A piece that does not exist: the whole call is undone.
    assert!(
        s.library
            .store_vectors(
                &s.model,
                &[
                    (s.pieces[0], vec![0.5, 0.5, 0.0, 0.0]),
                    (9_999, vec![1.0, 0.0, 0.0, 0.0])
                ],
            )
            .is_err()
    );
    assert_eq!(
        nearest(&s.library, &s.model, [1.0, 0.0, 0.0, 0.0], 1),
        [s.pieces[0]]
    );
    let too_long = EmbeddingModel {
        dimensions: MAX_DIMENSIONS + 1,
        ..s.model.clone()
    };
    assert!(s.library.store_vectors(&too_long, &[]).is_err());
}

#[test]
fn a_piece_unchanged_keeps_its_vector_and_a_changed_one_is_embedded_again() {
    let mut s = setup();
    // The note was edited: its first piece is the same, the second's text changed, the
    // third is gone, and a fourth is new.
    let pieces = s
        .library
        .replace_pieces(
            PieceOwner::Source(s.note),
            &[
                piece(0, 24, "h-launch"),
                piece(25, 50, "h-owner-edited"),
                piece(51, 60, "h-new"),
            ],
        )
        .unwrap();
    assert_eq!(pieces[0], s.pieces[0]);
    assert!(!s.pieces.contains(&pieces[1]) && !s.pieces.contains(&pieces[2]));
    assert_eq!(s.library.vectors_of(&s.model).unwrap(), 1);
    assert_eq!(rows(s.dir.path(), "vec_embedding_4_rowids"), 1);
    assert_eq!(
        nearest(&s.library, &s.model, [0.0, 1.0, 0.0, 0.0], 5),
        [s.pieces[0]]
    );
    let stored = s.library.pieces_of(PieceOwner::Source(s.note)).unwrap();
    assert_eq!(stored.len(), 3);
    assert_eq!(stored[1].piece, piece(25, 50, "h-owner-edited"));
    // A piece without the hash of its text is refused.
    assert!(
        s.library
            .replace_pieces(PieceOwner::Source(s.note), &[piece(0, 1, "")])
            .is_err()
    );
}

#[test]
fn the_trash_hides_a_sources_vectors_and_deleting_it_for_good_erases_them() {
    let mut s = setup();
    let other = s
        .library
        .create_note("Other", "Budget for May.")
        .unwrap()
        .id;
    let kept = s
        .library
        .replace_pieces(PieceOwner::Source(other), &[piece(0, 15, "h-budget")])
        .unwrap();
    s.library
        .store_vectors(&s.model, &[(kept[0], vec![1.0, 0.2, 0.0, 0.0])])
        .unwrap();

    // In the trash: kept, but the search leaves it out, and still finds `k` others.
    s.library.trash(s.note).unwrap();
    assert_eq!(
        nearest(&s.library, &s.model, [1.0, 0.0, 0.0, 0.0], 1),
        [kept[0]]
    );
    assert_eq!(s.library.vectors_of(&s.model).unwrap(), 4);
    s.library.restore(s.note).unwrap();
    assert_eq!(
        nearest(&s.library, &s.model, [1.0, 0.0, 0.0, 0.0], 1),
        [s.pieces[0]]
    );

    // Deleted for good: its pieces and vectors go with it, the other note's stay.
    s.library.trash(s.note).unwrap();
    s.library.delete_for_good(s.note).unwrap();
    assert!(
        s.library
            .pieces_of(PieceOwner::Source(s.note))
            .unwrap()
            .is_empty()
    );
    assert_eq!(s.library.vectors_of(&s.model).unwrap(), 1);
    assert_eq!(rows(s.dir.path(), "embedding_piece"), 1);
    assert_eq!(rows(s.dir.path(), "vec_embedding_4_rowids"), 1);
    assert_eq!(
        nearest(&s.library, &s.model, [0.0, 1.0, 0.0, 0.0], 5),
        [kept[0]]
    );
}

#[test]
fn removing_the_provider_removes_the_vectors_of_its_models() {
    let mut s = setup();
    s.library.remove_provider(s.model.provider_id).unwrap();
    assert_eq!(s.library.vectors_of(&s.model).unwrap(), 0);
    assert_eq!(rows(s.dir.path(), "vec_embedding_4_rowids"), 0);
    // The pieces are the library's: another model embeds them again.
    assert_eq!(
        s.library
            .pieces_of(PieceOwner::Source(s.note))
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn a_backup_holds_the_vectors_and_a_restore_brings_them_back() {
    let mut s = setup();
    let backup = s
        .library
        .prepare_backup(BackupReason::Manual)
        .unwrap()
        .write(s.backups.path())
        .unwrap();

    // A change after the backup, then the restore takes the library back to it.
    s.clock.advance(MINUTE);
    s.library.trash(s.note).unwrap();
    s.library.delete_for_good(s.note).unwrap();
    assert_eq!(s.library.vectors_of(&s.model).unwrap(), 0);
    let name = backup
        .path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    s.library.restore_backup(s.backups.path(), &name).unwrap();
    assert_eq!(s.library.vectors_of(&s.model).unwrap(), 3);
    assert_eq!(
        nearest(&s.library, &s.model, [0.0, 1.0, 0.0, 0.0], 1),
        [s.pieces[1]]
    );
    // Opened again later, as at the next start.
    drop(s.library);
    let library = Library::open(s.dir.path()).unwrap();
    assert_eq!(
        nearest(&library, &s.model, [0.9, 0.1, 0.0, 0.0], 1),
        [s.pieces[2]]
    );
}

/// What a program without sqlite-vec can do with a library that has vectors (another
/// tool, or a build of Trama without the extension, which the build does not allow): read
/// every ordinary table, but not the vectors, and change nothing that would touch them.
/// It fails with SQLite's "no such module: vec0", and the file is left as it was.
#[test]
fn without_the_extension_the_vectors_cannot_be_read_and_nothing_that_touches_them_changes() {
    let s = setup();
    let root = s.dir.path().to_path_buf();
    drop(s.library);
    let conn = Connection::open(root.join(DATABASE_FILE)).unwrap();
    conn.pragma_update(None, "foreign_keys", true).unwrap();

    let sources: i64 = conn
        .query_row("SELECT COUNT(*) FROM source", [], |row| row.get(0))
        .unwrap();
    assert_eq!(sources, 1);
    let err = conn
        .query_row("SELECT COUNT(*) FROM vec_embedding_4", [], |row| {
            row.get::<_, i64>(0)
        })
        .unwrap_err();
    assert!(err.to_string().contains("no such module: vec0"), "{err}");
    // Deleting the source would delete its vectors: refused, and nothing is deleted.
    let err = conn
        .execute("DELETE FROM source WHERE id = ?1", [s.note.to_string()])
        .unwrap_err();
    assert!(err.to_string().contains("no such module: vec0"), "{err}");
    assert_eq!(rows(&root, "source"), 1);
    assert_eq!(rows(&root, "embedding"), 3);
    let quick: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(quick, "ok");
    drop(conn);

    // Trama opens it as it was.
    let library = Library::open(&root).unwrap();
    assert_eq!(
        nearest(&library, &s.model, [1.0, 0.0, 0.0, 0.0], 1),
        [s.pieces[0]]
    );
}
