-- What each section of a page version was written from, so the next version rewrites only
-- the sections whose items changed and copies the others. See
-- docs/architecture/data-model.md (Page) and issue #86.
--
-- `sections` is a JSON object: the key of each section of the body (`goal`, `state`,
-- `role`, `work`, `actions`) and the fingerprint of what the writer read for it (the
-- items, quotes and notes of the section, with their text and state).

ALTER TABLE page_version ADD COLUMN sections TEXT NOT NULL DEFAULT '{}';
