-- The source that caused each change, and why, so the history can say it even once the
-- curator's run is gone (purging a source removes its curations). See
-- docs/architecture/data-model.md (Change) and issue #92.
--
-- `source_id` has no foreign key on purpose: a change keeps the id of a source purged
-- from the trash, and the history shows it as a deleted source.
-- `reason` says why the curator made a change outside a run on the text of the source:
-- the source was moved to the trash, restored, purged, or edited (a new version that no
-- longer says what an earlier one said). It is empty for the changes of a run and for the
-- changes of the user.

ALTER TABLE change ADD COLUMN source_id TEXT;
ALTER TABLE change ADD COLUMN reason TEXT
    CHECK (reason IN ('source_trashed', 'source_restored', 'source_purged', 'source_edited'));

-- The changes of a run, and those applied by answering one of its doubts.
UPDATE change SET source_id = (
    SELECT v.source_id FROM curation c JOIN source_version v ON v.id = c.version_id
    WHERE c.id = change.curation_id)
WHERE curation_id IS NOT NULL;

UPDATE change SET source_id = (
    SELECT v.source_id FROM doubt d
    JOIN curation c ON c.id = d.curation_id
    JOIN source_version v ON v.id = c.version_id
    WHERE d.id = change.doubt_id)
WHERE source_id IS NULL AND doubt_id IS NOT NULL;

CREATE INDEX change_by_source ON change (source_id) WHERE source_id IS NOT NULL;
