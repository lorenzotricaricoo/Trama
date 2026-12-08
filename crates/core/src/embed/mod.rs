//! The vectors of the library kept up to date with its text (#432): the `embed` pass.
//!
//! With a model chosen for *Embeddings*, the pass runs whenever the queue is idle and
//! there is something to do ([`Embed::due`]):
//!
//! 1. **Cut.** Each source or item whose text was written (`embedding_stale`, filled by
//!    triggers) is cut into pieces again ([`pieces`]); a piece whose text is the same
//!    keeps its vectors.
//! 2. **Embed.** The pieces with no vector of the chosen model are read, at most
//!    [`EMBEDDING_BATCH`] at a time, newest first, and sent to the model. The library is
//!    locked to read them and to store the vectors, never during the call: the app goes
//!    on, and a piece changed meanwhile is not stored (it is embedded again).
//! 3. **Tidy.** Once the chosen model has a vector for every piece, the vectors of any
//!    other model are deleted (decision N4: until then they serve the search).
//!
//! The pass gives the queue back as soon as another job is due or a meeting is being
//! recorded, and is queued again once the queue is idle: a backfill of a large library
//! never holds up a transcription. Everything it did is stored as it goes, so a pass
//! stopped by a quit goes on from there at the next start.
//!
//! With no model chosen nothing is queued and nothing is logged: the library behaves as
//! before. A pass that failed (no key, the provider down) is not queued again before
//! [`FAILURE_PAUSE_MS`]. Logs hold codes and counts only, never a text.

pub mod pieces;

use std::sync::Arc;

use crate::jobs::{JobContext, JobError, JobHandler, SharedLibrary, lock};
use crate::providers::{self, ClientConfig, EMBEDDING_BATCH, ErrorKind, SecretStore};
use crate::storage::{
    EmbeddingModel, Id, Job, JobKind, JobState, Library, ModelTask, NearPiece, PieceId, PieceOwner,
    Result, VectorCoverage,
};

pub use pieces::{CutPiece, cut_owner, piece_texts};

/// Sources and items cut into pieces with the library locked once.
const CUT_BATCH: u32 = 20;

/// How long after a failed pass the next one may be queued: the reason (a key missing, a
/// provider down) rarely goes away in less, and the log says it once.
pub const FAILURE_PAUSE_MS: i64 = 15 * 60 * 1000;

/// Handler of [`JobKind::Embed`].
pub struct Embed {
    secrets: Arc<dyn SecretStore>,
    config: ClientConfig,
}

impl std::fmt::Debug for Embed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Embed")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// What one pass did, for the log: counts only.
#[derive(Debug, Default)]
struct Report {
    cut: u32,
    embedded: u32,
    unread: u32,
    deleted: u32,
}

/// How far the indexing of the library is, for Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexProgress {
    /// The model chosen for *Embeddings*.
    pub provider_id: Id,
    pub model_id: String,
    pub coverage: VectorCoverage,
    /// A pass is queued or running.
    pub active: bool,
    /// The code of the last pass's error, when it failed.
    pub error_code: Option<String>,
}

/// The vectors stored for the model `model_id` of `provider_id`, at the length they have;
/// at length 0, which no vector has, when it has none yet.
fn stored_model(library: &Library, provider_id: Id, model_id: &str) -> Result<EmbeddingModel> {
    let stored = library
        .embedding_models()?
        .into_iter()
        .find(|model| model.provider_id == provider_id && model.model_id == model_id);
    Ok(stored.unwrap_or(EmbeddingModel {
        provider_id,
        model_id: model_id.to_owned(),
        dimensions: 0,
    }))
}

/// How far the indexing is for the model chosen for *Embeddings*; `None` when none is.
pub fn progress(library: &Library) -> Result<Option<IndexProgress>> {
    let Some(choice) = library.task_model(ModelTask::Embeddings)? else {
        return Ok(None);
    };
    let model = stored_model(library, choice.provider_id, &choice.model_id)?;
    let coverage = library.vector_coverage(&model)?;
    let last = library.last_pass(JobKind::Embed)?;
    Ok(Some(IndexProgress {
        provider_id: choice.provider_id,
        model_id: choice.model_id,
        coverage,
        active: last.as_ref().is_some_and(Job::is_active),
        error_code: last
            .filter(|job| job.state == JobState::Failed)
            .and_then(|job| job.error_code),
    }))
}

/// The vectors the search for a question reads (decision N4): the chosen model's once
/// they cover the library; meanwhile those of the model chosen before, while its provider
/// is configured (its vectors go with it); otherwise none, and the search goes by words
/// only. None when no model is chosen for *Embeddings*.
pub fn search_model(library: &Library) -> Result<Option<EmbeddingModel>> {
    let Some(choice) = library.task_model(ModelTask::Embeddings)? else {
        return Ok(None);
    };
    let mut models = library.embedding_models()?;
    if let Some(chosen) = models
        .iter()
        .position(|m| m.provider_id == choice.provider_id && m.model_id == choice.model_id)
    {
        let chosen = models.swap_remove(chosen);
        if library.vector_coverage(&chosen)?.complete() {
            return Ok(Some(chosen));
        }
    }
    // The vectors of another model, the one with the most first.
    Ok(models.into_iter().next())
}

/// The search of a question by meaning (#432): what it needs to embed the question with
/// the model whose vectors serve ([`search_model`]).
pub struct Meaning {
    secrets: Arc<dyn SecretStore>,
    config: ClientConfig,
}

impl std::fmt::Debug for Meaning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Meaning")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl Meaning {
    pub fn new(secrets: Arc<dyn SecretStore>, config: ClientConfig) -> Self {
        Self { secrets, config }
    }

    /// The pieces nearest `text`, nearest first, at most [`MAX_NEAR`](crate::answer::gather::MAX_NEAR); `None` when the
    /// search goes by words only: no model chosen for *Embeddings*, its vectors not ready
    /// and none of a model before, or the question could not be embedded (its code is
    /// logged, never the question). The library is locked to read, never during the call;
    /// the call's usage is recorded as any task's.
    pub fn near(&self, library: &SharedLibrary, text: &str) -> Option<Vec<NearPiece>> {
        let prepared = {
            let library = lock(library);
            search_model(&library).map(|model| {
                model.map(|model| {
                    let client = providers::model_client(
                        &library,
                        self.secrets.as_ref(),
                        ModelTask::Embeddings,
                        model.provider_id,
                        &model.model_id,
                        self.config.clone(),
                    );
                    (model, client)
                })
            })
        };
        let (model, client) = match prepared {
            Ok(Some(prepared)) => prepared,
            Ok(None) => return None,
            Err(err) => {
                crate::diagnostic!("WARN", "search by meaning: {}", err.code());
                return None;
            }
        };
        let client = match client {
            Ok(client) => client.recording_usage(Arc::clone(library)),
            Err(err) => {
                crate::diagnostic!("WARN", "search by meaning: {}", err.code());
                return None;
            }
        };
        let vector = match client.embed(&[text.to_owned()]) {
            Ok(mut vectors) => vectors.pop()?,
            Err(err) => {
                crate::diagnostic!("WARN", "search by meaning: {}", err.code());
                return None;
            }
        };
        match lock(library).nearest_pieces(&model, &vector, crate::answer::gather::MAX_NEAR as u32)
        {
            Ok(near) => Some(near),
            Err(err) => {
                // A model whose vectors changed length meanwhile, a broken table.
                crate::diagnostic!("WARN", "search by meaning: {}", err.code());
                None
            }
        }
    }
}

impl Embed {
    pub fn new(secrets: Arc<dyn SecretStore>, config: ClientConfig) -> Self {
        Self { secrets, config }
    }

    /// Whether a pass should be queued now: a model chosen, nothing else to do in the
    /// queue, no meeting being recorded, no pass failed in the last [`FAILURE_PAUSE_MS`],
    /// and work to do ([`Library::embedding_work`]).
    pub fn due(library: &Library) -> Result<bool> {
        let Some(choice) = library.task_model(ModelTask::Embeddings)? else {
            return Ok(false);
        };
        if library.is_busy()? {
            return Ok(false);
        }
        if let Some(last) = library.last_pass(JobKind::Embed)?
            && last.state == JobState::Failed
            && last
                .finished_at
                .is_some_and(|at| library.now() - at < FAILURE_PAUSE_MS)
        {
            return Ok(false);
        }
        library.embedding_work(choice.provider_id, &choice.model_id)
    }

    fn attempt(&self, job: &Job, ctx: &JobContext) -> std::result::Result<(), JobError> {
        let client = providers::task_client(
            &ctx.library(),
            self.secrets.as_ref(),
            ModelTask::Embeddings,
            self.config.clone(),
        );
        let client = match client {
            Ok(client) => client.recording_usage(ctx.shared_library()),
            // The choice was cleared since the pass was queued: nothing to do.
            Err(err) if err.kind == ErrorKind::NoModelForTask => return Ok(()),
            Err(err) => return Err(err.into()),
        };
        let mut model = stored_model(&ctx.library(), client.provider.id, &client.model.model_id)?;
        let mut report = Report::default();
        // Rounds where nothing could be embedded: a piece that cannot be read is cut
        // again, and if that does not help either the pass stops rather than spin.
        let mut idle_rounds = 0;
        let outcome = loop {
            if ctx.should_stop() {
                break Err(JobError::stopped());
            }
            if ctx.library().other_work_waits(job.id)? {
                break Ok(());
            }
            self.cut_stale(ctx, &mut report)?;
            let (pieces, texts) = {
                let library = ctx.library();
                let pieces = library.pieces_without_vector(&model, EMBEDDING_BATCH as u32)?;
                let texts = piece_texts(&library, &pieces)?;
                (pieces, texts)
            };
            if pieces.is_empty() {
                break Ok(());
            }
            let mut ids: Vec<PieceId> = Vec::new();
            let mut batch: Vec<String> = Vec::new();
            let mut unread: Vec<PieceOwner> = Vec::new();
            for (piece, text) in pieces.iter().zip(texts) {
                match text {
                    Some(text) => {
                        ids.push(piece.id);
                        batch.push(text);
                    }
                    None => unread.push(piece.owner),
                }
            }
            if !unread.is_empty() {
                let mut library = ctx.library();
                for owner in &unread {
                    library.mark_stale(*owner)?;
                }
                report.unread += unread.len() as u32;
            }
            if batch.is_empty() {
                idle_rounds += 1;
                if idle_rounds > 1 {
                    break Ok(());
                }
                continue;
            }
            idle_rounds = 0;
            // The call, with the library unlocked.
            let vectors = client.embed(&batch)?;
            let mut library = ctx.library();
            if !ctx.still_running(&library)? {
                break Err(JobError::stopped());
            }
            if let Some(length) = vectors.first().map(Vec::len) {
                model.dimensions = u32::try_from(length).unwrap_or(u32::MAX);
            }
            // Only the pieces still as they were read: one cut again meanwhile has
            // another row, or another hash.
            let current = library.pieces(&ids)?;
            let stored: Vec<(PieceId, Vec<f32>)> = ids
                .into_iter()
                .zip(vectors)
                .filter(|(id, _)| {
                    let read = pieces.iter().find(|piece| piece.id == *id);
                    current.iter().any(|now| Some(now) == read)
                })
                .collect();
            report.embedded += stored.len() as u32;
            library.store_vectors(&model, &stored)?;
            let coverage = library.vector_coverage(&model)?;
            drop(library);
            if coverage.pieces > 0 {
                ctx.progress(coverage.embedded as f32 / coverage.pieces as f32);
            }
        };
        if outcome.is_ok() {
            let mut library = ctx.library();
            // Also when the chosen model has no vector because nothing is left to search
            // (everything indexed is in the trash): the vectors of the others are work
            // for `due`, and a pass that left them would be queued again without end.
            if library.vector_coverage(&model)?.complete() {
                report.deleted = library.delete_other_vectors(&model)?;
            }
        }
        crate::diagnostic!(
            "INFO",
            "embed: {} sources and items cut, {} pieces embedded, {} not read, {} vectors of other models deleted",
            report.cut,
            report.embedded,
            report.unread,
            report.deleted,
        );
        outcome
    }

    /// Cuts into pieces every source and item whose text was written, [`CUT_BATCH`] with
    /// the library locked at a time.
    fn cut_stale(
        &self,
        ctx: &JobContext,
        report: &mut Report,
    ) -> std::result::Result<(), JobError> {
        loop {
            if ctx.should_stop() {
                return Err(JobError::stopped());
            }
            let mut library = ctx.library();
            let owners = library.stale_owners(CUT_BATCH)?;
            if owners.is_empty() {
                return Ok(());
            }
            for owner in owners {
                let cut = cut_owner(&library, owner)?;
                let pieces: Vec<_> = cut.into_iter().map(|cut| cut.piece).collect();
                library.transaction(|library| {
                    library.replace_pieces(owner, &pieces)?;
                    library.forget_stale(owner)
                })?;
                report.cut += 1;
            }
        }
    }
}

impl JobHandler for Embed {
    fn kind(&self) -> JobKind {
        JobKind::Embed
    }

    fn run(&self, job: &Job, ctx: &JobContext) -> std::result::Result<(), JobError> {
        self.attempt(job, ctx)
    }

    fn pass_when_idle(&self, library: &Library) -> Result<bool> {
        Self::due(library)
    }
}
