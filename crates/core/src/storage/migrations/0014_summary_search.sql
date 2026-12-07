-- Full-text search over summaries (#369): the title, the text and the key points of the
-- current summary of each source, where the user's memory of a meeting usually comes
-- from. Like the other indexes it ignores case and accents and is kept up to date by
-- triggers. See docs/architecture/data-model.md (Search).
--
-- Summaries are few and the index stores the text itself, one row per part: `part` is
-- 'title', 'body' or 'key_point', and a key point keeps its time (`at_ms`, or NULL), so
-- a hit on it opens the meeting there. Key points are read in both stored shapes: an
-- object with `text` and `at_ms`, or plain text. Only the newest summary of each version
-- is indexed: a summary generated again, or edited, replaces the one before. The search
-- still checks that the summary is the newest of the source's current version and that
-- the source is not in the trash, as it does for the text of notes.
CREATE VIRTUAL TABLE summary_search USING fts5 (
    text,
    source_id UNINDEXED,
    summary_id UNINDEXED,
    part UNINDEXED,
    at_ms UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- A new summary of a version replaces the one indexed for it. The newest is chosen the
-- way `Library::latest_summary` chooses it, so the two never disagree. Summaries are
-- written once and never changed (an edit adds a summary), so there is no update trigger.
CREATE TRIGGER summary_search_insert AFTER INSERT ON summary
BEGIN
    DELETE FROM summary_search
    WHERE summary_id IN (SELECT id FROM summary WHERE version_id = NEW.version_id);
    INSERT INTO summary_search (text, source_id, summary_id, part, at_ms)
    SELECT sm.title, v.source_id, sm.id, 'title', NULL
    FROM summary sm JOIN source_version v ON v.id = sm.version_id
    WHERE sm.id = (SELECT id FROM summary WHERE version_id = NEW.version_id
                   ORDER BY created_at DESC, id DESC LIMIT 1)
      AND sm.title <> ''
    UNION ALL
    SELECT sm.body, v.source_id, sm.id, 'body', NULL
    FROM summary sm JOIN source_version v ON v.id = sm.version_id
    WHERE sm.id = (SELECT id FROM summary WHERE version_id = NEW.version_id
                   ORDER BY created_at DESC, id DESC LIMIT 1)
      AND sm.body <> ''
    UNION ALL
    SELECT CASE kp.type WHEN 'object' THEN json_extract(kp.value, '$.text') ELSE kp.value END,
           v.source_id, sm.id, 'key_point',
           CASE kp.type WHEN 'object' THEN json_extract(kp.value, '$.at_ms') END
    FROM summary sm JOIN source_version v ON v.id = sm.version_id, json_each(sm.key_points) kp
    WHERE sm.id = (SELECT id FROM summary WHERE version_id = NEW.version_id
                   ORDER BY created_at DESC, id DESC LIMIT 1)
      AND COALESCE(CASE kp.type WHEN 'object' THEN json_extract(kp.value, '$.text')
                                ELSE kp.value END, '') <> '';
END;

-- A summary goes only with its version (when a source is removed for good).
CREATE TRIGGER summary_search_delete AFTER DELETE ON summary
BEGIN
    DELETE FROM summary_search WHERE summary_id = OLD.id;
END;

-- What a library of schema version 13 already holds: the newest summary of each version.
INSERT INTO summary_search (text, source_id, summary_id, part, at_ms)
SELECT sm.title, v.source_id, sm.id, 'title', NULL
FROM summary sm JOIN source_version v ON v.id = sm.version_id
WHERE sm.id = (SELECT id FROM summary WHERE version_id = sm.version_id
               ORDER BY created_at DESC, id DESC LIMIT 1)
  AND sm.title <> ''
UNION ALL
SELECT sm.body, v.source_id, sm.id, 'body', NULL
FROM summary sm JOIN source_version v ON v.id = sm.version_id
WHERE sm.id = (SELECT id FROM summary WHERE version_id = sm.version_id
               ORDER BY created_at DESC, id DESC LIMIT 1)
  AND sm.body <> ''
UNION ALL
SELECT CASE kp.type WHEN 'object' THEN json_extract(kp.value, '$.text') ELSE kp.value END,
       v.source_id, sm.id, 'key_point',
       CASE kp.type WHEN 'object' THEN json_extract(kp.value, '$.at_ms') END
FROM summary sm JOIN source_version v ON v.id = sm.version_id, json_each(sm.key_points) kp
WHERE sm.id = (SELECT id FROM summary WHERE version_id = sm.version_id
               ORDER BY created_at DESC, id DESC LIMIT 1)
  AND COALESCE(CASE kp.type WHEN 'object' THEN json_extract(kp.value, '$.text')
                            ELSE kp.value END, '') <> '';
