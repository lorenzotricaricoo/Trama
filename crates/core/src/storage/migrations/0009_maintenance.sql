-- The curator's maintenance pass (the `maintain` job): two projects that may be the same
-- project become a doubt of the new kind `same_project`, and the candidates the model
-- checked and found nothing to ask about are remembered, so the next pass does not pay
-- to ask again. See docs/architecture/data-model.md (Doubt, Maintenance check) and
-- issue #88.

-- `doubt.kind` gains `same_project`. A CHECK cannot be altered, so the table is rebuilt.
-- Dropping it would run `change.doubt_id`'s ON DELETE SET NULL, so those links are kept
-- aside and written back.
CREATE TABLE doubt_new (
    id          TEXT PRIMARY KEY NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('new_project', 'assignment', 'same_person', 'item',
                                              'close_action', 'replace_decision',
                                              'same_project')),
    curation_id TEXT REFERENCES curation (id) ON DELETE CASCADE,
    question    TEXT NOT NULL CHECK (json_valid(question)),
    evidence    TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(evidence)),
    state       TEXT NOT NULL CHECK (state IN ('open', 'answered', 'skipped', 'obsolete')),
    answer      TEXT CHECK (answer IS NULL OR json_valid(answer)),
    created_at  INTEGER NOT NULL,
    answered_at INTEGER,
    CHECK ((state = 'answered') = (answer IS NOT NULL))
) STRICT;

INSERT INTO doubt_new (id, kind, curation_id, question, evidence, state, answer, created_at,
                       answered_at)
SELECT id, kind, curation_id, question, evidence, state, answer, created_at, answered_at
FROM doubt;

CREATE TEMP TABLE change_doubt AS
SELECT id, doubt_id FROM change WHERE doubt_id IS NOT NULL;

DROP TABLE doubt;
ALTER TABLE doubt_new RENAME TO doubt;

UPDATE change SET doubt_id = (SELECT d.doubt_id FROM temp.change_doubt d WHERE d.id = change.id)
WHERE id IN (SELECT id FROM temp.change_doubt);

DROP TABLE temp.change_doubt;

CREATE INDEX doubt_open ON doubt (created_at) WHERE state = 'open';

-- A candidate of the maintenance pass the model checked and found nothing to ask about
-- (two people who are not the same, two decisions that do not conflict). It is checked
-- again only when what the model read changes (`basis`, which includes the model).
CREATE TABLE maintenance_check (
    -- What was checked, for example `same_person <id> <id>` with the ids sorted.
    subject    TEXT PRIMARY KEY NOT NULL,
    -- Hash of the model and of what it read.
    basis      TEXT NOT NULL,
    model      TEXT NOT NULL,
    -- The model's confidence in its answer.
    confidence REAL CHECK (confidence BETWEEN 0 AND 1),
    checked_at INTEGER NOT NULL
) STRICT;
