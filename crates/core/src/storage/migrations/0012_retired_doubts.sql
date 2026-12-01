-- The curator asks only about people and projects (ADR 0010): it no longer creates the
-- doubt kinds `item`, `close_action` and `replace_decision`. Those still open or skipped
-- are closed as obsolete, so the review queue holds none. The answered ones stay as they
-- are: their changes keep their effect, the doubts screen shows them in the history, and
-- the curator still goes by their answers. See docs/architecture/data-model.md (Doubt).
UPDATE doubt SET state = 'obsolete'
WHERE kind IN ('item', 'close_action', 'replace_decision') AND state IN ('open', 'skipped');
