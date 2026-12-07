use super::*;
use crate::test_support::test_library;

/// A stand-in for a running recording.
#[derive(Debug, PartialEq)]
struct Fake {
    meeting_id: Id,
    announced: bool,
    failed: bool,
}

impl Running for Fake {
    fn meeting_id(&self) -> Id {
        self.meeting_id
    }
    fn announced(&self) -> bool {
        self.announced
    }
    fn set_announced(&mut self) {
        self.announced = true;
    }
    fn failed(&self) -> bool {
        self.failed
    }
}

fn running(meeting_id: Id, announced: bool, failed: bool) -> Phase<Fake> {
    Phase::Recording(Fake {
        meeting_id,
        announced,
        failed,
    })
}

fn is<A>(phase: &Phase<A>, what: &str) -> bool {
    let name = match phase {
        Phase::Idle => "idle",
        Phase::Starting => "starting",
        Phase::Recording(_) => "recording",
        Phase::Stopping => "stopping",
    };
    name == what
}

#[test]
fn a_failure_before_the_announcement_is_left_to_the_start_which_finishes_it() {
    let a = Id::now_v7();
    // While starting, and once in place but not announced: left to the start.
    let mut phase: Phase<Fake> = Phase::Starting;
    assert_eq!(claim_failure(&mut phase, a), Err("the start"));
    assert!(is(&phase, "starting"));
    let mut phase = running(a, false, true);
    assert_eq!(claim_failure(&mut phase, a), Err("the start"));
    assert!(matches!(&phase, Phase::Recording(f) if !f.announced));
    // The start sees the failure and takes it: no one else can take it now.
    let taken = announce_in(&mut phase, a).unwrap();
    assert!(taken.failed && !taken.announced);
    assert!(is(&phase, "stopping"));
    assert_eq!(claim_failure(&mut phase, a), Err("the stop"));
    assert!(take_in(&mut phase, true).is_none());
}

#[test]
fn a_failure_after_the_announcement_takes_the_recording_once() {
    let a = Id::now_v7();
    let mut phase = running(a, false, false);
    assert!(announce_in(&mut phase, a).is_none());
    assert!(matches!(&phase, Phase::Recording(f) if f.announced));
    // Two failures (both tracks): the first takes it, the second finds it stopping.
    let taken = claim_failure(&mut phase, a).unwrap();
    assert_eq!(taken.meeting_id, a);
    assert!(is(&phase, "stopping"));
    assert_eq!(claim_failure(&mut phase, a), Err("the stop"));
    // Nor can the user's stop take it again.
    assert!(take_in(&mut phase, false).is_none());
    assert!(is(&phase, "stopping"));
}

#[test]
fn quitting_before_the_announcement_takes_the_recording() {
    let a = Id::now_v7();
    let mut phase = running(a, false, false);
    let taken = take_in(&mut phase, true).unwrap();
    assert!(!taken.announced);
    // The start then finds it gone and leaves the phase alone.
    assert!(announce_in(&mut phase, a).is_none());
    assert!(is(&phase, "stopping"));
}

#[test]
fn a_stop_is_refused_until_the_recording_is_announced() {
    let a = Id::now_v7();
    let mut phase = running(a, false, false);
    assert!(take_in(&mut phase, false).is_none());
    assert_eq!(toggle_stops(&phase), None);
    assert!(matches!(&phase, Phase::Recording(f) if !f.announced));
    assert!(announce_in(&mut phase, a).is_none());
    assert_eq!(toggle_stops(&phase), Some(true));
    assert!(take_in(&mut phase, false).is_some());
    assert!(is(&phase, "stopping"));
    assert_eq!(toggle_stops(&phase), None);
    assert_eq!(toggle_stops(&Phase::<Fake>::Starting), None);
    assert_eq!(toggle_stops(&Phase::<Fake>::Idle), Some(false));
}

#[test]
fn a_stale_failure_leaves_the_next_recording_alone() {
    let (a, b) = (Id::now_v7(), Id::now_v7());
    // Recording A ended; B is starting, then running: A's late failure is no one's.
    let mut phase: Phase<Fake> = Phase::Idle;
    assert_eq!(claim_failure(&mut phase, a), Err("no one"));
    assert!(is(&phase, "idle"));
    let mut phase = running(b, true, false);
    assert_eq!(claim_failure(&mut phase, a), Err("no one"));
    assert!(matches!(&phase, Phase::Recording(f) if f.meeting_id == b && f.announced));
    // Nor does announcing A touch B.
    let mut phase = running(b, false, true);
    assert!(announce_in(&mut phase, a).is_none());
    assert!(matches!(&phase, Phase::Recording(f) if f.meeting_id == b && !f.announced));
}

#[test]
fn starting_always_ends_and_nothing_else_is_touched() {
    let a = Id::now_v7();
    let mut phase: Phase<Fake> = Phase::Starting;
    leave_starting(&mut phase);
    assert!(is(&phase, "idle"));
    let mut phase = running(a, false, false);
    leave_starting(&mut phase);
    assert!(is(&phase, "recording"));
    let mut phase: Phase<Fake> = Phase::Stopping;
    leave_starting(&mut phase);
    assert!(is(&phase, "stopping"));
}

#[test]
fn a_stop_that_cannot_be_stored_fails_the_meeting_and_keeps_its_audio() {
    let (_dir, library) = test_library();
    let library = Arc::new(Mutex::new(library));
    let sink: Arc<dyn trama_core::jobs::EventSink> = Arc::new(|_: trama_core::jobs::JobEvent| {});
    let runner = trama_core::jobs::Runner::start(Arc::clone(&library), vec![], sink);
    let core = Core { library, runner };
    let meeting = lock(&core.library).create_meeting("en", 1_000).unwrap().id;
    // The transcription cannot be queued (here its audio is gone): nothing of the stop
    // is stored.
    lock(&core.library).mark_audio_deleted(meeting).unwrap();

    let err = finish(&core, meeting, Ok(61_000)).unwrap_err();
    assert_eq!(err, error_code::STORAGE_FAILED);
    // Not left `recording` with no recording: failed, with its code.
    let stored = lock(&core.library).meeting(meeting).unwrap();
    assert_eq!(stored.status, MeetingStatus::Failed);
    assert_eq!(
        stored.error_code.as_deref(),
        Some(error_code::STORAGE_FAILED)
    );
    assert_eq!(stored.duration_ms, Some(61_000));
    core.runner.stop();
}
