//! Bridge between the core's knowledge (projects, people, items and their evidence) and
//! the frontend: the reads of the project pages, and the commands of the user's edits
//! (see `docs/architecture/data-model.md`, Phase 2: knowledge). The rules of the edits
//! are the core's (`trama_core::knowledge::edits`).
//!
//! Every edit returns the id of the change it made, so the interface can offer *Undo*.

use serde::Deserialize;
use tauri::AppHandle;
use trama_core::knowledge::edits;
use trama_core::knowledge::views::actions::{self, ActionsFilter, ActionsView, Whose};
use trama_core::knowledge::views::lists::{self, PersonRow, ProjectRow};
use trama_core::knowledge::views::pages::{self, PersonPage, ProjectPage};
use trama_core::storage::{Change, Id, Library};

use crate::command::{CommandResult, parse_id, with_library, with_library_then_sweep};

/// The change an edit made, the one *Undo* undoes.
pub(crate) fn change_id(change: Change) -> String {
    change.id.to_string()
}

/// The change an edit made, or `None` when the values were already in place.
pub(crate) fn undo_id(change: Option<Change>) -> Option<String> {
    change.map(change_id)
}

/// The Projects list: the core's read model (`trama_core::knowledge::views::lists`).
pub fn project_rows(library: &Library) -> CommandResult<Vec<ProjectRow>> {
    Ok(lists::project_rows(library)?)
}

/// The People list.
pub fn person_rows(library: &Library) -> CommandResult<Vec<PersonRow>> {
    Ok(lists::person_rows(library)?)
}

/// The page of a project: the core's read model (`trama_core::knowledge::views::pages`).
/// A page that can't be read is `project_not_found`, `storage`, … (see
/// `trama_core::knowledge::views::ViewError`).
pub fn project_page(library: &Library, id: Id) -> CommandResult<ProjectPage> {
    Ok(pages::project_page(library, id)?)
}

/// The page of a person.
pub fn person_page(library: &Library, id: Id) -> CommandResult<PersonPage> {
    Ok(pages::person_page(library, id)?)
}

/// Whose actions the Actions screen asks for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ActionOwner {
    /// The user's.
    Mine,
    /// Everyone's, those with no owner included.
    Everyone,
    /// One person's.
    Person { id: String },
}

/// The Actions screen (#377): the core's read model
/// (`trama_core::knowledge::views::actions`). An unknown id is `invalid_id`, a removed
/// person `person_not_found`, a removed project `project_not_found`.
pub fn action_list(
    library: &Library,
    owner: &ActionOwner,
    closed: bool,
    project_id: Option<&str>,
) -> CommandResult<ActionsView> {
    let whose = match owner {
        ActionOwner::Mine => Whose::Mine,
        ActionOwner::Everyone => Whose::Everyone,
        ActionOwner::Person { id } => Whose::Person(parse_id(id)?),
    };
    let project_id = project_id.map(parse_id).transpose()?;
    Ok(actions::actions(
        library,
        &ActionsFilter {
            whose,
            closed,
            project_id,
        },
    )?)
}

/// The actions across projects: `owner`'s, open or `closed`, of one project or of all.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn list_actions(
    app: AppHandle,
    owner: ActionOwner,
    closed: bool,
    project_id: Option<String>,
) -> CommandResult<ActionsView> {
    with_library(app, move |library| {
        action_list(library, &owner, closed, project_id.as_deref())
    })
    .await
}

/// Projects for the sidebar and the Projects list.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn list_projects(app: AppHandle) -> CommandResult<Vec<ProjectRow>> {
    with_library(app, |library| project_rows(library)).await
}

/// The page of a project.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_project_page(app: AppHandle, id: String) -> CommandResult<ProjectPage> {
    let id = parse_id(&id)?;
    with_library(app, move |library| project_page(library, id)).await
}

/// Renames a project or changes its icon or colour; returns the change to undo. A refusal
/// is the core's code (see `trama_core::knowledge::edits::EditError`).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn update_project_details(
    app: AppHandle,
    id: String,
    name: Option<String>,
    icon: Option<String>,
    color: Option<String>,
) -> CommandResult<Option<String>> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        let change = edits::update_project(
            library,
            id,
            name.as_deref(),
            icon.as_deref(),
            color.as_deref(),
        )?;
        Ok(undo_id(change))
    })
    .await
}

/// Merges a project into another one; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn merge_projects(app: AppHandle, id: String, into: String) -> CommandResult<String> {
    let (id, into) = (parse_id(&id)?, parse_id(&into)?);
    with_library(app, move |library| {
        Ok(change_id(edits::merge_project(library, id, into)?))
    })
    .await
}

/// Undoes a change made by the user (from the *Undo* of a notice).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn undo_change(app: AppHandle, change_id: String) -> CommandResult<()> {
    let id = parse_id(&change_id)?;
    // Undoing the removal of a project may give a source several again (#335).
    with_library_then_sweep(app, move |library| {
        library.undo_change(id)?;
        Ok(())
    })
    .await
}

/// People for the People list.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn list_people(app: AppHandle) -> CommandResult<Vec<PersonRow>> {
    with_library(app, |library| person_rows(library)).await
}

/// The page of a person.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_person_page(app: AppHandle, id: String) -> CommandResult<PersonPage> {
    let id = parse_id(&id)?;
    with_library(app, move |library| person_page(library, id)).await
}

/// Renames a person or changes their role; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn update_person_details(
    app: AppHandle,
    id: String,
    name: Option<String>,
    role: Option<String>,
) -> CommandResult<Option<String>> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        let change = edits::update_person(library, id, name.as_deref(), role.as_deref())?;
        Ok(undo_id(change))
    })
    .await
}

/// Adds another name of a person; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn add_person_name(
    app: AppHandle,
    id: String,
    alias: String,
) -> CommandResult<Option<String>> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        Ok(undo_id(edits::add_person_alias(library, id, &alias)?))
    })
    .await
}

/// Merges a person into another one; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn merge_people(app: AppHandle, id: String, into: String) -> CommandResult<String> {
    let (id, into) = (parse_id(&id)?, parse_id(&into)?);
    with_library(app, move |library| {
        Ok(change_id(edits::merge_person(library, id, into)?))
    })
    .await
}

#[cfg(test)]
mod tests {
    //! The views themselves are tested in the core (`crates/core/tests/views*.rs`); here,
    //! that each command returns the core's view, and its error codes.
    use super::*;
    use crate::command::CommandError;
    use crate::test_support::test_library;
    use serde_json::json;
    use trama_core::storage::{Actor, NewChange, TargetKind};

    #[test]
    fn the_commands_return_the_core_views() {
        let (_dir, mut library) = test_library();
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
            Err(CommandError::new("project_not_found"))
        );
        assert_eq!(
            person_page(&library, giulia),
            Err(CommandError::new("person_not_found"))
        );
        assert_eq!(parse_id("x"), Err(CommandError::new("invalid_id")));
    }

    #[test]
    fn the_action_list_is_the_core_view_and_says_why_it_cannot_be_read() {
        let (_dir, mut library) = test_library();
        let create = |library: &mut Library, kind, values: serde_json::Value| {
            library
                .apply_change(NewChange::create(
                    Actor::User,
                    kind,
                    values.as_object().unwrap().clone(),
                ))
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        };
        let me = library.me().unwrap().id;
        let atlas = create(
            &mut library,
            TargetKind::Project,
            json!({ "name": "Atlas" }),
        );
        let ugo = create(&mut library, TargetKind::Person, json!({ "name": "Ugo" }));
        for owner in [me, ugo] {
            create(
                &mut library,
                TargetKind::Item,
                json!({ "kind": "action", "text": "Send the draft",
                        "owner_id": owner.to_string(), "project_id": atlas.to_string() }),
            );
        }

        let filter = |whose, closed, project_id| ActionsFilter {
            whose,
            closed,
            project_id,
        };
        for (owner, whose) in [
            (ActionOwner::Mine, Whose::Mine),
            (ActionOwner::Everyone, Whose::Everyone),
            (
                ActionOwner::Person {
                    id: ugo.to_string(),
                },
                Whose::Person(ugo),
            ),
        ] {
            for closed in [false, true] {
                assert_eq!(
                    action_list(&library, &owner, closed, None).unwrap(),
                    actions::actions(&library, &filter(whose, closed, None)).unwrap()
                );
            }
        }
        let atlas_id = atlas.to_string();
        let in_atlas = action_list(&library, &ActionOwner::Everyone, false, Some(&atlas_id));
        assert_eq!(in_atlas.unwrap().actions.len(), 2);
        let mine = action_list(&library, &ActionOwner::Mine, false, None).unwrap();
        assert_eq!(mine.actions.len(), 1);

        // The codes the interface translates.
        let unknown = ActionOwner::Person { id: "x".into() };
        assert_eq!(
            action_list(&library, &unknown, false, None),
            Err(CommandError::new("invalid_id"))
        );
        assert_eq!(
            action_list(&library, &ActionOwner::Mine, false, Some("x")),
            Err(CommandError::new("invalid_id"))
        );
        for (kind, id) in [(TargetKind::Project, atlas), (TargetKind::Person, ugo)] {
            library
                .apply_change(NewChange::remove(Actor::User, kind, id))
                .unwrap();
        }
        let ugo = ActionOwner::Person {
            id: ugo.to_string(),
        };
        assert_eq!(
            action_list(&library, &ugo, false, None),
            Err(CommandError::new("person_not_found"))
        );
        assert_eq!(
            action_list(&library, &ActionOwner::Everyone, false, Some(&atlas_id)),
            Err(CommandError::new("project_not_found"))
        );
    }

    #[test]
    fn the_owner_arrives_as_the_frontend_sends_it() {
        let parse = |value| serde_json::from_value::<ActionOwner>(value).unwrap();
        assert_eq!(parse(json!({ "kind": "mine" })), ActionOwner::Mine);
        assert_eq!(parse(json!({ "kind": "everyone" })), ActionOwner::Everyone);
        assert_eq!(
            parse(json!({ "kind": "person", "id": "abc" })),
            ActionOwner::Person { id: "abc".into() }
        );
    }
}
