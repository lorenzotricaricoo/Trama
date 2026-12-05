//! Bridge between the core's meetings and the frontend: the meeting page reads a meeting
//! with its transcript here. Its summary comes from `summary.rs`, its notes from
//! `recording.rs`, and transcription progress from the `job` event.

use serde::Serialize;
use tauri::AppHandle;
use trama_core::jobs::{SharedLibrary, lock};
use trama_core::knowledge::views;
use trama_core::storage::{Id, Job, JobKind, Library, Meeting, Segment, Source, Timestamp, Track};

use crate::command::{CommandResult, parse_id, with_core, with_library};
use crate::jobs::JobPayload;

/// A stretch of the transcript.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SegmentPayload {
    pub id: i64,
    /// `me` or `others`.
    #[cfg_attr(test, specta(type = crate::bindings::unions::TrackRole))]
    pub role: &'static str,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

impl From<&Segment> for SegmentPayload {
    fn from(segment: &Segment) -> Self {
        Self {
            id: segment.id,
            role: segment.role.as_str(),
            start_ms: segment.start_ms,
            end_ms: segment.end_ms,
            text: segment.text.clone(),
        }
    }
}

/// An audio track of a meeting, for the player.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AudioTrackPayload {
    /// `me` or `others`.
    #[cfg_attr(test, specta(type = crate::bindings::unions::TrackRole))]
    pub role: &'static str,
    /// Absolute path of the WAV file, played through the asset protocol.
    pub path: String,
}

/// A meeting as its page shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct MeetingPayload {
    pub id: String,
    /// Empty until the summary or the user gives one.
    pub title: String,
    pub occurred_at: Timestamp,
    /// Language of the meeting (BCP 47), when known.
    pub language: Option<String>,
    /// `recording`, `processing`, `ready` or `failed`.
    #[cfg_attr(test, specta(type = trama_core::knowledge::views::unions::MeetingStatus))]
    pub status: &'static str,
    pub duration_ms: Option<i64>,
    /// Why the meeting failed, as a code the interface translates.
    pub error_code: Option<String>,
    /// The current transcript; empty until the transcription is done.
    pub segments: Vec<SegmentPayload>,
    /// The tracks whose audio is still on disk; empty once the audio is deleted.
    pub audio: Vec<AudioTrackPayload>,
    /// The audio was deleted (audio retention).
    pub audio_deleted: bool,
    /// It can be transcribed again from its audio (see
    /// `trama_core::knowledge::views::can_retranscribe`).
    pub can_retranscribe: bool,
    /// Why it can't go to the trash now: `recording`, `transcribing` or `None`.
    #[cfg_attr(test, specta(type = Option<trama_core::knowledge::views::unions::TrashBlock>))]
    pub trash_blocked: Option<&'static str>,
}

impl MeetingPayload {
    fn new(
        source: &Source,
        meeting: &Meeting,
        segments: &[Segment],
        audio: Vec<AudioTrackPayload>,
    ) -> Self {
        Self {
            id: source.id.to_string(),
            title: source.title.clone(),
            occurred_at: source.occurred_at,
            language: source.language.clone(),
            status: meeting.status.as_str(),
            duration_ms: meeting.duration_ms,
            error_code: meeting.error_code.clone(),
            segments: segments.iter().map(Into::into).collect(),
            can_retranscribe: views::can_retranscribe(
                meeting.error_code.as_deref(),
                meeting.audio_deleted_at.is_some(),
                !audio.is_empty(),
            ),
            trash_blocked: views::trash_blocked(Some(meeting.status)),
            audio,
            audio_deleted: meeting.audio_deleted_at.is_some(),
        }
    }
}

/// The tracks a player can open: not while recording (the files are still growing), not
/// once the audio is deleted, and only files still on disk.
fn playable(library: &Library, meeting: &Meeting, tracks: &[Track]) -> Vec<AudioTrackPayload> {
    if meeting.audio_deleted_at.is_some()
        || meeting.status == trama_core::storage::MeetingStatus::Recording
    {
        return Vec::new();
    }
    tracks
        .iter()
        .filter_map(|track| {
            let path = library.root().join(&track.audio_path);
            path.is_file().then(|| AudioTrackPayload {
                role: track.role.as_str(),
                path: path.to_string_lossy().into_owned(),
            })
        })
        .collect()
}

/// Reads a meeting; one in the trash is `not_found`, as a note in the trash is
/// (`Library::live_source`).
fn read(library: &Library, id: Id) -> CommandResult<MeetingPayload> {
    library.live_source(id)?;
    Ok(read_stored(library, id)?)
}

fn read_stored(library: &Library, id: Id) -> trama_core::storage::Result<MeetingPayload> {
    let source = library.source(id)?;
    let meeting = library.meeting(id)?;
    let segments = match library.current_version(id)? {
        Some(version) => library.segments(version.id)?,
        None => Vec::new(),
    };
    let audio = playable(library, &meeting, &library.tracks(id)?);
    Ok(MeetingPayload::new(&source, &meeting, &segments, audio))
}

/// A meeting with its current transcript.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_meeting(app: AppHandle, id: String) -> CommandResult<MeetingPayload> {
    let id = parse_id(&id)?;
    with_library(app, move |library| read(library, id)).await
}

/// Transcribes a meeting again from its audio, after a failure without a job to retry
/// (the app stopped while recording, for example). Returns the queued job. A meeting
/// whose audio was deleted is refused with `audio_missing` and keeps its transcript.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn retranscribe(app: AppHandle, id: String) -> CommandResult<JobPayload> {
    let id = parse_id(&id)?;
    with_core(app, move |_, core| {
        enqueue_transcription(&core.library, id, |id| {
            core.runner.enqueue(JobKind::Transcribe, id)
        })
    })
    .await
}

/// Queues the transcription with `enqueue`, unless the meeting is in the trash.
fn enqueue_transcription(
    library: &SharedLibrary,
    id: Id,
    enqueue: impl FnOnce(Id) -> trama_core::storage::Result<Job>,
) -> CommandResult<JobPayload> {
    lock(library).live_source(id)?;
    let job = enqueue(id)?;
    Ok(JobPayload::new(&job, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use trama_core::storage::{MeetingStatus, NewSegment, Role};

    #[test]
    fn a_meeting_reads_with_its_transcript() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let source = library.create_meeting("it", 1_000).unwrap();
        let payload = read(&library, source.id).unwrap();
        assert_eq!(payload.status, "recording");
        assert!(payload.segments.is_empty());
        // Recording: it can't go to the trash, and there is no audio to transcribe again.
        assert_eq!(payload.trash_blocked, Some("recording"));
        assert!(!payload.can_retranscribe);

        library
            .set_meeting_status(source.id, MeetingStatus::Processing, Some(90_000))
            .unwrap();
        library
            .complete_transcription(
                source.id,
                "test-engine",
                &[NewSegment {
                    role: Role::Others,
                    start_ms: 0,
                    end_ms: 1_500,
                    text: "Buongiorno a tutti".into(),
                }],
            )
            .unwrap();
        let payload = read(&library, source.id).unwrap();
        assert_eq!(payload.duration_ms, Some(90_000));
        assert_eq!(payload.segments.len(), 1);
        let json = serde_json::to_value(&payload).unwrap();
        assert_eq!(json["occurredAt"], 1_000);
        assert_eq!(json["segments"][0]["role"], "others");
        assert_eq!(json["segments"][0]["endMs"], 1_500);
        // No track was recorded: nothing to play.
        assert_eq!(json["audio"], serde_json::json!([]));
        assert_eq!(json["audioDeleted"], false);
        assert_eq!(json["canRetranscribe"], false);
        assert_eq!(json["trashBlocked"], serde_json::Value::Null);
    }

    #[test]
    fn a_meeting_in_the_trash_is_not_found_and_not_transcribed() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let source = library.create_meeting("it", 1_000).unwrap();
        library
            .set_meeting_status(source.id, MeetingStatus::Failed, Some(1_000))
            .unwrap();
        library.trash(source.id).unwrap();

        // The frontend recognises the missing meeting by its code.
        let err = read(&library, source.id).unwrap_err();
        assert_eq!(err.code(), "not_found");

        let shared: SharedLibrary = std::sync::Arc::new(std::sync::Mutex::new(library));
        let err = enqueue_transcription(&shared, source.id, |_| {
            panic!("a meeting in the trash must not be queued")
        })
        .unwrap_err();
        assert_eq!(err.code(), "not_found");

        // Restored, it opens and queues again.
        lock(&shared).restore(source.id).unwrap();
        assert!(read(&lock(&shared), source.id).is_ok());
        let queued = std::cell::Cell::new(false);
        let _ = enqueue_transcription(&shared, source.id, |_| {
            queued.set(true);
            Err(trama_core::storage::StorageError::Invalid("stop"))
        });
        assert!(queued.get());
    }

    #[test]
    fn transcribing_again_without_the_audio_is_refused_with_its_code() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let source = library.create_meeting("it", 1_000).unwrap();
        library
            .set_meeting_status(source.id, MeetingStatus::Processing, Some(1_000))
            .unwrap();
        library
            .complete_transcription(source.id, "test-engine", &[])
            .unwrap();
        library.mark_audio_deleted(source.id).unwrap();
        let shared: SharedLibrary = std::sync::Arc::new(std::sync::Mutex::new(library));
        // The command's own mapping, on the core's refusal.
        let err = enqueue_transcription(&shared, source.id, |id| {
            lock(&shared).enqueue_job(JobKind::Transcribe, id)
        })
        .unwrap_err();
        assert_eq!(
            err.code(),
            trama_core::transcription::error_code::AUDIO_MISSING
        );
        let payload = read(&lock(&shared), source.id).unwrap();
        assert_eq!(payload.status, "ready");
        assert!(lock(&shared).active_jobs().unwrap().is_empty());
    }

    #[test]
    fn only_audio_still_on_disk_is_playable() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let source = library.create_meeting("it", 1_000).unwrap();
        let audio_dir = Library::meeting_audio_dir(source.id);
        for role in [Role::Me, Role::Others] {
            library
                .add_track(
                    source.id,
                    &trama_core::storage::NewTrack {
                        role,
                        audio_path: audio_dir.join(format!("{}.wav", role.as_str())),
                        timing_path: None,
                        device: None,
                    },
                )
                .unwrap();
        }
        std::fs::create_dir_all(dir.path().join(&audio_dir)).unwrap();
        std::fs::write(dir.path().join(audio_dir.join("me.wav")), b"RIFF").unwrap();
        // Still recording: the files are growing.
        assert!(read(&library, source.id).unwrap().audio.is_empty());

        library
            .set_meeting_status(source.id, MeetingStatus::Processing, Some(1_000))
            .unwrap();
        let audio = read(&library, source.id).unwrap().audio;
        assert_eq!(audio.len(), 1);
        assert_eq!(audio[0].role, "me");
        assert!(audio[0].path.ends_with("me.wav"));

        library.mark_audio_deleted(source.id).unwrap();
        let payload = read(&library, source.id).unwrap();
        assert!(payload.audio.is_empty());
        assert!(payload.audio_deleted);
    }
}
