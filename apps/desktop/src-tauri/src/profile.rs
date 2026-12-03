//! The user's profile (Settings › Profile and the onboarding's "Who are you" step) and the
//! phase 2 welcome of a library upgraded from 0.1.0.
//!
//! The profile is the person with `is_me`: their name, the other names they go by and
//! their role. Edits go through the change API as the user's, so they show in the
//! history and can be undone, and the person is listed on the People page like anyone
//! else. The curator reads the name to know who "Io", the microphone track, is. How the
//! names are cleaned is the core's rule (`trama_core::knowledge::edits::update_profile`).
//!
//! The welcome asks once for the name and the curator's models. Answering or skipping it
//! stores `curator.backlog_ready` in the library, which lets the sources from phase 1 be
//! queued for the curator (#87); without a model for `extraction` they wait.

use serde::Serialize;
use tauri::State;
use trama_core::jobs::lock;
use trama_core::knowledge::edits;
use trama_core::knowledge::views::PersonView;
use trama_core::storage::Library;

use crate::jobs::Core;
use crate::knowledge::{edit_error, undo_id};

fn storage_error(err: impl std::fmt::Display) -> String {
    err.to_string()
}

/// The user, as Settings › Profile shows them.
pub fn profile(library: &Library) -> Result<PersonView, String> {
    Ok(PersonView::from(&library.me().map_err(storage_error)?))
}

/// Whether the phase 2 welcome is shown at start.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CuratorWelcomePayload {
    pub needed: bool,
}

/// The user's profile.
#[tauri::command]
pub fn get_profile(core: State<'_, Core>) -> Result<PersonView, String> {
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
    edits::update_profile(&mut lock(&core.library), &name, &role, &aliases)
        .map(undo_id)
        .map_err(edit_error)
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
