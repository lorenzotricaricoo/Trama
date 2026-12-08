//! The migration runner: a fresh database, running twice, a newer or broken schema; and,
//! in `upgrades`, libraries written by earlier versions.

mod upgrades;

use super::*;

fn memory() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", true).unwrap();
    conn
}

fn tables(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
        .unwrap();
    stmt.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn fresh_database_gets_every_migration() {
    let mut conn = memory();
    migrate(&mut conn, MIGRATIONS).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), SCHEMA_VERSION);
    let tables = tables(&conn);
    for table in [
        "source",
        "source_version",
        "meeting",
        "track",
        "transcript_segment",
        "recording_note",
        "summary",
        "setting",
        "job",
        "provider",
        "provider_model",
        "task_model",
        "model_usage",
        "segment_search",
        "text_search",
        "project",
        "project_alias",
        "person",
        "person_alias",
        "assignment",
        "item",
        "evidence",
        "curation",
        "change",
        "doubt",
        "curator_note",
        "page",
        "page_version",
        "page_citation",
        "knowledge_search",
        "curation_reply",
        "maintenance_check",
        "summary_search",
        "embedding_piece",
        "embedding",
        "embedding_stale",
    ] {
        assert!(tables.iter().any(|t| t == table), "missing table {table}");
    }
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
}

#[test]
fn migrating_twice_changes_nothing() {
    let mut conn = memory();
    migrate(&mut conn, MIGRATIONS).unwrap();
    migrate(&mut conn, MIGRATIONS).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), SCHEMA_VERSION);
}

#[test]
fn upgrades_keep_existing_data() {
    let v1 = "CREATE TABLE item (id INTEGER PRIMARY KEY, name TEXT NOT NULL);";
    let v2 = "ALTER TABLE item ADD COLUMN note TEXT NOT NULL DEFAULT '';";
    let mut conn = memory();
    migrate(&mut conn, &[v1]).unwrap();
    conn.execute("INSERT INTO item (name) VALUES ('kept')", [])
        .unwrap();

    migrate(&mut conn, &[v1, v2]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 2);
    let (name, note): (String, String) = conn
        .query_row("SELECT name, note FROM item", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!((name.as_str(), note.as_str()), ("kept", ""));
}

/// A migration that rebuilds a table drops the old one: on a connection with foreign keys
/// on, that would delete every row pointing to it. The runner turns them off while it
/// works, and gives the connection its setting back.
#[test]
fn rebuilding_a_table_keeps_the_rows_pointing_to_it() {
    let v1 = "CREATE TABLE parent (id INTEGER PRIMARY KEY, kind TEXT CHECK (kind IN ('a')));
              CREATE TABLE child (parent_id INTEGER REFERENCES parent (id) ON DELETE CASCADE);";
    let rebuild =
        "CREATE TABLE parent_new (id INTEGER PRIMARY KEY, kind TEXT CHECK (kind IN ('a', 'b')));
                   INSERT INTO parent_new SELECT * FROM parent;
                   DROP TABLE parent;
                   ALTER TABLE parent_new RENAME TO parent;";
    let mut conn = memory();
    migrate(&mut conn, &[v1]).unwrap();
    conn.execute_batch("INSERT INTO parent VALUES (1, 'a'); INSERT INTO child VALUES (1);")
        .unwrap();

    migrate(&mut conn, &[v1, rebuild]).unwrap();
    let children: i64 = conn
        .query_row("SELECT COUNT(*) FROM child", [], |row| row.get(0))
        .unwrap();
    assert_eq!(children, 1);
    let enforced: bool = conn
        .pragma_query_value(None, "foreign_keys", |row| row.get(0))
        .unwrap();
    assert!(enforced);
    assert!(conn.execute("INSERT INTO child VALUES (9)", []).is_err());
}

#[test]
fn refuses_a_newer_schema() {
    let mut conn = memory();
    conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    let err = migrate(&mut conn, MIGRATIONS).unwrap_err();
    assert!(matches!(
        err,
        StorageError::NewerSchema { found, supported }
            if found == SCHEMA_VERSION + 1 && supported == SCHEMA_VERSION
    ));
}

#[test]
fn a_failing_migration_is_rolled_back() {
    let v1 = "CREATE TABLE item (id INTEGER PRIMARY KEY);";
    let broken = "CREATE TABLE other (id INTEGER PRIMARY KEY); SELECT nope FROM nowhere;";
    let mut conn = memory();
    migrate(&mut conn, &[v1]).unwrap();
    assert!(migrate(&mut conn, &[v1, broken]).is_err());
    assert_eq!(schema_version(&conn).unwrap(), 1);
    assert!(!tables(&conn).iter().any(|t| t == "other"));
}

#[test]
fn a_migration_breaking_foreign_keys_fails() {
    let v1 = "CREATE TABLE parent (id INTEGER PRIMARY KEY);
                  CREATE TABLE child (parent_id INTEGER REFERENCES parent (id));";
    let orphan = "INSERT INTO child VALUES (42);";
    let mut conn = memory();
    // Foreign keys are checked at the end of the migration, not per statement.
    conn.pragma_update(None, "foreign_keys", false).unwrap();
    migrate(&mut conn, &[v1]).unwrap();
    let err = migrate(&mut conn, &[v1, orphan]).unwrap_err();
    assert!(matches!(err, StorageError::Corrupt(_)));
    assert_eq!(schema_version(&conn).unwrap(), 1);
}
