-- Documents (#433): a Word file or a PDF loaded into the library becomes a source of its
-- own kind, `document`, whose one version holds the text read from the file (origin
-- `file`, sealed at once). See docs/architecture/data-model.md (Source, Document).
--
-- `source.kind` and `source_version.origin` are CHECK constraints, which SQLite cannot
-- alter: both tables are rebuilt with SQLite's procedure (create the new table, copy,
-- drop the old one, rename). The migration runner has foreign keys off, so dropping a
-- table runs no ON DELETE action, and checks them once the script is done.
--
-- Triggers of other tables name `source` and `source_version` in their bodies (the
-- segments' check, the summaries' search). With the modern ALTER TABLE, the rename checks
-- every trigger of the schema and fails on those, since the old table is gone by then:
-- the legacy behaviour renames the table alone, which is all this needs. References
-- from other tables (foreign keys, trigger bodies) name the tables, so they point at the
-- rebuilt ones as they did before.
PRAGMA legacy_alter_table = ON;

CREATE TABLE source_new (
    id           TEXT PRIMARY KEY NOT NULL,
    kind         TEXT NOT NULL CHECK (kind IN ('meeting', 'note', 'document')),
    title        TEXT NOT NULL DEFAULT '',
    title_origin TEXT NOT NULL DEFAULT 'auto' CHECK (title_origin IN ('auto', 'user')),
    language     TEXT,
    occurred_at  INTEGER NOT NULL,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    deleted_at   INTEGER
) STRICT;

INSERT INTO source_new (id, kind, title, title_origin, language, occurred_at, created_at,
                        updated_at, deleted_at)
SELECT id, kind, title, title_origin, language, occurred_at, created_at, updated_at, deleted_at
FROM source;

DROP TABLE source;
ALTER TABLE source_new RENAME TO source;

-- What `source` had, written again: its indexes (0001) and its trigger (0006).
CREATE INDEX source_by_date ON source (occurred_at DESC) WHERE deleted_at IS NULL;
CREATE INDEX source_trash ON source (deleted_at) WHERE deleted_at IS NOT NULL;

CREATE TRIGGER job_source_delete AFTER DELETE ON source
BEGIN
    DELETE FROM job WHERE target_id = OLD.id AND kind IN ('transcribe', 'summarize', 'delete_audio', 'curate');
END;

-- A document's version holds the text read from its file, as a note's holds the note.
CREATE TABLE source_version_new (
    id         TEXT PRIMARY KEY NOT NULL,
    source_id  TEXT NOT NULL REFERENCES source (id) ON DELETE CASCADE,
    number     INTEGER NOT NULL CHECK (number >= 1),
    origin     TEXT NOT NULL CHECK (origin IN ('transcription', 'editor', 'file')),
    engine     TEXT,
    body       TEXT,
    created_at INTEGER NOT NULL,
    edited_at  INTEGER NOT NULL,
    sealed_at  INTEGER,
    UNIQUE (source_id, number),
    CHECK (origin IN ('editor', 'file') OR (body IS NULL AND engine IS NOT NULL)),
    CHECK (origin <> 'file' OR (body IS NOT NULL AND engine IS NULL))
) STRICT;

INSERT INTO source_version_new (id, source_id, number, origin, engine, body, created_at,
                                edited_at, sealed_at)
SELECT id, source_id, number, origin, engine, body, created_at, edited_at, sealed_at
FROM source_version;

DROP TABLE source_version;
ALTER TABLE source_version_new RENAME TO source_version;

-- What `source_version` had, written again (0001): the sealed versions that never change,
-- and the search index of their text. The index itself (`text_search`) was not touched:
-- dropping a table runs none of its triggers.
CREATE TRIGGER source_version_sealed_update
BEFORE UPDATE ON source_version
WHEN OLD.sealed_at IS NOT NULL
BEGIN
    SELECT RAISE(ABORT, 'sealed version');
END;

CREATE TRIGGER text_search_note_insert AFTER INSERT ON source_version
WHEN NEW.body IS NOT NULL
BEGIN
    INSERT INTO text_search (text, source_id, kind, ref)
    VALUES (NEW.body, NEW.source_id, 'note', NEW.id);
END;

CREATE TRIGGER text_search_note_update AFTER UPDATE OF body ON source_version
BEGIN
    DELETE FROM text_search WHERE kind = 'note' AND ref = OLD.id;
    INSERT INTO text_search (text, source_id, kind, ref)
    SELECT NEW.body, NEW.source_id, 'note', NEW.id WHERE NEW.body IS NOT NULL;
END;

CREATE TRIGGER text_search_note_delete AFTER DELETE ON source_version
BEGIN
    DELETE FROM text_search WHERE kind = 'note' AND ref = OLD.id;
END;

PRAGMA legacy_alter_table = OFF;

-- The file a document was read from. `sha256` is the hash of the file's bytes: the same
-- file loaded twice is found by it, whatever its name. `original_path` is where Trama
-- keeps its copy of the file, relative to the library and with `/`
-- (`documents/<source id>/<file name>`); empty when no copy is kept.
CREATE TABLE document (
    source_id     TEXT PRIMARY KEY NOT NULL REFERENCES source (id) ON DELETE CASCADE,
    format        TEXT NOT NULL CHECK (format IN ('docx', 'pdf')),
    file_name     TEXT NOT NULL CHECK (file_name <> ''),
    file_bytes    INTEGER NOT NULL CHECK (file_bytes >= 0),
    sha256        TEXT NOT NULL CHECK (length(sha256) = 64),
    page_count    INTEGER CHECK (page_count >= 1),
    original_path TEXT CHECK (original_path IS NULL OR (original_path <> ''
                                                        AND instr(original_path, '\') = 0)),
    imported_at   INTEGER NOT NULL
) STRICT;

CREATE INDEX document_by_hash ON document (sha256);

-- Where each page of a document's text starts, in characters of the version's body (as
-- evidence counts them), so a citation can say the page. PDF only; a Word document has
-- no pages of its own.
CREATE TABLE document_page (
    version_id TEXT NOT NULL REFERENCES source_version (id) ON DELETE CASCADE,
    page       INTEGER NOT NULL CHECK (page >= 1),
    char_start INTEGER NOT NULL CHECK (char_start >= 0),
    PRIMARY KEY (version_id, page)
) STRICT;
