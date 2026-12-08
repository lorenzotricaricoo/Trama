-- Vectors (#432, decisions N2, N4 and N10): the pieces of the library an embedding model
-- reads, and the vector each model made of each piece. A piece points to where its text
-- is; the text itself is not copied, it is read from the source when it is needed.
--
-- The numbers of a vector live in a table of sqlite-vec, one per length of vector
-- (`vec_embedding_<dimensions>`, see `storage/vectors.rs`), made when a model of that
-- length stores its first vector. `embedding.id` is the vector's row there, and a trigger
-- made with that table deletes the vector with its `embedding` row. So a piece deleted, a
-- source deleted for good, an item cleared or a provider removed takes its vectors with it,
-- in the same transaction, and `secure_delete` erases them.

CREATE TABLE embedding_piece (
    -- Never reused: a vector made from a piece that was replaced meanwhile must not land
    -- on another piece that took its number.
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    -- What it belongs to: a source, or an item of the curator (exactly one).
    source_id    TEXT REFERENCES source(id) ON DELETE CASCADE,
    item_id      TEXT REFERENCES item(id) ON DELETE CASCADE,
    kind         TEXT NOT NULL CHECK (kind IN (
                     'transcript', 'note', 'document', 'summary', 'recording_note', 'item')),
    -- A stretch of a transcript: the `seq` of its first and last segments.
    segment_from INTEGER CHECK (segment_from >= 0),
    segment_to   INTEGER CHECK (segment_to >= segment_from),
    -- A stretch of a note or a document: characters of its current version, end excluded.
    char_start   INTEGER CHECK (char_start >= 0),
    char_end     INTEGER CHECK (char_end > char_start),
    -- The minute it was said at, in a meeting.
    at_ms        INTEGER CHECK (at_ms >= 0),
    -- A hash of the text embedded: a piece whose text changed is embedded again.
    text_hash    TEXT NOT NULL CHECK (text_hash <> ''),
    CHECK ((source_id IS NULL) <> (item_id IS NULL)),
    CHECK ((kind = 'item') = (item_id IS NOT NULL))
) STRICT;

CREATE INDEX embedding_piece_by_source ON embedding_piece (source_id) WHERE source_id IS NOT NULL;
CREATE INDEX embedding_piece_by_item ON embedding_piece (item_id) WHERE item_id IS NOT NULL;

CREATE TABLE embedding (
    id          INTEGER PRIMARY KEY,
    piece_id    INTEGER NOT NULL REFERENCES embedding_piece(id) ON DELETE CASCADE,
    -- The model that made it: vectors of two models are never compared.
    provider_id TEXT NOT NULL REFERENCES provider(id) ON DELETE CASCADE,
    model_id    TEXT NOT NULL,
    dimensions  INTEGER NOT NULL CHECK (dimensions BETWEEN 1 AND 8192),
    created_at  INTEGER NOT NULL,
    UNIQUE (piece_id, provider_id, model_id)
) STRICT;

-- Also the index of the provider's foreign key.
CREATE INDEX embedding_by_model ON embedding (provider_id, model_id);

-- What changed since the last indexing: a source or an item whose text was written. The
-- `embed` pass cuts its text into pieces again and forgets the row; a piece whose text is
-- the same keeps its vectors. Triggers fill it, so no writer has to remember it. With no
-- Embeddings model chosen nothing reads it, and it holds at most one row per source and
-- item.
CREATE TABLE embedding_stale (
    source_id TEXT UNIQUE REFERENCES source(id) ON DELETE CASCADE,
    item_id   TEXT UNIQUE REFERENCES item(id) ON DELETE CASCADE,
    CHECK ((source_id IS NULL) <> (item_id IS NULL))
) STRICT;

-- A note or a document written, a transcription sealed (its segments are written before).
CREATE TRIGGER embedding_stale_version_insert AFTER INSERT ON source_version
BEGIN
    INSERT OR IGNORE INTO embedding_stale (source_id) VALUES (NEW.source_id);
END;

CREATE TRIGGER embedding_stale_version_update AFTER UPDATE OF body, sealed_at ON source_version
WHEN OLD.body IS NOT NEW.body OR OLD.sealed_at IS NOT NEW.sealed_at
BEGIN
    INSERT OR IGNORE INTO embedding_stale (source_id) VALUES (NEW.source_id);
END;

CREATE TRIGGER embedding_stale_summary AFTER INSERT ON summary
BEGIN
    INSERT OR IGNORE INTO embedding_stale (source_id)
    SELECT source_id FROM source_version WHERE id = NEW.version_id;
END;

CREATE TRIGGER embedding_stale_recording_note_insert AFTER INSERT ON recording_note
BEGIN
    INSERT OR IGNORE INTO embedding_stale (source_id) VALUES (NEW.meeting_id);
END;

CREATE TRIGGER embedding_stale_recording_note_update AFTER UPDATE OF text ON recording_note
WHEN OLD.text IS NOT NEW.text
BEGIN
    INSERT OR IGNORE INTO embedding_stale (source_id) VALUES (NEW.meeting_id);
END;

-- Not when the note goes with its meeting, deleted for good.
CREATE TRIGGER embedding_stale_recording_note_delete AFTER DELETE ON recording_note
BEGIN
    INSERT OR IGNORE INTO embedding_stale (source_id)
    SELECT OLD.meeting_id WHERE EXISTS (SELECT 1 FROM meeting WHERE source_id = OLD.meeting_id);
END;

CREATE TRIGGER embedding_stale_item_insert AFTER INSERT ON item
BEGIN
    INSERT OR IGNORE INTO embedding_stale (item_id) VALUES (NEW.id);
END;

CREATE TRIGGER embedding_stale_item_update AFTER UPDATE OF text, kind ON item
WHEN OLD.text IS NOT NEW.text OR OLD.kind IS NOT NEW.kind
BEGIN
    INSERT OR IGNORE INTO embedding_stale (item_id) VALUES (NEW.id);
END;

-- What a library of schema version 18 already holds is all to be indexed.
INSERT INTO embedding_stale (source_id) SELECT id FROM source;
INSERT INTO embedding_stale (item_id) SELECT id FROM item;

-- Whether the search for a question went by meaning too, with the vectors, or by its
-- words only, as every question asked before this schema did: Ask says which.
ALTER TABLE conversation_turn ADD COLUMN searched_by_meaning INTEGER NOT NULL DEFAULT 0
    CHECK (searched_by_meaning IN (0, 1));

-- Jobs: the `embed` pass keeps the vectors up to date; like `maintain`, it has no target.
-- `kind` is a CHECK constraint, which SQLite cannot alter: the table is rebuilt as 0006
-- did it, with the legacy rename of 0017, since the triggers of `source` and `page` name
-- `job` in their bodies. `curation.job_id` names the table, so it points at the new one.
PRAGMA legacy_alter_table = ON;

CREATE TABLE job_new (
    id           TEXT PRIMARY KEY NOT NULL,
    kind         TEXT NOT NULL CHECK (kind IN ('transcribe', 'summarize', 'delete_audio',
                                               'curate', 'write_page', 'maintain', 'embed')),
    target_id    TEXT,
    state        TEXT NOT NULL CHECK (state IN ('queued', 'running', 'done', 'failed', 'cancelled')),
    attempts     INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    max_attempts INTEGER NOT NULL CHECK (max_attempts >= 1),
    run_after    INTEGER NOT NULL,
    error_code   TEXT,
    error_detail TEXT,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    finished_at  INTEGER,
    CHECK ((kind IN ('maintain', 'embed')) = (target_id IS NULL))
) STRICT;

INSERT INTO job_new (id, kind, target_id, state, attempts, max_attempts, run_after,
                     error_code, error_detail, created_at, updated_at, finished_at)
SELECT id, kind, target_id, state, attempts, max_attempts, run_after,
       error_code, error_detail, created_at, updated_at, finished_at
FROM job;

DROP TABLE job;
ALTER TABLE job_new RENAME TO job;

PRAGMA legacy_alter_table = OFF;

-- What `job` had, written again (0006).
CREATE UNIQUE INDEX job_active ON job (kind, ifnull(target_id, ''))
    WHERE state IN ('queued', 'running');
CREATE INDEX job_due ON job (run_after) WHERE state = 'queued';
CREATE INDEX job_by_target ON job (target_id);
