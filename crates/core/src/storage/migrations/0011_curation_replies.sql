-- The replies the curator was paid for in a run that did not finish, so that a retry of
-- the same version of the source does not pay for them again. See
-- docs/architecture/data-model.md (Curation reply) and issue #174.
--
-- `key` is a hash of the model, the prompt version, the messages and the schema of the
-- request. `reply` is the checked JSON reply; `cut_at` says instead that the reply was
-- still cut at that output limit after the client's raises, so a retry goes straight to
-- the halves of the request.
--
-- The rows are derived from the source: they go with their curation, so with the source
-- when it is purged, when a run of any version of the source ends done, and when the job
-- of their run fails for good.
CREATE TABLE curation_reply (
    curation_id TEXT NOT NULL REFERENCES curation (id) ON DELETE CASCADE,
    key         TEXT NOT NULL,
    reply       TEXT,
    cut_at      INTEGER CHECK (cut_at > 0),
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (curation_id, key),
    CHECK ((reply IS NULL) <> (cut_at IS NULL))
) STRICT;

CREATE INDEX curation_reply_by_key ON curation_reply (key);
