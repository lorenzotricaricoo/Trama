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
use tauri::AppHandle;
use trama_core::jobs::lock;
use trama_core::knowledge::edits;
use trama_core::knowledge::views::PersonView;
use trama_core::storage::Library;

use crate::command::{CommandResult, with_core, with_library};
use crate::knowledge::undo_id;

/// The user, as Settings › Profile shows them.
pub fn profile(library: &Library) -> CommandResult<PersonView> {
    Ok(PersonView::from(&library.me()?))
}

/// Whether the phase 2 welcome is shown at start.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CuratorWelcomePayload {
    pub needed: bool,
}

/// The user's profile.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_profile(app: AppHandle) -> CommandResult<PersonView> {
    with_library(app, |library| profile(library)).await
}

/// Saves the user's profile; returns the change to undo.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn update_profile_details(
    app: AppHandle,
    name: String,
    role: String,
    aliases: Vec<String>,
) -> CommandResult<Option<String>> {
    with_library(app, move |library| {
        Ok(undo_id(edits::update_profile(
            library, &name, &role, &aliases,
        )?))
    })
    .await
}

/// Whether to show the phase 2 welcome (a library upgraded from 0.1.0).
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn curator_welcome_state(app: AppHandle) -> CommandResult<CuratorWelcomePayload> {
    with_library(app, |library| {
        Ok(CuratorWelcomePayload {
            needed: library.needs_curator_welcome()?,
        })
    })
    .await
}

/// The welcome was answered or skipped: it is not shown again, and the sources from
/// phase 1 may be queued for the curator.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn finish_curator_welcome(app: AppHandle) -> CommandResult<()> {
    with_core(app, |_, core| {
        lock(&core.library).set_curator_backlog_ready()?;
        core.runner.request_sweep();
        Ok(())
    })
    .await
}
