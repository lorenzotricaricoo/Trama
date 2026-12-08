//! Conversations with Trama, kept (#432): the questions asked, the sentences answered and
//! where each was said (migration 0018).
//!
//! What is not kept: the passages given to the model (read again from the sources when a
//! citation is opened), the sentences left out for want of a citation (only their count)
//! and the reply as the model sent it. A citation goes with its source when the source is
//! deleted for good, and a sentence left with no citation goes too (a trigger of the
//! migration), so nothing the model wrote from a deleted source stays in the file. A turn
//! whose sentences all went keeps its question.

use rusqlite::{OptionalExtension, params};

use super::{Id, Library, Result, StorageError, Timestamp, id_column, new_id, opt_id_column};

/// Longest title of a conversation, in characters: its first question, cut.
pub const CONVERSATION_TITLE_CHARS: usize = 120;

/// A citation of a sentence to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTurnCitation {
    pub source_id: Id,
    pub at_ms: Option<i64>,
    pub char_start: Option<u32>,
    pub char_end: Option<u32>,
    pub item_id: Option<Id>,
}

/// A sentence of an answer to keep, with at least one citation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTurnSentence {
    pub text: String,
    pub citations: Vec<NewTurnCitation>,
}

/// A question and its answer, to add to a conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewTurn {
    pub question: String,
    pub answered: bool,
    pub sentences: Vec<NewTurnSentence>,
    pub left_out: u32,
    pub items_given: u32,
    pub passages_given: u32,
    /// Whether the search went by meaning too, with the vectors, or by words only.
    pub searched_by_meaning: bool,
    /// The model that answered; `None` when no model was asked.
    pub provider_id: Option<Id>,
    pub model_id: Option<String>,
    pub prompt_version: Option<String>,
}

/// A kept conversation, without its turns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversation {
    pub id: Id,
    /// The project its questions are about; `None` for the whole library (or a project
    /// removed since).
    pub scope_project_id: Option<Id>,
    pub title: String,
    /// How many questions it has.
    pub questions: u32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A kept citation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnCitation {
    pub source_id: Id,
    pub at_ms: Option<i64>,
    pub char_start: Option<u32>,
    pub char_end: Option<u32>,
    pub item_id: Option<Id>,
}

/// A kept sentence with its citations, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnSentence {
    pub text: String,
    pub citations: Vec<TurnCitation>,
}

/// A kept question and its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub id: Id,
    pub position: u32,
    pub question: String,
    pub answered: bool,
    /// The sentences still cited: one whose sources were all deleted for good is gone.
    pub sentences: Vec<TurnSentence>,
    pub left_out: u32,
    pub items_given: u32,
    pub passages_given: u32,
    pub searched_by_meaning: bool,
    pub provider_id: Option<Id>,
    pub model_id: Option<String>,
    pub prompt_version: Option<String>,
    pub created_at: Timestamp,
}

fn title_of(question: &str) -> String {
    let question = question.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut title: String = question.chars().take(CONVERSATION_TITLE_CHARS).collect();
    if question.chars().count() > CONVERSATION_TITLE_CHARS {
        title.push('…');
    }
    title
}

fn conversation_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Conversation> {
    Ok(Conversation {
        id: id_column(row, 0)?,
        scope_project_id: opt_id_column(row, 1)?,
        title: row.get(2)?,
        questions: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

const CONVERSATION_COLUMNS: &str = "id, scope_project_id, title,
    (SELECT COUNT(*) FROM conversation_turn t WHERE t.conversation_id = conversation.id),
    created_at, updated_at";

impl Library {
    /// Starts a conversation with its first question, about `scope_project_id` or the
    /// whole library.
    pub fn start_conversation(
        &mut self,
        scope_project_id: Option<Id>,
        turn: &NewTurn,
    ) -> Result<(Conversation, Turn)> {
        let title = title_of(&turn.question);
        if title.is_empty() {
            return Err(StorageError::Invalid("a question is empty"));
        }
        let now = self.now();
        let id = new_id();
        let tx = self.conn.savepoint()?;
        tx.execute(
            "INSERT INTO conversation (id, scope_project_id, title, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)",
            params![
                id.to_string(),
                scope_project_id.map(|p| p.to_string()),
                title,
                now
            ],
        )?;
        let turn_id = insert_turn(&tx, id, turn, now)?;
        tx.commit()?;
        let conversation = self.conversation(id)?.ok_or(StorageError::NotFound {
            kind: "conversation",
            id: id.to_string(),
        })?;
        let turn = self.turn(turn_id)?;
        Ok((conversation, turn))
    }

    /// Adds a question and its answer at the end of a conversation.
    pub fn add_turn(&mut self, conversation_id: Id, turn: &NewTurn) -> Result<Turn> {
        let now = self.now();
        let tx = self.conn.savepoint()?;
        let updated = tx.execute(
            "UPDATE conversation SET updated_at = ?2 WHERE id = ?1",
            params![conversation_id.to_string(), now],
        )?;
        if updated == 0 {
            return Err(StorageError::NotFound {
                kind: "conversation",
                id: conversation_id.to_string(),
            });
        }
        let turn_id = insert_turn(&tx, conversation_id, turn, now)?;
        tx.commit()?;
        self.turn(turn_id)
    }

    /// A conversation, without its turns; `None` when there is none with that id.
    pub fn conversation(&self, id: Id) -> Result<Option<Conversation>> {
        Ok(self
            .conn
            .query_row(
                &format!("SELECT {CONVERSATION_COLUMNS} FROM conversation WHERE id = ?1"),
                [id.to_string()],
                conversation_row,
            )
            .optional()?)
    }

    /// Every conversation, the one with the latest question first.
    pub fn conversations(&self) -> Result<Vec<Conversation>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {CONVERSATION_COLUMNS} FROM conversation ORDER BY updated_at DESC, id DESC"
        ))?;
        let rows = stmt.query_map([], conversation_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The turns of a conversation, in the order they were asked.
    pub fn turns(&self, conversation_id: Id) -> Result<Vec<Turn>> {
        let ids: Vec<Id> = {
            let mut stmt = self.conn.prepare_cached(
                "SELECT id FROM conversation_turn WHERE conversation_id = ?1 ORDER BY position",
            )?;
            stmt.query_map([conversation_id.to_string()], |row| id_column(row, 0))?
                .collect::<rusqlite::Result<_>>()?
        };
        ids.into_iter().map(|id| self.turn(id)).collect()
    }

    /// Deletes a conversation for good, its turns, sentences and citations with it. Erased
    /// from the file, as everything deleted is (`secure_delete`).
    pub fn delete_conversation(&mut self, id: Id) -> Result<()> {
        let deleted = self
            .conn
            .execute("DELETE FROM conversation WHERE id = ?1", [id.to_string()])?;
        if deleted == 0 {
            return Err(StorageError::NotFound {
                kind: "conversation",
                id: id.to_string(),
            });
        }
        Ok(())
    }

    fn turn(&self, id: Id) -> Result<Turn> {
        let mut turn = self.conn.query_row(
            "SELECT id, position, question, answered, left_out, items_given, passages_given,
                    provider_id, model_id, prompt_version, created_at, searched_by_meaning
             FROM conversation_turn WHERE id = ?1",
            [id.to_string()],
            |row| {
                Ok(Turn {
                    id: id_column(row, 0)?,
                    position: row.get(1)?,
                    question: row.get(2)?,
                    answered: row.get(3)?,
                    sentences: Vec::new(),
                    left_out: row.get(4)?,
                    items_given: row.get(5)?,
                    passages_given: row.get(6)?,
                    searched_by_meaning: row.get(11)?,
                    provider_id: opt_id_column(row, 7)?,
                    model_id: row.get(8)?,
                    prompt_version: row.get(9)?,
                    created_at: row.get(10)?,
                })
            },
        )?;
        let mut sentences = self.conn.prepare_cached(
            "SELECT position, text FROM conversation_sentence WHERE turn_id = ?1 ORDER BY position",
        )?;
        let rows: Vec<(u32, String)> = sentences
            .query_map([id.to_string()], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut citations = self.conn.prepare_cached(
            "SELECT source_id, at_ms, char_start, char_end, item_id FROM conversation_citation
             WHERE turn_id = ?1 AND sentence_position = ?2 ORDER BY position",
        )?;
        for (position, text) in rows {
            let cited = citations
                .query_map(params![id.to_string(), position], |row| {
                    Ok(TurnCitation {
                        source_id: id_column(row, 0)?,
                        at_ms: row.get(1)?,
                        char_start: row.get(2)?,
                        char_end: row.get(3)?,
                        item_id: opt_id_column(row, 4)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            turn.sentences.push(TurnSentence {
                text,
                citations: cited,
            });
        }
        Ok(turn)
    }
}

/// Writes a turn at the end of `conversation_id`; returns its id.
fn insert_turn(
    tx: &rusqlite::Connection,
    conversation_id: Id,
    turn: &NewTurn,
    now: Timestamp,
) -> Result<Id> {
    if turn.question.trim().is_empty() {
        return Err(StorageError::Invalid("a question is empty"));
    }
    if turn
        .sentences
        .iter()
        .any(|s| s.text.trim().is_empty() || s.citations.is_empty())
    {
        return Err(StorageError::Invalid(
            "a sentence of an answer is empty or has no citation",
        ));
    }
    let id = new_id();
    let position: u32 = tx.query_row(
        "SELECT COALESCE(MAX(position), 0) + 1 FROM conversation_turn WHERE conversation_id = ?1",
        [conversation_id.to_string()],
        |row| row.get(0),
    )?;
    tx.execute(
        "INSERT INTO conversation_turn (id, conversation_id, position, question, answered,
             left_out, items_given, passages_given, provider_id, model_id, prompt_version,
             created_at, searched_by_meaning)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            id.to_string(),
            conversation_id.to_string(),
            position,
            turn.question.trim(),
            turn.answered,
            turn.left_out,
            turn.items_given,
            turn.passages_given,
            turn.provider_id.map(|p| p.to_string()),
            turn.model_id,
            turn.prompt_version,
            now,
            turn.searched_by_meaning,
        ],
    )?;
    for (s, sentence) in turn.sentences.iter().enumerate() {
        let s = s as u32 + 1;
        tx.execute(
            "INSERT INTO conversation_sentence (turn_id, position, text) VALUES (?1, ?2, ?3)",
            params![id.to_string(), s, sentence.text.trim()],
        )?;
        for (c, citation) in sentence.citations.iter().enumerate() {
            tx.execute(
                "INSERT INTO conversation_citation (turn_id, sentence_position, position,
                     source_id, at_ms, char_start, char_end, item_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id.to_string(),
                    s,
                    c as u32 + 1,
                    citation.source_id.to_string(),
                    citation.at_ms,
                    citation.char_start,
                    citation.char_end,
                    citation.item_id.map(|i| i.to_string())
                ],
            )?;
        }
    }
    Ok(id)
}
