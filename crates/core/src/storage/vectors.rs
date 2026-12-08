//! Vectors (#432): the pieces of the library an embedding model reads, the vector each
//! model made of each piece, and the search for the pieces nearest a question.
//!
//! - A **piece** is a stretch of a transcript, of a note or of a document, a summary, a
//!   note typed while recording, or an item of the curator (decision N2). It points to
//!   where its text is, with a hash of that text: the text is not copied, and a piece
//!   whose text changed is embedded again.
//! - A **vector** belongs to the model that made it (provider, model, length): vectors of
//!   two models are never compared, and the search reads only the model's own. They are
//!   32-bit floats (N10), kept by sqlite-vec ([`super::sqlite_vec`]) in one table per
//!   length, `vec_embedding_<dimensions>`, made with the first vector of that length. A
//!   trigger made with it deletes a vector with its `embedding` row: a piece deleted, a
//!   source deleted for good, an item cleared or a provider removed takes its vectors with
//!   it, in the same transaction, and `secure_delete` erases them (sqlite-vec also zeroes
//!   the numbers of a vector it deletes).
//! - A source in the trash keeps its pieces and vectors until it is purged, but the search
//!   leaves them out, as it leaves out an item removed or merged.

use rusqlite::{OptionalExtension, params};

use super::{Id, Library, Result, StorageError, Timestamp, enum_column, id_column};

text_enum! {
    /// What a piece is a stretch of.
    PieceKind {
        /// Consecutive segments of a meeting's transcript.
        Transcript = "transcript",
        /// Characters of a note's current version.
        Note = "note",
        /// Characters of a document's text.
        Document = "document",
        /// A source's summary, whole.
        Summary = "summary",
        /// A note typed while recording, whole, at its minute.
        RecordingNote = "recording_note",
        /// An item of the curator: its kind and text.
        Item = "item",
    }
}

/// The row of a piece.
pub type PieceId = i64;

/// The longest vector a model may make: the schema refuses longer ones.
pub const MAX_DIMENSIONS: u32 = 8192;

/// The most pieces one search returns: sqlite-vec answers at most 4,096 nearest.
pub const MAX_NEAREST: u32 = 4096;

/// What a piece belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PieceOwner {
    Source(Id),
    Item(Id),
}

/// A piece as it is cut from its text: where it points and the hash of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPiece {
    pub kind: PieceKind,
    /// A stretch of a transcript: the `seq` of its first and last segments.
    pub segments: Option<(u32, u32)>,
    /// A stretch of a note or a document: characters of its text, the end excluded.
    pub chars: Option<(u32, u32)>,
    /// The minute it was said at, in a meeting.
    pub at_ms: Option<i64>,
    /// A hash of the text embedded; never empty.
    pub text_hash: String,
}

/// A piece stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub id: PieceId,
    pub owner: PieceOwner,
    pub piece: NewPiece,
}

/// The model that made a vector.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EmbeddingModel {
    pub provider_id: Id,
    pub model_id: String,
    /// The length of its vectors, from 1 to [`MAX_DIMENSIONS`].
    pub dimensions: u32,
}

impl EmbeddingModel {
    /// The partition of its vectors in their table: the provider and the model.
    fn key(&self) -> String {
        format!("{} {}", self.provider_id, self.model_id)
    }

    /// The table of its vectors, after the length is checked (it is part of the name).
    fn table(&self) -> Result<String> {
        if !(1..=MAX_DIMENSIONS).contains(&self.dimensions) {
            return Err(StorageError::Invalid(
                "a vector must have from 1 to 8192 numbers",
            ));
        }
        Ok(vector_table(self.dimensions))
    }
}

/// A piece found near a question, and how far: the cosine distance, from 0 (the same
/// direction) to 2 (the opposite).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NearPiece {
    pub piece: PieceId,
    pub distance: f32,
}

/// How far the vectors of a model cover the library. Only the pieces the search reads
/// count: not those of a source in the trash, nor of an item removed or merged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VectorCoverage {
    /// The pieces cut so far.
    pub pieces: u32,
    /// Those with a vector of the model.
    pub embedded: u32,
    /// Sources and items whose text was written since it was last cut: their pieces may
    /// change.
    pub stale: u32,
}

impl VectorCoverage {
    /// Every piece has a vector of the model, and no text waits to be cut: the search
    /// can use it.
    pub fn complete(&self) -> bool {
        self.stale == 0 && self.embedded >= self.pieces
    }
}

/// The condition on `embedding_piece p` of the pieces the search reads.
const SEARCHED: &str = "(p.source_id IS NULL OR EXISTS (
        SELECT 1 FROM source s WHERE s.id = p.source_id AND s.deleted_at IS NULL))
    AND (p.item_id IS NULL OR EXISTS (
        SELECT 1 FROM item i WHERE i.id = p.item_id
          AND i.removed_at IS NULL AND i.merged_into_id IS NULL))";

/// The name of the table of the vectors of `dimensions` numbers.
fn vector_table(dimensions: u32) -> String {
    format!("vec_embedding_{dimensions}")
}

/// The bytes sqlite-vec reads a vector from: its numbers as little-endian 32-bit floats.
fn vector_bytes(vector: &[f32]) -> Vec<u8> {
    vector.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn check_vector(vector: &[f32], dimensions: u32) -> Result<()> {
    if vector.len() != dimensions as usize {
        return Err(StorageError::Invalid(
            "a vector of another length than its model's",
        ));
    }
    if vector.iter().any(|x| !x.is_finite()) || vector.iter().all(|x| *x == 0.0) {
        return Err(StorageError::Invalid(
            "a vector that is not finite or all zero",
        ));
    }
    Ok(())
}

fn owner_columns(owner: PieceOwner) -> (Option<String>, Option<String>) {
    match owner {
        PieceOwner::Source(id) => (Some(id.to_string()), None),
        PieceOwner::Item(id) => (None, Some(id.to_string())),
    }
}

fn read_piece(row: &rusqlite::Row<'_>) -> rusqlite::Result<Piece> {
    let source: Option<String> = row.get(1)?;
    let owner = match source {
        Some(_) => PieceOwner::Source(id_column(row, 1)?),
        None => PieceOwner::Item(id_column(row, 2)?),
    };
    let pair = |from: Option<u32>, to: Option<u32>| from.zip(to);
    Ok(Piece {
        id: row.get(0)?,
        owner,
        piece: NewPiece {
            kind: enum_column(row, 3)?,
            segments: pair(row.get(4)?, row.get(5)?),
            chars: pair(row.get(6)?, row.get(7)?),
            at_ms: row.get(8)?,
            text_hash: row.get(9)?,
        },
    })
}

const PIECE_COLUMNS: &str = "id, source_id, item_id, kind, segment_from, segment_to, \
                             char_start, char_end, at_ms, text_hash";

impl Library {
    /// The pieces of `owner`, in the order they were stored.
    pub fn pieces_of(&self, owner: PieceOwner) -> Result<Vec<Piece>> {
        let (source, item) = owner_columns(owner);
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {PIECE_COLUMNS} FROM embedding_piece
             WHERE source_id IS ?1 AND item_id IS ?2 ORDER BY id"
        ))?;
        let pieces = stmt
            .query_map(params![source, item], read_piece)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(pieces)
    }

    /// Makes `pieces` the pieces of `owner`, in one transaction. A piece already stored
    /// with the same kind, place and hash keeps its row and its vectors: only what changed
    /// is embedded again. The others are deleted, with their vectors, and the new ones are
    /// stored without any. Returns the row of each of `pieces`, in their order.
    pub fn replace_pieces(
        &mut self,
        owner: PieceOwner,
        pieces: &[NewPiece],
    ) -> Result<Vec<PieceId>> {
        if pieces.iter().any(|piece| piece.text_hash.is_empty()) {
            return Err(StorageError::Invalid(
                "a piece without the hash of its text",
            ));
        }
        self.transaction(|library| {
            let mut stored = library.pieces_of(owner)?;
            let mut ids = Vec::with_capacity(pieces.len());
            let mut fresh = Vec::new();
            for (position, piece) in pieces.iter().enumerate() {
                match stored.iter().position(|old| &old.piece == piece) {
                    Some(found) => ids.push(Some(stored.swap_remove(found).id)),
                    None => {
                        ids.push(None);
                        fresh.push(position);
                    }
                }
            }
            for old in &stored {
                library
                    .conn
                    .execute("DELETE FROM embedding_piece WHERE id = ?1", [old.id])?;
            }
            let (source, item) = owner_columns(owner);
            let mut insert = library.conn.prepare(
                "INSERT INTO embedding_piece (source_id, item_id, kind, segment_from, segment_to,
                                              char_start, char_end, at_ms, text_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for position in fresh {
                let piece = &pieces[position];
                insert.execute(params![
                    source,
                    item,
                    piece.kind.as_str(),
                    piece.segments.map(|(from, _)| from),
                    piece.segments.map(|(_, to)| to),
                    piece.chars.map(|(start, _)| start),
                    piece.chars.map(|(_, end)| end),
                    piece.at_ms,
                    piece.text_hash,
                ])?;
                ids[position] = Some(library.conn.last_insert_rowid());
            }
            Ok(ids.into_iter().flatten().collect())
        })
    }

    /// Stores the vectors `model` made of pieces, each in place of the one it made before,
    /// in one transaction. Every vector must have the model's length, finite numbers and
    /// not all zero, and every piece must exist: otherwise nothing is stored.
    pub fn store_vectors(
        &mut self,
        model: &EmbeddingModel,
        vectors: &[(PieceId, Vec<f32>)],
    ) -> Result<()> {
        let table = model.table()?;
        for (_, vector) in vectors {
            check_vector(vector, model.dimensions)?;
        }
        let key = model.key();
        let now: Timestamp = self.now();
        self.transaction(|library| {
            library.ensure_vector_table(model.dimensions)?;
            let provider = model.provider_id.to_string();
            for (piece, vector) in vectors {
                // A plain delete, not `INSERT OR REPLACE`: the rows that replaces are
                // deleted without firing the trigger that deletes their vector.
                library.conn.execute(
                    "DELETE FROM embedding WHERE piece_id = ?1 AND provider_id = ?2 AND model_id = ?3",
                    params![piece, provider, model.model_id],
                )?;
                library.conn.execute(
                    "INSERT INTO embedding (piece_id, provider_id, model_id, dimensions, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![piece, provider, model.model_id, model.dimensions, now],
                )?;
                let id = library.conn.last_insert_rowid();
                library.conn.execute(
                    &format!(
                        "INSERT INTO {table} (embedding_id, model, vector) VALUES (?1, ?2, ?3)"
                    ),
                    params![id, key, vector_bytes(vector)],
                )?;
            }
            Ok(())
        })
    }

    /// The table of the vectors of `dimensions` numbers, and the trigger that deletes a
    /// vector with its `embedding` row, made the first time a vector of that length is
    /// stored.
    fn ensure_vector_table(&self, dimensions: u32) -> Result<()> {
        let table = vector_table(dimensions);
        self.conn.execute_batch(&format!(
            "CREATE VIRTUAL TABLE IF NOT EXISTS {table} USING vec0(
                 embedding_id INTEGER PRIMARY KEY,
                 model TEXT PARTITION KEY,
                 vector FLOAT[{dimensions}] distance_metric=cosine
             );
             CREATE TRIGGER IF NOT EXISTS {table}_deleted AFTER DELETE ON embedding
             WHEN old.dimensions = {dimensions}
             BEGIN
                 DELETE FROM {table} WHERE embedding_id = old.id;
             END;"
        ))?;
        Ok(())
    }

    /// How many pieces have a vector of `model`.
    pub fn vectors_of(&self, model: &EmbeddingModel) -> Result<u32> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM embedding
             WHERE provider_id = ?1 AND model_id = ?2 AND dimensions = ?3",
            params![
                model.provider_id.to_string(),
                model.model_id,
                model.dimensions
            ],
            |row| row.get(0),
        )?)
    }

    /// Pieces by row, those that still exist, in the order asked.
    pub fn pieces(&self, ids: &[PieceId]) -> Result<Vec<Piece>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {PIECE_COLUMNS} FROM embedding_piece WHERE id = ?1"
        ))?;
        let mut pieces = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(piece) = stmt.query_row([id], read_piece).optional()? {
                pieces.push(piece);
            }
        }
        Ok(pieces)
    }

    /// Up to `limit` sources and items whose text was written since it was last cut into
    /// pieces (`embedding_stale`): the most recent sources first, then the items.
    pub fn stale_owners(&self, limit: u32) -> Result<Vec<PieceOwner>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT st.source_id, st.item_id FROM embedding_stale st
             LEFT JOIN source s ON s.id = st.source_id
             ORDER BY st.source_id IS NULL, s.occurred_at DESC, st.rowid
             LIMIT ?1",
        )?;
        let owners = stmt
            .query_map([limit], |row| {
                let source: Option<String> = row.get(0)?;
                Ok(match source {
                    Some(_) => PieceOwner::Source(id_column(row, 0)?),
                    None => PieceOwner::Item(id_column(row, 1)?),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(owners)
    }

    /// Forgets that `owner`'s text was written: its pieces are up to date.
    pub fn forget_stale(&mut self, owner: PieceOwner) -> Result<()> {
        let (source, item) = owner_columns(owner);
        self.conn.execute(
            "DELETE FROM embedding_stale WHERE source_id IS ?1 AND item_id IS ?2",
            params![source, item],
        )?;
        Ok(())
    }

    /// Marks `owner`'s text as written: its pieces are cut again at the next pass.
    pub fn mark_stale(&mut self, owner: PieceOwner) -> Result<()> {
        let (source, item) = owner_columns(owner);
        self.conn.execute(
            "INSERT OR IGNORE INTO embedding_stale (source_id, item_id) VALUES (?1, ?2)",
            params![source, item],
        )?;
        Ok(())
    }

    /// Whether the model `model_id` of `provider_id` has work to do: text to cut, a piece
    /// the search reads with no vector of it, or, once every piece has one, the vectors of
    /// another model to delete.
    pub fn embedding_work(&self, provider_id: Id, model_id: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 FROM embedding_stale st
                                LEFT JOIN source s ON s.id = st.source_id
                                WHERE s.deleted_at IS NULL)
                     OR EXISTS (SELECT 1 FROM embedding_piece p
                                WHERE {SEARCHED}
                                  AND NOT EXISTS (SELECT 1 FROM embedding e
                                                  WHERE e.piece_id = p.id AND e.provider_id = ?1
                                                    AND e.model_id = ?2))
                     OR EXISTS (SELECT 1 FROM embedding
                                WHERE NOT (provider_id = ?1 AND model_id = ?2))"
            ),
            params![provider_id.to_string(), model_id],
            |row| row.get(0),
        )?)
    }

    /// Up to `limit` pieces that have no vector of `model` yet, newest first. The pieces
    /// of a source in the trash and of an item removed or merged wait: nothing searches
    /// them.
    pub fn pieces_without_vector(&self, model: &EmbeddingModel, limit: u32) -> Result<Vec<Piece>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT {PIECE_COLUMNS} FROM embedding_piece p
             WHERE {SEARCHED}
               AND NOT EXISTS (SELECT 1 FROM embedding e
                               WHERE e.piece_id = p.id AND e.provider_id = ?1
                                 AND e.model_id = ?2 AND e.dimensions = ?3)
             ORDER BY p.id DESC LIMIT ?4"
        ))?;
        let pieces = stmt
            .query_map(
                params![
                    model.provider_id.to_string(),
                    model.model_id,
                    model.dimensions,
                    limit
                ],
                read_piece,
            )?
            .collect::<rusqlite::Result<_>>()?;
        Ok(pieces)
    }

    /// How far the vectors of `model` cover the library: see [`VectorCoverage`].
    pub fn vector_coverage(&self, model: &EmbeddingModel) -> Result<VectorCoverage> {
        Ok(self.conn.query_row(
            &format!(
                "SELECT
                     (SELECT COUNT(*) FROM embedding_piece p WHERE {SEARCHED}),
                     (SELECT COUNT(*) FROM embedding_piece p
                      JOIN embedding e ON e.piece_id = p.id AND e.provider_id = ?1
                                      AND e.model_id = ?2 AND e.dimensions = ?3
                      WHERE {SEARCHED}),
                     (SELECT COUNT(*) FROM embedding_stale st
                      LEFT JOIN source s ON s.id = st.source_id
                      WHERE s.deleted_at IS NULL)"
            ),
            params![
                model.provider_id.to_string(),
                model.model_id,
                model.dimensions
            ],
            |row| {
                Ok(VectorCoverage {
                    pieces: row.get(0)?,
                    embedded: row.get(1)?,
                    stale: row.get(2)?,
                })
            },
        )?)
    }

    /// The models that have vectors in the library, the one with the most first.
    pub fn embedding_models(&self) -> Result<Vec<EmbeddingModel>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT provider_id, model_id, dimensions FROM embedding
             GROUP BY provider_id, model_id, dimensions
             ORDER BY COUNT(*) DESC, provider_id, model_id",
        )?;
        let models = stmt
            .query_map([], |row| {
                Ok(EmbeddingModel {
                    provider_id: id_column(row, 0)?,
                    model_id: row.get(1)?,
                    dimensions: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(models)
    }

    /// Deletes the vectors of every model but `model`, once its own cover the library
    /// (decision N4). Returns how many were deleted.
    pub fn delete_other_vectors(&mut self, model: &EmbeddingModel) -> Result<u32> {
        let deleted = self.conn.execute(
            "DELETE FROM embedding
             WHERE NOT (provider_id = ?1 AND model_id = ?2 AND dimensions = ?3)",
            params![
                model.provider_id.to_string(),
                model.model_id,
                model.dimensions
            ],
        )?;
        Ok(u32::try_from(deleted).unwrap_or(u32::MAX))
    }

    /// The `k` pieces whose vectors of `model` are nearest `query`, nearest first, by
    /// cosine distance (at most [`MAX_NEAREST`]). Pieces of a source in the trash, and of
    /// an item removed or merged, are left out. None without a vector of that length.
    pub fn nearest_pieces(
        &self,
        model: &EmbeddingModel,
        query: &[f32],
        k: u32,
    ) -> Result<Vec<NearPiece>> {
        let table = model.table()?;
        check_vector(query, model.dimensions)?;
        let k = k.min(MAX_NEAREST);
        let exists: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [&table],
                |row| row.get(0),
            )
            .optional()?;
        if k == 0 || exists.is_none() {
            return Ok(Vec::new());
        }
        let provider = model.provider_id.to_string();
        // The search finds the nearest of all the model's vectors; those left out after it
        // are asked for on top, so that `k` remain.
        let hidden: u32 = self.conn.query_row(
            "SELECT
                 (SELECT COUNT(*) FROM source s
                  JOIN embedding_piece p ON p.source_id = s.id
                  JOIN embedding e ON e.piece_id = p.id AND e.provider_id = ?1 AND e.model_id = ?2
                  WHERE s.deleted_at IS NOT NULL)
               + (SELECT COUNT(*) FROM item i
                  JOIN embedding_piece p ON p.item_id = i.id
                  JOIN embedding e ON e.piece_id = p.id AND e.provider_id = ?1 AND e.model_id = ?2
                  WHERE i.removed_at IS NOT NULL OR i.merged_into_id IS NOT NULL)",
            params![provider, model.model_id],
            |row| row.get(0),
        )?;
        let asked = k.saturating_add(hidden).min(MAX_NEAREST);
        let mut stmt = self.conn.prepare(&format!(
            "WITH near AS (
                 SELECT embedding_id, distance FROM {table}
                 WHERE vector MATCH ?1 AND k = ?2 AND model = ?3
             )
             SELECT e.piece_id, near.distance
             FROM near
             JOIN embedding e ON e.id = near.embedding_id
             JOIN embedding_piece p ON p.id = e.piece_id
             LEFT JOIN source s ON s.id = p.source_id
             LEFT JOIN item i ON i.id = p.item_id
             WHERE s.deleted_at IS NULL
               AND i.removed_at IS NULL AND i.merged_into_id IS NULL
             ORDER BY near.distance, e.piece_id
             LIMIT ?4"
        ))?;
        let near = stmt
            .query_map(params![vector_bytes(query), asked, model.key(), k], |row| {
                Ok(NearPiece {
                    piece: row.get(0)?,
                    distance: row.get::<_, f64>(1)? as f32,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(near)
    }
}
