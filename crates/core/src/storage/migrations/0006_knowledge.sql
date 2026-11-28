-- Phase 2: the knowledge the curator builds on the sources (projects, people, items and
-- their evidence), the history of every change, the curator's doubts and notes, the pages,
-- and the job kinds of the curator. See docs/architecture/data-model.md (Phase 2:
-- knowledge) and docs/adr/0009-curator-pipeline.md.
--
-- Rows hold the current state; `change` holds the history. Nothing a change points to is
-- deleted: removing, merging and unassigning set `removed_at` or `merged_into_id`, so an
-- undo can bring the row back. Purging a source from the trash removes what quotes it
-- (evidence, assignments, curations, doubts); items, people, projects and changes stay.

-- Jobs: the curator adds `curate` (on a source), `write_page` (on a page) and `maintain`
-- (no target). The target is no longer always a source, so the table is rebuilt without
-- the foreign key; triggers below remove the jobs of a deleted source or page instead.
CREATE TABLE job_new (
    id           TEXT PRIMARY KEY NOT NULL,
    kind         TEXT NOT NULL CHECK (kind IN ('transcribe', 'summarize', 'delete_audio',
                                               'curate', 'write_page', 'maintain')),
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
    CHECK ((kind = 'maintain') = (target_id IS NULL))
) STRICT;

INSERT INTO job_new (id, kind, target_id, state, attempts, max_attempts, run_after,
                     error_code, error_detail, created_at, updated_at, finished_at)
SELECT id, kind, target_id, state, attempts, max_attempts, run_after,
       error_code, error_detail, created_at, updated_at, finished_at
FROM job;

DROP TABLE job;
ALTER TABLE job_new RENAME TO job;

-- At most one queued or running job of each kind per target (and one `maintain` pass).
CREATE UNIQUE INDEX job_active ON job (kind, ifnull(target_id, ''))
    WHERE state IN ('queued', 'running');
CREATE INDEX job_due ON job (run_after) WHERE state = 'queued';
CREATE INDEX job_by_target ON job (target_id);

CREATE TRIGGER job_source_delete AFTER DELETE ON source
BEGIN
    DELETE FROM job WHERE target_id = OLD.id AND kind IN ('transcribe', 'summarize', 'delete_audio', 'curate');
END;

-- Projects. A project exists only once the user confirms it (a `new_project` doubt).
CREATE TABLE project (
    id             TEXT PRIMARY KEY NOT NULL,
    name           TEXT NOT NULL CHECK (name <> ''),
    description    TEXT NOT NULL DEFAULT '',
    -- A Phosphor icon name.
    icon           TEXT,
    -- One of the six project colours (docs/design/tokens.css).
    color          TEXT CHECK (color IN ('pc1', 'pc2', 'pc3', 'pc4', 'pc5', 'pc6')),
    merged_into_id TEXT REFERENCES project (id),
    archived_at    INTEGER,
    removed_at     INTEGER,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL,
    CHECK (merged_into_id IS NULL OR merged_into_id <> id)
) STRICT;

CREATE TABLE project_alias (
    project_id TEXT NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    alias      TEXT NOT NULL COLLATE NOCASE CHECK (alias <> ''),
    PRIMARY KEY (project_id, alias)
) STRICT;

CREATE INDEX project_alias_by_alias ON project_alias (alias);

-- People. `is_me` marks the user, whose voice is the microphone track: there is one.
CREATE TABLE person (
    id             TEXT PRIMARY KEY NOT NULL,
    name           TEXT NOT NULL,
    role           TEXT NOT NULL DEFAULT '',
    is_me          INTEGER NOT NULL DEFAULT 0 CHECK (is_me IN (0, 1)),
    merged_into_id TEXT REFERENCES person (id),
    removed_at     INTEGER,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL,
    -- Only the user may have no name yet: the interface shows "you" until they give one.
    CHECK (name <> '' OR is_me = 1),
    CHECK (merged_into_id IS NULL OR merged_into_id <> id),
    CHECK (is_me = 0 OR (merged_into_id IS NULL AND removed_at IS NULL))
) STRICT;

CREATE UNIQUE INDEX person_me ON person (is_me) WHERE is_me = 1;

CREATE TABLE person_alias (
    person_id TEXT NOT NULL REFERENCES person (id) ON DELETE CASCADE,
    alias     TEXT NOT NULL COLLATE NOCASE CHECK (alias <> ''),
    PRIMARY KEY (person_id, alias)
) STRICT;

CREATE INDEX person_alias_by_alias ON person_alias (alias);

-- A source belongs to zero, one or more projects.
CREATE TABLE assignment (
    id         TEXT PRIMARY KEY NOT NULL,
    source_id  TEXT NOT NULL REFERENCES source (id) ON DELETE CASCADE,
    project_id TEXT NOT NULL REFERENCES project (id),
    -- The curator's confidence; NULL when the user made the assignment.
    confidence REAL CHECK (confidence BETWEEN 0 AND 1),
    removed_at INTEGER,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (source_id, project_id)
) STRICT;

CREATE INDEX assignment_by_project ON assignment (project_id) WHERE removed_at IS NULL;

-- Decisions, actions, requirements and open questions.
CREATE TABLE item (
    id             TEXT PRIMARY KEY NOT NULL,
    kind           TEXT NOT NULL CHECK (kind IN ('decision', 'action', 'requirement', 'open_question')),
    text           TEXT NOT NULL CHECK (text <> ''),
    project_id     TEXT REFERENCES project (id),
    state          TEXT NOT NULL,
    owner_id       TEXT REFERENCES person (id),
    -- Calendar dates, YYYY-MM-DD.
    due_on         TEXT CHECK (due_on IS NULL OR date(due_on) IS due_on),
    decided_on     TEXT CHECK (decided_on IS NULL OR date(decided_on) IS decided_on),
    replaced_by_id TEXT REFERENCES item (id),
    closed_by      TEXT CHECK (closed_by IN ('curator', 'user')),
    merged_into_id TEXT REFERENCES item (id),
    removed_at     INTEGER,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL,
    CHECK (
        (kind = 'action' AND state IN ('open', 'done', 'dropped'))
        OR (kind = 'decision' AND state IN ('active', 'replaced'))
        OR (kind = 'requirement' AND state IN ('active', 'dropped'))
        OR (kind = 'open_question' AND state IN ('open', 'answered'))
    ),
    CHECK (kind = 'action' OR (owner_id IS NULL AND due_on IS NULL AND closed_by IS NULL)),
    CHECK (kind = 'decision' OR (decided_on IS NULL AND replaced_by_id IS NULL)),
    CHECK (closed_by IS NULL OR state IN ('done', 'dropped')),
    CHECK (replaced_by_id IS NULL OR replaced_by_id <> id),
    CHECK (merged_into_id IS NULL OR merged_into_id <> id)
) STRICT;

CREATE INDEX item_by_project ON item (project_id, kind) WHERE removed_at IS NULL;
CREATE INDEX item_by_owner ON item (owner_id) WHERE owner_id IS NOT NULL;

-- One run of the curator on a source version.
CREATE TABLE curation (
    id             TEXT PRIMARY KEY NOT NULL,
    version_id     TEXT NOT NULL REFERENCES source_version (id) ON DELETE CASCADE,
    job_id         TEXT REFERENCES job (id) ON DELETE SET NULL,
    model          TEXT NOT NULL,
    prompt_version TEXT NOT NULL,
    state          TEXT NOT NULL CHECK (state IN ('running', 'done', 'failed')),
    started_at     INTEGER NOT NULL,
    finished_at    INTEGER
) STRICT;

CREATE INDEX curation_by_version ON curation (version_id, started_at);

-- A question the curator asks instead of applying a change it is not sure of.
CREATE TABLE doubt (
    id          TEXT PRIMARY KEY NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('new_project', 'assignment', 'same_person', 'item',
                                              'close_action', 'replace_decision')),
    curation_id TEXT REFERENCES curation (id) ON DELETE CASCADE,
    -- The options with their proposed changes, the curator's proposal and its confidence.
    question    TEXT NOT NULL CHECK (json_valid(question)),
    -- The quotes, with their version and segment.
    evidence    TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(evidence)),
    state       TEXT NOT NULL CHECK (state IN ('open', 'answered', 'skipped', 'obsolete')),
    -- The chosen option, with another name, icon or colour for a new project.
    answer      TEXT CHECK (answer IS NULL OR json_valid(answer)),
    created_at  INTEGER NOT NULL,
    answered_at INTEGER,
    CHECK ((state = 'answered') = (answer IS NOT NULL))
) STRICT;

CREATE INDEX doubt_open ON doubt (created_at) WHERE state = 'open';

-- One entry in the history. Undoing a change writes a new change (`undoes_id`); undoing
-- that one is a redo. `state` says whether the change's effect is in place.
CREATE TABLE change (
    id            TEXT PRIMARY KEY NOT NULL,
    at            INTEGER NOT NULL,
    actor         TEXT NOT NULL CHECK (actor IN ('curator', 'user')),
    operation     TEXT NOT NULL CHECK (operation IN ('create', 'update', 'remove', 'merge', 'assign',
                                                     'unassign', 'close', 'note')),
    target_kind   TEXT NOT NULL CHECK (target_kind IN ('project', 'person', 'item', 'assignment',
                                                       'curator_note')),
    target_id     TEXT NOT NULL,
    -- The fields that changed, before and after, as JSON objects. NULL before: a creation.
    before        TEXT CHECK (before IS NULL OR json_valid(before)),
    after         TEXT NOT NULL CHECK (json_valid(after)),
    curation_id   TEXT REFERENCES curation (id) ON DELETE SET NULL,
    confidence    REAL CHECK (confidence BETWEEN 0 AND 1),
    doubt_id      TEXT REFERENCES doubt (id) ON DELETE SET NULL,
    depends_on_id TEXT REFERENCES change (id),
    undoes_id     TEXT REFERENCES change (id),
    state         TEXT NOT NULL CHECK (state IN ('applied', 'undone')),
    -- Hash of the target, the operation and the values after; NULL for undos and redos.
    fingerprint   TEXT,
    CHECK (undoes_id IS NULL OR fingerprint IS NULL)
) STRICT;

CREATE INDEX change_by_target ON change (target_kind, target_id, at);
CREATE INDEX change_by_fingerprint ON change (fingerprint) WHERE fingerprint IS NOT NULL;
CREATE INDEX change_by_dependency ON change (depends_on_id) WHERE depends_on_id IS NOT NULL;
CREATE INDEX change_by_undone ON change (undoes_id) WHERE undoes_id IS NOT NULL;
CREATE INDEX change_by_curation ON change (curation_id) WHERE curation_id IS NOT NULL;

-- What backs an item or a person: a quote from a source version. It is shown while the
-- change that added it is applied.
CREATE TABLE evidence (
    id                TEXT PRIMARY KEY NOT NULL,
    item_id           TEXT REFERENCES item (id),
    person_id         TEXT REFERENCES person (id),
    change_id         TEXT REFERENCES change (id),
    role              TEXT NOT NULL CHECK (role IN ('opened', 'updated', 'closed', 'mentioned')),
    version_id        TEXT NOT NULL REFERENCES source_version (id) ON DELETE CASCADE,
    segment_id        INTEGER REFERENCES transcript_segment (id) ON DELETE CASCADE,
    -- Recording notes stay editable: removing one keeps the quote.
    recording_note_id TEXT REFERENCES recording_note (id) ON DELETE SET NULL,
    char_start        INTEGER CHECK (char_start >= 0),
    char_end          INTEGER CHECK (char_end >= char_start),
    quote             TEXT NOT NULL CHECK (quote <> ''),
    created_at        INTEGER NOT NULL,
    CHECK ((item_id IS NULL) <> (person_id IS NULL)),
    CHECK ((char_start IS NULL) = (char_end IS NULL))
) STRICT;

CREATE INDEX evidence_by_item ON evidence (item_id) WHERE item_id IS NOT NULL;
CREATE INDEX evidence_by_person ON evidence (person_id) WHERE person_id IS NOT NULL;
CREATE INDEX evidence_by_version ON evidence (version_id);
CREATE INDEX evidence_by_change ON evidence (change_id);

-- A correction or some context the user writes for the curator.
CREATE TABLE curator_note (
    id          TEXT PRIMARY KEY NOT NULL,
    target_kind TEXT NOT NULL CHECK (target_kind IN ('project', 'person', 'item')),
    target_id   TEXT NOT NULL,
    text        TEXT NOT NULL CHECK (text <> ''),
    removed_at  INTEGER,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
) STRICT;

CREATE INDEX curator_note_by_target ON curator_note (target_kind, target_id) WHERE removed_at IS NULL;

-- The written overview of a project or a person, versioned like a source.
CREATE TABLE page (
    id           TEXT PRIMARY KEY NOT NULL,
    subject_kind TEXT NOT NULL CHECK (subject_kind IN ('project', 'person')),
    subject_id   TEXT NOT NULL,
    stale_since  INTEGER,
    created_at   INTEGER NOT NULL,
    UNIQUE (subject_kind, subject_id)
) STRICT;

CREATE TABLE page_version (
    id             TEXT PRIMARY KEY NOT NULL,
    page_id        TEXT NOT NULL REFERENCES page (id) ON DELETE CASCADE,
    number         INTEGER NOT NULL CHECK (number >= 1),
    -- Markdown, one section per heading.
    body           TEXT NOT NULL,
    language       TEXT NOT NULL,
    model          TEXT NOT NULL,
    prompt_version TEXT NOT NULL,
    created_at     INTEGER NOT NULL,
    UNIQUE (page_id, number)
) STRICT;

-- Page versions are written once.
CREATE TRIGGER page_version_update
BEFORE UPDATE ON page_version
BEGIN
    SELECT RAISE(ABORT, 'page versions never change');
END;

CREATE TABLE page_citation (
    id              TEXT PRIMARY KEY NOT NULL,
    page_version_id TEXT NOT NULL REFERENCES page_version (id) ON DELETE CASCADE,
    item_id         TEXT REFERENCES item (id),
    evidence_id     TEXT REFERENCES evidence (id) ON DELETE CASCADE,
    CHECK ((item_id IS NULL) <> (evidence_id IS NULL))
) STRICT;

CREATE INDEX page_citation_by_version ON page_citation (page_version_id);
CREATE INDEX page_citation_by_item ON page_citation (item_id) WHERE item_id IS NOT NULL;
CREATE INDEX page_citation_by_evidence ON page_citation (evidence_id) WHERE evidence_id IS NOT NULL;

CREATE TRIGGER job_page_delete AFTER DELETE ON page
BEGIN
    DELETE FROM job WHERE target_id = OLD.id AND kind = 'write_page';
END;
