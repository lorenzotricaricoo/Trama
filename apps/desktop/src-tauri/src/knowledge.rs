//! Bridge between the core's knowledge (projects, people, items and their evidence) and
//! the frontend: the reads of the project pages, and the commands of the user's edits
//! (see `docs/architecture/data-model.md`, Phase 2: knowledge). The rules of the edits
//! are the core's (`trama_core::knowledge::edits`).
//!
//! Every edit returns the id of the change it made, so the interface can offer *Undo*.

use tauri::State;
use trama_core::jobs::lock;
use trama_core::knowledge::views::ViewError;
use trama_core::knowledge::views::lists::{self, PersonRow, ProjectRow};
use trama_core::knowledge::views::pages::{self, PersonPage, ProjectPage};
use trama_core::knowledge::{
    self,
    edits::{self, EditError},
};
use trama_core::storage::{Change, Id, Library, Person, Project};

use crate::jobs::Core;

pub(crate) fn parse_id(id: &str) -> Result<Id, String> {
    Id::parse_str(id).map_err(|_| "invalid_id".to_owned())
}

pub(crate) fn storage_error(err: impl std::fmt::Display) -> String {
    err.to_string()
}

/// A read model the core could not give, as the code the interface translates
/// (`project_not_found`, …; see `trama_core::knowledge::views::ViewError`).
pub(crate) fn view_error(err: ViewError) -> String {
    if let ViewError::Page(cause) = &err {
        trama_core::diagnostic!("WARN", "cannot read the pages: {}", cause.code());
    }
    err.to_string()
}

/// An edit the core refused, as the code the interface translates (see
/// `trama_core::knowledge::edits::EditError`).
pub(crate) fn edit_error(err: EditError) -> String {
    err.to_string()
}

/// The change an edit made, the one *Undo* undoes.
pub(crate) fn change_id(change: Change) -> String {
    change.id.to_string()
}

/// The change an edit made, or `None` when the values were already in place.
pub(crate) fn undo_id(change: Option<Change>) -> Option<String> {
    change.map(change_id)
}

/// The project a merged one now lives in, or `None` if it was removed.
pub(crate) fn live_project(library: &Library, id: Id) -> Result<Option<Project>, String> {
    knowledge::live_project(library, id).map_err(storage_error)
}

/// The person a merged one now is, or `None` if they were removed.
pub(crate) fn live_person(library: &Library, id: Id) -> Result<Option<Person>, String> {
    knowledge::live_person(library, id).map_err(storage_error)
}

/// The Projects list: the core's read model (`trama_core::knowledge::views::lists`).
pub fn project_rows(library: &Library) -> Result<Vec<ProjectRow>, String> {
    lists::project_rows(library).map_err(storage_error)
}

/// The People list.
pub fn person_rows(library: &Library) -> Result<Vec<PersonRow>, String> {
    lists::person_rows(library).map_err(storage_error)
}

/// The page of a project: the core's read model (`trama_core::knowledge::views::pages`).
pub fn project_page(library: &Library, id: Id) -> Result<ProjectPage, String> {
    pages::project_page(library, id).map_err(view_error)
}

/// The page of a person.
pub fn person_page(library: &Library, id: Id) -> Result<PersonPage, String> {
    pages::person_page(library, id).map_err(view_error)
}

/// Projects for the sidebar and the Projects list.
#[tauri::command]
pub fn list_projects(core: State<'_, Core>) -> Result<Vec<ProjectRow>, String> {
    project_rows(&lock(&core.library))
}

/// The page of a project.
#[tauri::command]
pub fn get_project_page(core: State<'_, Core>, id: String) -> Result<ProjectPage, String> {
    project_page(&lock(&core.library), parse_id(&id)?)
}

/// Renames a project or changes its icon or colour; returns the change to undo.
#[tauri::command]
pub fn update_project_details(
    core: State<'_, Core>,
    id: String,
    name: Option<String>,
    icon: Option<String>,
    color: Option<String>,
) -> Result<Option<String>, String> {
    let id = parse_id(&id)?;
    let edit = edits::update_project(
        &mut lock(&core.library),
        id,
        name.as_deref(),
        icon.as_deref(),
        color.as_deref(),
    );
    edit.map(undo_id).map_err(edit_error)
}

/// Merges a project into another one; returns the change to undo.
#[tauri::command]
pub fn merge_projects(core: State<'_, Core>, id: String, into: String) -> Result<String, String> {
    let (id, into) = (parse_id(&id)?, parse_id(&into)?);
    edits::merge_project(&mut lock(&core.library), id, into)
        .map(change_id)
        .map_err(edit_error)
}

/// Undoes a change made by the user (from the *Undo* of a notice).
#[tauri::command]
pub fn undo_change(core: State<'_, Core>, change_id: String) -> Result<(), String> {
    let id = parse_id(&change_id)?;
    lock(&core.library)
        .undo_change(id)
        .map(|_| ())
        .map_err(storage_error)
}

/// People for the People list.
#[tauri::command]
pub fn list_people(core: State<'_, Core>) -> Result<Vec<PersonRow>, String> {
    person_rows(&lock(&core.library))
}

/// The page of a person.
#[tauri::command]
pub fn get_person_page(core: State<'_, Core>, id: String) -> Result<PersonPage, String> {
    person_page(&lock(&core.library), parse_id(&id)?)
}

/// Renames a person or changes their role; returns the change to undo.
#[tauri::command]
pub fn update_person_details(
    core: State<'_, Core>,
    id: String,
    name: Option<String>,
    role: Option<String>,
) -> Result<Option<String>, String> {
    let id = parse_id(&id)?;
    edits::update_person(
        &mut lock(&core.library),
        id,
        name.as_deref(),
        role.as_deref(),
    )
    .map(undo_id)
    .map_err(edit_error)
}

/// Adds another name of a person; returns the change to undo.
#[tauri::command]
pub fn add_person_name(
    core: State<'_, Core>,
    id: String,
    alias: String,
) -> Result<Option<String>, String> {
    let id = parse_id(&id)?;
    edits::add_person_alias(&mut lock(&core.library), id, &alias)
        .map(undo_id)
        .map_err(edit_error)
}

/// Merges a person into another one; returns the change to undo.
#[tauri::command]
pub fn merge_people(core: State<'_, Core>, id: String, into: String) -> Result<String, String> {
    let (id, into) = (parse_id(&id)?, parse_id(&into)?);
    edits::merge_person(&mut lock(&core.library), id, into)
        .map(change_id)
        .map_err(edit_error)
}

#[cfg(test)]
mod tests {
    //! The views themselves are tested in the core (`crates/core/tests/views*.rs`); here,
    //! that each command returns the core's view, and its error codes.
    use super::*;
    use serde_json::json;
    use trama_core::storage::{Actor, NewChange, TargetKind};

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
            project_rows(&library).unwrap(),
            lists::project_rows(&library).unwrap()
        );
        assert_eq!(
            person_rows(&library).unwrap(),
            lists::person_rows(&library).unwrap()
        );
        assert_eq!(
            project_page(&library, atlas).unwrap(),
            pages::project_page(&library, atlas).unwrap()
        );
        assert_eq!(
            person_page(&library, giulia).unwrap(),
            pages::person_page(&library, giulia).unwrap()
        );
        // The codes the interface translates.
        for (kind, id) in [(TargetKind::Project, atlas), (TargetKind::Person, giulia)] {
            library
                .apply_change(NewChange::remove(Actor::User, kind, id))
                .unwrap();
        }
        assert_eq!(
            project_page(&library, atlas),
            Err("project_not_found".to_owned())
        );
        assert_eq!(
            person_page(&library, giulia),
            Err("person_not_found".to_owned())
        );
        assert_eq!(parse_id("x"), Err("invalid_id".to_owned()));
    }
}
