//! The user's profile (Settings › Profile and the onboarding's "Who are you" step) and the
//! phase 2 welcome of a library upgraded from 0.1.0.
//!
//! The profile is the person with `is_me`: their name, the other names they go by and
//! their role. Edits go through the change API as the user's, so they show in the
//! history and can be undone, and the person is listed on the People page like anyone
//! else. The curator reads the name to know who "Io", the microphone track, is.
//!
//! The welcome asks once for the name and the curator's models. Answering or skipping it
//! stores `curator.backlog_ready` in the library, which lets the sources from phase 1 be
//! queued for the curator (#87); without a model for `extraction` they wait.

use serde::Serialize;
use serde_json::json;
use tauri::State;
use trama_core::jobs::lock;
use trama_core::storage::{Actor, ChangeOutcome, Fields, Library, NewChange, TargetKind};

use crate::jobs::Core;
use crate::knowledge::{PersonPayload, clean_name, person_payload};

/// Most other names kept for the user.
const MAX_ALIASES: usize = 12;

fn storage_error(err: impl std::fmt::Display) -> String {
    err.to_string()
}

/// The user, as Settings › Profile shows them.
pub fn profile(library: &Library) -> Result<PersonPayload, String> {
    Ok(person_payload(&library.me().map_err(storage_error)?))
}

/// The other names as typed: each on one line, without blanks, the name itself and
/// repeats (ignoring case), at most [`MAX_ALIASES`].
fn clean_aliases(name: &str, aliases: &[String]) -> Vec<String> {
    let mut seen = vec![name.to_lowercase()];
    let mut kept = Vec::new();
    for alias in aliases {
        let alias = clean_name(alias);
        let folded = alias.to_lowercase();
        if alias.is_empty() || seen.contains(&folded) {
            continue;
        }
        seen.push(folded);
        kept.push(alias);
        if kept.len() == MAX_ALIASES {
            break;
        }
    }
    kept
}

/// Saves the user's name, role and other names as one change by the user. Returns the
/// change to undo, or `None` when nothing changed. The name may stay empty.
pub fn update_profile(
    library: &mut Library,
    name: &str,
    role: &str,
    aliases: &[String],
) -> Result<Option<String>, String> {
    let me = library.me().map_err(storage_error)?;
    let name = clean_name(name);
    let role = clean_name(role);
    let aliases = clean_aliases(&name, aliases);
    let mut fields = Fields::new();
    if name != me.name {
        fields.insert("name".into(), name.into());
    }
    if role != me.role {
        fields.insert("role".into(), role.into());
    }
    let mut sorted = aliases.clone();
    sorted.sort_by_key(|alias| alias.to_lowercase());
    let mut current = me.aliases.clone();
    current.sort_by_key(|alias| alias.to_lowercase());
    if sorted != current {
        fields.insert("aliases".into(), json!(aliases));
    }
    if fields.is_empty() {
        return Ok(None);
    }
    let outcome = library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Person,
            me.id,
            fields,
        ))
        .map_err(storage_error)?;
    Ok(match outcome {
        ChangeOutcome::Applied(change) => Some(change.id.to_string()),
        ChangeOutcome::Skipped(_) => None,
    })
}

/// Whether the phase 2 welcome is shown at start.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CuratorWelcomePayload {
    pub needed: bool,
}

/// The user's profile.
#[tauri::command]
pub fn get_profile(core: State<'_, Core>) -> Result<PersonPayload, String> {
    profile(&lock(&core.library))
}

/// Saves the user's profile; returns the change to undo.
#[tauri::command]
pub fn update_profile_details(
    core: State<'_, Core>,
    name: String,
    role: String,
    aliases: Vec<String>,
) -> Result<Option<String>, String> {
    update_profile(&mut lock(&core.library), &name, &role, &aliases)
}

/// Whether to show the phase 2 welcome (a library upgraded from 0.1.0).
#[tauri::command]
pub fn curator_welcome_state(core: State<'_, Core>) -> Result<CuratorWelcomePayload, String> {
    let needed = lock(&core.library)
        .needs_curator_welcome()
        .map_err(storage_error)?;
    Ok(CuratorWelcomePayload { needed })
}

/// The welcome was answered or skipped: it is not shown again, and the sources from
/// phase 1 may be queued for the curator.
#[tauri::command]
pub fn finish_curator_welcome(core: State<'_, Core>) -> Result<(), String> {
    lock(&core.library)
        .set_curator_backlog_ready()
        .map_err(storage_error)?;
    core.runner.request_sweep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(dir.path()).unwrap();
        (dir, library)
    }

    #[test]
    fn the_profile_is_the_user_and_edits_are_the_users_changes() {
        let (_dir, mut library) = library();
        let me = profile(&library).unwrap();
        assert!(me.is_me);
        assert_eq!(me.name, "");

        let change = update_profile(
            &mut library,
            "  Giulia   Conti ",
            "Product manager",
            &[
                "Giuli".into(),
                " giuli ".into(),
                "giulia conti".into(),
                " ".into(),
            ],
        )
        .unwrap()
        .expect("a change");
        let me = library.me().unwrap();
        assert_eq!(me.name, "Giulia Conti");
        assert_eq!(me.role, "Product manager");
        assert_eq!(me.aliases, vec!["Giuli".to_owned()]);
        let history = library.history(TargetKind::Person, me.id).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].id.to_string(), change);
        assert_eq!(history[0].actor, Actor::User);

        // The same values again: nothing to record.
        assert_eq!(
            update_profile(
                &mut library,
                "Giulia Conti",
                "Product manager",
                &["Giuli".into()]
            )
            .unwrap(),
            None
        );
        // Undone like any change.
        library.undo_change(history[0].id).unwrap();
        assert_eq!(library.me().unwrap().name, "");
    }

    #[test]
    fn other_names_can_be_removed_and_the_name_emptied() {
        let (_dir, mut library) = library();
        update_profile(&mut library, "Giulia", "", &["Giuli".into(), "G.".into()]).unwrap();
        update_profile(&mut library, "", "", &[]).unwrap();
        let me = library.me().unwrap();
        assert_eq!(me.name, "");
        assert!(me.aliases.is_empty());
    }

    #[test]
    fn other_names_are_capped() {
        let many: Vec<String> = (0..20).map(|i| format!("Nome {i}")).collect();
        assert_eq!(clean_aliases("Giulia", &many).len(), MAX_ALIASES);
    }
}
