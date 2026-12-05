//! The history of a page (the Cronologia drawer) and the commands of the user's own
//! actions on its items: closing an action by hand, and the notes for the curator (ADR
//! 0009, "What the user can do"). Their rules are the core's
//! (`trama_core::knowledge::edits`). Every action is a change, so it shows in the history
//! and can be undone.

use tauri::AppHandle;
use trama_core::knowledge::edits;
use trama_core::knowledge::views::history::{self, HistoryEntry};
use trama_core::storage::{Id, Library, TargetKind};

use crate::command::{CommandError, CommandResult, parse_id, with_library};
use crate::knowledge::{change_id, undo_id};

/// The history of a project page, newest first: the core's read model
/// (`trama_core::knowledge::views::history`).
pub fn project_history(library: &Library, id: Id) -> CommandResult<Vec<HistoryEntry>> {
    Ok(history::project_history(library, id)?)
}

/// The history of a person page.
pub fn person_history(library: &Library, id: Id) -> CommandResult<Vec<HistoryEntry>> {
    Ok(history::person_history(library, id)?)
}

/// A note sent about something that is not a project, a person or an item.
pub const INVALID_TARGET: &str = "invalid_target";

/// What a note is about, as the frontend names it.
fn note_target(kind: &str) -> CommandResult<TargetKind> {
    match kind {
        "project" => Ok(TargetKind::Project),
        "person" => Ok(TargetKind::Person),
        "item" => Ok(TargetKind::Item),
        _ => Err(CommandError::new(INVALID_TARGET)),
    }
}

/// The history of a project page.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_project_history(app: AppHandle, id: String) -> CommandResult<Vec<HistoryEntry>> {
    let id = parse_id(&id)?;
    with_library(app, move |library| project_history(library, id)).await
}

/// The history of a person page.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_person_history(app: AppHandle, id: String) -> CommandResult<Vec<HistoryEntry>> {
    let id = parse_id(&id)?;
    with_library(app, move |library| person_history(library, id)).await
}

/// Redoes an undone change (from the history, or the *Redo* of a notice).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn redo_change(app: AppHandle, change_id: String) -> CommandResult<()> {
    let id = parse_id(&change_id)?;
    with_library(app, move |library| {
        library.redo_change(id)?;
        Ok(())
    })
    .await
}

/// Closes an action by hand, or opens it again; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn set_action_closed(
    app: AppHandle,
    id: String,
    closed: bool,
) -> CommandResult<Option<String>> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        Ok(undo_id(edits::close_action(library, id, closed)?))
    })
    .await
}

/// Writes a note for the curator; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn add_curator_note(
    app: AppHandle,
    target_kind: String,
    target_id: String,
    text: String,
) -> CommandResult<String> {
    let (kind, id) = (note_target(&target_kind)?, parse_id(&target_id)?);
    with_library(app, move |library| {
        Ok(change_id(edits::add_note(library, kind, id, &text)?))
    })
    .await
}

/// Changes the text of a note for the curator; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn edit_curator_note(
    app: AppHandle,
    id: String,
    text: String,
) -> CommandResult<Option<String>> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        Ok(undo_id(edits::edit_note(library, id, &text)?))
    })
    .await
}

/// Removes a note for the curator; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn remove_curator_note(app: AppHandle, id: String) -> CommandResult<String> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        Ok(change_id(edits::remove_note(library, id)?))
    })
    .await
}

#[cfg(test)]
mod tests {
    //! The view itself is tested in the core (`crates/core/tests/views*.rs`); here, that
    //! the command returns the core's view, and its error codes.
    use super::*;
    use serde_json::json;
    use trama_core::storage::{Actor, NewChange};

    #[test]
    fn the_commands_return_the_core_views() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let create = |library: &mut Library, kind, name: &str| {
            let fields = json!({ "name": name }).as_object().unwrap().clone();
            library
                .apply_change(NewChange::create(Actor::User, kind, fields))
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        };
        let atlas = create(&mut library, TargetKind::Project, "Atlas");
        let giulia = create(&mut library, TargetKind::Person, "Giulia");
        assert_eq!(
            project_history(&library, atlas).unwrap(),
            history::project_history(&library, atlas).unwrap()
        );
        assert_eq!(
            person_history(&library, giulia).unwrap(),
            history::person_history(&library, giulia).unwrap()
        );
        for (kind, id) in [(TargetKind::Project, atlas), (TargetKind::Person, giulia)] {
            library
                .apply_change(NewChange::remove(Actor::User, kind, id))
                .unwrap();
        }
        assert_eq!(
            project_history(&library, atlas),
            Err(CommandError::new("project_not_found"))
        );
        assert_eq!(
            person_history(&library, giulia),
            Err(CommandError::new("person_not_found"))
        );
        assert_eq!(
            note_target("source"),
            Err(CommandError::new("invalid_target"))
        );
    }
}
