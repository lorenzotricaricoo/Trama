//! The idle maintenance the runner triggers: outside the lock, backing off, and the clock set back.

use super::*;

struct IdleEvents(std::sync::mpsc::Sender<(Timestamp, bool)>);

impl EventSink for IdleEvents {
    fn send(&self, _event: JobEvent) {}

    fn idle_day(&self, library: &SharedLibrary) -> bool {
        let result = match library.try_lock() {
            Ok(library) => (library.now(), true),
            Err(_) => (0, false),
        };
        let _ = self.0.send(result);
        true
    }
}

#[test]
fn idle_day_runs_outside_the_lock_after_wall_time_advances() {
    let (_dir, clock, library) = common::library();
    let library = Arc::new(Mutex::new(library));
    let (tx, rx) = channel();
    let runner = Runner::start(Arc::clone(&library), vec![], Arc::new(IdleEvents(tx)));

    let (first, first_unlocked) = rx.recv_timeout(PATIENCE).unwrap();
    assert_eq!(first, ManualClock::START);
    assert!(
        first_unlocked,
        "the idle callback must run outside the library lock"
    );

    clock.advance(DAY + 1);
    runner.request_sweep();
    let (second, second_unlocked) = rx.recv_timeout(PATIENCE).unwrap();
    assert_eq!(second, ManualClock::START + DAY + 1);
    assert!(
        second_unlocked,
        "the daily callback must run outside the library lock"
    );

    runner.stop();
}

/// Idle maintenance that fails until `works` is set, and says when it ran.
struct FailingIdle {
    ran: std::sync::mpsc::Sender<Timestamp>,
    works: Arc<AtomicBool>,
}

impl EventSink for FailingIdle {
    fn send(&self, _event: JobEvent) {}

    fn idle_day(&self, library: &SharedLibrary) -> bool {
        // Whether it works is decided before saying it ran: a test that sets `works` once
        // it hears of a run changes the next run, never this one. Read after the send, a
        // test that set it at once could turn this failed run into a success, and the
        // next run would then be a day away instead of an hour.
        let works = self.works.load(Ordering::SeqCst);
        let _ = self.ran.send(lock(library).now());
        works
    }
}

/// A purge that keeps failing is tried again after 30 seconds, then once an hour (and
/// logged as often), and once a day again when it works.
#[test]
fn failing_idle_maintenance_backs_off_to_an_hour() {
    const HOUR: i64 = 60 * 60 * 1000;
    let (_dir, clock, library) = common::library();
    let library = Arc::new(Mutex::new(library));
    let (ran, runs) = channel();
    let works = Arc::new(AtomicBool::new(false));
    let events = FailingIdle {
        ran,
        works: Arc::clone(&works),
    };
    let runner = Runner::start(Arc::clone(&library), vec![], Arc::new(events));
    let nothing_more = |runs: &Receiver<Timestamp>| {
        assert!(runs.recv_timeout(Duration::from_millis(300)).is_err());
    };
    let advance = |by: i64| {
        clock.advance(by);
        runner.request_sweep();
    };

    assert_eq!(runs.recv_timeout(PATIENCE).unwrap(), ManualClock::START);
    advance(IDLE_DAY_RETRY_MS);
    assert_eq!(
        runs.recv_timeout(PATIENCE).unwrap(),
        ManualClock::START + IDLE_DAY_RETRY_MS
    );
    // Failed twice: not again 30 seconds later, but an hour later.
    advance(IDLE_DAY_RETRY_MS);
    nothing_more(&runs);
    advance(HOUR - IDLE_DAY_RETRY_MS);
    assert_eq!(
        runs.recv_timeout(PATIENCE).unwrap(),
        ManualClock::START + IDLE_DAY_RETRY_MS + HOUR
    );
    assert_eq!(IDLE_DAY_BACKOFF_MS, HOUR);

    // It works: the next one is a day later, not an hour.
    works.store(true, Ordering::SeqCst);
    advance(HOUR);
    assert_eq!(
        runs.recv_timeout(PATIENCE).unwrap(),
        ManualClock::START + IDLE_DAY_RETRY_MS + 2 * HOUR
    );
    advance(HOUR);
    nothing_more(&runs);
    advance(DAY);
    assert!(runs.recv_timeout(PATIENCE).is_ok());

    runner.stop();
}

/// A clock set back by more than a day would put the next purge further away than a
/// day: it runs at once instead, then a day later as usual.
#[test]
fn idle_maintenance_runs_at_once_when_the_clock_is_set_back() {
    let (_dir, clock, library) = common::library();
    let library = Arc::new(Mutex::new(library));
    let (ran, runs) = channel();
    let events = FailingIdle {
        ran,
        works: Arc::new(AtomicBool::new(true)),
    };
    let runner = Runner::start(Arc::clone(&library), vec![], Arc::new(events));
    assert_eq!(runs.recv_timeout(PATIENCE).unwrap(), ManualClock::START);

    // Half a day on, then set back a quarter: the next one is still less than a day away.
    clock.advance(DAY / 2);
    runner.request_sweep();
    assert!(runs.recv_timeout(Duration::from_millis(300)).is_err());
    clock.advance(-DAY / 4);
    runner.request_sweep();
    assert!(runs.recv_timeout(Duration::from_millis(300)).is_err());

    // Set back further: it would be more than a day away, so it runs now.
    clock.advance(-DAY / 2);
    runner.request_sweep();
    let back = ManualClock::START - DAY / 4;
    assert_eq!(runs.recv_timeout(PATIENCE).unwrap(), back);
    clock.advance(DAY - 1);
    runner.request_sweep();
    assert!(runs.recv_timeout(Duration::from_millis(300)).is_err());
    clock.advance(1);
    runner.request_sweep();
    assert_eq!(runs.recv_timeout(PATIENCE).unwrap(), back + DAY);

    runner.stop();
}

/// Says when the idle sweep ran, and whether the library was unlocked then.
struct SweepEvents(std::sync::mpsc::Sender<(Timestamp, bool)>);

impl EventSink for SweepEvents {
    fn send(&self, _event: JobEvent) {}

    fn idle_sweep(&self, library: &SharedLibrary) {
        let result = match library.try_lock() {
            Ok(library) => (library.now(), true),
            Err(_) => (0, false),
        };
        let _ = self.0.send(result);
    }
}

/// The idle sweep (the daily backup checks there whether it is due) runs at first idle,
/// outside the lock, then once every sweep interval, and at once after the clock is set
/// back further than that.
#[test]
fn the_idle_sweep_runs_at_first_idle_then_every_sweep_interval() {
    let (_dir, clock, library) = common::library();
    let library = Arc::new(Mutex::new(library));
    let (tx, runs) = channel();
    let runner = Runner::start(Arc::clone(&library), vec![], Arc::new(SweepEvents(tx)));

    assert_eq!(
        runs.recv_timeout(PATIENCE).unwrap(),
        (ManualClock::START, true)
    );
    clock.advance(SWEEP_INTERVAL_MS - 1);
    runner.request_sweep();
    assert!(runs.recv_timeout(Duration::from_millis(300)).is_err());
    clock.advance(1);
    runner.request_sweep();
    let at = ManualClock::START + SWEEP_INTERVAL_MS;
    assert_eq!(runs.recv_timeout(PATIENCE).unwrap(), (at, true));

    clock.advance(-2 * SWEEP_INTERVAL_MS);
    runner.request_sweep();
    assert_eq!(
        runs.recv_timeout(PATIENCE).unwrap(),
        (at - 2 * SWEEP_INTERVAL_MS, true)
    );

    runner.stop();
}
