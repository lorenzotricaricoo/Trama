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
