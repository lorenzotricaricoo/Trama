-- The model of the run that made each change, kept on the change (#213): whether an
-- item is confident reads its confidence against that model's threshold, and purging a
-- source removes its runs (`curation_id` becomes NULL), which must not change it. See
-- docs/architecture/data-model.md (Confident items).
--
-- Changes whose run was already purged before this migration have no model left: they
-- read with the uncalibrated threshold, the conservative one.

ALTER TABLE change ADD COLUMN model TEXT;

UPDATE change SET model = (SELECT c.model FROM curation c WHERE c.id = change.curation_id)
WHERE curation_id IS NOT NULL;
