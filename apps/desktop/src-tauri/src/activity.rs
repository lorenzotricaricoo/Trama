//! What Trama is doing in the background: the recording and the meetings being transcribed
//! or summarized. The menu bar item shows it, quitting asks for confirmation while it
//! lasts, and the computer does not go to sleep while recording or processing: on macOS
//! `caffeinate` holds an idle-sleep assertion for as long as it runs, on Windows a thread
//! of Trama holds `SetThreadExecutionState` (`awake`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use tauri::{AppHandle, Manager, Runtime};
use trama_core::storage::{
    Id, JOB_ERROR_BUDGET_EXCEEDED, JOB_ERROR_SOURCE_IN_TRASH, Job, JobKind, JobState,
};

/// A meeting being transcribed or summarized.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Processing {
    pub kind: JobKind,
    pub target_id: Id,
    pub running: bool,
    /// Waiting to try again after a failure: it is not about to run.
    pub retrying: bool,
    /// Paused by the monthly budget: it waits for the next month or a new budget, and
    /// resumes at the next start without loss. The menu shows it as waiting.
    pub paused: bool,
    /// From 0 to 1, while running, when known.
    pub progress: Option<f32>,
}

/// The recording and the processing jobs, by job id (oldest first).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub recording: bool,
    pub jobs: BTreeMap<Id, Processing>,
    /// Jobs said to be cancelled, until they are queued again (retried). The runner
    /// announces the start and the progress of a job without the library lock, so one
    /// of them can arrive just after the cancel (#200): it must not bring the job back,
    /// or quitting would ask, and the Mac stay awake, for a job that no longer runs.
    pub cancelled: BTreeSet<Id>,
}

/// What keeps quitting from being silent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    Recording,
    Processing,
}

/// What a change did to the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    None,
    /// Only the progress of a running job moved.
    Progress,
    /// Something to rebuild the menu for.
    Structure,
}

impl State {
    /// Takes in a job change.
    pub fn apply_job(&mut self, job: &Job, progress: Option<f32>) -> Change {
        let Some(target_id) = job
            .target_id
            .filter(|_| matches!(job.kind, JobKind::Transcribe | JobKind::Summarize))
        else {
            return Change::None;
        };
        match job.state {
            JobState::Cancelled => {
                self.cancelled.insert(job.id);
            }
            // Only a retry queues a cancelled job again.
            JobState::Queued => {
                self.cancelled.remove(&job.id);
            }
            JobState::Running if self.cancelled.contains(&job.id) => return Change::None,
            _ => {}
        }
        // A job waiting for its source to leave the trash is not work to do (#171, #200).
        let active = match job.state {
            JobState::Running => true,
            JobState::Queued => job.error_code.as_deref() != Some(JOB_ERROR_SOURCE_IN_TRASH),
            _ => false,
        };
        if !active {
            return if self.jobs.remove(&job.id).is_some() {
                Change::Structure
            } else {
                Change::None
            };
        }
        let running = job.state == JobState::Running;
        let paused = job.state == JobState::Queued
            && job.error_code.as_deref() == Some(JOB_ERROR_BUDGET_EXCEEDED);
        let next = Processing {
            kind: job.kind,
            target_id,
            running,
            // A pause outranks an earlier failure: a job that failed once, ran again and
            // was then paused by the budget waits for the month, it is not about to retry.
            retrying: job.state == JobState::Queued && job.attempts > 0 && !paused,
            paused,
            progress: if running { progress } else { None },
        };
        match self.jobs.insert(job.id, next) {
            Some(before)
                if Processing {
                    progress: next.progress,
                    ..before
                } == next =>
            {
                if before.progress == next.progress {
                    Change::None
                } else {
                    Change::Progress
                }
            }
            _ => Change::Structure,
        }
    }

    /// Whether the Mac must stay awake: recording, or a meeting being processed now.
    pub fn keeps_awake(&self) -> bool {
        self.recording || self.jobs.values().any(|job| job.running)
    }

    /// What quitting would interrupt: the recording first, then a meeting being processed
    /// or about to be. A job waiting to retry, or paused by the budget, resumes at the next
    /// start without loss.
    pub fn busy(&self) -> Option<Busy> {
        if self.recording {
            Some(Busy::Recording)
        } else if self.jobs.values().any(|job| !job.retrying && !job.paused) {
            Some(Busy::Processing)
        } else {
            None
        }
    }
}

/// A progress from 0 to 1 in whole percent, never 100 before the end.
pub fn percent(progress: f32) -> u32 {
    // Clamped to 0..=99 first, so the cast cannot truncate.
    (progress.clamp(0.0, 0.99) * 100.0).floor() as u32
}

/// The state and what keeps the computer awake.
#[derive(Default)]
pub struct Activity {
    state: Mutex<State>,
    awake: Mutex<Option<Awake>>,
}

impl Activity {
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts or stops what prevents idle sleep: `caffeinate` on macOS, which ends with
    /// Trama (`-w`) even after a crash; on Windows a thread of Trama, whose hold ends with
    /// it.
    fn keep_awake(&self, on: bool) {
        let mut awake = self.awake.lock().unwrap_or_else(PoisonError::into_inner);
        match (on, awake.take()) {
            (true, None) => match stay_awake() {
                Ok(held) => *awake = held,
                Err(_) => trama_core::diagnostic!("WARN", "cannot keep the computer awake"),
            },
            (false, Some(held)) => let_sleep(held),
            (_, held) => *awake = held,
        }
    }

    /// Whether something keeps the computer awake now.
    #[cfg(test)]
    fn is_kept_awake(&self) -> bool {
        self.awake
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }
}

/// What keeps the computer awake while it is held: `caffeinate` on macOS.
#[cfg(target_os = "macos")]
type Awake = std::process::Child;

/// Starts `caffeinate`, which holds the sleep assertion until it is killed or Trama ends.
#[cfg(target_os = "macos")]
fn stay_awake() -> std::io::Result<Option<Awake>> {
    std::process::Command::new("/usr/bin/caffeinate")
        .args(["-i", "-w", &std::process::id().to_string()])
        .spawn()
        .map(Some)
}

/// Stops `caffeinate`.
#[cfg(target_os = "macos")]
fn let_sleep(mut child: Awake) {
    if child.kill().is_err() {
        trama_core::diagnostic!("WARN", "cannot let the Mac sleep again");
    }
    let _ = child.wait();
}

/// What keeps the computer awake while it is held: on Windows, the thread that holds the
/// execution state.
#[cfg(windows)]
type Awake = awake::Hold;

/// Starts the thread that keeps Windows from idle sleep.
#[cfg(windows)]
fn stay_awake() -> std::io::Result<Option<Awake>> {
    awake::Hold::start().map(Some)
}

/// Ends the thread: Windows may sleep again.
#[cfg(windows)]
fn let_sleep(held: Awake) {
    if held.release().is_err() {
        trama_core::diagnostic!("WARN", "cannot let the computer sleep again");
    }
}

/// Nothing keeps the computer awake on other systems.
#[cfg(not(any(target_os = "macos", windows)))]
type Awake = std::convert::Infallible;

#[cfg(not(any(target_os = "macos", windows)))]
fn stay_awake() -> std::io::Result<Option<Awake>> {
    Ok(None)
}

#[cfg(not(any(target_os = "macos", windows)))]
fn let_sleep(held: Awake) {
    match held {}
}

/// Windows keeps the computer from idle sleep while a thread has said it needs it
/// (`SetThreadExecutionState` with `ES_SYSTEM_REQUIRED | ES_CONTINUOUS`), until the same
/// thread says it no longer does or ends. So a thread of its own holds it: it says so,
/// waits until it is released, and says it no longer needs it. It is a thread of Trama,
/// not a process: it cannot outlive the app, and a crash ends the hold with it. The
/// display may still turn off (`ES_DISPLAY_REQUIRED` is not asked), as with `caffeinate
/// -i` on macOS.
#[cfg(windows)]
mod awake {
    use std::io;
    use std::sync::mpsc;
    use std::thread::JoinHandle;

    use windows_sys::Win32::System::Power::{
        ES_CONTINUOUS, ES_SYSTEM_REQUIRED, EXECUTION_STATE, SetThreadExecutionState,
    };

    /// What the thread asks for while it holds.
    const HELD: EXECUTION_STATE = ES_CONTINUOUS | ES_SYSTEM_REQUIRED;

    /// The holding thread: dropping the sender, or [`Hold::release`], ends it.
    pub struct Hold {
        release: mpsc::Sender<()>,
        thread: JoinHandle<bool>,
    }

    impl Hold {
        /// Starts the thread and waits until it holds the state; an error if Windows
        /// refused it.
        pub fn start() -> io::Result<Self> {
            let (release, released) = mpsc::channel::<()>();
            let (held, holding) = mpsc::channel();
            let thread = std::thread::Builder::new()
                .name("keep-awake".into())
                .spawn(move || {
                    let _ = held.send(set_state(HELD).is_some());
                    // Until released, or the `Hold` dropped.
                    let _ = released.recv();
                    // Windows answers the state the thread had: still the one it asked for.
                    set_state(ES_CONTINUOUS) == Some(HELD)
                })?;
            if holding.recv() == Ok(true) {
                Ok(Self { release, thread })
            } else {
                drop(release);
                let _ = thread.join();
                Err(io::Error::other("Windows did not keep the computer awake"))
            }
        }

        /// Ends the hold and waits for the thread; an error unless Windows says the
        /// thread held the state until then.
        pub fn release(self) -> io::Result<()> {
            drop(self.release);
            match self.thread.join() {
                Ok(true) => Ok(()),
                _ => Err(io::Error::other("Windows may not sleep again")),
            }
        }
    }

    /// Sets the execution state of the calling thread; the one it had before, `None` when
    /// Windows refused.
    #[allow(unsafe_code)]
    fn set_state(flags: EXECUTION_STATE) -> Option<EXECUTION_STATE> {
        // SAFETY: `SetThreadExecutionState` takes its flags by value, reads and writes no
        // memory of the caller and only changes the state of the calling thread; it
        // answers 0 when it fails.
        let before = unsafe { SetThreadExecutionState(flags) };
        (before != 0).then_some(before)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Windows says the thread held `ES_SYSTEM_REQUIRED | ES_CONTINUOUS` until it was
        /// released, twice in a row.
        #[test]
        fn the_thread_holds_the_state_until_released() {
            for _ in 0..2 {
                Hold::start().unwrap().release().unwrap();
            }
        }
    }
}

/// Follows a change: the sleep assertion, then the menu bar item.
fn changed<R: Runtime>(app: &AppHandle<R>, change: Change) {
    let activity = app.state::<Activity>();
    let awake = activity.state().keeps_awake();
    activity.keep_awake(awake);
    match change {
        Change::None => {}
        Change::Progress => crate::tray::progress(app),
        Change::Structure => crate::tray::refresh(app),
    }
}

/// Takes in a job event.
pub fn on_job<R: Runtime>(app: &AppHandle<R>, job: &Job, progress: Option<f32>) {
    let Some(activity) = app.try_state::<Activity>() else {
        return;
    };
    let change = activity.state().apply_job(job, progress);
    if change != Change::None {
        changed(app, change);
    }
}

/// Takes in the jobs already queued at start.
pub fn seed<R: Runtime>(app: &AppHandle<R>, jobs: &[Job]) {
    let activity = app.state::<Activity>();
    let mut changed_any = false;
    for job in jobs {
        changed_any |= activity.state().apply_job(job, None) != Change::None;
    }
    if changed_any {
        changed(app, Change::Structure);
    }
}

/// Takes in the start or the end of a recording.
pub fn set_recording<R: Runtime>(app: &AppHandle<R>, recording: bool) {
    let Some(activity) = app.try_state::<Activity>() else {
        return;
    };
    let before = std::mem::replace(&mut activity.state().recording, recording);
    if before != recording {
        changed(app, Change::Structure);
    }
}

/// Lets the computer sleep again when Trama quits.
pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    if let Some(activity) = app.try_state::<Activity>() {
        activity.keep_awake(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(kind: JobKind, state: JobState, attempts: u32) -> Job {
        Job {
            id: Id::now_v7(),
            kind,
            target_id: Some(Id::now_v7()),
            state,
            attempts,
            max_attempts: 5,
            run_after: 0,
            error_code: None,
            error_detail: None,
            created_at: 0,
            updated_at: 0,
            finished_at: None,
        }
    }

    #[test]
    fn processing_follows_the_jobs() {
        let mut state = State::default();
        let mut transcribe = job(JobKind::Transcribe, JobState::Queued, 0);
        assert_eq!(state.apply_job(&transcribe, None), Change::Structure);
        assert_eq!(state.busy(), Some(Busy::Processing));
        // Queued, not running yet: the Mac may still sleep.
        assert!(!state.keeps_awake());

        transcribe.state = JobState::Running;
        transcribe.attempts = 1;
        assert_eq!(state.apply_job(&transcribe, None), Change::Structure);
        assert!(state.keeps_awake());
        assert_eq!(state.apply_job(&transcribe, Some(0.42)), Change::Progress);
        assert_eq!(state.apply_job(&transcribe, Some(0.42)), Change::None);

        transcribe.state = JobState::Done;
        assert_eq!(state.apply_job(&transcribe, None), Change::Structure);
        assert_eq!(state, State::default());
        assert_eq!(state.busy(), None);
        // Gone already: nothing changes.
        assert_eq!(state.apply_job(&transcribe, None), Change::None);
    }

    /// #200: the start or the progress of a job that arrives after its cancel does not
    /// bring it back; once retried, it counts again.
    #[test]
    fn a_cancelled_job_does_not_ask_before_quitting() {
        let mut state = State::default();
        let mut transcribe = job(JobKind::Transcribe, JobState::Running, 1);
        state.apply_job(&transcribe, Some(0.3));
        assert_eq!(state.busy(), Some(Busy::Processing));

        transcribe.state = JobState::Cancelled;
        assert_eq!(state.apply_job(&transcribe, None), Change::Structure);
        assert_eq!(state.busy(), None);
        transcribe.state = JobState::Running;
        assert_eq!(state.apply_job(&transcribe, Some(0.0)), Change::None);
        assert_eq!(state.apply_job(&transcribe, Some(0.4)), Change::None);
        assert_eq!(state.busy(), None);
        assert!(!state.keeps_awake());

        // Retried: queued again, then running.
        transcribe.state = JobState::Queued;
        transcribe.attempts = 0;
        state.apply_job(&transcribe, None);
        assert_eq!(state.busy(), Some(Busy::Processing));
        transcribe.state = JobState::Running;
        transcribe.attempts = 1;
        assert_eq!(state.apply_job(&transcribe, Some(0.0)), Change::Structure);
        assert!(state.keeps_awake());
    }

    #[test]
    fn a_job_retried_on_a_source_in_the_trash_does_not_ask_before_quitting() {
        let mut state = State::default();
        let mut transcribe = job(JobKind::Transcribe, JobState::Queued, 0);
        transcribe.error_code = Some(JOB_ERROR_SOURCE_IN_TRASH.into());
        assert_eq!(state.apply_job(&transcribe, None), Change::None);
        assert_eq!(state.busy(), None);
        assert!(!state.keeps_awake());
    }

    #[test]
    fn other_jobs_are_not_processing() {
        let mut state = State::default();
        let delete = job(JobKind::DeleteAudio, JobState::Running, 1);
        assert_eq!(state.apply_job(&delete, None), Change::None);
        assert!(state.jobs.is_empty());
    }

    #[test]
    fn a_job_waiting_to_retry_does_not_ask_before_quitting() {
        let mut state = State::default();
        let summary = job(JobKind::Summarize, JobState::Queued, 2);
        state.apply_job(&summary, None);
        assert_eq!(state.busy(), None);
        assert!(!state.keeps_awake());
    }

    #[test]
    fn a_budget_paused_summary_does_not_ask_before_quitting() {
        let mut state = State::default();
        let mut summary = job(JobKind::Summarize, JobState::Queued, 0);
        summary.error_code = Some(JOB_ERROR_BUDGET_EXCEEDED.into());
        summary.run_after = 100;
        state.apply_job(&summary, None);
        assert_eq!(state.busy(), None);
        // Waiting, not retrying: the menu says so (see `tray.rs`).
        let shown = state.jobs[&summary.id];
        assert!(shown.paused && !shown.retrying);
        summary.state = JobState::Running;
        state.apply_job(&summary, None);
        assert_eq!(state.busy(), Some(Busy::Processing));
    }

    #[test]
    fn the_recording_comes_first() {
        let mut state = State {
            recording: true,
            ..State::default()
        };
        state.apply_job(&job(JobKind::Transcribe, JobState::Running, 1), None);
        assert_eq!(state.busy(), Some(Busy::Recording));
        assert!(state.keeps_awake());
    }

    /// The hold starts once, however often it is asked, and ends when nothing needs it.
    /// On Windows this holds the real execution state for a moment.
    #[test]
    fn the_computer_is_kept_awake_only_while_needed() {
        let activity = Activity::default();
        let held = cfg!(any(target_os = "macos", windows));
        activity.keep_awake(true);
        assert_eq!(activity.is_kept_awake(), held);
        activity.keep_awake(true);
        assert_eq!(activity.is_kept_awake(), held);
        activity.keep_awake(false);
        assert!(!activity.is_kept_awake());
        activity.keep_awake(false);
        assert!(!activity.is_kept_awake());
        // Again after a release.
        activity.keep_awake(true);
        assert_eq!(activity.is_kept_awake(), held);
        activity.keep_awake(false);
        assert!(!activity.is_kept_awake());
    }

    /// Keeps the computer awake as a recording does, for `TRAMA_AWAKE_SECONDS` (30 by
    /// default), to look at it from outside: on Windows `powercfg /requests` (as an
    /// administrator) lists this test's executable under SYSTEM. Run with
    /// `cargo test -p trama-desktop --lib hold_awake -- --ignored --nocapture`.
    #[test]
    #[ignore = "a check by hand"]
    fn hold_awake_to_look_from_outside() {
        let seconds = std::env::var("TRAMA_AWAKE_SECONDS")
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(30);
        let activity = Activity::default();
        activity.state().recording = true;
        activity.keep_awake(activity.state().keeps_awake());
        println!("kept awake: {}", activity.is_kept_awake());
        std::thread::sleep(std::time::Duration::from_secs(seconds));
        activity.state().recording = false;
        activity.keep_awake(activity.state().keeps_awake());
        println!("kept awake: {}", activity.is_kept_awake());
    }

    #[test]
    fn percent_is_whole_and_never_100_early() {
        assert_eq!(percent(0.0), 0);
        assert_eq!(percent(0.625), 62);
        assert_eq!(percent(1.0), 99);
        assert_eq!(percent(-1.0), 0);
        assert_eq!(percent(f32::NAN), 0);
    }
}
