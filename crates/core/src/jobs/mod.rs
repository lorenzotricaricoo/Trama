//! Background work: the runner that executes queued jobs and reports their progress.
//!
//! Jobs are stored by the library ([`crate::storage::Job`]), so they survive a restart.
//! The [`Runner`] owns one worker thread that claims due jobs, hands each one to the
//! [`JobHandler`] registered for its kind, and records the outcome. Every state change and
//! progress step goes to an [`EventSink`]: the desktop shell forwards them to the
//! frontend as events, the tests collect them.
//!
//! Jobs run one at a time: transcription uses the whole machine, and the others are short.
//!
//! Some jobs are not asked for by anyone but fall due with time, like deleting the audio
//! the retention setting no longer keeps: the runner asks each handler which sources are
//! due ([`JobHandler::due`]) when it starts, every [`SWEEP_INTERVAL_MS`] after that, and
//! when told to ([`Runner::request_sweep`]), and queues a job for each. A kind with no
//! target, like the curator's `maintain` pass, is asked instead whether a pass is due
//! ([`JobHandler::pass_due`]); there is never more than one queued or running.
//!
//! Other work fills the time the queue is idle, like the curator's backlog of sources
//! recorded before it (#87): whenever no job is due, the runner asks each handler for one
//! more target ([`JobHandler::when_idle`]) and queues it. Anything queued meanwhile, like
//! a meeting just recorded, goes first.

mod delete_audio;
mod transcribe;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub use delete_audio::DeleteAudio;
pub use transcribe::Transcribe;

use crate::storage::{
    DAY_MS, Id, JOB_ERROR_BUDGET_EXCEEDED, JOB_ERROR_SOURCE_IN_TRASH, Job, JobKind, JobState,
    Library, Result, StorageError, Timestamp, month_start,
};

/// The library shared by the runner and the app.
pub type SharedLibrary = Arc<Mutex<Library>>;

/// Locks the library, even if a handler panicked while holding it: the database stays
/// consistent because every change runs in a transaction.
pub fn lock(library: &SharedLibrary) -> MutexGuard<'_, Library> {
    library.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Error codes set by the runner itself.
pub mod error_code {
    /// A handler panicked; a bug.
    pub const PANICKED: &str = "panicked";
    /// The runner could not store the outcome of a job.
    pub const STORAGE: &str = "storage";
}

/// Longest the worker sleeps without checking the queue, in case a wake-up is missed.
const IDLE_WAIT: Duration = Duration::from_secs(30);

/// When [`EventSink::idle_day`] fails: tried again after this the first time, in library
/// time, then after [`IDLE_DAY_BACKOFF_MS`] until it works.
pub const IDLE_DAY_RETRY_MS: i64 = 30 * 1000;
/// When [`EventSink::idle_day`] fails again: an hour, so that a purge that keeps failing
/// is tried, and logged, once an hour rather than every 30 seconds.
pub const IDLE_DAY_BACKOFF_MS: i64 = 60 * 60 * 1000;

/// When the next [`EventSink::idle_day`] is due after one that went through (`true`) or
/// failed, given how many failed in a row before it.
fn next_idle_day(now: Timestamp, success: bool, failed_before: u32) -> Timestamp {
    let after = match (success, failed_before) {
        (true, _) => DAY_MS,
        (false, 0) => IDLE_DAY_RETRY_MS,
        (false, _) => IDLE_DAY_BACKOFF_MS,
    };
    now.saturating_add(after)
}

/// How often the runner asks the handlers which sources are due, in library time.
pub const SWEEP_INTERVAL_MS: i64 = 15 * 60 * 1000;

/// Why an attempt failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobError {
    /// Stable code the interface translates, for example `"model_missing"`.
    pub code: String,
    /// Technical detail for diagnostics; not shown as is.
    pub detail: String,
    /// Whether trying again later may succeed (a busy resource, a network error).
    pub retryable: bool,
    /// Set when the job should wait in the queue until then instead of failing, without
    /// counting the attempt: something outside it must change first, like the monthly
    /// budget ([`Library::pause_job`]).
    pub resume_at: Option<Timestamp>,
}

impl JobError {
    /// An error worth retrying later.
    pub fn retryable(code: &str, detail: impl ToString) -> Self {
        Self {
            code: code.to_owned(),
            detail: detail.to_string(),
            retryable: true,
            resume_at: None,
        }
    }

    /// An error that retrying won't fix.
    pub fn permanent(code: &str, detail: impl ToString) -> Self {
        Self {
            code: code.to_owned(),
            detail: detail.to_string(),
            retryable: false,
            resume_at: None,
        }
    }

    /// The same error, but the job pauses until `at` instead of failing.
    pub fn paused_until(mut self, at: Timestamp) -> Self {
        self.resume_at = Some(at);
        self
    }

    /// The handler stopped because [`JobContext::should_stop`] said so.
    pub fn stopped() -> Self {
        Self::retryable("stopped", "")
    }
}

impl From<StorageError> for JobError {
    fn from(err: StorageError) -> Self {
        Self::retryable(error_code::STORAGE, err)
    }
}

/// Executes the jobs of one kind.
pub trait JobHandler: Send + Sync {
    /// The kind of job this handler runs.
    fn kind(&self) -> JobKind;

    /// Runs one attempt. Long work reports progress through `ctx` and returns
    /// [`JobError::stopped`] soon after [`JobContext::should_stop`] becomes true.
    fn run(&self, job: &Job, ctx: &JobContext) -> std::result::Result<(), JobError>;

    /// Sources that need this kind of job now without anyone asking, for example the
    /// meetings whose audio the retention setting says to delete. The runner queues a job
    /// for each (see the module documentation). Sources with a job of this kind already
    /// queued or running are best left out. None by default.
    fn due(&self, library: &Library) -> Result<Vec<Id>> {
        let _ = library;
        Ok(Vec::new())
    }

    /// For a kind with no target (the `maintain` pass): whether a pass should be queued
    /// now. The runner asks at every sweep and queues it ([`Library::enqueue_pass`]),
    /// never more than one at a time. Never by default.
    fn pass_due(&self, library: &Library) -> Result<bool> {
        let _ = library;
        Ok(false)
    }

    /// One target to work on when the queue has nothing else due, for background work
    /// that must not hold up the rest, like the curator's backlog. The runner queues it
    /// and asks again once the queue is idle again, so it should return `None` while its
    /// previous one is still queued or running. It may record what it needs to tell its
    /// work apart later. None by default.
    fn when_idle(&self, library: &mut Library) -> Result<Option<Id>> {
        let _ = library;
        Ok(None)
    }
}

/// A change worth telling the interface about.
#[derive(Debug, Clone, PartialEq)]
pub struct JobEvent {
    /// The job as stored after the change.
    pub job: Job,
    /// Progress of a running job, from 0 to 1, when known.
    pub progress: Option<f32>,
}

/// Receives job events, and runs the daily maintenance when the runner is idle.
pub trait EventSink: Send + Sync {
    /// Must not block: it is called for every change of a job, from the thread that runs
    /// it, between steps of the job.
    ///
    /// An event that reports a change stored in the library (queued, cancelled, done,
    /// failed, paused…) is sent before the library is unlocked, so the events of a job
    /// arrive in the order its changes were stored: a job queued and claimed at once is
    /// never said to be queued after it was said to run (#225). So it must not lock the
    /// library itself. Only the event that a job started (progress 0) and its progress
    /// are sent with the library unlocked.
    ///
    /// So one of those can still arrive just after the event that the job was cancelled
    /// (a cancel that lands between the runner's check and its send): a sink that keeps
    /// the state of each job ignores a job's start and progress once it was said to be
    /// cancelled, until it is said to be queued again, which only a retry does (#200).
    /// Progress is not sent once the job's flag is raised, which narrows that window.
    fn send(&self, event: JobEvent);
    /// Daily maintenance (the purge of the trash), when no job is due. Called on the
    /// worker thread, so no job runs meanwhile, and without the library lock, which it may
    /// take briefly; it may block on disk work, but must not wait for a job.
    ///
    /// At first idle, then a day of library time later (time the machine slept
    /// included), or at once if the clock was set back by more than that. Returns whether
    /// it went through: if not, it is tried again after [`IDLE_DAY_RETRY_MS`], then every
    /// [`IDLE_DAY_BACKOFF_MS`] until it does.
    fn idle_day(&self, _library: &SharedLibrary) -> bool {
        true
    }
}

impl<F: Fn(JobEvent) + Send + Sync> EventSink for F {
    fn send(&self, event: JobEvent) {
        self(event)
    }
}

/// What a handler can use while it runs.
pub struct JobContext {
    library: SharedLibrary,
    job: Job,
    events: Arc<dyn EventSink>,
    stop: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    last_percent: AtomicI32,
}

impl JobContext {
    /// The library. Don't hold the lock during long work: the app needs it too.
    pub fn library(&self) -> MutexGuard<'_, Library> {
        lock(&self.library)
    }

    /// The shared library itself, for work that locks it briefly on its own, such as
    /// recording the usage of each model call.
    pub fn shared_library(&self) -> SharedLibrary {
        Arc::clone(&self.library)
    }

    /// Reports progress, from 0 to 1. Only whole-percent changes are sent on, and none
    /// once the job is cancelled (see [`EventSink::send`]).
    pub fn progress(&self, fraction: f32) {
        if self.cancelled.load(Ordering::SeqCst) {
            return;
        }
        let fraction = if fraction.is_nan() {
            0.0
        } else {
            fraction.clamp(0.0, 1.0)
        };
        let percent = (fraction * 100.0).round() as i32;
        if self.last_percent.swap(percent, Ordering::Relaxed) != percent {
            self.events.send(JobEvent {
                job: self.job.clone(),
                progress: Some(fraction),
            });
        }
    }

    /// Queues a follow-up job (or returns the same one already queued) and tells the
    /// interface; for example the summary after a transcription. The worker picks it up
    /// once the current job is over.
    pub fn enqueue(&self, kind: JobKind, target_id: Id) -> Result<Job> {
        let mut library = self.library();
        let job = library.enqueue_job(kind, target_id)?;
        self.events.send(JobEvent {
            job: job.clone(),
            progress: None,
        });
        drop(library);
        Ok(job)
    }

    /// True when the app is stopping or the user cancelled the job.
    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.cancelled.load(Ordering::Relaxed)
    }

    /// Whether the job may still write what it did: not asked to stop, and still
    /// `running` in `library`, which the caller holds locked for the writes. The stored
    /// state covers a cancellation stored just before its flag is raised.
    pub fn still_running(&self, library: &Library) -> Result<bool> {
        Ok(!self.should_stop() && library.job(self.job.id)?.state == JobState::Running)
    }
}

struct Shared {
    library: SharedLibrary,
    handlers: Vec<Arc<dyn JobHandler>>,
    events: Arc<dyn EventSink>,
    stop: Arc<AtomicBool>,
    wake: Mutex<bool>,
    wake_signal: Condvar,
    /// Set by [`Runner::request_sweep`]: ask the handlers which sources are due.
    sweep: AtomicBool,
    /// The running job and its cancellation flag.
    current: Mutex<Option<(Id, Arc<AtomicBool>)>>,
    /// Who waits for the worker to be idle ([`Runner::wait_idle`]).
    idle: Idle,
}

/// The requests to be told when the worker is idle, and the last one it answered.
#[derive(Default)]
struct Idle {
    /// The number of the last request.
    asked: AtomicU64,
    /// The last request the worker found idle, read at the start of the pass that found
    /// nothing to do.
    answered: Mutex<u64>,
    signal: Condvar,
}

impl Shared {
    fn kinds(&self) -> Vec<JobKind> {
        self.handlers.iter().map(|h| h.kind()).collect()
    }

    fn handler(&self, kind: JobKind) -> Option<Arc<dyn JobHandler>> {
        self.handlers.iter().find(|h| h.kind() == kind).cloned()
    }

    fn emit(&self, job: Job, progress: Option<f32>) {
        self.events.send(JobEvent { job, progress });
    }

    /// Stores a change of a job with `change` and announces it before the library is
    /// unlocked (see [`EventSink::send`]), then wakes the worker. The event sent after the
    /// unlock, the worker could claim the job and say it runs first (#225).
    fn store_and_emit(&self, change: impl FnOnce(&mut Library) -> Result<Job>) -> Result<Job> {
        let mut library = lock(&self.library);
        let job = change(&mut library)?;
        self.emit(job.clone(), None);
        drop(library);
        self.notify();
        Ok(job)
    }

    fn notify(&self) {
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake_signal.notify_all();
    }

    /// Sleeps until notified, stopping, or `timeout`.
    fn wait(&self, timeout: Duration) {
        let mut woken = self.wake.lock().unwrap_or_else(PoisonError::into_inner);
        if !*woken && !self.stop.load(Ordering::SeqCst) {
            woken = self
                .wake_signal
                .wait_timeout(woken, timeout)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        *woken = false;
    }
}

/// Runs queued jobs on a worker thread until stopped.
pub struct Runner {
    shared: Arc<Shared>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for Runner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runner").finish_non_exhaustive()
    }
}

impl Runner {
    /// Starts the worker. Only jobs whose kind has a handler are claimed; the others wait
    /// in the queue for a build that can run them.
    pub fn start(
        library: SharedLibrary,
        handlers: Vec<Arc<dyn JobHandler>>,
        events: Arc<dyn EventSink>,
    ) -> Self {
        let shared = Arc::new(Shared {
            library,
            handlers,
            events,
            stop: Arc::new(AtomicBool::new(false)),
            wake: Mutex::new(false),
            wake_signal: Condvar::new(),
            sweep: AtomicBool::new(false),
            current: Mutex::new(None),
            idle: Idle::default(),
        });
        let worker = {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("trama-jobs".into())
                .spawn(move || work(&shared))
                .expect("the job worker thread starts")
        };
        Self {
            shared,
            worker: Mutex::new(Some(worker)),
        }
    }

    /// Queues a job (or returns the same one already queued) and wakes the worker.
    pub fn enqueue(&self, kind: JobKind, target_id: Id) -> Result<Job> {
        self.shared
            .store_and_emit(|library| library.enqueue_job(kind, target_id))
    }

    /// A recording stopped: marks its meeting `processing`, with its duration, and queues
    /// its transcription, in one transaction, then wakes the worker. Written in two steps,
    /// a crash between them left the meeting `processing` with no job (#199, B21). If the
    /// job cannot be queued, the status is not written either.
    pub fn finish_recording(&self, id: Id, duration_ms: i64) -> Result<Job> {
        self.shared.store_and_emit(|library| {
            library.transaction(|library| {
                library.set_meeting_status(
                    id,
                    crate::storage::MeetingStatus::Processing,
                    Some(duration_ms),
                )?;
                library.enqueue_job(JobKind::Transcribe, id)
            })
        })
    }

    /// Queues a pass with no target (or returns the one already queued) and wakes the
    /// worker.
    pub fn enqueue_pass(&self, kind: JobKind) -> Result<Job> {
        self.shared
            .store_and_emit(|library| library.enqueue_pass(kind))
    }

    /// Queues a failed or cancelled job again.
    pub fn retry(&self, id: Id) -> Result<Job> {
        self.shared.store_and_emit(|library| library.retry_job(id))
    }

    /// Cancels a job; if it is running, its handler is told to stop.
    pub fn cancel(&self, id: Id) -> Result<Job> {
        let mut library = lock(&self.shared.library);
        let job = library.cancel_job(id)?;
        if let Some((running, flag)) = &*self
            .shared
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            && *running == id
        {
            flag.store(true, Ordering::SeqCst);
        }
        self.shared.emit(job.clone(), None);
        // The curator reads a meeting after its summary, or once there will be none
        // (ADR 0009, "When it runs"): a cancelled summary, running or queued, is the
        // second case. The handler of a running one does not queue it once stopped, and
        // a queued one never runs (#200). It does not need the summary, so a failure to
        // queue it is only logged.
        if job.kind == JobKind::Summarize
            && let Some(meeting) = job.target_id
        {
            match library.enqueue_job(JobKind::Curate, meeting) {
                Ok(curate) => {
                    self.shared.emit(curate, None);
                    drop(library);
                    self.shared.notify();
                }
                Err(err) => crate::diagnostic!(
                    "WARN",
                    "cannot queue the curation of meeting {meeting}: {}",
                    err.code()
                ),
            }
        }
        Ok(job)
    }

    /// Tells the job `id` to stop if it is the one running, without storing anything for
    /// it: for a job whose row is gone because the library started over (#153). Its
    /// outcome is not stored either, as for a cancelled job.
    pub fn interrupt(&self, id: Id) {
        if let Some((running, flag)) = &*self
            .shared
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            && *running == id
        {
            flag.store(true, Ordering::SeqCst);
        }
    }

    /// Wakes the worker, for example after time moved on in a test.
    pub fn notify(&self) {
        self.shared.notify();
    }

    /// Asks the handlers which sources are due now instead of at the next sweep, for
    /// example after the retention setting changed.
    pub fn request_sweep(&self) {
        self.shared.sweep.store(true, Ordering::SeqCst);
        self.shared.notify();
    }

    /// Test support, not used by the app: waits until the worker has nothing due, so a
    /// test can check that something did not happen without sleeping. Returns once the
    /// worker went through a whole pass that started after this call (a sweep, when one
    /// was requested or is due, then claims and idle work) and found no job due now:
    /// everything queued before the call, and what it queued in turn, has run, and its
    /// events were sent. A job waiting for a later time (a retry, a pause) does not count,
    /// and neither does work a sweep that was not run would have queued. False if
    /// `timeout` passed first, or the runner is stopping.
    #[doc(hidden)]
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let idle = &self.shared.idle;
        let ticket = idle.asked.fetch_add(1, Ordering::SeqCst) + 1;
        // A worker asleep is woken for a new pass; one at work starts it after.
        self.shared.notify();
        let deadline = Instant::now() + timeout;
        let mut answered = idle.answered.lock().unwrap_or_else(PoisonError::into_inner);
        while *answered < ticket {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || self.shared.stop.load(Ordering::SeqCst) {
                return false;
            }
            answered = idle
                .signal
                .wait_timeout(answered, left.min(Duration::from_millis(100)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    /// Asks the running job to stop, waits for the worker to exit, and leaves unfinished
    /// jobs in the queue for the next start. Called automatically on drop.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.notify();
        let worker = self
            .worker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(worker) = worker {
            // A panic outside a handler is a bug; it has been reported on stderr already.
            let _ = worker.join();
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The worker loop.
fn work(shared: &Shared) {
    let kinds = shared.kinds();
    // The first sweep happens right away.
    let mut next_sweep: Option<Timestamp> = None;
    let mut next_idle: Option<Timestamp> = None;
    let mut idle_failures: u32 = 0;
    while !shared.stop.load(Ordering::SeqCst) {
        // Read before anything else: a pass that finds nothing due answers the requests
        // made before it started (`Runner::wait_idle`).
        let idle_asked = shared.idle.asked.load(Ordering::SeqCst);
        let now = lock(&shared.library).now();
        if shared.sweep.swap(false, Ordering::SeqCst) || next_sweep.is_none_or(|at| now >= at) {
            sweep(shared);
            next_sweep = Some(now.saturating_add(SWEEP_INTERVAL_MS));
        }
        // The claimed job becomes the current one before the library is unlocked: a
        // `cancel` or an `interrupt` made under the library lock (the library started
        // over, #153) then either finds it current or finds no row to claim.
        let claimed = {
            let mut library = lock(&shared.library);
            library.claim_job(&kinds).map(|claimed| {
                claimed.map(|job| {
                    let cancelled = Arc::new(AtomicBool::new(false));
                    *shared
                        .current
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) =
                        Some((job.id, Arc::clone(&cancelled)));
                    (job, cancelled)
                })
            })
        };
        match claimed {
            Ok(Some((job, cancelled))) => run(shared, job, cancelled),
            Ok(None) => {
                // Due, or further away than a day can make it: the clock was set back.
                if next_idle.is_none_or(|at| now >= at || at.saturating_sub(now) > DAY_MS) {
                    let success = shared.events.idle_day(&shared.library);
                    next_idle = Some(next_idle_day(now, success, idle_failures));
                    idle_failures = if success {
                        0
                    } else {
                        idle_failures.saturating_add(1)
                    };
                }
                if fill_idle_queue(shared) {
                    continue;
                }
                {
                    let mut answered = shared
                        .idle
                        .answered
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    *answered = (*answered).max(idle_asked);
                    shared.idle.signal.notify_all();
                }
                let wait = {
                    let library = lock(&shared.library);
                    let now = library.now();
                    let due = match library.next_job_due(&kinds) {
                        Ok(Some(due)) => due,
                        _ => i64::MAX,
                    };
                    let until = due.min(next_sweep.unwrap_or(now));
                    let ms = (until.saturating_sub(now)).clamp(0, IDLE_WAIT.as_millis() as i64);
                    Duration::from_millis(ms as u64)
                };
                shared.wait(wait);
            }
            Err(err) => {
                // The database is unusable; keep trying, but say so (principle A4).
                crate::diagnostic!("WARN", "cannot read the job queue: {}", err.code());
                shared.wait(IDLE_WAIT);
            }
        }
    }
}

/// Queues a job for every source a handler says is due.
fn sweep(shared: &Shared) {
    for handler in &shared.handlers {
        let kind = handler.kind();
        let name = kind.as_str();
        let due = handler.due(&lock(&shared.library));
        let due = match due {
            Ok(due) => due,
            Err(err) => {
                crate::diagnostic!(
                    "WARN",
                    "cannot tell which {name} jobs are due: {}",
                    err.code()
                );
                continue;
            }
        };
        for target in due {
            let mut library = lock(&shared.library);
            match library.enqueue_job(kind, target) {
                Ok(job) => {
                    crate::diagnostic!("INFO", "queued {name} job {} for source {target}", job.id);
                    shared.emit(job, None);
                }
                Err(err) => crate::diagnostic!(
                    "WARN",
                    "cannot queue {name} for source {target}: {}",
                    err.code()
                ),
            }
        }
        if kind.has_target() {
            continue;
        }
        let mut library = lock(&shared.library);
        let queued = match handler.pass_due(&library) {
            Ok(true) => Some(library.enqueue_pass(kind)),
            Ok(false) => None,
            Err(err) => Some(Err(err)),
        };
        match queued {
            Some(Ok(job)) => {
                crate::diagnostic!("INFO", "queued {name} job {}", job.id);
                shared.emit(job, None);
            }
            Some(Err(err)) => {
                crate::diagnostic!("WARN", "cannot queue a {name} pass: {}", err.code());
            }
            None => {}
        }
    }
}

/// Queues the work a handler does when nothing else is due ([`JobHandler::when_idle`]).
/// True when a job that can run now was queued.
fn fill_idle_queue(shared: &Shared) -> bool {
    for handler in &shared.handlers {
        let kind = handler.kind();
        let name = kind.as_str();
        let next = handler.when_idle(&mut lock(&shared.library));
        let target = match next {
            Ok(Some(target)) => target,
            Ok(None) => continue,
            Err(err) => {
                crate::diagnostic!(
                    "WARN",
                    "cannot tell which {name} job comes next: {}",
                    err.code()
                );
                continue;
            }
        };
        let mut library = lock(&shared.library);
        let now = library.now();
        let queued = library
            .enqueue_job(kind, target)
            .map(|job| (job.state == JobState::Queued && job.run_after <= now, job));
        match queued {
            Ok((due, job)) => {
                shared.emit(job, None);
                // A job already queued and not due yet would make the worker spin.
                if due {
                    return true;
                }
            }
            Err(err) => {
                crate::diagnostic!("WARN", "cannot queue {name} for {target}: {}", err.code());
            }
        }
    }
    false
}

/// Midnight UTC of the first day of the month after the one that contains `at`, when
/// the monthly budget starts again.
pub fn next_month(at: Timestamp) -> Timestamp {
    month_start(month_start(at).saturating_add(32 * DAY_MS))
}

/// Runs one attempt of a claimed job, already the current one with its `cancelled` flag,
/// and records the outcome.
fn run(shared: &Shared, job: Job, cancelled: Arc<AtomicBool>) {
    // Cancelled or interrupted since it was claimed: it is not run, and nothing is sent
    // or stored for it (a cancel stored and announced itself, with what its target
    // needs, `Library::cancel_job`; an interrupted job's row is gone). Read under the
    // library lock, which a start over holds while it interrupts: a job it interrupts is
    // seen here. A user's cancel raises the flag under that lock too, so one that lands
    // just after this read is caught by the check before the handler, or by the handler
    // itself.
    let skipped = {
        let _library = lock(&shared.library);
        cancelled.load(Ordering::SeqCst)
    };
    if skipped {
        *shared
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        return;
    }
    shared.emit(job.clone(), Some(0.0));

    let outcome = match shared.handler(job.kind) {
        // Cancelled or interrupted while it was said to start: the handler is not called,
        // so no provider either, and nothing is stored below. A cancel already stored
        // what its target needs (#222).
        _ if cancelled.load(Ordering::SeqCst) => Ok(()),
        Some(handler) => {
            let ctx = JobContext {
                library: Arc::clone(&shared.library),
                job: job.clone(),
                events: Arc::clone(&shared.events),
                stop: Arc::clone(&shared.stop),
                cancelled: Arc::clone(&cancelled),
                last_percent: AtomicI32::new(0),
            };
            catch_unwind(AssertUnwindSafe(|| handler.run(&job, &ctx))).unwrap_or_else(|panic| {
                let detail = panic
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_owned())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_default();
                Err(JobError::permanent(error_code::PANICKED, detail))
            })
        }
        // Not reachable: only kinds with a handler are claimed.
        None => Err(JobError::permanent("no_handler", job.kind.as_str())),
    };
    *shared
        .current
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = None;

    // The outcome is announced before the library is unlocked: a retry made right after
    // it is then said to be queued after the failure, not before (#225).
    let mut library = lock(&shared.library);
    if cancelled.load(Ordering::SeqCst) {
        // Cancelled by the user: already stored and announced.
        return;
    }
    let stored = match outcome {
        Ok(()) => library.finish_job(job.id),
        Err(_) if shared.stop.load(Ordering::SeqCst) => library.release_job(job.id),
        Err(JobError {
            code,
            detail,
            resume_at: Some(at),
            ..
        }) => library.pause_job(job.id, at, &code, &detail),
        // A call refused by the monthly budget: the job waits for the next month, or
        // for the budget to change (ADR 0009, "Models").
        Err(err) if err.code == JOB_ERROR_BUDGET_EXCEEDED => {
            let until = next_month(library.now());
            library.pause_job(job.id, until, &err.code, &err.detail)
        }
        Err(err) => library.fail_job(job.id, &err.code, &err.detail, err.retryable),
    };
    match stored {
        Ok(job) => {
            // A job that waits for its source in the trash is not a fault (#171).
            if job.error_code.as_deref() == Some(JOB_ERROR_SOURCE_IN_TRASH) {
                crate::diagnostic!(
                    "INFO",
                    "job {} ({}) waits for its source in the trash",
                    job.id,
                    job.kind.as_str()
                );
            } else if let Some(code) = &job.error_code {
                crate::diagnostic!(
                    "WARN",
                    "job {} ({}) {}: {code}",
                    job.id,
                    job.kind.as_str(),
                    job.state.as_str()
                );
            }
            shared.emit(job, None);
        }
        Err(err) => crate::diagnostic!(
            "WARN",
            "cannot store the outcome of job {}: {}",
            job.id,
            err.code()
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicU32;

    use super::*;

    struct Counted(Arc<AtomicU32>);

    impl JobHandler for Counted {
        fn kind(&self) -> JobKind {
            JobKind::Curate
        }

        fn run(&self, _: &Job, _: &JobContext) -> std::result::Result<(), JobError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    /// Runs a curation once `gate` opens, then queues a second one for the same kind of
    /// work, as a summary queues its curation.
    struct Gated {
        runs: Arc<AtomicU32>,
        gate: Arc<(Mutex<bool>, Condvar)>,
    }

    impl JobHandler for Gated {
        fn kind(&self) -> JobKind {
            JobKind::Curate
        }

        fn run(&self, job: &Job, ctx: &JobContext) -> std::result::Result<(), JobError> {
            let (open, signal) = &*self.gate;
            let mut open = open.lock().unwrap();
            while !*open {
                // A failed assertion drops the runner, which must not wait for the gate.
                if ctx.should_stop() {
                    return Err(JobError::stopped());
                }
                open = signal
                    .wait_timeout(open, Duration::from_millis(20))
                    .unwrap()
                    .0;
            }
            drop(open);
            if self.runs.fetch_add(1, Ordering::SeqCst) == 0 {
                let note = ctx.library().create_note("Next", "More words")?;
                ctx.enqueue(JobKind::Curate, note.id)?;
            }
            let _ = job;
            Ok(())
        }
    }

    /// `wait_idle` returns only once the job queued before it, and the job that one
    /// queued, have run; while a job is still running, it times out.
    #[test]
    fn wait_idle_waits_for_queued_work_and_what_it_queues() {
        let temp = tempfile::tempdir().unwrap();
        let mut library = Library::open(temp.path().join("Library")).unwrap();
        let note = library.create_note("Note", "Some words").unwrap();
        let library = Arc::new(Mutex::new(library));
        let runs = Arc::new(AtomicU32::new(0));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let runner = Runner::start(
            Arc::clone(&library),
            vec![Arc::new(Gated {
                runs: Arc::clone(&runs),
                gate: Arc::clone(&gate),
            })],
            Arc::new(|_: JobEvent| {}),
        );
        assert!(runner.wait_idle(Duration::from_secs(10)), "idle at first");

        runner.enqueue(JobKind::Curate, note.id).unwrap();
        assert!(
            !runner.wait_idle(Duration::from_millis(200)),
            "idle while a job waits at its gate"
        );
        assert_eq!(runs.load(Ordering::SeqCst), 0);

        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        assert!(runner.wait_idle(Duration::from_secs(10)));
        assert_eq!(runs.load(Ordering::SeqCst), 2);
        assert!(lock(&library).active_jobs().unwrap().is_empty());
        runner.stop();
        assert!(!runner.wait_idle(Duration::from_secs(10)), "stopped");
    }

    /// A job interrupted between its claim and its start (the library started over) is
    /// not run, and sends no event: not even that it started.
    #[test]
    fn a_job_interrupted_before_it_starts_sends_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let mut library = Library::open(temp.path().join("Library")).unwrap();
        let note = library.create_note("Note", "Some words").unwrap();
        library.enqueue_job(JobKind::Curate, note.id).unwrap();
        let job = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        let runs = Arc::new(AtomicU32::new(0));
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = {
            let events = Arc::clone(&events);
            move |event: JobEvent| events.lock().unwrap().push(event)
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let shared = Shared {
            library: Arc::new(Mutex::new(library)),
            handlers: vec![Arc::new(Counted(Arc::clone(&runs)))],
            events: Arc::new(sink),
            stop: Arc::new(AtomicBool::new(false)),
            wake: Mutex::new(false),
            wake_signal: Condvar::new(),
            sweep: AtomicBool::new(false),
            current: Mutex::new(Some((job.id, Arc::clone(&cancelled)))),
            idle: Idle::default(),
        };
        cancelled.store(true, Ordering::SeqCst);

        run(&shared, job.clone(), cancelled);

        assert_eq!(runs.load(Ordering::SeqCst), 0, "the handler ran");
        assert!(events.lock().unwrap().is_empty(), "{:?}", events.lock());
        assert!(shared.current.lock().unwrap().is_none());
        assert_eq!(
            lock(&shared.library).job(job.id).unwrap().state,
            JobState::Running
        );
    }
}
