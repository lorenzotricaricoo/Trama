//! The `write_page` job: a new version of a stale page (ADR 0009, "Pages").
//!
//! Changes queue it, debounced ([`crate::storage::PAGE_WRITE_DELAY_MS`]); the runner's
//! sweep queues the stale pages left without a job ([`JobHandler::due`]), at start and
//! every [`crate::jobs::SWEEP_INTERVAL_MS`], and with them a page whose write failed or
//! was cancelled, after a delay and a few times only ([`Library::pages_to_write`], #380).
//!
//! - Without a model for the `page_writing` task the job does nothing and the page stays
//!   stale: it is written once a model is chosen. Nothing fails.
//! - A page whose subject is gone, or the user's own page, is not written.
//! - The stale mark is taken off when the job reads the page, and put back if it fails, so
//!   a change made while it runs is written by the next run.
//! - Only the sections whose facts changed are written; the others are copied. When
//!   nothing changed, no version is added.
//! - A written page whose facts are all gone (every item removed) gets an empty version,
//!   without a model call; the versions before it stay in its history. After it, the
//!   page is planned against the latest version that says something, so facts back from
//!   the trash copy their old sections, again without a model call.
//! - A section the reply leaves without a cited sentence is left out of the version. When
//!   no section is left, no version is added and the job fails for good
//!   (`degenerate_output`): the page stays stale, and the sweep tries it again later, a
//!   few times, then leaves it alone until a change touches it again
//!   ([`Library::pages_to_write`]).
//! - A bad reply (not the JSON asked for, or citing only ids it was not given) is asked
//!   again once ([`PAGE_CONTENT_ATTEMPTS`]); then the job fails for good, without the
//!   job's own retries ([`providers::bad_content_is_final`]): each would pay again.

use std::sync::Arc;

use super::input::{self, BuiltInput};
use super::{
    PAGE_CONTENT_ATTEMPTS, PAGE_PROMPT_VERSION, Plan, Previous, compose, only, parse_body, plan,
};
use crate::jobs::{JobContext, JobError, JobHandler};
use crate::providers::{self, ClientConfig, ErrorKind, SecretStore, TaskModelClient, error_code};
use crate::storage::{Id, Job, JobKind, Library, ModelTask, NewPageVersion, Result, Timestamp};

/// The language the pages are written in: the app's interface language.
pub type Language = Arc<dyn Fn() -> String + Send + Sync>;

/// Handler for [`JobKind::WritePage`].
pub struct WritePage {
    secrets: Arc<dyn SecretStore>,
    config: ClientConfig,
    language: Language,
    /// The offset of the user's time zone at a time, in minutes, for the dates the model
    /// reads.
    utc_offset_minutes: fn(Timestamp) -> i32,
}

impl std::fmt::Debug for WritePage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WritePage")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// What the job read before calling the model.
struct Prepared {
    model: TaskModelClient,
    built: BuiltInput,
    /// The latest version with something to say.
    previous: Option<Previous>,
    /// Whether the latest version is empty, written when every fact was gone.
    emptied: bool,
    plan: Plan,
    language: String,
    stale_since: Timestamp,
}

impl WritePage {
    pub fn new(secrets: Arc<dyn SecretStore>, config: ClientConfig, language: Language) -> Self {
        let mut config = config;
        config.retry.content_attempts = config.retry.content_attempts.min(PAGE_CONTENT_ATTEMPTS);
        Self {
            secrets,
            config,
            language,
            utc_offset_minutes: crate::curator::job::local_utc_offset_minutes,
        }
    }

    /// The same handler with another time zone, for tests.
    pub fn with_utc_offset(mut self, utc_offset_minutes: fn(Timestamp) -> i32) -> Self {
        self.utc_offset_minutes = utc_offset_minutes;
        self
    }

    /// Reads the page; `None` when there is nothing to write.
    fn prepare(&self, library: &mut Library, page_id: Id) -> Result<Option<Prepared>, JobError> {
        let Ok(page) = library.page(page_id) else {
            return Ok(None);
        };
        let model = match providers::task_client(
            library,
            self.secrets.as_ref(),
            ModelTask::PageWriting,
            self.config.clone(),
        ) {
            Ok(model) => model,
            // No page writer: the page waits, still stale, for one to be chosen.
            Err(err) if err.kind == ErrorKind::NoModelForTask => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        let now = library.now();
        let stale_since = library.take_page_stale(page_id)?.unwrap_or(now);
        let Some(built) = input::build(library, &page, self.utc_offset_minutes)? else {
            return Ok(None);
        };
        // Planned against the latest version that says something: after an empty one
        // (every fact gone), the facts back from the trash copy their old sections.
        let mut latest = library.latest_page_version(page_id)?;
        let emptied = latest.as_ref().is_some_and(|v| v.body.is_empty());
        if emptied {
            latest = library
                .page_versions(page_id)?
                .into_iter()
                .find(|v| !v.body.is_empty());
        }
        let previous = latest.map(|version| Previous {
            language: version.language,
            sections: parse_body(&version.body),
            fingerprints: version.sections,
        });
        let language = (self.language)();
        let plan = plan(&built.input, previous.as_ref(), &language);
        Ok(Some(Prepared {
            model,
            built,
            previous,
            emptied,
            plan,
            language,
            stale_since,
        }))
    }

    fn attempt(&self, job: &Job, ctx: &JobContext, prepared: Prepared) -> Result<(), JobError> {
        let Prepared {
            model,
            built,
            previous,
            emptied,
            plan,
            language,
            ..
        } = prepared;
        let page_id = job.target()?;
        let nothing_to_say = plan.copied.is_empty() && plan.rewrite.is_empty();
        // After an empty version, the same facts as the version before it are news.
        if (!emptied && plan.unchanged(previous.as_ref())) || (emptied && nothing_to_say) {
            return Ok(());
        }
        let model_id = model.model.model_id.clone();
        if nothing_to_say {
            // Nothing left to say (every item removed): an empty version, without asking
            // the model, so the page no longer says what is gone; its history stays (B20).
            // A page never written has nothing to replace.
            if previous.is_none() {
                return Ok(());
            }
            let version = NewPageVersion {
                body: String::new(),
                language,
                model: model_id,
                prompt_version: PAGE_PROMPT_VERSION.to_owned(),
                sections: Default::default(),
                citations: Vec::new(),
            };
            let mut library = ctx.library();
            if !ctx.still_running(&library)? {
                return Err(JobError::stopped());
            }
            let stored = library.add_page_version(page_id, &version)?;
            crate::diagnostic!(
                "INFO",
                "wrote version {} of page {page_id}: empty, nothing left to say",
                stored.number
            );
            return Ok(());
        }
        let written = if plan.rewrite.is_empty() {
            super::Written::default()
        } else {
            let model = model.recording_usage(ctx.shared_library());
            ctx.progress(0.1);
            super::write_sections(&model, &only(&built.input, &plan.rewrite), &language)?
        };
        if ctx.should_stop() {
            return Err(JobError::stopped());
        }
        let cite = |id: &str| built.citations.get(id).copied();
        let sections = compose(&built.input, previous.as_ref(), &plan, &written, &cite);
        if sections.is_empty() {
            // Not a passing failure: the same facts would get the same reply.
            return Err(JobError::permanent(
                error_code::DEGENERATE_OUTPUT,
                format!(
                    "no section with a cited sentence: {}",
                    plan.rewrite.join(", ")
                ),
            ));
        }
        let left_out: Vec<&str> = plan
            .rewrite
            .iter()
            .filter(|key| !sections.iter().any(|s| &s.key == *key))
            .map(String::as_str)
            .collect();
        let mut fingerprints = plan.fingerprints.clone();
        fingerprints.retain(|key, _| sections.iter().any(|s| &s.key == key));
        if !emptied
            && previous.as_ref().is_some_and(|p| {
                p.language == language && p.sections == sections && p.fingerprints == fingerprints
            })
        {
            // The sections asked for were all left out again: nothing new to say.
            return Ok(());
        }
        let version = NewPageVersion {
            body: super::render_body(&sections),
            language,
            model: model_id,
            prompt_version: PAGE_PROMPT_VERSION.to_owned(),
            sections: fingerprints,
            citations: super::citations_of(&sections),
        };
        let mut library = ctx.library();
        if !ctx.still_running(&library)? {
            return Err(JobError::stopped());
        }
        let stored = library.add_page_version(page_id, &version)?;
        crate::diagnostic!(
            "INFO",
            "wrote version {} of page {page_id}: {} sections written, {} copied, {} left out without a citation, {} sentences dropped",
            stored.number,
            plan.rewrite.len() - left_out.len(),
            plan.copied.len(),
            left_out.len(),
            written.dropped,
        );
        Ok(())
    }
}

impl JobHandler for WritePage {
    fn kind(&self) -> JobKind {
        JobKind::WritePage
    }

    fn run(&self, job: &Job, ctx: &JobContext) -> Result<(), JobError> {
        let page_id = job.target()?;
        let Some(prepared) = self.prepare(&mut ctx.library(), page_id)? else {
            return Ok(());
        };
        let stale_since = prepared.stale_since;
        let result = self
            .attempt(job, ctx, prepared)
            .map_err(providers::bad_content_is_final);
        if result.is_err()
            && let Err(err) = ctx.library().restore_page_stale(page_id, stale_since)
        {
            crate::diagnostic!(
                "WARN",
                "cannot mark page {page_id} stale again: {}",
                err.code()
            );
        }
        ctx.progress(1.0);
        result
    }

    /// Stale pages without a job, once a page writer is chosen; with them the pages whose
    /// write failed or was cancelled, when their next try is due.
    fn due(&self, library: &Library) -> Result<Vec<Id>> {
        library.pages_to_write()
    }
}
