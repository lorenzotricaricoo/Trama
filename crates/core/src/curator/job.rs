//! The `curate` job (ADR 0009, "When it runs"): the whole pipeline on one source.
//!
//! It runs on the current version of a source:
//!
//! - a **meeting**, after its summary (queued by the summary job, also when the summary
//!   fails for good);
//! - a **note**, once nobody has edited it for [`NOTE_VERSION_PAUSE_MS`]: the runner's
//!   sweep finds it ([`JobHandler::due`]) and the job seals its version first, so the
//!   text the curator read never changes;
//! - an **imported note** right away (the import queues it; its version is sealed).
//!
//! - a source recorded **before the curator** (a library upgraded from 0.1.0), once the
//!   user answered or skipped the phase 2 welcome or chose a model for `extraction`: one
//!   at a time, oldest first, when nothing else is due ([`JobHandler::when_idle`],
//!   [`Library::next_backlog_source`]);
//! - once that backlog is over, a source the curator read **before the backlog was
//!   over**, again, once ([`Library::backlog_reread_source`]): it may now close actions
//!   and update items of the older sources read after it;
//! - a source **restored from the trash**: a job queued, or claimed but not started
//!   reading, when the source went there waits with it and runs once it is restored
//!   (#171);
//! - a source **restored from the trash** that went there while the job read it, again
//!   ([`Library::restore`]; one restored by 0.2.0 when nothing else is due,
//!   [`Library::next_cut_short_source`]).
//!
//! A version already curated is not curated again, except by that pass; a new version
//! (a meeting transcribed again) is. Both are compared with the previous runs
//! ([`super::apply`]): what is found again is left as it is. Each run is a
//! `curation` row, `done` or `failed`. Model calls have the client's retries and record
//! their usage; a call refused by the monthly budget pauses the job until the next month
//! or until the budget changes (the runner does it for every job). Without a model for
//! the `extraction` task the job waits in the queue, with the error `no_model_for_task`,
//! until the user chooses one.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;

use super::apply::{self, EarlierItems, Input, Report};
use super::linking::{self, KnownItem};
use super::{
    Asker, KnownProject, PROMPT_VERSION, ReplyStore, SourceError, SourceText, curate_with,
};
use crate::jobs::{self, JobContext, JobError, JobHandler};
use crate::providers::{self, ClientConfig, ProviderError, SecretStore, TaskModelClient};
use crate::storage::{
    CurationState, Id, ItemFilter, ItemKind, ItemState, JOB_ERROR_NO_MODEL,
    JOB_ERROR_SOURCE_IN_TRASH, JOB_WAITS_FOR_USER, Job, JobKind, KeptReply, Library, ModelTask,
    NOTE_VERSION_PAUSE_MS, Result, SourceKind, StorageError, TargetKind, Timestamp, date_of,
};

/// Share of the progress bar taken by assignment, extraction and filter; linking and
/// applying take the rest.
const PIPELINE_SHARE: f32 = 0.85;

/// Handler for [`JobKind::Curate`].
pub struct Curate {
    secrets: Arc<dyn SecretStore>,
    config: ClientConfig,
    /// The offset of the user's time zone at a time, in minutes, for the dates the model
    /// reads.
    utc_offset_minutes: fn(Timestamp) -> i32,
    /// Called with the report of each run that ends done, for tests.
    reports: Option<ReportSink>,
}

/// Receives the report of a run, for tests.
type ReportSink = Arc<dyn Fn(&Report) + Send + Sync>;

impl std::fmt::Debug for Curate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Curate")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// The offset of this Mac's time zone at `at`, in minutes.
#[cfg(target_os = "macos")]
pub fn local_utc_offset_minutes(at: Timestamp) -> i32 {
    use objc2_foundation::{NSDate, NSTimeZone};
    let date = NSDate::dateWithTimeIntervalSince1970(at as f64 / 1000.0);
    let seconds = NSTimeZone::localTimeZone().secondsFromGMTForDate(&date);
    i32::try_from(seconds / 60).unwrap_or(0)
}

/// The offset of this computer's time zone at `at`, in minutes (0 if `at` is out of range).
#[cfg(not(target_os = "macos"))]
pub fn local_utc_offset_minutes(at: Timestamp) -> i32 {
    use chrono::{Local, Offset, TimeZone};
    Local
        .timestamp_millis_opt(at)
        .single()
        .map_or(0, |local| local.offset().fix().local_minus_utc() / 60)
}

/// Queues the curation of a source (for example an imported note), or returns the job
/// already queued.
pub fn enqueue(runner: &crate::jobs::Runner, source_id: Id) -> Result<Job> {
    runner.enqueue(JobKind::Curate, source_id)
}

/// Queues the curation of a meeting after its summary.
pub fn enqueue_after_summary(ctx: &JobContext, meeting_id: Id) -> Result<Job> {
    ctx.enqueue(JobKind::Curate, meeting_id)
}

/// What the job reads before the first model call.
struct Prepared {
    text: SourceText,
    version_id: Id,
    model: TaskModelClient,
    projects: Vec<KnownProject>,
    /// The real id of each project, by its id in the prompts.
    project_ids: HashMap<String, Id>,
    curation_id: Id,
}

impl Curate {
    pub fn new(secrets: Arc<dyn SecretStore>, config: ClientConfig) -> Self {
        Self {
            secrets,
            config,
            utc_offset_minutes: local_utc_offset_minutes,
            reports: None,
        }
    }

    /// The same handler with another time zone, for tests.
    pub fn with_utc_offset(mut self, utc_offset_minutes: fn(Timestamp) -> i32) -> Self {
        self.utc_offset_minutes = utc_offset_minutes;
        self
    }

    /// The same handler, handing the report of each run that ends done to `sink`, for
    /// tests.
    pub fn with_reports(mut self, sink: impl Fn(&Report) + Send + Sync + 'static) -> Self {
        self.reports = Some(Arc::new(sink));
        self
    }

    /// Reads the source and starts a curation row; `None` when there is nothing to do.
    fn prepare(&self, library: &mut Library, job: &Job) -> Result<Option<Prepared>, JobError> {
        let source_id = job.target()?;
        let source = library.source(source_id)?;
        if source.deleted_at.is_some() {
            // Trashed after the runner claimed the job, before it read anything (#171):
            // the job goes back in the queue, without counting the attempt, and waits
            // there with the source, as one still queued does ([`Library::claim_job`]).
            // Restored, the source is read by it, once; nothing is asked meanwhile.
            return Err(
                JobError::retryable(JOB_ERROR_SOURCE_IN_TRASH, "").paused_until(library.now())
            );
        }
        if source.kind == SourceKind::Note {
            let Some(version) = library.current_version(source_id)? else {
                return Ok(None);
            };
            if !version.is_sealed() {
                if library.now() - version.edited_at < NOTE_VERSION_PAUSE_MS {
                    // Still being written: the sweep queues it again once it is idle.
                    return Ok(None);
                }
                library.seal_current_version(source_id)?;
            }
        }
        let offset = (self.utc_offset_minutes)(source.occurred_at);
        let text = match SourceText::from_library(library, source_id, offset) {
            Ok(text) => text,
            // A meeting not transcribed yet, or a source without words.
            Err(SourceError::NoText(_) | SourceError::Empty(_)) => return Ok(None),
            Err(SourceError::Storage(err)) => return Err(err.into()),
        };
        let Some(version_id) = text.version_id else {
            return Ok(None);
        };
        if library
            .curations(version_id)?
            .iter()
            .any(|c| c.state == CurationState::Done)
            && !library.needs_backlog_reread(source_id)?
        {
            return Ok(None);
        }
        let model = providers::task_client(
            library,
            self.secrets.as_ref(),
            ModelTask::Extraction,
            self.config.clone(),
        )
        .map_err(wait_for_model)?;
        let mut projects = Vec::new();
        let mut project_ids = HashMap::new();
        for project in library.projects()? {
            if project.archived_at.is_some() {
                continue;
            }
            let id = format!("p{}", projects.len() + 1);
            let notes = library
                .curator_notes(TargetKind::Project, project.id)?
                .into_iter()
                .map(|n| n.text)
                .collect();
            project_ids.insert(id.clone(), project.id);
            projects.push(KnownProject {
                id,
                name: project.name,
                aliases: project.aliases,
                description: project.description,
                notes,
            });
        }
        let curation = library.start_curation(
            version_id,
            Some(job.id),
            &model.model.model_id,
            PROMPT_VERSION,
        )?;
        Ok(Some(Prepared {
            text,
            version_id,
            model,
            projects,
            project_ids,
            curation_id: curation.id,
        }))
    }

    fn attempt(&self, job: &Job, ctx: &JobContext) -> Result<(), JobError> {
        let Some(mut prepared) = self.prepare(&mut ctx.library(), job)? else {
            // The current version was read already, or there is nothing to read: what
            // is left is to place the items of a source with several projects (#335),
            // when it is due.
            super::placement::place(self.secrets.as_ref(), &self.config, job, ctx)?;
            return Ok(());
        };
        prepared.model = prepared.model.recording_usage(ctx.shared_library());
        // A run that wrote its changes was marked done with them, in one transaction.
        // Any other end, a panic included, leaves nothing of the run: it is marked
        // failed, so it never stays `running`.
        let halvings = Cell::new(0);
        let result = catch_unwind(AssertUnwindSafe(|| {
            self.run_pipeline(job, ctx, &prepared, &halvings)
        }));
        if !matches!(result, Ok(Ok(Some(_))))
            && let Err(err) = ctx
                .library()
                .finish_curation(prepared.curation_id, CurationState::Failed)
        {
            crate::diagnostic!(
                "WARN",
                "cannot finish curation {}: {}",
                prepared.curation_id,
                err.code()
            );
        }
        let result = result.unwrap_or_else(|panic| resume_unwind(panic));
        if let Err(err) = &result {
            crate::diagnostic!(
                "WARN",
                "curation of source {} wrote nothing ({}); {} replies asked again with a larger output limit, {} requests halved",
                job.target()?,
                err.code,
                prepared.model.client.raises(),
                halvings.get(),
            );
        }
        let Some(report) = result? else {
            // The source went to the trash while the model read it: nothing was written,
            // and the run does not count as done, so restoring the source queues it
            // again ([`Library::restore`]).
            crate::diagnostic!(
                "INFO",
                "source {} went to the trash while it was curated; nothing written",
                job.target()?
            );
            return Ok(());
        };
        crate::diagnostic!(
            "INFO",
            "curated source {}: {} changes, {} doubts, {} items found again, {} kept, {} reworded, {} taken back, {} left to the user, {} doubts obsolete, {} already open about a change the user declined, {} known items left out of linking for lack of room, {} replies asked again with a larger output limit, {} requests halved, {} copies folded ({} of another kind), {} folded by the copies step ({} of another kind, {} proposed, {} refused{})",
            job.target()?,
            report.applied,
            report.doubts,
            report.unchanged,
            report.kept,
            report.reworded,
            report.retracted,
            report.refused,
            report.obsolete,
            report.already_open,
            report.known_left_out,
            report.raises,
            report.halvings,
            report.folded.total(),
            report.folded.other_kind,
            report.copies.folded.total(),
            report.copies.folded.other_kind,
            report.copies.proposed,
            report.copies.refused,
            match &report.copies.skipped {
                None => String::new(),
                Some(skipped) => format!(", skipped: {}", skipped.as_str()),
            },
        );
        if let Some(sink) = &self.reports {
            sink(&report);
        }
        ctx.progress(1.0);
        Ok(())
    }

    /// Runs the model steps and applies what they found; `None` when the source went to
    /// the trash meanwhile, and nothing was written.
    fn run_pipeline(
        &self,
        job: &Job,
        ctx: &JobContext,
        prepared: &Prepared,
        halvings: &Cell<u32>,
    ) -> Result<Option<Report>, JobError> {
        let source_id = job.target()?;
        // The replies paid for by an earlier run of this version that did not finish are
        // used again, and the new ones kept, until a run ends done (#174).
        let replies = KeptReplies {
            ctx,
            version_id: prepared.version_id,
            curation_id: prepared.curation_id,
        };
        let asker = Asker {
            model: &prepared.model,
            replies: &replies,
            halvings,
        };
        let mut curation = curate_with(
            &asker,
            &prepared.text,
            &prepared.projects,
            &|f| ctx.progress(f * PIPELINE_SHARE),
            &|| ctx.should_stop(),
        )?;
        // The copies the fold left, found by the model and checked (#235). An item an
        // earlier run recorded, or one the user undid, is never folded away: those items
        // are read only when the step is about to call, and when they cannot be read the
        // step leaves the fold's result, as a failed or cut call does.
        if curation.parts > 1 {
            let names: Vec<String> = prepared.projects.iter().map(|p| p.name.clone()).collect();
            let earlier = |candidates: &[super::ProposedItem]| {
                let earlier = EarlierItems::of(&ctx.library(), source_id, &prepared.text).ok()?;
                Some(candidates.iter().map(|c| earlier.find(c)).collect())
            };
            super::copies::fold_copies(
                &asker,
                &prepared.text,
                &mut curation,
                &names,
                &earlier,
                &|| ctx.should_stop(),
            )?;
        } else {
            curation.copies.skipped = Some(super::copies::Skipped::OnePart);
        }

        let (known, notes) = {
            let library = ctx.library();
            let mut projects: Vec<Id> = library
                .assignments(source_id)?
                .into_iter()
                .map(|a| a.project_id)
                .collect();
            for proposal in &curation.assignment.projects {
                if let Some(&id) = prepared.project_ids.get(&proposal.project_id)
                    && !projects.contains(&id)
                {
                    projects.push(id);
                }
            }
            let occurred_at = library.source(source_id)?.occurred_at;
            known_items(
                &library,
                source_id,
                occurred_at,
                &projects,
                &curation,
                self.utc_offset_minutes,
            )?
        };
        if ctx.should_stop() {
            return Err(JobError::stopped());
        }
        let linked = linking::link(&asker, &prepared.text, &curation, &known, &notes, &|| {
            ctx.should_stop()
        })?;
        ctx.progress(0.95);

        let mut library = ctx.library();
        // Cancelled, or the app stopping: write nothing.
        if !ctx.still_running(&library)? {
            return Err(JobError::stopped());
        }
        // Trashed while the model read it: trashing hid what existed then, so writing now
        // would show knowledge from a source in the trash. Checked under the same lock
        // as the writes.
        if library.source(source_id)?.deleted_at.is_some() {
            return Ok(None);
        }
        // Everything the run writes, and the run marked done, or nothing: an error or a
        // panic in the middle leaves no partial knowledge. The usage of the calls was
        // recorded as they were made, outside it, and stays: it was paid for.
        let input = Input {
            source_id,
            version_id: prepared.version_id,
            curation_id: prepared.curation_id,
            model: &prepared.model.model.model_id,
            projects: &prepared.project_ids,
            curation: &curation,
            known: &known,
            links: &linked.links,
            text: &prepared.text,
        };
        let mut report = library.transaction(|library| -> Result<Report, JobError> {
            let report = apply::apply(library, &input).map_err(apply_error)?;
            library
                .finish_curation(prepared.curation_id, CurationState::Done)
                .map_err(apply_error)?;
            // A source it leaves with several projects, whose items to place it all
            // created (its extraction chose no project for them), is not read again to
            // place them until those change; items found again are read (#335).
            library
                .record_placement_after_curation(
                    source_id,
                    prepared.curation_id,
                    &prepared.model.model.model_id,
                )
                .map_err(apply_error)?;
            Ok(report)
        })?;
        report.known_left_out = linked.known_left_out;
        report.raises = prepared.model.client.raises();
        // The curation's and linking's.
        report.halvings = halvings.get();
        report.folded = curation.folded;
        report.copies = curation.copies.clone();
        Ok(Some(report))
    }
}

/// The decisions in force and open actions of `projects` that come from other sources,
/// oldest first, and the user's notes about the projects, people and items involved.
/// Their dates are those of the user's time zone, as in the header of the source.
///
/// Items first said in a source that took place after this one (`occurred_at`) are left
/// out: a source never closes an action or replaces a decision that did not exist yet.
/// That happens when an older source is curated after a newer one, like the backlog of
/// sources recorded before the curator, read while new meetings go first (#87).
fn known_items(
    library: &Library,
    source_id: Id,
    occurred_at: Timestamp,
    projects: &[Id],
    curation: &super::Curation,
    utc_offset_minutes: fn(Timestamp) -> i32,
) -> Result<(Vec<KnownItem>, Vec<String>)> {
    let date_of = |at: Timestamp| date_of(at, utc_offset_minutes(at));
    let own: HashSet<Id> = library
        .items_from_source(source_id)?
        .into_iter()
        .map(|item| item.id)
        .collect();
    let me = library.me()?.id;
    let mut names: HashMap<Id, String> = HashMap::new();
    // The date of each version's source, and when it took place.
    let mut dates: HashMap<Id, (String, Timestamp)> = HashMap::new();
    let mut seen = HashSet::new();
    let mut known = Vec::new();
    let mut notes = Vec::new();
    for &project in projects {
        notes.extend(
            library
                .curator_notes(TargetKind::Project, project)?
                .into_iter()
                .map(|n| n.text),
        );
        for (kind, state) in [
            (ItemKind::Decision, ItemState::Active),
            (ItemKind::Action, ItemState::Open),
        ] {
            let filter = ItemFilter {
                project_id: Some(project),
                kind: Some(kind),
                state: Some(state),
                ..ItemFilter::default()
            };
            for entry in library.items(&filter)? {
                let item = entry.item;
                if own.contains(&item.id) || !seen.insert(item.id) {
                    continue;
                }
                let owner = match item.owner_id {
                    Some(id) if id == me => Some(super::labels::ME.to_owned()),
                    Some(id) => Some(match names.get(&id) {
                        Some(name) => name.clone(),
                        None => {
                            let name = library.person(id)?.name;
                            names.insert(id, name.clone());
                            name
                        }
                    }),
                    None => None,
                };
                // The date of the source the item was first said in.
                let first = entry
                    .evidence
                    .iter()
                    .find(|e| e.role == crate::storage::EvidenceRole::Opened)
                    .or(entry.evidence.first());
                let date = match first {
                    Some(evidence) => {
                        let (date, said_at) = match dates.get(&evidence.version_id) {
                            Some(known) => known.clone(),
                            None => {
                                let version = library.version(evidence.version_id)?;
                                let source = library.source(version.source_id)?;
                                let known = (date_of(source.occurred_at), source.occurred_at);
                                dates.insert(evidence.version_id, known.clone());
                                known
                            }
                        };
                        if said_at > occurred_at {
                            continue;
                        }
                        date
                    }
                    None => date_of(item.created_at),
                };
                notes.extend(
                    library
                        .curator_notes(TargetKind::Item, item.id)?
                        .into_iter()
                        .map(|n| n.text),
                );
                known.push((
                    item.created_at,
                    KnownItem {
                        id: item.id,
                        kind: item.kind,
                        text: item.text,
                        owner,
                        due_on: item.due_on,
                        project_id: item.project_id,
                        date,
                    },
                ));
            }
        }
    }
    known.sort_by_key(|(created, _)| *created);
    // Notes about the people the source names, when they are known by that name.
    let names: HashSet<String> = curation
        .people
        .iter()
        .map(|p| super::fold_name(&p.name))
        .collect();
    for person in library.people()? {
        let mut all = vec![person.name.clone()];
        all.extend(person.aliases.iter().cloned());
        if all.iter().any(|n| names.contains(&super::fold_name(n))) {
            notes.extend(
                library
                    .curator_notes(TargetKind::Person, person.id)?
                    .into_iter()
                    .map(|n| n.text),
            );
        }
    }
    let mut seen_notes = HashSet::new();
    notes.retain(|note| seen_notes.insert(note.clone()));
    Ok((known.into_iter().map(|(_, item)| item).collect(), notes))
}

/// The replies kept in the library for the runs of one version (#174). A failure to read
/// or keep one is logged, without the reply, and the request is asked: reading and
/// keeping replies saves money, it never stops a run. (Deleting them is part of the
/// step that deletes them: a failure there fails that step.)
struct KeptReplies<'a> {
    ctx: &'a JobContext,
    version_id: Id,
    curation_id: Id,
}

impl ReplyStore for KeptReplies<'_> {
    fn get(&self, key: &str) -> Option<KeptReply> {
        match self.ctx.library().kept_curation_reply(self.version_id, key) {
            Ok(reply) => reply,
            Err(err) => {
                crate::diagnostic!(
                    "WARN",
                    "cannot read the replies kept for curation {}: {}",
                    self.curation_id,
                    err.code()
                );
                None
            }
        }
    }

    fn put(&self, key: &str, reply: &KeptReply) {
        if let Err(err) = self
            .ctx
            .library()
            .keep_curation_reply(self.curation_id, key, reply)
        {
            crate::diagnostic!(
                "WARN",
                "cannot keep a reply of curation {}: {}",
                self.curation_id,
                err.code()
            );
        }
    }
}

/// A storage error while applying a run, as the job's error. One that will happen again
/// on the same run fails the job for good: a broken invariant (`Invalid`), a damaged value
/// (`Corrupt`) or a broken constraint, since every retry would reuse the same replies and
/// fail the same way. The others (a busy database, a disk error, a record
/// gone meanwhile) are retried, as any storage error.
fn apply_error(err: StorageError) -> JobError {
    let lasting = match &err {
        StorageError::Invalid(_) | StorageError::Corrupt(_) => true,
        StorageError::Sqlite(rusqlite::Error::SqliteFailure(failure, _)) => {
            failure.code == rusqlite::ErrorCode::ConstraintViolation
        }
        _ => false,
    };
    if lasting {
        JobError::permanent(jobs::error_code::STORAGE, err)
    } else {
        err.into()
    }
}

/// Without a model for `extraction` the source waits in the queue instead of failing,
/// until the user chooses one (#91): the processing indicator says why it waits, and the
/// job runs as soon as a model is set ([`Library::set_task_model`]).
pub(super) fn wait_for_model(err: ProviderError) -> JobError {
    let waits = err.code() == JOB_ERROR_NO_MODEL;
    let err = JobError::from(err);
    if waits {
        err.paused_until(JOB_WAITS_FOR_USER)
    } else {
        err
    }
}

impl JobHandler for Curate {
    fn kind(&self) -> JobKind {
        JobKind::Curate
    }

    /// A bad reply the client already asked again for, and the curator read again in
    /// halves where it could, fails the job for good: the retry would reuse the replies
    /// kept before it and ask the same request again, most likely with the same result.
    /// Those replies stay kept, so a retry by the user pays only for what failed (#342).
    fn run(&self, job: &Job, ctx: &JobContext) -> Result<(), JobError> {
        self.attempt(job, ctx)
            .map_err(providers::bad_content_is_final)
    }

    /// Notes nobody has edited for [`NOTE_VERSION_PAUSE_MS`] whose version is still open,
    /// and the sources with several projects whose items are to place (#335,
    /// [`Library::sources_to_place`]).
    fn due(&self, library: &Library) -> Result<Vec<Id>> {
        let mut due = library.idle_open_notes(library.now() - NOTE_VERSION_PAUSE_MS)?;
        for source in library.sources_to_place()? {
            if !due.contains(&source) {
                due.push(source);
            }
        }
        Ok(due)
    }

    /// The next source of the backlog, the sources recorded before the curator (#87):
    /// one at a time, oldest first, when nothing else is due. Then a source whose read
    /// the trash cut short, restored before restoring queued it again (#154). Once the
    /// backlog is over, the next source read before it was over, to read again (#117).
    fn when_idle(&self, library: &mut Library) -> Result<Option<Id>> {
        if let Some(next) = library.next_backlog_source()? {
            return Ok(Some(next));
        }
        if let Some(next) = library.next_cut_short_source()? {
            return Ok(Some(next));
        }
        library.start_backlog_reread()?;
        library.backlog_reread_source()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sqlite(code: std::os::raw::c_int) -> StorageError {
        StorageError::Sqlite(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(code),
            None,
        ))
    }

    #[test]
    fn the_local_offset_is_a_real_time_zone_offset() {
        // 2026-01-15 and 2026-07-15, either side of daylight saving time.
        for at in [1_768_478_400_000, 1_784_116_800_000] {
            let minutes = local_utc_offset_minutes(at);
            assert!((-12 * 60..=14 * 60).contains(&minutes), "{minutes}");
            assert_eq!(minutes % 15, 0, "{minutes}");
        }
    }

    #[test]
    fn a_storage_error_that_would_repeat_fails_the_run_for_good() {
        for lasting in [
            StorageError::Invalid("a new item is created with its id"),
            StorageError::Corrupt("bad value".into()),
            sqlite(rusqlite::ffi::SQLITE_CONSTRAINT),
        ] {
            let err = apply_error(lasting);
            assert!(!err.retryable, "{err:?}");
            assert_eq!(err.code, jobs::error_code::STORAGE);
        }
        for passing in [
            sqlite(rusqlite::ffi::SQLITE_BUSY),
            sqlite(rusqlite::ffi::SQLITE_IOERR),
            sqlite(rusqlite::ffi::SQLITE_FULL),
            StorageError::not_found("item", "x"),
        ] {
            let err = apply_error(passing);
            assert!(err.retryable, "{err:?}");
            assert_eq!(err.code, jobs::error_code::STORAGE);
        }
    }
}
