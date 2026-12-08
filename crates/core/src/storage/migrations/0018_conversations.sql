-- Conversations with Trama, kept (#432, decision D3): each question asked, the sentences
-- answered and where each was said. The passages given to the model are not stored (they
-- are read again from the sources), nor the sentences left out for want of a citation
-- (only their count), nor the reply as the model sent it.
--
-- A citation goes with its source when the source is deleted for good, and a sentence
-- left with no citation goes with it (the trigger below): nothing the model wrote from a
-- deleted source stays in the file (#398, decision N6).

CREATE TABLE conversation (
    id                TEXT PRIMARY KEY NOT NULL,
    -- The project the questions are about; NULL for the whole library.
    scope_project_id  TEXT REFERENCES project(id) ON DELETE SET NULL,
    -- The first question, cut.
    title             TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 200),
    created_at        INTEGER NOT NULL,
    updated_at        INTEGER NOT NULL
) STRICT;

CREATE INDEX conversation_by_update ON conversation (updated_at DESC);

CREATE TABLE conversation_turn (
    id                TEXT PRIMARY KEY NOT NULL,
    conversation_id   TEXT NOT NULL REFERENCES conversation(id) ON DELETE CASCADE,
    position          INTEGER NOT NULL CHECK (position >= 1),
    question          TEXT NOT NULL CHECK (question <> ''),
    -- Whether the sources answered it, as the answer said when it was given.
    answered          INTEGER NOT NULL CHECK (answered IN (0, 1)),
    left_out          INTEGER NOT NULL DEFAULT 0 CHECK (left_out >= 0),
    items_given       INTEGER NOT NULL DEFAULT 0 CHECK (items_given >= 0),
    passages_given    INTEGER NOT NULL DEFAULT 0 CHECK (passages_given >= 0),
    -- Which model answered, and with which prompt; NULL when nothing was found and no
    -- model was asked.
    provider_id       TEXT,
    model_id          TEXT,
    prompt_version    TEXT,
    created_at        INTEGER NOT NULL,
    UNIQUE (conversation_id, position)
) STRICT;

CREATE TABLE conversation_sentence (
    turn_id    TEXT NOT NULL REFERENCES conversation_turn(id) ON DELETE CASCADE,
    position   INTEGER NOT NULL CHECK (position >= 1),
    text       TEXT NOT NULL CHECK (text <> ''),
    PRIMARY KEY (turn_id, position)
) STRICT;

CREATE TABLE conversation_citation (
    turn_id           TEXT NOT NULL,
    sentence_position INTEGER NOT NULL,
    position          INTEGER NOT NULL CHECK (position >= 1),
    source_id         TEXT NOT NULL REFERENCES source(id) ON DELETE CASCADE,
    -- For a meeting: where it was said, from the start.
    at_ms             INTEGER,
    -- For a note: the stretch, in characters of the version cited.
    char_start        INTEGER,
    char_end          INTEGER,
    -- The item cited, when the answer cited an item rather than a passage.
    item_id           TEXT REFERENCES item(id) ON DELETE SET NULL,
    PRIMARY KEY (turn_id, sentence_position, position),
    FOREIGN KEY (turn_id, sentence_position)
        REFERENCES conversation_sentence(turn_id, position) ON DELETE CASCADE
) STRICT;

CREATE INDEX conversation_citation_by_source ON conversation_citation (source_id);

-- A sentence whose last citation went (its source deleted for good) goes too.
CREATE TRIGGER conversation_sentence_without_citation
AFTER DELETE ON conversation_citation
BEGIN
    DELETE FROM conversation_sentence
    WHERE turn_id = OLD.turn_id
      AND position = OLD.sentence_position
      AND NOT EXISTS (SELECT 1 FROM conversation_citation
                      WHERE turn_id = OLD.turn_id
                        AND sentence_position = OLD.sentence_position);
END;
