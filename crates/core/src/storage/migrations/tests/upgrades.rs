//! Libraries written by earlier versions, upgraded to this one without losing anything.

use super::*;

#[test]
fn audio_recorded_before_retention_is_put_on_hold() {
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..4]).unwrap();
    for (id, deleted) in [("kept", None), ("gone", Some(5_i64))] {
        conn.execute(
            "INSERT INTO source (id, kind, occurred_at, created_at, updated_at)
                 VALUES (?1, 'meeting', 1, 1, 1)",
            [id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO meeting (source_id, status, audio_deleted_at) VALUES (?1, 'ready', ?2)",
            rusqlite::params![id, deleted],
        )
        .unwrap();
    }

    migrate(&mut conn, MIGRATIONS).unwrap();
    let hold = |id: &str| -> bool {
        conn.query_row(
            "SELECT audio_on_hold FROM meeting WHERE source_id = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert!(hold("kept"));
    assert!(!hold("gone"));
    // Meetings recorded from now on follow the setting.
    conn.execute(
        "INSERT INTO source (id, kind, occurred_at, created_at, updated_at)
             VALUES ('new', 'meeting', 1, 1, 1)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO meeting (source_id, status) VALUES ('new', 'recording')",
        [],
    )
    .unwrap();
    assert!(!hold("new"));
}

/// Phase 1 data in every table of schema version 5.
const PHASE_1_DATA: &str = "
        INSERT INTO source (id, kind, title, title_origin, language, occurred_at, created_at, updated_at)
        VALUES ('01900000-0000-7000-8000-000000000001', 'meeting', 'Kickoff', 'auto', 'it', 10, 10, 20),
               ('01900000-0000-7000-8000-000000000002', 'note', 'Ideas', 'user', NULL, 30, 30, 40);
        INSERT INTO source (id, kind, occurred_at, created_at, updated_at, deleted_at)
        VALUES ('01900000-0000-7000-8000-000000000003', 'note', 50, 50, 50, 60);
        INSERT INTO meeting (source_id, status, duration_ms, audio_deleted_at, error_code, audio_on_hold)
        VALUES ('01900000-0000-7000-8000-000000000001', 'ready', 120000, NULL, NULL, 1);
        INSERT INTO track (id, meeting_id, role, audio_path, timing_path, device)
        VALUES ('01900000-0000-7000-8000-000000000004', '01900000-0000-7000-8000-000000000001', 'me', 'audio/m1/me.wav', 'audio/m1/me.timing', 'Mic'),
               ('01900000-0000-7000-8000-000000000005', '01900000-0000-7000-8000-000000000001', 'others', 'audio/m1/others.wav', NULL, NULL);
        INSERT INTO source_version (id, source_id, number, origin, engine, body, created_at, edited_at)
        VALUES ('01900000-0000-7000-8000-000000000006', '01900000-0000-7000-8000-000000000001', 1, 'transcription', 'parakeet-ultra-fp32', NULL, 11, 11);
        INSERT INTO transcript_segment (id, version_id, seq, role, start_ms, end_ms, text)
        VALUES (1, '01900000-0000-7000-8000-000000000006', 0, 'me', 0, 1500, 'Approviamo il budget'),
               (2, '01900000-0000-7000-8000-000000000006', 1, 'others', 1500, 3000, 'Perfetto, procediamo');
        UPDATE source_version SET sealed_at = 12 WHERE id = '01900000-0000-7000-8000-000000000006';
        INSERT INTO source_version (id, source_id, number, origin, engine, body, created_at, edited_at, sealed_at)
        VALUES ('01900000-0000-7000-8000-000000000007', '01900000-0000-7000-8000-000000000002', 1, 'editor', NULL, 'Una nota sul budget', 31, 32, 33),
               ('01900000-0000-7000-8000-000000000008', '01900000-0000-7000-8000-000000000002', 2, 'editor', NULL, 'Una nota aperta', 41, 42, NULL);
        INSERT INTO recording_note (id, meeting_id, at_ms, text, created_at, updated_at)
        VALUES ('01900000-0000-7000-8000-000000000009', '01900000-0000-7000-8000-000000000001', 900, 'Budget!', 10, 10);
        INSERT INTO summary (id, version_id, title, body, key_points, language, model, prompt_version, created_at)
        VALUES ('01900000-0000-7000-8000-000000000010', '01900000-0000-7000-8000-000000000006', 'Kickoff', 'Si approva il budget', '[{\"text\":\"Budget\",\"at_ms\":0}]',
                'it', 'model', 'summary-v1', 13);
        INSERT INTO setting (key, value) VALUES ('meeting.language', 'it'), ('audio.retention', '7_days');
        INSERT INTO job (id, kind, target_id, state, attempts, max_attempts, run_after,
                         error_code, error_detail, created_at, updated_at, finished_at)
        VALUES ('01900000-0000-7000-8000-000000000011', 'transcribe', '01900000-0000-7000-8000-000000000001', 'done', 1, 5, 10, NULL, NULL, 10, 11, 11),
               ('01900000-0000-7000-8000-000000000012', 'summarize', '01900000-0000-7000-8000-000000000001', 'failed', 5, 5, 10, 'network', 'timeout', 10, 12, 12),
               ('01900000-0000-7000-8000-000000000013', 'summarize', '01900000-0000-7000-8000-000000000002', 'queued', 0, 5, 45, NULL, NULL, 45, 45, NULL);
        INSERT INTO provider (id, name, base_url, key_ref, catalog_fetched_at, created_at, updated_at)
        VALUES ('01900000-0000-7000-8000-000000000014', 'Local', 'http://localhost:1234/v1', NULL, 5, 1, 2);
        INSERT INTO provider_model (provider_id, model_id, listed, context_tokens, max_output_tokens,
                                    context_tokens_override, max_output_tokens_override, updated_at,
                                    input_price_micros, output_price_micros)
        VALUES ('01900000-0000-7000-8000-000000000014', 'qwen', 1, 32768, 4096, NULL, 2048, 3, 100000, 200000);
        INSERT INTO task_model (task, provider_id, model_id, updated_at) VALUES ('summary', '01900000-0000-7000-8000-000000000014', 'qwen', 4);
        INSERT INTO model_usage (id, at, provider_id, model_id, task, input_tokens, output_tokens, cost_micros)
        VALUES (1, 13, '01900000-0000-7000-8000-000000000014', 'qwen', 'summary', 1200, 300, 180);
    ";

/// The phase 1 tables, and the column that orders their rows.
const PHASE_1_TABLES: &[(&str, &str)] = &[
    ("source", "id"),
    ("source_version", "id"),
    ("meeting", "source_id"),
    ("track", "id"),
    ("transcript_segment", "id"),
    ("recording_note", "id"),
    ("summary", "id"),
    ("setting", "key"),
    ("job", "id"),
    ("provider", "id"),
    ("provider_model", "model_id"),
    ("task_model", "task"),
    ("model_usage", "id"),
];

/// The rows of the phase 1 tables: for each table its columns by name, then every row.
type Dump = Vec<(String, Vec<String>, Vec<Vec<rusqlite::types::Value>>)>;

/// Opening the library stores when the curator first saw it (#87), and gives the library
/// its identifier (#379): neither was in the library before.
fn dump_filter(table: &str) -> &'static str {
    if table == "setting" {
        "WHERE key NOT IN ('curator.since', 'library.id')"
    } else {
        ""
    }
}

/// The rows of `table` in `columns` (every column when `None`), in the order of `order`.
fn dump_table(
    conn: &Connection,
    table: &str,
    order: &str,
    columns: Option<&[String]>,
) -> (Vec<String>, Vec<Vec<rusqlite::types::Value>>) {
    let wanted = columns.map_or_else(|| "*".to_owned(), |columns| columns.join(", "));
    let filter = dump_filter(table);
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {wanted} FROM {table} {filter} ORDER BY {order}"
        ))
        .unwrap();
    let names: Vec<String> = stmt.column_names().map(str::to_owned).collect();
    let rows = stmt
        .query_map([], |row| {
            (0..names.len())
                .map(|i| row.get(i))
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    (names, rows)
}

/// Every row of the phase 1 tables, column by column.
fn dump(conn: &Connection) -> Dump {
    PHASE_1_TABLES
        .iter()
        .map(|(table, order)| {
            let (columns, rows) = dump_table(conn, table, order, None);
            (table.to_string(), columns, rows)
        })
        .collect()
}

/// The phase 1 tables after an upgrade, read in the columns they had `before`, so the two
/// dumps compare value by value. A later migration may add a column to one of these tables
/// (0016 added the reasoning of a model): a row from before holds nothing in it, which is
/// checked here, so an upgrade can neither lose what was there nor invent what was not.
fn dump_like(conn: &Connection, before: &Dump) -> Dump {
    PHASE_1_TABLES
        .iter()
        .zip(before)
        .map(|((table, order), (_, columns, _))| {
            let (now, _) = dump_table(conn, table, order, None);
            for added in now.iter().filter(|column| !columns.contains(column)) {
                let filter = dump_filter(table);
                let glue = if filter.is_empty() { "WHERE" } else { "AND" };
                let filled: i64 = conn
                    .query_row(
                        &format!(
                            "SELECT COUNT(*) FROM {table} {filter} {glue} {added} IS NOT NULL"
                        ),
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                assert_eq!(
                    filled, 0,
                    "{table}.{added} is empty in the rows from before"
                );
            }
            let (columns, rows) = dump_table(conn, table, order, Some(columns));
            (table.to_string(), columns, rows)
        })
        .collect()
}

#[test]
fn a_phase_1_library_upgrades_without_losing_anything() {
    let dir = tempfile::tempdir().unwrap();
    let before = {
        let mut conn =
            Connection::open(dir.path().join(super::super::super::DATABASE_FILE)).unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        migrate(&mut conn, &MIGRATIONS[..5]).unwrap();
        conn.execute_batch(PHASE_1_DATA).unwrap();
        dump(&conn)
    };
    assert!(before.iter().all(|(_, _, rows)| !rows.is_empty()));

    let library = super::super::super::Library::open(dir.path()).unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(dump_like(&library.conn, &before), before);
    let integrity: String = library
        .conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    let broken: i64 = library
        .conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(broken, 0);

    // Its live sources are the curator's backlog, once the welcome is answered.
    let backlog = library.curator_backlog().unwrap();
    assert_eq!((backlog.started, backlog.total), (false, 2));

    // Search, jobs and sealed versions behave as before.
    let found: i64 = library
        .conn
        .query_row(
            "SELECT COUNT(*) FROM segment_search WHERE segment_search MATCH 'budget'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(found, 1);
    let id = |text: &str| super::super::super::parse_id(text).unwrap();
    let queued = library.active_jobs().unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(
        queued[0].target_id,
        Some(id("01900000-0000-7000-8000-000000000002"))
    );
    assert_eq!(
        library
            .jobs_for(id("01900000-0000-7000-8000-000000000001"))
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        library
            .source(id("01900000-0000-7000-8000-000000000001"))
            .unwrap()
            .title,
        "Kickoff"
    );
    assert_eq!(
        library
            .segments(id("01900000-0000-7000-8000-000000000006"))
            .unwrap()
            .len(),
        2
    );
    assert!(
            library
                .conn
                .execute("UPDATE source_version SET body = 'x' WHERE id = '01900000-0000-7000-8000-000000000007'", [])
                .is_err()
        );
    assert!(
            library
                .conn
                .execute(
                    "INSERT INTO job (id, kind, target_id, state, max_attempts, run_after, created_at, updated_at)
                     VALUES ('j4', 'summarize', '01900000-0000-7000-8000-000000000002', 'queued', 5, 0, 0, 0)",
                    [],
                )
                .is_err(),
            "one active job of a kind per source"
        );
    // The user exists, and the knowledge starts empty.
    assert!(library.me().unwrap().is_me);
    assert!(library.projects().unwrap().is_empty());

    // Purging a source still removes its jobs.
    library
        .conn
        .execute(
            "DELETE FROM source WHERE id = '01900000-0000-7000-8000-000000000001'",
            [],
        )
        .unwrap();
    let jobs: i64 = library
        .conn
        .query_row(
            "SELECT COUNT(*) FROM job WHERE target_id = '01900000-0000-7000-8000-000000000001'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(jobs, 0);
}

/// Search entries of the knowledge index matching an FTS query, as `kind:field:text`.
fn knowledge_entries(conn: &Connection, query: &str) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT kind || ':' || field || ':' || text FROM knowledge_search
                 WHERE knowledge_search MATCH ?1 ORDER BY kind, field, text",
        )
        .unwrap();
    stmt.query_map([query], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn a_phase_2_library_gets_its_knowledge_indexed() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut conn =
            Connection::open(dir.path().join(super::super::super::DATABASE_FILE)).unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        migrate(&mut conn, &MIGRATIONS[..6]).unwrap();
        conn.execute_batch(PHASE_1_DATA).unwrap();
        conn.execute_batch(
                "INSERT INTO project (id, name, color, created_at, updated_at)
                 VALUES ('01900000-0000-7000-8000-0000000000a1', 'Città Nuova', 'pc2', 1, 1),
                        ('01900000-0000-7000-8000-0000000000a2', 'Vecchio', NULL, 1, 1);
                 UPDATE project SET removed_at = 5 WHERE id = '01900000-0000-7000-8000-0000000000a2';
                 INSERT INTO project_alias (project_id, alias) VALUES ('01900000-0000-7000-8000-0000000000a1', 'CN');
                 INSERT INTO person (id, name, is_me, created_at, updated_at)
                 VALUES ('01900000-0000-7000-8000-0000000000a3', '', 1, 1, 1), ('01900000-0000-7000-8000-0000000000a4', 'Giulia Ricci', 0, 1, 1);
                 INSERT INTO person_alias (person_id, alias) VALUES ('01900000-0000-7000-8000-0000000000a4', 'Gigi');
                 INSERT INTO item (id, kind, text, project_id, state, created_at, updated_at)
                 VALUES ('01900000-0000-7000-8000-0000000000a5', 'decision', 'Si approva il perché del budget', '01900000-0000-7000-8000-0000000000a1', 'active', 1, 1);
                 INSERT INTO assignment (id, source_id, project_id, confidence, created_at, updated_at)
                 VALUES ('01900000-0000-7000-8000-0000000000a6', '01900000-0000-7000-8000-000000000001', '01900000-0000-7000-8000-0000000000a1', 0.9, 1, 1);",
            )
            .unwrap();
    }

    let mut library = super::super::super::Library::open(dir.path()).unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    let integrity: String = library
        .conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");

    // What was there before is indexed, the user's empty name is not.
    assert_eq!(
        knowledge_entries(&library.conn, "\"citta\"*"),
        ["project:name:Città Nuova"]
    );
    assert_eq!(
        knowledge_entries(&library.conn, "\"cn\""),
        ["project:alias:CN"]
    );
    assert_eq!(
        knowledge_entries(&library.conn, "\"gigi\" OR \"giulia\""),
        ["person:alias:Gigi", "person:name:Giulia Ricci"]
    );
    assert_eq!(
        knowledge_entries(&library.conn, "\"perche\""),
        ["item:text:Si approva il perché del budget"]
    );
    let indexed: i64 = library
        .conn
        .query_row("SELECT COUNT(*) FROM knowledge_search", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(indexed, 6);

    // The search reads it, leaving out the removed project.
    let found = library.search_knowledge("citta", 10).unwrap();
    assert_eq!(found.projects.len(), 1);
    assert_eq!(found.items.len(), 0);
    assert!(
        library
            .search_knowledge("vecchio", 10)
            .unwrap()
            .projects
            .is_empty()
    );
    assert_eq!(
        library.search_knowledge("gigi", 10).unwrap().people.len(),
        1
    );
    let id = |text: &str| super::super::super::parse_id(text).unwrap();
    assert_eq!(
        library
            .list_source_items_in(None, super::super::super::ProjectFilter::Without, None, 10)
            .unwrap()
            .into_iter()
            .map(|item| item.source.id)
            .collect::<Vec<_>>(),
        [id("01900000-0000-7000-8000-000000000002")]
    );

    // The triggers keep it up to date from now on.
    library
            .conn
            .execute_batch(
                "UPDATE person SET name = 'Lorena' WHERE id = '01900000-0000-7000-8000-0000000000a3';
                 UPDATE project SET name = 'Orione' WHERE id = '01900000-0000-7000-8000-0000000000a1';
                 DELETE FROM person_alias WHERE person_id = '01900000-0000-7000-8000-0000000000a4';
                 UPDATE item SET text = 'Si rinvia il budget' WHERE id = '01900000-0000-7000-8000-0000000000a5';",
            )
            .unwrap();
    assert_eq!(
        knowledge_entries(&library.conn, "\"lorena\""),
        ["person:name:Lorena"]
    );
    assert!(knowledge_entries(&library.conn, "\"citta\"*").is_empty());
    assert_eq!(
        knowledge_entries(&library.conn, "\"orione\""),
        ["project:name:Orione"]
    );
    assert!(knowledge_entries(&library.conn, "\"gigi\"").is_empty());
    assert!(knowledge_entries(&library.conn, "\"perche\"").is_empty());
    assert_eq!(
        knowledge_entries(&library.conn, "\"rinvia\""),
        ["item:text:Si rinvia il budget"]
    );
    let tx = library.conn.transaction().unwrap();
    tx.execute_batch(
            "DELETE FROM assignment; DELETE FROM project_alias; DELETE FROM item;
             DELETE FROM project; DELETE FROM person WHERE id = '01900000-0000-7000-8000-0000000000a4';",
        )
        .unwrap();
    tx.commit().unwrap();
    let left: Vec<String> = knowledge_entries(
        &library.conn,
        "\"lorena\" OR \"orione\" OR \"giulia\" OR \"rinvia\" OR \"cn\"",
    );
    assert_eq!(left, ["person:name:Lorena"]);
}

#[test]
fn jobs_accept_the_curator_kinds() {
    let mut conn = memory();
    migrate(&mut conn, MIGRATIONS).unwrap();
    let insert = |id: &str, kind: &str, target: Option<&str>| {
        conn.execute(
                "INSERT INTO job (id, kind, target_id, state, max_attempts, run_after, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 'queued', 5, 0, 0, 0)",
                rusqlite::params![id, kind, target],
            )
    };
    assert!(insert("a", "write_page", Some("page")).is_ok());
    assert!(insert("b", "maintain", None).is_ok());
    assert!(
        insert("c", "maintain", None).is_err(),
        "one maintain pass at a time"
    );
    assert!(insert("d", "maintain", Some("x")).is_err());
    assert!(insert("e", "curate", None).is_err());
    assert!(insert("f", "index", Some("x")).is_err());
}

#[test]
fn changes_made_before_migration_8_get_the_source_of_their_run() {
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..7]).unwrap();
    conn.execute_batch(
            "INSERT INTO source (id, kind, title, title_origin, occurred_at, created_at, updated_at)
             VALUES ('01900000-0000-7000-8000-0000000000a1', 'note', 'N', 'user', 1, 1, 1);
             INSERT INTO source_version (id, source_id, number, origin, body, created_at, edited_at, sealed_at)
             VALUES ('01900000-0000-7000-8000-0000000000a2', '01900000-0000-7000-8000-0000000000a1',
                     1, 'editor', 'Atlas', 1, 1, 1);
             INSERT INTO curation (id, version_id, model, prompt_version, state, started_at)
             VALUES ('01900000-0000-7000-8000-0000000000a3', '01900000-0000-7000-8000-0000000000a2',
                     'm', 'curator-v2', 'done', 1);
             INSERT INTO doubt (id, kind, curation_id, question, state, answer, created_at)
             VALUES ('01900000-0000-7000-8000-0000000000a4', 'new_project',
                     '01900000-0000-7000-8000-0000000000a3', '{}', 'answered', '{}', 1);
             INSERT INTO change (id, at, actor, operation, target_kind, target_id, after,
                                 curation_id, state)
             VALUES ('01900000-0000-7000-8000-0000000000b1', 1, 'curator', 'create', 'person',
                     '01900000-0000-7000-8000-0000000000c1', '{}',
                     '01900000-0000-7000-8000-0000000000a3', 'applied');
             INSERT INTO change (id, at, actor, operation, target_kind, target_id, after,
                                 doubt_id, state)
             VALUES ('01900000-0000-7000-8000-0000000000b2', 1, 'user', 'create', 'project',
                     '01900000-0000-7000-8000-0000000000c2', '{}',
                     '01900000-0000-7000-8000-0000000000a4', 'applied');
             INSERT INTO change (id, at, actor, operation, target_kind, target_id, after, state)
             VALUES ('01900000-0000-7000-8000-0000000000b3', 1, 'user', 'create', 'project',
                     '01900000-0000-7000-8000-0000000000c3', '{}', 'applied');",
        )
        .unwrap();
    migrate(&mut conn, MIGRATIONS).unwrap();
    let mut stmt = conn
        .prepare("SELECT source_id, reason FROM change ORDER BY id")
        .unwrap();
    let rows: Vec<(Option<String>, Option<String>)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let note = Some("01900000-0000-7000-8000-0000000000a1".to_owned());
    assert_eq!(rows, vec![(note.clone(), None), (note, None), (None, None)]);
}

#[test]
fn doubts_gain_same_project_and_keep_their_changes() {
    // Up to 0.2.2: the open `item` doubt below would be retired after (ADR 0010).
    let migrations = &MIGRATIONS[..11];
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..8]).unwrap();
    conn.execute_batch(
        "INSERT INTO doubt (id, kind, question, state, answer, created_at, answered_at)
             VALUES ('01900000-0000-7000-8000-0000000000a4', 'same_person', '{}', 'answered',
                     '{}', 1, 2);
             INSERT INTO doubt (id, kind, question, state, created_at)
             VALUES ('01900000-0000-7000-8000-0000000000a5', 'item', '{}', 'open', 3);
             INSERT INTO change (id, at, actor, operation, target_kind, target_id, after,
                                 doubt_id, state)
             VALUES ('01900000-0000-7000-8000-0000000000b2', 1, 'user', 'merge', 'person',
                     '01900000-0000-7000-8000-0000000000c2', '{}',
                     '01900000-0000-7000-8000-0000000000a4', 'applied');",
    )
    .unwrap();
    assert!(
        conn.execute(
            "INSERT INTO doubt (id, kind, question, state, created_at)
                 VALUES ('x', 'same_project', '{}', 'open', 1)",
            [],
        )
        .is_err()
    );
    migrate(&mut conn, migrations).unwrap();
    let doubt: Option<String> = conn
        .query_row(
            "SELECT doubt_id FROM change WHERE id = '01900000-0000-7000-8000-0000000000b2'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        doubt.as_deref(),
        Some("01900000-0000-7000-8000-0000000000a4")
    );
    let doubts: i64 = conn
        .query_row("SELECT COUNT(*) FROM doubt", [], |row| row.get(0))
        .unwrap();
    assert_eq!(doubts, 2);
    conn.execute(
        "INSERT INTO doubt (id, kind, question, state, created_at)
             VALUES ('x', 'same_project', '{}', 'open', 1)",
        [],
    )
    .unwrap();
    let open: Vec<String> = conn
        .prepare("SELECT id FROM doubt INDEXED BY doubt_open WHERE state = 'open'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(open.len(), 2);
}

/// Migration 0010 over a page written before it: the version keeps its text and gets
/// an empty object for `sections`, which the next version reads as "nothing to copy".
#[test]
fn page_versions_written_before_0010_get_empty_sections() {
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..9]).unwrap();
    conn.execute_batch(
        "INSERT INTO project (id, name, created_at, updated_at)
             VALUES ('01900000-0000-7000-8000-0000000000e1', 'Atlas', 1, 1);
             INSERT INTO page (id, subject_kind, subject_id, created_at)
             VALUES ('01900000-0000-7000-8000-0000000000e2', 'project',
                     '01900000-0000-7000-8000-0000000000e1', 2);
             INSERT INTO page_version (id, page_id, number, body, language, model,
                                       prompt_version, created_at)
             VALUES ('01900000-0000-7000-8000-0000000000e3',
                     '01900000-0000-7000-8000-0000000000e2', 1, '## Goal\nShip it.', 'en',
                     'qwen', 'page-v1', 3);",
    )
    .unwrap();
    migrate(&mut conn, &MIGRATIONS[..10]).unwrap();
    let (body, sections): (String, String) = conn
        .query_row(
            "SELECT body, sections FROM page_version
                 WHERE id = '01900000-0000-7000-8000-0000000000e3'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(body, "## Goal\nShip it.");
    assert_eq!(sections, "{}");
    let parsed: serde_json::Value = serde_json::from_str(&sections).unwrap();
    assert!(parsed.as_object().is_some_and(|o| o.is_empty()));
}

/// Schema version of a library written by 0.2.1.
const RELEASE_0_2_1: usize = 10;

#[test]
fn a_0_2_1_library_gains_curation_replies_and_keeps_its_data() {
    let dir = tempfile::tempdir().unwrap();
    let curation = "01900000-0000-7000-8000-0000000000d1";
    let (before, curations) = {
        let mut conn =
            Connection::open(dir.path().join(super::super::super::DATABASE_FILE)).unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        migrate(&mut conn, &MIGRATIONS[..RELEASE_0_2_1]).unwrap();
        conn.execute_batch(PHASE_1_DATA).unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO curation (id, version_id, job_id, model, prompt_version, state,
                                       started_at, finished_at)
                 VALUES ('{curation}', '01900000-0000-7000-8000-000000000006', NULL, 'qwen',
                         'curator-v4', 'failed', 14, 15),
                        ('01900000-0000-7000-8000-0000000000d2',
                         '01900000-0000-7000-8000-000000000007', NULL, 'qwen', 'curator-v4',
                         'done', 34, 35);"
        ))
        .unwrap();
        let curations: i64 = conn
            .query_row("SELECT COUNT(*) FROM curation", [], |row| row.get(0))
            .unwrap();
        (dump(&conn), curations)
    };

    let library = super::super::super::Library::open(dir.path()).unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(dump_like(&library.conn, &before), before);
    let count = |table: &str| -> i64 {
        library
            .conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap()
    };
    assert_eq!(count("curation"), curations);
    assert_eq!(count("curation_reply"), 0, "nothing is kept before 0.2.2");
    let broken: i64 = library
        .conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(broken, 0);

    // A reply is a JSON reply or a cut limit, never both or neither.
    let insert = |key: &str, reply: Option<&str>, cut_at: Option<i64>| {
        library.conn.execute(
            "INSERT INTO curation_reply (curation_id, key, reply, cut_at, created_at)
                 VALUES (?1, ?2, ?3, ?4, 16)",
            rusqlite::params![curation, key, reply, cut_at],
        )
    };
    insert("a", Some("{}"), None).unwrap();
    insert("b", None, Some(8192)).unwrap();
    assert!(insert("c", None, None).is_err());
    assert!(insert("d", Some("{}"), Some(8192)).is_err());
    assert!(insert("a", Some("{}"), None).is_err(), "one reply per key");
    // Purging the source removes its kept replies with its curations.
    library
        .conn
        .execute(
            "DELETE FROM source WHERE id = '01900000-0000-7000-8000-000000000001'",
            [],
        )
        .unwrap();
    assert_eq!(count("curation_reply"), 0);
    assert_eq!(count("curation"), curations - 1);
}

/// Schema version of a library written by 0.2.2.
const RELEASE_0_2_2: usize = 11;

/// ADR 0010: a 0.2.2 library opened by this version has no doubt of the retired kinds
/// left in the queue; the answered ones, and the other kinds, stay as they were.
#[test]
fn a_0_2_2_library_has_no_retired_doubt_left_open() {
    let dir = tempfile::tempdir().unwrap();
    let doubts = [
        ("a1", "item", "open"),
        ("a2", "item", "skipped"),
        ("a3", "item", "answered"),
        ("a4", "close_action", "open"),
        ("a5", "close_action", "answered"),
        ("a6", "replace_decision", "skipped"),
        ("a7", "replace_decision", "answered"),
        ("a8", "item", "obsolete"),
        ("a9", "assignment", "open"),
        ("aa", "same_person", "skipped"),
        ("ab", "new_project", "open"),
        ("ac", "same_project", "answered"),
    ];
    let id = |suffix: &str| format!("01900000-0000-7000-8000-0000000000{suffix}");
    {
        let mut conn =
            Connection::open(dir.path().join(super::super::super::DATABASE_FILE)).unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        migrate(&mut conn, &MIGRATIONS[..RELEASE_0_2_2]).unwrap();
        for (suffix, kind, state) in doubts {
            let answer = (state == "answered").then_some(r#"{"option":"no"}"#);
            conn.execute(
                "INSERT INTO doubt (id, kind, question, state, answer, created_at)
                     VALUES (?1, ?2, '{}', ?3, ?4, 1)",
                rusqlite::params![id(suffix), kind, state, answer],
            )
            .unwrap();
        }
    }

    let library = super::super::super::Library::open(dir.path()).unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    for (suffix, kind, before) in doubts {
        let retired = ["item", "close_action", "replace_decision"].contains(&kind);
        let expected = if retired && matches!(before, "open" | "skipped") {
            "obsolete"
        } else {
            before
        };
        let (state, answer): (String, Option<String>) = library
            .conn
            .query_row(
                "SELECT state, answer FROM doubt WHERE id = ?1",
                [id(suffix)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(state, expected, "{kind} {before}");
        assert_eq!(answer.is_some(), before == "answered", "{kind} {before}");
    }
}

/// #213: each change keeps the model of its run, so purging the source (which removes
/// the run) does not change how confident its items read.
#[test]
fn changes_keep_the_model_of_their_run() {
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..12]).unwrap();
    conn.execute_batch(
            "INSERT INTO source (id, kind, title, title_origin, occurred_at, created_at, updated_at)
             VALUES ('01900000-0000-7000-8000-0000000000a1', 'note', 'N', 'user', 1, 1, 1);
             INSERT INTO source_version (id, source_id, number, origin, body, created_at, edited_at, sealed_at)
             VALUES ('01900000-0000-7000-8000-0000000000a2', '01900000-0000-7000-8000-0000000000a1',
                     1, 'editor', 'Atlas', 1, 1, 1);
             INSERT INTO curation (id, version_id, model, prompt_version, state, started_at)
             VALUES ('01900000-0000-7000-8000-0000000000a3', '01900000-0000-7000-8000-0000000000a2',
                     'claude-haiku-5-5', 'curator-v5', 'done', 1);
             INSERT INTO change (id, at, actor, operation, target_kind, target_id, after,
                                 curation_id, confidence, state)
             VALUES ('01900000-0000-7000-8000-0000000000b1', 1, 'curator', 'create', 'item',
                     '01900000-0000-7000-8000-0000000000c1', '{}',
                     '01900000-0000-7000-8000-0000000000a3', 0.85, 'applied');
             INSERT INTO change (id, at, actor, operation, target_kind, target_id, after, state)
             VALUES ('01900000-0000-7000-8000-0000000000b2', 1, 'user', 'create', 'project',
                     '01900000-0000-7000-8000-0000000000c2', '{}', 'applied');",
        )
        .unwrap();
    migrate(&mut conn, MIGRATIONS).unwrap();
    // The run goes with its source; the model stays on the change.
    conn.execute(
        "DELETE FROM source WHERE id = '01900000-0000-7000-8000-0000000000a1'",
        [],
    )
    .unwrap();
    let models: Vec<(Option<String>, Option<String>)> = conn
        .prepare("SELECT curation_id, model FROM change ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        models,
        vec![(None, Some("claude-haiku-5-5".to_owned())), (None, None)]
    );
}

/// Rows of the summary index, as `part:at_ms:text`, in order.
fn summary_entries(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT part || ':' || COALESCE(at_ms, '-') || ':' || text FROM summary_search
             ORDER BY summary_id, part, text",
        )
        .unwrap();
    stmt.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// #369: the summaries a library already holds are indexed by the upgrade, the newest of
/// each version only, with key points in both stored shapes.
#[test]
fn a_library_at_schema_13_gets_its_summaries_indexed() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut conn =
            Connection::open(dir.path().join(super::super::super::DATABASE_FILE)).unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        migrate(&mut conn, &MIGRATIONS[..13]).unwrap();
        conn.execute_batch(PHASE_1_DATA).unwrap();
        // A newer summary of the meeting's version, with a key point of the first shape
        // (plain text) and one without text; and a summary of the note's open version.
        conn.execute_batch(
            "INSERT INTO summary (id, version_id, title, body, key_points, language, model, prompt_version, created_at)
             VALUES ('01900000-0000-7000-8000-0000000000a1', '01900000-0000-7000-8000-000000000006',
                     'Kickoff', 'Budget approvato con riserva',
                     '[\"Riserva sul fornitore\", {\"text\": \"Data di lancio\", \"at_ms\": 1500}, {\"text\": \"\"}]',
                     'it', 'model', 'summary-v1', 14),
                    ('01900000-0000-7000-8000-0000000000a2', '01900000-0000-7000-8000-000000000008',
                     'Idee', 'Una nota sulle idee', '[]', 'it', 'model', 'summary-v1', 43);",
        )
        .unwrap();
    }

    let library = super::super::super::Library::open(dir.path()).unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    let integrity: String = library
        .conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    // The older summary of the meeting ("Si approva il budget") is not indexed.
    assert_eq!(
        summary_entries(&library.conn),
        [
            "body:-:Budget approvato con riserva",
            "key_point:1500:Data di lancio",
            "key_point:-:Riserva sul fornitore",
            "title:-:Kickoff",
            "body:-:Una nota sulle idee",
            "title:-:Idee",
        ]
    );
    // The search reads them: the meeting by its key point, at its time.
    let found = library.search("lancio", 10).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].at_ms, Some(1500));
    // The note is titled "Ideas", not as its summary: the summary's title finds it.
    assert_eq!(library.search_sources("idee", None, 10).unwrap().len(), 1);
}

#[test]
fn an_empty_library_at_schema_13_upgrades_with_an_empty_summary_index() {
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..13]).unwrap();
    migrate(&mut conn, MIGRATIONS).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), SCHEMA_VERSION);
    assert!(summary_entries(&conn).is_empty());
}

/// The schema before the migration that stores the paths with `/` (0015_portable_paths),
/// found by its text so that it holds if the migration is renumbered.
fn before_portable_paths() -> usize {
    MIGRATIONS
        .iter()
        .position(|script| script.contains("Paths inside the library with `/`"))
        .unwrap()
}

/// A library written by Windows before #379: its paths are stored with `\`. The
/// migration that makes them portable rewrites them with `/`, and leaves alone what is
/// already written with `/` and what is not a path inside the library.
#[test]
fn paths_written_by_windows_are_stored_with_slashes() {
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..before_portable_paths()]).unwrap();
    conn.execute_batch(
        "INSERT INTO source (id, kind, occurred_at, created_at, updated_at)
         VALUES ('m1', 'meeting', 1, 1, 1), ('m2', 'meeting', 1, 1, 1), ('m3', 'meeting', 1, 1, 1);
         INSERT INTO meeting (source_id, status) VALUES ('m1', 'ready'), ('m2', 'ready'), ('m3', 'ready');
         INSERT INTO track (id, meeting_id, role, audio_path, timing_path, device)
         VALUES ('t1', 'm1', 'me', 'audio\\m1\\me.wav', 'audio\\m1\\me.timing', NULL),
                ('t2', 'm1', 'others', 'audio\\m1\\others.wav', NULL, NULL),
                ('t3', 'm2', 'me', 'audio/m2/me.wav', 'audio/m2/me.timing', NULL),
                ('t4', 'm3', 'me', 'C:\\Users\\me.wav', '\\\\server\\me.timing', NULL);
         INSERT INTO setting (key, value)
         VALUES ('trash.pending_audio',
                 '[\"audio\\\\m9\\\\me.wav\",\"audio/m8/me.wav\",\"audio\\\\m9\",\"C:\\\\x\\\\me.wav\"]'),
                ('meeting.language', 'it\\en');",
    )
    .unwrap();
    // As Windows stored them: one `\` between the parts.
    let stored: String = conn
        .query_row("SELECT audio_path FROM track WHERE id = 't1'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(stored, "audio\\m1\\me.wav");

    migrate(&mut conn, MIGRATIONS).unwrap();
    let tracks: Vec<(String, String, Option<String>)> = conn
        .prepare("SELECT id, audio_path, timing_path FROM track ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let owned = |id: &str, audio: &str, timing: Option<&str>| {
        (id.to_owned(), audio.to_owned(), timing.map(str::to_owned))
    };
    assert_eq!(
        tracks,
        [
            owned("t1", "audio/m1/me.wav", Some("audio/m1/me.timing")),
            owned("t2", "audio/m1/others.wav", None),
            owned("t3", "audio/m2/me.wav", Some("audio/m2/me.timing")),
            // Not paths inside the library: left as they are, and refused by the app.
            owned("t4", "C:\\Users\\me.wav", Some("\\\\server\\me.timing")),
        ]
    );
    let setting = |key: &str| -> String {
        conn.query_row("SELECT value FROM setting WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .unwrap()
    };
    let pending: Vec<String> = serde_json::from_str(&setting("trash.pending_audio")).unwrap();
    assert_eq!(
        pending,
        [
            "audio/m9/me.wav",
            "audio/m8/me.wav",
            "audio/m9",
            "C:\\x\\me.wav"
        ]
    );
    // Other settings are not paths.
    assert_eq!(setting("meeting.language"), "it\\en");
}

/// A library already written with `/` (macOS, or Windows after #379) is not changed.
#[test]
fn paths_with_slashes_are_not_changed() {
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..before_portable_paths()]).unwrap();
    conn.execute_batch(
        "INSERT INTO source (id, kind, occurred_at, created_at, updated_at)
         VALUES ('m1', 'meeting', 1, 1, 1);
         INSERT INTO meeting (source_id, status) VALUES ('m1', 'ready');
         INSERT INTO track (id, meeting_id, role, audio_path, timing_path, device)
         VALUES ('t1', 'm1', 'me', 'audio/m1/me.wav', 'audio/m1/me.timing', NULL),
                ('t2', 'm1', 'others', 'audio/m1/others.wav', NULL, NULL);
         INSERT INTO setting (key, value)
         VALUES ('trash.pending_audio', '[\"audio/m2/me.wav\",\"audio/m2\"]'),
                ('audio.retention', '7_days');",
    )
    .unwrap();
    let dump = |conn: &Connection| -> Vec<(String, Option<String>)> {
        conn.prepare(
            "SELECT audio_path, timing_path FROM track
             UNION ALL SELECT key || '=' || value, NULL FROM setting
             ORDER BY 1",
        )
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    };
    let before = dump(&conn);
    migrate(&mut conn, MIGRATIONS).unwrap();
    assert_eq!(dump(&conn), before);
}

/// The schema before the migration that adds the reasoning of a model
/// (0016_model_reasoning), found by its text so that it holds if the migration is
/// renumbered.
fn before_model_reasoning() -> usize {
    MIGRATIONS
        .iter()
        .position(|script| script.contains("How much a model is asked to reason"))
        .unwrap()
}

/// A model configured before #415 keeps its limits and prices and asks for no reasoning:
/// nothing is sent, as before. The new column takes one short word, or nothing.
#[test]
fn models_from_before_keep_their_settings_and_ask_for_no_reasoning() {
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..before_model_reasoning()]).unwrap();
    conn.execute_batch(
        "INSERT INTO provider (id, name, base_url, key_ref, catalog_fetched_at, created_at, updated_at)
         VALUES ('p1', 'Local', 'http://localhost:1/v1', NULL, NULL, 1, 1);
         INSERT INTO provider_model (provider_id, model_id, listed, context_tokens,
             max_output_tokens, context_tokens_override, max_output_tokens_override,
             updated_at, input_price_micros, output_price_micros)
         VALUES ('p1', 'm', 1, 1000, 100, 2000, NULL, 1, 5, 7);",
    )
    .unwrap();

    migrate(&mut conn, MIGRATIONS).unwrap();
    let kept: (i64, Option<i64>, i64, i64, Option<String>) = conn
        .query_row(
            "SELECT context_tokens_override, max_output_tokens_override, input_price_micros,
                    output_price_micros, reasoning_effort
             FROM provider_model WHERE provider_id = 'p1' AND model_id = 'm'",
            [],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(kept, (2000, None, 5, 7, None));

    let set = |word: &str| conn.execute("UPDATE provider_model SET reasoning_effort = ?1", [word]);
    assert_eq!(set("low").unwrap(), 1);
    assert!(set("").is_err(), "an empty word is not a level");
    assert!(set(&"x".repeat(33)).is_err(), "nor is a long text");
    assert_eq!(set(&"x".repeat(32)).unwrap(), 1);
}

/// The schema before the migration that adds documents (0017_documents), found by its text
/// so that it holds if the migration is renumbered.
fn before_documents() -> usize {
    MIGRATIONS
        .iter()
        .position(|script| script.contains("Documents (#433)"))
        .unwrap()
}

/// Knowledge in every table the phase 1 data leaves empty, as a library at schema 16 has
/// it: a project with its page, people, an item with its evidence (in a note and in a
/// meeting), the curation that found it, its change, doubt and reply.
const KNOWLEDGE_DATA: &str = "
    INSERT INTO project (id, name, description, icon, color, created_at, updated_at)
    VALUES ('01900000-0000-7000-8000-0000000000e1', 'Atlas', 'Il nuovo magazzino', 'cube', 'pc1', 1, 1);
    INSERT INTO project_alias (project_id, alias) VALUES ('01900000-0000-7000-8000-0000000000e1', 'ATL');
    INSERT INTO person (id, name, is_me, created_at, updated_at)
    VALUES ('01900000-0000-7000-8000-0000000000e2', '', 1, 1, 1),
           ('01900000-0000-7000-8000-0000000000e3', 'Marta Neri', 0, 1, 1);
    INSERT INTO person_alias (person_id, alias) VALUES ('01900000-0000-7000-8000-0000000000e3', 'Marti');
    INSERT INTO assignment (id, source_id, project_id, confidence, created_at, updated_at)
    VALUES ('01900000-0000-7000-8000-0000000000e4', '01900000-0000-7000-8000-000000000002', '01900000-0000-7000-8000-0000000000e1', 0.8, 1, 1);
    INSERT INTO item (id, kind, text, project_id, state, owner_id, due_on, created_at, updated_at)
    VALUES ('01900000-0000-7000-8000-0000000000e5', 'action', 'Marta manda il preventivo', '01900000-0000-7000-8000-0000000000e1', 'open', '01900000-0000-7000-8000-0000000000e3', '2026-12-20', 1, 1);
    INSERT INTO curation (id, version_id, job_id, model, prompt_version, state, started_at, finished_at)
    VALUES ('01900000-0000-7000-8000-0000000000e6', '01900000-0000-7000-8000-000000000007', '01900000-0000-7000-8000-000000000013', 'qwen', 'curator-v4', 'done', 34, 35);
    INSERT INTO curation_reply (curation_id, key, reply, cut_at, created_at)
    VALUES ('01900000-0000-7000-8000-0000000000e6', 'extraction:0', '{}', NULL, 35);
    INSERT INTO doubt (id, kind, curation_id, question, evidence, state, answer, created_at, answered_at)
    VALUES ('01900000-0000-7000-8000-0000000000e7', 'new_project', '01900000-0000-7000-8000-0000000000e6', '{}', '[]', 'answered', '{}', 35, 36);
    INSERT INTO change (id, at, actor, operation, target_kind, target_id, before, after, curation_id, confidence, doubt_id, state, fingerprint, source_id, model)
    VALUES ('01900000-0000-7000-8000-0000000000e8', 35, 'curator', 'create', 'item', '01900000-0000-7000-8000-0000000000e5', NULL, '{}', '01900000-0000-7000-8000-0000000000e6', 0.9, '01900000-0000-7000-8000-0000000000e7', 'applied', 'f1', '01900000-0000-7000-8000-000000000002', 'qwen');
    INSERT INTO evidence (id, item_id, change_id, role, version_id, char_start, char_end, quote, created_at)
    VALUES ('01900000-0000-7000-8000-0000000000e9', '01900000-0000-7000-8000-0000000000e5', '01900000-0000-7000-8000-0000000000e8', 'opened', '01900000-0000-7000-8000-000000000007', 0, 8, 'Una nota', 35);
    INSERT INTO evidence (id, person_id, role, version_id, segment_id, recording_note_id, quote, created_at)
    VALUES ('01900000-0000-7000-8000-0000000000ea', '01900000-0000-7000-8000-0000000000e3', 'mentioned', '01900000-0000-7000-8000-000000000006', 1, '01900000-0000-7000-8000-000000000009', 'Approviamo', 35);
    INSERT INTO curator_note (id, target_kind, target_id, text, created_at, updated_at)
    VALUES ('01900000-0000-7000-8000-0000000000eb', 'project', '01900000-0000-7000-8000-0000000000e1', 'Atlas è il magazzino', 36, 36);
    INSERT INTO page (id, subject_kind, subject_id, stale_since, created_at)
    VALUES ('01900000-0000-7000-8000-0000000000ec', 'project', '01900000-0000-7000-8000-0000000000e1', NULL, 37);
    INSERT INTO page_version (id, page_id, number, body, language, model, prompt_version, created_at, sections)
    VALUES ('01900000-0000-7000-8000-0000000000ed', '01900000-0000-7000-8000-0000000000ec', 1, '## Panoramica', 'it', 'qwen', 'page-v1', 37, '{}');
    INSERT INTO page_citation (id, page_version_id, item_id, evidence_id)
    VALUES ('01900000-0000-7000-8000-0000000000ee', '01900000-0000-7000-8000-0000000000ed', NULL, '01900000-0000-7000-8000-0000000000e9');
    INSERT INTO maintenance_check (subject, basis, model, confidence, checked_at)
    VALUES ('same_person a b', 'h', 'qwen', 0.7, 38);
";

/// Every table and its number of rows; settings apart, since opening a library adds its
/// own (they are compared row by row in [`dump`]).
fn row_counts(conn: &Connection) -> Vec<(String, i64)> {
    tables(conn)
        .into_iter()
        .filter(|table| !table.starts_with("sqlite_") && table != "setting")
        .map(|table| {
            let count = conn
                .query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
                    row.get(0)
                })
                .unwrap();
            (table, count)
        })
        .collect()
}

/// The schema of everything but the two rebuilt tables and what is on them (`others`),
/// and the type and name of what is on them (`rebuilt`).
fn schema_around_sources(conn: &Connection) -> (Vec<(String, Option<String>)>, Vec<String>) {
    let read = |sql: &str| -> Vec<(String, Option<String>)> {
        let mut stmt = conn.prepare(sql).unwrap();
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let others = read(
        "SELECT name, sql FROM sqlite_schema
         WHERE tbl_name NOT IN ('source', 'source_version', 'document', 'document_page')
         ORDER BY name",
    );
    let rebuilt = read(
        "SELECT type || ' ' || name, NULL FROM sqlite_schema
         WHERE tbl_name IN ('source', 'source_version') ORDER BY name",
    )
    .into_iter()
    .map(|(name, _)| name)
    .collect();
    (others, rebuilt)
}

/// Migration 0017 rebuilds `source` and `source_version` (#433). On a library with every
/// table filled, nothing is lost or changed: the same rows, the rest of the schema as it
/// was, every index and trigger of the two tables written again and working (sealed
/// versions, search, purging), no broken foreign key, and the copy taken before it
/// restores the library as it was.
#[test]
fn a_library_at_schema_16_gains_documents_and_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let backups = tempfile::tempdir().unwrap();
    let before_version = before_documents();
    let (counts, dumped, schema) = {
        let mut conn =
            Connection::open(dir.path().join(super::super::super::DATABASE_FILE)).unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        migrate(&mut conn, &MIGRATIONS[..5]).unwrap();
        conn.execute_batch(PHASE_1_DATA).unwrap();
        migrate(&mut conn, &MIGRATIONS[..before_version]).unwrap();
        conn.execute_batch(KNOWLEDGE_DATA).unwrap();
        let counts = row_counts(&conn);
        let empty: Vec<&str> = counts
            .iter()
            .filter(|(table, count)| *count == 0 && !table.contains("search_"))
            .map(|(table, _)| table.as_str())
            .collect();
        assert!(empty.is_empty(), "tables left empty: {empty:?}");
        (counts, dump(&conn), schema_around_sources(&conn))
    };

    let mut library = super::super::super::Library::open_with(
        dir.path(),
        super::super::super::OpenOptions::new().backups(backups.path()),
    )
    .unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    let count = |conn: &Connection, table: &str| -> i64 {
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
    };
    // The same rows in every table the library had, two new tables, empty; the phase 1
    // tables value by value. The tables of later migrations are theirs to test.
    let after: Vec<(String, i64)> = row_counts(&library.conn)
        .into_iter()
        .filter(|(table, _)| counts.iter().any(|(known, _)| known == table))
        .collect();
    assert_eq!(after, counts);
    assert_eq!(count(&library.conn, "document"), 0);
    assert_eq!(count(&library.conn, "document_page"), 0);
    assert_eq!(dump_like(&library.conn, &dumped), dumped);
    // The rest of the schema as it was: nothing that was there is gone or changed. Later
    // migrations add their own triggers to the two tables, and 0019 rebuilds `job`: they
    // are theirs to test.
    let (others, rebuilt) = schema_around_sources(&library.conn);
    let others: Vec<_> = others
        .into_iter()
        .filter(|(name, _)| name != "job" && schema.0.iter().any(|(known, _)| known == name))
        .collect();
    let rebuilt: Vec<_> = rebuilt
        .into_iter()
        .filter(|name| schema.1.contains(name))
        .collect();
    let expected_others: Vec<_> = schema
        .0
        .iter()
        .filter(|(name, _)| name != "job")
        .cloned()
        .collect();
    assert_eq!((others, rebuilt), (expected_others, schema.1.clone()));
    let broken: i64 = library
        .conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(broken, 0);
    let integrity: String = library
        .conn
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");
    let legacy: bool = library
        .conn
        .pragma_query_value(None, "legacy_alter_table", |row| row.get(0))
        .unwrap();
    assert!(!legacy, "the migration turns the legacy rename off again");

    // Sealed versions still refuse a change; the open one still takes it.
    let edit = |id: &str| {
        library.conn.execute(
            "UPDATE source_version SET body = 'cambiata' WHERE id = ?1",
            [id],
        )
    };
    assert!(edit("01900000-0000-7000-8000-000000000007").is_err());
    // The search index answers as before, and follows a change of the open version.
    let note_hits = |conn: &Connection, word: &str| -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM text_search WHERE text_search MATCH ?1 AND kind = 'note'",
            [word],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(note_hits(&library.conn, "budget"), 1);
    assert_eq!(note_hits(&library.conn, "aperta"), 1);
    assert_eq!(edit("01900000-0000-7000-8000-000000000008").unwrap(), 1);
    assert_eq!(note_hits(&library.conn, "aperta"), 0);
    assert_eq!(note_hits(&library.conn, "cambiata"), 1);
    // The new kind and origin are accepted, a document's text is searched, and its
    // version holds text, never an engine.
    library
        .conn
        .execute_batch(
            "INSERT INTO source (id, kind, title, occurred_at, created_at, updated_at)
             VALUES ('d1', 'document', 'Offerta', 1, 1, 1);
             INSERT INTO source_version (id, source_id, number, origin, body, created_at, edited_at, sealed_at)
             VALUES ('d1v1', 'd1', 1, 'file', 'Il preventivo del magazzino', 1, 1, 1);
             INSERT INTO document (source_id, format, file_name, file_bytes, sha256, original_path, imported_at)
             VALUES ('d1', 'docx', 'Offerta.docx', 1234, printf('%064d', 0), 'documents/d1/Offerta.docx', 1);
             INSERT INTO document_page (version_id, page, char_start) VALUES ('d1v1', 1, 0);",
        )
        .unwrap();
    assert_eq!(note_hits(&library.conn, "preventivo"), 1);
    assert!(
        library
            .conn
            .execute(
                "INSERT INTO source_version (id, source_id, number, origin, engine, body, created_at, edited_at)
                 VALUES ('d1v2', 'd1', 2, 'file', 'x', NULL, 1, 1)",
                [],
            )
            .is_err()
    );
    assert!(
        library
            .conn
            .execute(
                "UPDATE document SET original_path = 'documents\\d1\\Offerta.docx'",
                [],
            )
            .is_err(),
        "paths are stored with /"
    );
    // Purging a source still removes its jobs, versions and what hangs on them.
    library
        .conn
        .execute(
            "DELETE FROM source WHERE id IN ('01900000-0000-7000-8000-000000000001', 'd1')",
            [],
        )
        .unwrap();
    for table in ["job", "source_version", "meeting"] {
        let left: i64 = library
            .conn
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM {table}
                     WHERE {} = '01900000-0000-7000-8000-000000000001'",
                    if table == "job" {
                        "target_id"
                    } else {
                        "source_id"
                    }
                ),
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(left, 0, "{table}");
    }
    assert_eq!(count(&library.conn, "document"), 0);
    assert_eq!(count(&library.conn, "document_page"), 0);

    // The copy taken before the migration is the library at schema 16, and restores it.
    let folder = super::super::super::backup::library_backups_dir(
        backups.path(),
        library.library_id().unwrap(),
    );
    let taken = super::super::super::backup::list_backups(&folder).unwrap();
    assert_eq!(taken.len(), 1);
    assert_eq!(
        taken[0].reason,
        super::super::super::BackupReason::BeforeMigration
    );
    assert_eq!(taken[0].schema_version as usize, before_version);
    let name = taken[0]
        .path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    library.restore_backup(backups.path(), &name).unwrap();
    assert_eq!(library.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(dump_like(&library.conn, &dumped), dumped);
    let restored: Vec<(String, i64)> = row_counts(&library.conn)
        .into_iter()
        .filter(|(table, _)| counts.iter().any(|(known, _)| known == table))
        .collect();
    assert_eq!(restored, counts);
}

#[test]
fn a_library_of_schema_17_gets_empty_conversations_tied_to_its_sources() {
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..17]).unwrap();
    conn.execute_batch(
        "INSERT INTO source (id, kind, occurred_at, created_at, updated_at)
         VALUES ('s1', 'meeting', 1, 1, 1), ('s2', 'note', 1, 1, 1);",
    )
    .unwrap();

    migrate(&mut conn, MIGRATIONS).unwrap();
    let count = |table: &str| -> i64 {
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
    };
    assert_eq!(count("conversation"), 0);
    assert_eq!(count("source"), 2);

    conn.execute_batch(
        "INSERT INTO conversation (id, title, created_at, updated_at) VALUES ('c1', 'When?', 1, 1);
         INSERT INTO conversation_turn (id, conversation_id, position, question, answered, created_at)
         VALUES ('t1', 'c1', 1, 'When?', 1, 1);
         INSERT INTO conversation_sentence (turn_id, position, text)
         VALUES ('t1', 1, 'In May.'), ('t1', 2, 'Confirmed.');
         INSERT INTO conversation_citation (turn_id, sentence_position, position, source_id, at_ms)
         VALUES ('t1', 1, 1, 's1', 60000), ('t1', 2, 1, 's1', 60000), ('t1', 2, 2, 's2', NULL);",
    )
    .unwrap();
    // A citation must point to a source that exists.
    assert!(
        conn.execute(
            "INSERT INTO conversation_citation (turn_id, sentence_position, position, source_id)
             VALUES ('t1', 1, 2, 'nowhere')",
            [],
        )
        .is_err()
    );
    // A source deleted for good takes its citations, and the sentence it alone supported.
    conn.execute("DELETE FROM source WHERE id = 's1'", [])
        .unwrap();
    assert_eq!(count("conversation_citation"), 1);
    assert_eq!(count("conversation_sentence"), 1);
    assert_eq!(count("conversation_turn"), 1);
    // Deleting the conversation takes everything of it.
    conn.execute("DELETE FROM conversation WHERE id = 'c1'", [])
        .unwrap();
    for table in [
        "conversation_turn",
        "conversation_sentence",
        "conversation_citation",
    ] {
        assert_eq!(count(table), 0, "{table}");
    }
}

#[test]
fn a_library_of_schema_18_gets_empty_pieces_tied_to_its_sources_items_and_providers() {
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..18]).unwrap();
    conn.execute_batch(
        "INSERT INTO source (id, kind, occurred_at, created_at, updated_at)
         VALUES ('s1', 'meeting', 1, 1, 1), ('s2', 'note', 1, 1, 1);
         INSERT INTO item (id, kind, text, state, created_at, updated_at)
         VALUES ('i1', 'decision', 'The launch moves to May', 'active', 1, 1);
         INSERT INTO provider (id, name, base_url, created_at, updated_at)
         VALUES ('p1', 'Local', 'http://127.0.0.1:9/v1', 1, 1);",
    )
    .unwrap();

    migrate(&mut conn, MIGRATIONS).unwrap();
    let count = |table: &str| -> i64 {
        conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
    };
    assert_eq!(count("embedding_piece"), 0);
    assert_eq!(count("embedding"), 0);
    assert_eq!(count("source"), 2);
    assert_eq!(count("item"), 1);

    conn.execute_batch(
        "INSERT INTO embedding_piece (id, source_id, kind, segment_from, segment_to, at_ms, text_hash)
         VALUES (1, 's1', 'transcript', 0, 4, 60000, 'a');
         INSERT INTO embedding_piece (id, source_id, kind, char_start, char_end, text_hash)
         VALUES (2, 's2', 'note', 0, 600, 'b');
         INSERT INTO embedding_piece (id, item_id, kind, text_hash) VALUES (3, 'i1', 'item', 'c');
         INSERT INTO embedding (piece_id, provider_id, model_id, dimensions, created_at)
         VALUES (1, 'p1', 'embed', 4, 1), (2, 'p1', 'embed', 4, 1), (3, 'p1', 'embed', 4, 1);",
    )
    .unwrap();
    // A piece belongs to a source or an item, never both nor neither, and only an item's
    // piece is of kind `item`; its place makes sense; its hash is never empty.
    for wrong in [
        "INSERT INTO embedding_piece (source_id, item_id, kind, text_hash) VALUES ('s1', 'i1', 'item', 'x')",
        "INSERT INTO embedding_piece (kind, text_hash) VALUES ('note', 'x')",
        "INSERT INTO embedding_piece (source_id, kind, text_hash) VALUES ('s1', 'item', 'x')",
        "INSERT INTO embedding_piece (item_id, kind, text_hash) VALUES ('i1', 'note', 'x')",
        "INSERT INTO embedding_piece (source_id, kind, text_hash) VALUES ('nowhere', 'note', 'x')",
        "INSERT INTO embedding_piece (source_id, kind, char_start, char_end, text_hash) VALUES ('s2', 'note', 9, 3, 'x')",
        "INSERT INTO embedding_piece (source_id, kind, text_hash) VALUES ('s2', 'note', '')",
        "INSERT INTO embedding (piece_id, provider_id, model_id, dimensions, created_at) VALUES (1, 'p1', 'embed', 4, 2)",
        "INSERT INTO embedding (piece_id, provider_id, model_id, dimensions, created_at) VALUES (1, 'p1', 'big', 9000, 2)",
        "INSERT INTO embedding (piece_id, provider_id, model_id, dimensions, created_at) VALUES (1, 'nowhere', 'embed', 4, 2)",
    ] {
        assert!(conn.execute(wrong, []).is_err(), "{wrong}");
    }
    // A source deleted for good takes its pieces and their vectors; so does an item.
    conn.execute("DELETE FROM source WHERE id = 's1'", [])
        .unwrap();
    conn.execute("DELETE FROM item WHERE id = 'i1'", [])
        .unwrap();
    assert_eq!(count("embedding_piece"), 1);
    assert_eq!(count("embedding"), 1);
    // A provider removed takes the vectors of its models, not the pieces.
    conn.execute("DELETE FROM provider WHERE id = 'p1'", [])
        .unwrap();
    assert_eq!(count("embedding"), 0);
    assert_eq!(count("embedding_piece"), 1);
}

/// A job as the upgrade to schema 19 reads it: id, kind, target, state, attempts and
/// error code.
type JobRow = (String, String, Option<String>, String, i64, Option<String>);

#[test]
fn a_library_of_schema_18_keeps_its_jobs_and_questions_and_marks_its_text_to_index() {
    let mut conn = memory();
    migrate(&mut conn, &MIGRATIONS[..18]).unwrap();
    conn.execute_batch(
        "INSERT INTO source (id, kind, occurred_at, created_at, updated_at)
         VALUES ('s1', 'meeting', 1, 1, 1), ('s2', 'note', 1, 1, 1);
         INSERT INTO meeting (source_id, status) VALUES ('s1', 'ready');
         INSERT INTO item (id, kind, text, state, created_at, updated_at)
         VALUES ('i1', 'decision', 'The launch moves to May', 'active', 1, 1);
         INSERT INTO page (id, subject_kind, subject_id, created_at) VALUES ('pg1', 'project', 'x', 1);
         INSERT INTO job (id, kind, target_id, state, attempts, max_attempts, run_after,
                          error_code, error_detail, created_at, updated_at, finished_at)
         VALUES ('j1', 'curate', 's1', 'failed', 2, 5, 3, 'timeout', 'HTTP 504', 1, 2, 4),
                ('j2', 'maintain', NULL, 'queued', 0, 5, 3, NULL, NULL, 1, 1, NULL),
                ('j3', 'write_page', 'pg1', 'queued', 0, 5, 3, NULL, NULL, 1, 1, NULL);
         INSERT INTO conversation (id, title, created_at, updated_at) VALUES ('c1', 'Launch?', 1, 1);
         INSERT INTO conversation_turn (id, conversation_id, position, question, answered, created_at)
         VALUES ('t1', 'c1', 1, 'When is the launch?', 0, 1);",
    )
    .unwrap();
    let jobs = |conn: &Connection| -> Vec<JobRow> {
        let mut stmt = conn
            .prepare("SELECT id, kind, target_id, state, attempts, error_code FROM job ORDER BY id")
            .unwrap();
        stmt.query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    };
    let before = jobs(&conn);

    migrate(&mut conn, MIGRATIONS).unwrap();
    assert_eq!(jobs(&conn), before);
    // A question asked before searched its words only.
    let by_meaning: i64 = conn
        .query_row(
            "SELECT searched_by_meaning FROM conversation_turn WHERE id = 't1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(by_meaning, 0);
    let stale = |conn: &Connection| -> Vec<String> {
        let mut stmt = conn
            .prepare("SELECT coalesce(source_id, item_id) FROM embedding_stale ORDER BY 1")
            .unwrap();
        stmt.query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    // Everything already in the library is to be indexed.
    assert_eq!(stale(&conn), ["i1", "s1", "s2"]);

    // The embed pass has no target, and there is one at a time.
    let insert = |id: &str, kind: &str, target: Option<&str>| {
        conn.execute(
            "INSERT INTO job (id, kind, target_id, state, max_attempts, run_after, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'queued', 5, 0, 0, 0)",
            rusqlite::params![id, kind, target],
        )
    };
    assert!(insert("e1", "embed", None).is_ok());
    assert!(
        insert("e2", "embed", None).is_err(),
        "one embed pass at a time"
    );
    assert!(insert("e3", "embed", Some("s1")).is_err());
    assert!(insert("e4", "curate", None).is_err());

    // The triggers of sources and pages still remove their jobs.
    conn.execute("DELETE FROM page WHERE id = 'pg1'", [])
        .unwrap();
    assert!(jobs(&conn).iter().all(|job| job.0 != "j3"));

    // A text written marks its source or item; one written again with the same words
    // does not need to, and a source deleted for good leaves no row.
    conn.execute("DELETE FROM embedding_stale", []).unwrap();
    conn.execute_batch(
        "INSERT INTO source_version (id, source_id, number, origin, body, created_at, edited_at)
         VALUES ('v2', 's2', 1, 'editor', 'Draft', 1, 1);",
    )
    .unwrap();
    assert_eq!(stale(&conn), ["s2"]);
    conn.execute("DELETE FROM embedding_stale", []).unwrap();
    conn.execute(
        "UPDATE source_version SET body = 'Draft' WHERE id = 'v2'",
        [],
    )
    .unwrap();
    conn.execute("UPDATE item SET state = 'replaced' WHERE id = 'i1'", [])
        .unwrap();
    assert!(stale(&conn).is_empty());
    conn.execute_batch(
        "UPDATE source_version SET body = 'Final' WHERE id = 'v2';
         UPDATE item SET text = 'The launch moves to June' WHERE id = 'i1';
         INSERT INTO recording_note (id, meeting_id, at_ms, text, created_at, updated_at)
         VALUES ('n1', 's1', 0, 'Ask about May', 1, 1);",
    )
    .unwrap();
    assert_eq!(stale(&conn), ["i1", "s1", "s2"]);
    conn.execute("DELETE FROM source WHERE id = 's1'", [])
        .unwrap();
    assert_eq!(stale(&conn), ["i1", "s2"]);
    let broken: i64 = conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(broken, 0);
}
