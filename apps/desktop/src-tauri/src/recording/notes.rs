//! Notes pinned to a minute of the recording: added, edited, deleted and brought back
//! while it runs.

use tauri::{AppHandle, Manager, Runtime};
use trama_core::jobs::lock;
use trama_core::storage::Id;

use super::{Phase, Recorder, RecordingNotePayload, error_code, storage_error};
// For the links of the docs.
#[cfg(doc)]
use super::announce;
use crate::command::{CommandError, CommandResult, parse_id, with_core, with_library};

/// Longest note, in characters.
const MAX_NOTE_CHARS: usize = 2000;

/// A note as typed: trimmed and at most [`MAX_NOTE_CHARS`] long.
fn clean_note(text: &str) -> CommandResult<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(CommandError::new(error_code::EMPTY_NOTE));
    }
    Ok(text.chars().take(MAX_NOTE_CHARS).collect())
}

/// Adds a note pinned to the current moment of the recording.
///
/// The note commands run on a blocking thread, as every command that locks the library
/// ([`with_core`]): the order of the locks inside is the same as it was on the main
/// thread, and the panel sends one change at a time (`recording/useRecordingNotes.ts`).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn add_recording_note<R: Runtime>(
    app: AppHandle<R>,
    text: String,
) -> CommandResult<RecordingNotePayload> {
    let text = clean_note(&text)?;
    with_core(app, move |app, core| {
        let (meeting_id, at_ms) = match &*app.state::<Recorder>().phase() {
            Phase::Recording(active) => (active.meeting_id, active.elapsed_ms()),
            _ => return Err(CommandError::new(error_code::NOT_RECORDING)),
        };
        let at_ms = i64::try_from(at_ms).unwrap_or(i64::MAX);
        let note = lock(&core.library)
            .add_recording_note(meeting_id, at_ms, &text)
            .map_err(storage_error)?;
        Ok((&note).into())
    })
    .await
}

/// The meeting being recorded. The note commands call it with the library already locked,
/// so their write lands before the stop marks the meeting as processing (`finish` waits for
/// the library). The lock order is library, then phase, as in `start_over`: no path holds
/// the phase while it locks the library (see [`Recorder`]).
///
/// A recording not announced yet ([`announce`]) takes notes too: it is in place with its
/// meeting, and the panel may already show it (`recording_status`). A note typed in its
/// first moments is filed to that meeting, which keeps it whether the recording goes on
/// or is finished after a failure; once the recording is taken to stop, notes are refused
/// and the panel keeps the text.
fn recording_meeting(recorder: &Recorder) -> CommandResult<Id> {
    match &*recorder.phase() {
        Phase::Recording(active) => Ok(active.meeting_id),
        _ => Err(CommandError::new(error_code::NOT_RECORDING)),
    }
}

/// Changes the text of a note of the meeting being recorded; its moment stays.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn update_recording_note<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    text: String,
) -> CommandResult<RecordingNotePayload> {
    with_core(app, move |app, core| {
        let mut library = lock(&core.library);
        let meeting_id = recording_meeting(&app.state::<Recorder>())?;
        edit_note(&mut library, meeting_id, &id, &text)
    })
    .await
}

fn edit_note(
    library: &mut trama_core::storage::Library,
    meeting_id: Id,
    id: &str,
    text: &str,
) -> CommandResult<RecordingNotePayload> {
    let text = clean_note(text)?;
    let note = library
        .update_recording_note(meeting_id, parse_id(id)?, &text)
        .map_err(storage_error)?;
    Ok((&note).into())
}

/// Deletes a note of the meeting being recorded. [`undo_delete_recording_note`] brings it
/// back until the recording stops.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn delete_recording_note<R: Runtime>(app: AppHandle<R>, id: String) -> CommandResult<()> {
    with_core(app, move |app, core| {
        let mut library = lock(&core.library);
        let recorder = app.state::<Recorder>();
        let meeting_id = recording_meeting(&recorder)?;
        delete_note(&mut library, &recorder, meeting_id, &id)
    })
    .await
}

fn delete_note(
    library: &mut trama_core::storage::Library,
    recorder: &Recorder,
    meeting_id: Id,
    id: &str,
) -> CommandResult<()> {
    let id = parse_id(id)?;
    forget_other_meeting(recorder, meeting_id);
    let note = library
        .delete_recording_note(meeting_id, id)
        .map_err(storage_error)?;
    *recorder.deleted_note() = Some(note);
    Ok(())
}

/// Brings back the note deleted last, with its id, moment and text, while its meeting is
/// still recording.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn undo_delete_recording_note<R: Runtime>(
    app: AppHandle<R>,
    id: String,
) -> CommandResult<RecordingNotePayload> {
    with_core(app, move |app, core| {
        let mut library = lock(&core.library);
        let recorder = app.state::<Recorder>();
        let meeting_id = recording_meeting(&recorder)?;
        undo_delete(&mut library, &recorder, meeting_id, &id)
    })
    .await
}

/// A note deleted in another recording can never come back: it is let go.
fn forget_other_meeting(recorder: &Recorder, meeting_id: Id) {
    let mut deleted = recorder.deleted_note();
    if deleted
        .as_ref()
        .is_some_and(|note| note.meeting_id != meeting_id)
    {
        *deleted = None;
    }
}

fn undo_delete(
    library: &mut trama_core::storage::Library,
    recorder: &Recorder,
    meeting_id: Id,
    id: &str,
) -> CommandResult<RecordingNotePayload> {
    let id = parse_id(id)?;
    forget_other_meeting(recorder, meeting_id);
    let mut deleted = recorder.deleted_note();
    let Some(note) = deleted
        .as_ref()
        .filter(|note| note.id == id && note.meeting_id == meeting_id)
    else {
        trama_core::diagnostic!("WARN", "recording: no deleted note {id} to bring back");
        return Err(CommandError::new(error_code::STORAGE_FAILED));
    };
    library
        .restore_recording_note(note)
        .map_err(storage_error)?;
    let payload = note.into();
    // Back once: a second Undo finds nothing.
    *deleted = None;
    Ok(payload)
}

/// The notes of a meeting, in order of time.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn recording_notes(
    app: AppHandle,
    meeting_id: String,
) -> CommandResult<Vec<RecordingNotePayload>> {
    let id = parse_id(&meeting_id)?;
    with_library(app, move |library| {
        library.live_source(id)?;
        let notes = library.recording_notes(id).map_err(storage_error)?;
        Ok(notes.iter().map(Into::into).collect())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_library;
    use trama_core::storage::Library;

    #[test]
    fn notes_are_trimmed_and_never_empty() {
        assert_eq!(clean_note("  ok \n").unwrap(), "ok");
        assert_eq!(clean_note(" \n ").unwrap_err(), error_code::EMPTY_NOTE);
        assert_eq!(
            clean_note(&"a".repeat(MAX_NOTE_CHARS + 5))
                .unwrap()
                .chars()
                .count(),
            MAX_NOTE_CHARS
        );
    }

    fn texts(library: &Library, meeting_id: Id) -> Vec<(i64, String)> {
        library
            .recording_notes(meeting_id)
            .unwrap()
            .into_iter()
            .map(|note| (note.at_ms, note.text))
            .collect()
    }

    #[test]
    fn a_note_edited_while_recording_keeps_its_moment() {
        let (_dir, mut library) = test_library();
        let meeting = library.create_meeting("it", 0).unwrap();
        let id = library
            .add_recording_note(meeting.id, 65_000, "bozza")
            .unwrap()
            .id
            .to_string();

        let edited = edit_note(&mut library, meeting.id, &id, "  approvato \n").unwrap();
        assert_eq!((edited.at_ms, edited.text.as_str()), (65_000, "approvato"));
        let long = edit_note(
            &mut library,
            meeting.id,
            &id,
            &"a".repeat(MAX_NOTE_CHARS + 5),
        );
        assert_eq!(long.unwrap().text.chars().count(), MAX_NOTE_CHARS);
        edit_note(&mut library, meeting.id, &id, "approvato").unwrap();

        // An empty text is refused, and the note stays as it was.
        let empty = edit_note(&mut library, meeting.id, &id, " \n ");
        assert_eq!(empty.unwrap_err(), error_code::EMPTY_NOTE);
        // So is a note of another meeting, or one that is not there.
        let other = library.create_meeting("it", 0).unwrap();
        let elsewhere = edit_note(&mut library, other.id, &id, "altrove");
        assert_eq!(elsewhere.unwrap_err(), error_code::STORAGE_FAILED);
        let missing = edit_note(&mut library, meeting.id, &Id::now_v7().to_string(), "x");
        assert_eq!(missing.unwrap_err(), error_code::STORAGE_FAILED);
        assert_eq!(
            texts(&library, meeting.id),
            [(65_000, "approvato".to_owned())]
        );
        // Without a recording there is nothing to edit.
        assert_eq!(
            recording_meeting(&Recorder::default()).unwrap_err(),
            error_code::NOT_RECORDING
        );
    }

    #[test]
    fn a_deleted_note_comes_back_once_in_its_place() {
        let (_dir, mut library) = test_library();
        let recorder = Recorder::default();
        let meeting = library.create_meeting("it", 0).unwrap();
        let mut add = |at_ms, text| {
            library
                .add_recording_note(meeting.id, at_ms, text)
                .unwrap()
                .id
                .to_string()
        };
        let first = add(5_000, "uno");
        let second = add(30_000, "due");
        let third = add(90_000, "tre");
        let all = texts(&library, meeting.id);

        delete_note(&mut library, &recorder, meeting.id, &second).unwrap();
        assert_eq!(
            texts(&library, meeting.id),
            [all[0].clone(), all[2].clone()]
        );
        let back = undo_delete(&mut library, &recorder, meeting.id, &second).unwrap();
        assert_eq!((back.id.as_str(), back.at_ms), (second.as_str(), 30_000));
        assert_eq!(texts(&library, meeting.id), all);
        // Once: a second Undo finds nothing and adds nothing.
        let again = undo_delete(&mut library, &recorder, meeting.id, &second);
        assert_eq!(again.unwrap_err(), error_code::STORAGE_FAILED);
        assert_eq!(texts(&library, meeting.id), all);

        // Only the note deleted last comes back.
        delete_note(&mut library, &recorder, meeting.id, &first).unwrap();
        delete_note(&mut library, &recorder, meeting.id, &third).unwrap();
        assert!(undo_delete(&mut library, &recorder, meeting.id, &first).is_err());
        undo_delete(&mut library, &recorder, meeting.id, &third).unwrap();
        assert_eq!(
            texts(&library, meeting.id),
            [all[1].clone(), all[2].clone()]
        );

        // A note of another meeting is neither deleted nor brought back through it: once
        // the recording stopped, the next one can't undo its deletion.
        let other = library.create_meeting("it", 0).unwrap();
        let elsewhere = delete_note(&mut library, &recorder, other.id, &second);
        assert_eq!(elsewhere.unwrap_err(), error_code::STORAGE_FAILED);
        delete_note(&mut library, &recorder, meeting.id, &second).unwrap();
        assert!(undo_delete(&mut library, &recorder, other.id, &second).is_err());
        assert_eq!(texts(&library, meeting.id), [all[2].clone()]);
        assert!(texts(&library, other.id).is_empty());
        // ...and it is let go: the deletion of the stopped recording is gone for good.
        assert!(recorder.deleted_note().is_none());
    }

    #[test]
    fn a_failed_undo_can_be_tried_again() {
        let (_dir, mut library) = test_library();
        let recorder = Recorder::default();
        let meeting = library.create_meeting("it", 0).unwrap();
        let note = library
            .add_recording_note(meeting.id, 5_000, "uno")
            .unwrap();
        let id = note.id.to_string();
        delete_note(&mut library, &recorder, meeting.id, &id).unwrap();

        // The id is taken again (as by a write that slipped in): the restore fails.
        let kept = recorder.deleted_note().clone().unwrap();
        library.restore_recording_note(&kept).unwrap();
        let failed = undo_delete(&mut library, &recorder, meeting.id, &id);
        assert_eq!(failed.unwrap_err(), error_code::STORAGE_FAILED);
        assert_eq!(recorder.deleted_note().as_ref(), Some(&kept));

        // Once the id is free again, the same Undo works.
        library.delete_recording_note(meeting.id, note.id).unwrap();
        let back = undo_delete(&mut library, &recorder, meeting.id, &id).unwrap();
        assert_eq!((back.id, back.at_ms), (id, 5_000));
        assert_eq!(library.recording_notes(meeting.id).unwrap(), [note]);
        assert!(recorder.deleted_note().is_none());
    }
}
