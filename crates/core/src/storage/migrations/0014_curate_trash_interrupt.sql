-- Distinguish curation runs cut short by trash from ordinary no-op or failed jobs.
ALTER TABLE job ADD COLUMN interrupted_by_trash INTEGER NOT NULL DEFAULT 0
    CHECK (interrupted_by_trash IN (0, 1));
