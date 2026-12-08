//! Audio damaged by a crash: a track cut short, a recording interrupted before its checkpoint.

use super::*;

#[test]
fn a_track_cut_short_by_a_crash_is_transcribed_up_to_where_it_ends() {
    let (_dir, library, runner, events) = start(FakeLoader::default());
    let id = recorded_meeting(&mut lock(&library), "it");
    // The "others" track loses its last two seconds (silence) and ends inside a
    // sample; its header still declares all of it.
    let path = lock(&library)
        .root()
        .join(Library::meeting_audio_dir(id))
        .join("others.wav");
    let len = std::fs::metadata(&path).unwrap().len();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(len - 2 * 48_000 * 4 - 3).unwrap();
    drop(file);

    runner.enqueue(JobKind::Transcribe, id).unwrap();
    let last = events.wait_for(finished).pop().unwrap();
    assert_eq!(last.job.state, JobState::Done, "{:?}", last.job);
    let library = lock(&library);
    assert_eq!(library.meeting(id).unwrap().status, MeetingStatus::Ready);
    let version = library.current_version(id).unwrap().unwrap();
    let texts: Vec<_> = library
        .segments(version.id)
        .unwrap()
        .into_iter()
        .map(|s| (s.role, s.text))
        .collect();
    assert_eq!(
        texts,
        [
            (Role::Me, "uno".to_owned()),
            (Role::Others, "due".to_owned())
        ]
    );
}

#[test]
fn an_interrupted_recording_is_transcribed_past_its_last_checkpoint() {
    let (_dir, library, runner, events) = start(FakeLoader::default());
    let id = recorded_meeting(&mut lock(&library), "it");
    // The app crashed while recording "me": the recorder's header counts only up to its
    // last checkpoint (0.3 s), before the tone; the file holds all of it.
    let path = lock(&library)
        .root()
        .join(Library::meeting_audio_dir(id))
        .join("me.wav");
    std::fs::remove_file(&path).unwrap();
    let format = trama_core::capture::StreamFormat {
        sample_rate: 48_000,
        channels: 1,
    };
    let mut writer = trama_core::capture::wav::WavWriter::create(&path, format).unwrap();
    let samples = concat(&[silence(0.5), tone(1.0, 250.0), silence(4.0)]);
    let tripled: Vec<f32> = samples.iter().flat_map(|&s| [s; 3]).collect();
    let (before, after) = tripled.split_at(48_000 * 3 / 10);
    writer.write(before).unwrap();
    writer.checkpoint().unwrap();
    writer.write(after).unwrap();
    drop(writer);
    let crashed = trama_core::capture::wav::inspect(&path).unwrap();
    assert!(crashed.header_frames < crashed.file_frames, "{crashed:?}");
    lock(&library)
        .set_meeting_failed(id, meeting_error::RECORDING_INTERRUPTED)
        .unwrap();

    runner.enqueue(JobKind::Transcribe, id).unwrap();
    let last = events.wait_for(finished).pop().unwrap();
    assert_eq!(last.job.state, JobState::Done, "{:?}", last.job);
    let library = lock(&library);
    assert_eq!(library.meeting(id).unwrap().status, MeetingStatus::Ready);
    let version = library.current_version(id).unwrap().unwrap();
    let texts: Vec<_> = library
        .segments(version.id)
        .unwrap()
        .into_iter()
        .map(|s| (s.role, s.text))
        .collect();
    assert_eq!(
        texts,
        [
            (Role::Me, "uno".to_owned()),
            (Role::Others, "due".to_owned())
        ]
    );
    // The header now counts the whole file.
    let info = trama_core::capture::wav::inspect(&path).unwrap();
    assert_eq!(info.header_frames, info.file_frames);
}

/// Writes a track as the recorder does, cut by a crash: its header counts only the first
/// 0.3 s (its last checkpoint), the file holds all of `samples` (16 kHz, written at 48).
fn crashed_track(path: &Path, samples: &[f32]) {
    let format = trama_core::capture::StreamFormat {
        sample_rate: 48_000,
        channels: 1,
    };
    let mut writer = trama_core::capture::wav::WavWriter::create(path, format).unwrap();
    let tripled: Vec<f32> = samples.iter().flat_map(|&s| [s; 3]).collect();
    let (before, after) = tripled.split_at((48_000 * 3 / 10).min(tripled.len()));
    writer.write(before).unwrap();
    writer.checkpoint().unwrap();
    writer.write(after).unwrap();
}

/// A meeting left `recording` by a crash, with the tracks `me` and `others` cut as
/// [`crashed_track`] cuts them; `None` registers no track.
fn crashed_recording(library: &mut Library, tracks: Option<[Vec<f32>; 2]>) -> Id {
    let id = library.create_meeting("it", ManualClock::START).unwrap().id;
    let Some(tracks) = tracks else {
        return id;
    };
    let relative = Library::meeting_audio_dir(id);
    std::fs::create_dir_all(library.root().join(&relative)).unwrap();
    for (role, samples) in [Role::Me, Role::Others].into_iter().zip(tracks) {
        let audio_path = relative.join(format!("{}.wav", role.as_str()));
        crashed_track(&library.root().join(&audio_path), &samples);
        library
            .add_track(
                id,
                &NewTrack {
                    role,
                    audio_path,
                    timing_path: None,
                    device: None,
                },
            )
            .unwrap();
    }
    id
}

#[test]
fn a_recording_cut_short_by_a_crash_is_transcribed_when_the_library_opens() {
    // #380: the app crashed while recording. Opening the library marks the meeting
    // interrupted; picking it up repairs its audio and queues its transcription, as a
    // stop would, and the meeting keeps the mark that it was cut short.
    let dir = tempfile::TempDir::new().unwrap();
    let id = crashed_recording(
        &mut Library::open(dir.path()).unwrap(),
        Some([
            concat(&[silence(0.5), tone(1.0, 250.0), silence(4.0)]),
            concat(&[silence(2.5), tone(1.0, 500.0), silence(2.0)]),
        ]),
    );
    let mut library = Library::open(dir.path()).unwrap();
    assert_eq!(library.recovery().interrupted_recordings, [id]);

    let picked = trama_core::capture::pick_up_interrupted_recordings(&mut library);
    assert_eq!(picked.transcribed, [id]);
    assert!(picked.without_audio.is_empty() && picked.left.is_empty());
    let meeting = library.meeting(id).unwrap();
    assert_eq!(meeting.status, MeetingStatus::Processing);
    assert_eq!(
        meeting.error_code.as_deref(),
        Some(meeting_error::RECORDING_INTERRUPTED)
    );
    // Its length is what the audio holds, the longest track.
    assert_eq!(meeting.duration_ms, Some(5_500));
    let me = library
        .root()
        .join(Library::meeting_audio_dir(id))
        .join("me.wav");
    let info = trama_core::capture::wav::inspect(&me).unwrap();
    assert_eq!(info.header_frames, info.file_frames);
    let queued = library.active_jobs().unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(
        (queued[0].kind, queued[0].target_id),
        (JobKind::Transcribe, Some(id))
    );

    // The runner starts after: it transcribes what was captured.
    let library = Arc::new(Mutex::new(library));
    let (sink, events) = Events::sink_with(PATIENCE);
    let runner = Runner::start(
        Arc::clone(&library),
        vec![Arc::new(Transcribe::new(FakeLoader::default()))],
        sink,
    );
    let last = events.wait_for(finished).pop().unwrap();
    runner.stop();
    assert_eq!(last.job.state, JobState::Done, "{:?}", last.job);
    let library = lock(&library);
    let meeting = library.meeting(id).unwrap();
    assert_eq!(meeting.status, MeetingStatus::Ready);
    // Still marked: the page says the recording was cut short.
    assert_eq!(
        meeting.error_code.as_deref(),
        Some(meeting_error::RECORDING_INTERRUPTED)
    );
    let version = library.current_version(id).unwrap().unwrap();
    let texts: Vec<_> = library
        .segments(version.id)
        .unwrap()
        .into_iter()
        .map(|s| s.text)
        .collect();
    assert_eq!(texts, ["uno", "due"]);
}

#[test]
fn a_recording_cut_short_without_enough_audio_stays_failed_and_says_so() {
    let dir = tempfile::TempDir::new().unwrap();
    // Half a second of audio, and a meeting that registered no track.
    let (short, empty) = {
        let mut library = Library::open(dir.path()).unwrap();
        (
            crashed_recording(&mut library, Some([silence(0.5), silence(0.4)])),
            crashed_recording(&mut library, None),
        )
    };
    let mut library = Library::open(dir.path()).unwrap();

    let mut picked = trama_core::capture::pick_up_interrupted_recordings(&mut library);
    picked.without_audio.sort();
    let mut expected = vec![short, empty];
    expected.sort();
    assert_eq!(picked.without_audio, expected);
    assert!(picked.transcribed.is_empty() && picked.left.is_empty());
    for id in [short, empty] {
        let meeting = library.meeting(id).unwrap();
        assert_eq!(meeting.status, MeetingStatus::Failed);
        assert_eq!(
            meeting.error_code.as_deref(),
            Some(meeting_error::RECORDING_INTERRUPTED_NO_AUDIO)
        );
    }
    assert!(library.active_jobs().unwrap().is_empty());
    // Only a meeting marked interrupted is transcribed this way.
    assert!(
        library
            .transcribe_interrupted_recording(short, 1_000)
            .is_err()
    );
    // Nothing is left to pick up at the next start.
    drop(library);
    let mut library = Library::open(dir.path()).unwrap();
    assert!(library.recovery().is_empty());
    assert_eq!(
        trama_core::capture::pick_up_interrupted_recordings(&mut library),
        trama_core::capture::InterruptedRecordings::default()
    );
}
