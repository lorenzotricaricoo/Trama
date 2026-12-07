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
