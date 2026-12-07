//! What the curator made of one source, for the meeting page and the note page (#85):
//! the projects it belongs to, which the user can change, the people it mentions, the
//! items first said in it with their quotes, and where the curator stands on it.
//!
//! Adding or removing a project is a change by the user, so it shows in the project's
//! history and can be undone; the curator does not bring back an assignment the user
//! removed (ADR 0009, "What the user can do"). Its rules are the core's
//! (`trama_core::knowledge::edits`).

use tauri::AppHandle;
use trama_core::knowledge::edits;
use trama_core::knowledge::views::source::{self, SourceKnowledge};
use trama_core::storage::{Id, Library};

use crate::command::{CommandResult, parse_id, with_library, with_library_then_sweep};
use crate::knowledge::undo_id;

/// Everything the meeting page and the note page show of the curator's work on a source:
/// the core's read model (`trama_core::knowledge::views::source`).
pub fn source_knowledge(library: &Library, id: Id) -> CommandResult<SourceKnowledge> {
    Ok(source::source_knowledge(library, id)?)
}

/// What the curator made of a source (`source_not_found` when it is in the trash).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_source_knowledge(app: AppHandle, id: String) -> CommandResult<SourceKnowledge> {
    let id = parse_id(&id)?;
    with_library(app, move |library| source_knowledge(library, id)).await
}

/// Links a source to a project; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn assign_source_project(
    app: AppHandle,
    source_id: String,
    project_id: String,
) -> CommandResult<Option<String>> {
    let (source_id, project_id) = (parse_id(&source_id)?, parse_id(&project_id)?);
    // A second project leaves the source's items to place (#335).
    with_library_then_sweep(app, move |library| {
        Ok(undo_id(edits::assign(library, source_id, project_id)?))
    })
    .await
}

/// Takes a source out of a project; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn unassign_source_project(
    app: AppHandle,
    source_id: String,
    project_id: String,
) -> CommandResult<Option<String>> {
    let (source_id, project_id) = (parse_id(&source_id)?, parse_id(&project_id)?);
    with_library(app, move |library| {
        Ok(undo_id(edits::unassign(library, source_id, project_id)?))
    })
    .await
}

#[cfg(test)]
mod tests {
    //! The view itself is tested in the core (`crates/core/tests/views*.rs`); here, that
    //! the command returns the core's view, and its error codes.
    use super::*;
    use crate::command::CommandError;
    use crate::test_support::test_library;

    #[test]
    fn the_command_returns_the_core_view() {
        let (_dir, mut library) = test_library();
        let note = library.create_note("Notes", "Hello").unwrap().id;
        assert_eq!(
            source_knowledge(&library, note).unwrap(),
            source::source_knowledge(&library, note).unwrap()
        );
        library.trash(note).unwrap();
        assert_eq!(
            source_knowledge(&library, note),
            Err(CommandError::new("source_not_found"))
        );
    }
}
