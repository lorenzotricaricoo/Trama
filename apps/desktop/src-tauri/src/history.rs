//! The history of a page (the Cronologia drawer) and the commands of the user's own
//! actions on its items: closing an action by hand, correcting an item (#386), and the
//! notes for the curator (ADR 0009, "What the user can do"). Their rules are the core's
//! (`trama_core::knowledge::edits`). Every action is a change, so it shows in the history
//! and can be undone.

use serde::Deserialize;
use tauri::AppHandle;
use trama_core::knowledge::edits::{self, ItemPatch};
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

/// One correction of an item by hand (#386), as the "…" menu of a row makes it: one field
/// at a time. An empty id or date (`null`) clears the field.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(tag = "field", rename_all = "camelCase")]
pub enum ItemCorrection {
    /// The item's text.
    Text { text: String },
    /// An action's owner, or no one.
    Owner { id: Option<String> },
    /// An action's due date (`YYYY-MM-DD`), or none.
    DueOn { date: Option<String> },
    /// A decision's date (`YYYY-MM-DD`), or none.
    DecidedOn { date: Option<String> },
    /// The item's project, or none.
    Project { id: Option<String> },
}

/// Corrects an item: the core's rules (`edits::update_item`). An id that is not one is
/// `invalid_id`.
pub fn correct_item(
    library: &mut Library,
    id: Id,
    correction: ItemCorrection,
) -> CommandResult<String> {
    let id_of = |id: Option<String>| id.as_deref().map(parse_id).transpose();
    let patch = match correction {
        ItemCorrection::Text { text } => ItemPatch {
            text: Some(text),
            ..ItemPatch::default()
        },
        ItemCorrection::Owner { id } => ItemPatch {
            owner_id: Some(id_of(id)?),
            ..ItemPatch::default()
        },
        ItemCorrection::DueOn { date } => ItemPatch {
            due_on: Some(date),
            ..ItemPatch::default()
        },
        ItemCorrection::DecidedOn { date } => ItemPatch {
            decided_on: Some(date),
            ..ItemPatch::default()
        },
        ItemCorrection::Project { id } => ItemPatch {
            project_id: Some(id_of(id)?),
            ..ItemPatch::default()
        },
    };
    Ok(change_id(edits::update_item(library, id, &patch)?))
}

/// Corrects one field of an item by hand; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn update_item(
    app: AppHandle,
    id: String,
    correction: ItemCorrection,
) -> CommandResult<String> {
    let id = parse_id(&id)?;
    with_library(app, move |library| correct_item(library, id, correction)).await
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
    use crate::test_support::test_library;
    use serde_json::json;
    use trama_core::storage::{Actor, NewChange};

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

    #[test]
    fn an_item_is_corrected_one_field_at_a_time_with_the_core_s_codes() {
        let (_dir, mut library) = test_library();
        let create = |library: &mut Library, kind, values: serde_json::Value| {
            library
                .apply_change(NewChange::create(
                    Actor::Curator,
                    kind,
                    values.as_object().unwrap().clone(),
                ))
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        };
        let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
        let giulia = create(&mut library, TargetKind::Person, json!({"name": "Giulia"}));
        let action = create(
            &mut library,
            TargetKind::Item,
            json!({"kind": "action", "text": "Send the keys"}),
        );
        let decision = create(
            &mut library,
            TargetKind::Item,
            json!({"kind": "decision", "text": "OAuth"}),
        );
        let correct = |library: &mut Library, id, correction| {
            correct_item(library, id, correction).map(|change| !change.is_empty())
        };
        for (id, correction) in [
            (
                action,
                ItemCorrection::Text {
                    text: "Send the spare keys".into(),
                },
            ),
            (
                action,
                ItemCorrection::Owner {
                    id: Some(giulia.to_string()),
                },
            ),
            (
                action,
                ItemCorrection::DueOn {
                    date: Some("2026-05-22".into()),
                },
            ),
            (
                action,
                ItemCorrection::Project {
                    id: Some(atlas.to_string()),
                },
            ),
            (action, ItemCorrection::Owner { id: None }),
            (
                decision,
                ItemCorrection::DecidedOn {
                    date: Some("2026-04-30".into()),
                },
            ),
        ] {
            assert_eq!(correct(&mut library, id, correction.clone()), Ok(true));
        }
        let item = library.item(action).unwrap().item;
        assert_eq!(item.text, "Send the spare keys");
        assert_eq!(item.owner_id, None);
        assert_eq!(item.due_on.as_deref(), Some("2026-05-22"));
        assert_eq!(item.project_id, Some(atlas));

        for (id, correction, code) in [
            (
                action,
                ItemCorrection::Owner {
                    id: Some("x".into()),
                },
                "invalid_id",
            ),
            (
                action,
                ItemCorrection::Text { text: " ".into() },
                "empty_text",
            ),
            (
                decision,
                ItemCorrection::DueOn {
                    date: Some("2026-05-22".into()),
                },
                "field_not_for_kind",
            ),
            (
                action,
                ItemCorrection::DueOn {
                    date: Some("tomorrow".into()),
                },
                "invalid_date",
            ),
            (
                action,
                ItemCorrection::Project {
                    id: Some(atlas.to_string()),
                },
                "nothing_to_change",
            ),
        ] {
            assert_eq!(
                correct(&mut library, id, correction),
                Err(CommandError::new(code))
            );
        }
        // The payload as the frontend sends it.
        let sent: ItemCorrection =
            serde_json::from_value(json!({"field": "dueOn", "date": null})).unwrap();
        assert_eq!(sent, ItemCorrection::DueOn { date: None });
    }
}
