//! The history of a page (the Cronologia drawer) and the commands of the user's own
//! actions on its items: closing an action by hand, and the notes for the curator (ADR
//! 0009, "What the user can do"). Their rules are the core's
//! (`trama_core::knowledge::edits`). Every action is a change, so it shows in the history
//! and can be undone.

use tauri::State;
use trama_core::jobs::lock;
use trama_core::knowledge::edits;
use trama_core::knowledge::views::history::{self, HistoryEntry};
use trama_core::storage::{Id, Library, TargetKind};

use crate::jobs::Core;
use crate::knowledge::{change_id, edit_error, parse_id, storage_error, undo_id, view_error};

/// The history of a project page, newest first: the core's read model
/// (`trama_core::knowledge::views::history`).
pub fn project_history(library: &Library, id: Id) -> Result<Vec<HistoryEntry>, String> {
    history::project_history(library, id).map_err(view_error)
}

/// The history of a person page.
pub fn person_history(library: &Library, id: Id) -> Result<Vec<HistoryEntry>, String> {
    history::person_history(library, id).map_err(view_error)
}

/// What a note is about, as the frontend names it.
fn note_target(kind: &str) -> Result<TargetKind, String> {
    match kind {
        "project" => Ok(TargetKind::Project),
        "person" => Ok(TargetKind::Person),
        "item" => Ok(TargetKind::Item),
        _ => Err("invalid_target".to_owned()),
    }
}

/// The history of a project page.
#[tauri::command]
pub fn get_project_history(core: State<'_, Core>, id: String) -> Result<Vec<HistoryEntry>, String> {
    project_history(&lock(&core.library), parse_id(&id)?)
}

/// The history of a person page.
#[tauri::command]
pub fn get_person_history(core: State<'_, Core>, id: String) -> Result<Vec<HistoryEntry>, String> {
    person_history(&lock(&core.library), parse_id(&id)?)
}

/// Redoes an undone change (from the history, or the *Redo* of a notice).
#[tauri::command]
pub fn redo_change(core: State<'_, Core>, change_id: String) -> Result<(), String> {
    let id = parse_id(&change_id)?;
    lock(&core.library)
        .redo_change(id)
        .map(|_| ())
        .map_err(storage_error)
}

/// Closes an action by hand, or opens it again; returns the change to undo.
#[tauri::command]
pub fn set_action_closed(
    core: State<'_, Core>,
    id: String,
    closed: bool,
) -> Result<Option<String>, String> {
    let id = parse_id(&id)?;
    edits::close_action(&mut lock(&core.library), id, closed)
        .map(undo_id)
        .map_err(edit_error)
}

/// Writes a note for the curator; returns the change to undo.
#[tauri::command]
pub fn add_curator_note(
    core: State<'_, Core>,
    target_kind: String,
    target_id: String,
    text: String,
) -> Result<String, String> {
    let (kind, id) = (note_target(&target_kind)?, parse_id(&target_id)?);
    edits::add_note(&mut lock(&core.library), kind, id, &text)
        .map(change_id)
        .map_err(edit_error)
}

/// Changes the text of a note for the curator; returns the change to undo.
#[tauri::command]
pub fn edit_curator_note(
    core: State<'_, Core>,
    id: String,
    text: String,
) -> Result<Option<String>, String> {
    let id = parse_id(&id)?;
    edits::edit_note(&mut lock(&core.library), id, &text)
        .map(undo_id)
        .map_err(edit_error)
}

/// Removes a note for the curator; returns the change to undo.
#[tauri::command]
pub fn remove_curator_note(core: State<'_, Core>, id: String) -> Result<String, String> {
    let id = parse_id(&id)?;
    edits::remove_note(&mut lock(&core.library), id)
        .map(change_id)
        .map_err(edit_error)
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
        // The codes the interface translates.
        for (kind, id) in [(TargetKind::Project, atlas), (TargetKind::Person, giulia)] {
            library
                .apply_change(NewChange::remove(Actor::User, kind, id))
                .unwrap();
        }
        assert_eq!(
            project_history(&library, atlas),
            Err("project_not_found".to_owned())
        );
        assert_eq!(
            person_history(&library, giulia),
            Err("person_not_found".to_owned())
        );
        assert_eq!(note_target("source"), Err("invalid_target".to_owned()));
    }
}
