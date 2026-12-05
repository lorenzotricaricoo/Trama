//! The tiles of Home that phase 2 adds (#85): the counts in the header, the curator's
//! latest changes with *Undo*, the active projects and the people seen most recently.
//! The latest meetings and notes still come from the Sources list, the doubts from the
//! Doubts queue.

use tauri::AppHandle;
use trama_core::knowledge::views::home::{self, Home};
use trama_core::storage::{Library, Timestamp};

use crate::command::{CommandResult, with_library};

/// What the knowledge tiles of Home show: the core's read model
/// (`trama_core::knowledge::views::home`).
pub fn home(library: &Library, week_start: Timestamp, now: Timestamp) -> CommandResult<Home> {
    Ok(home::home(library, week_start, now)?)
}

/// The phase 2 tiles of Home; `week_start` is the start of this week in the user's zone.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_home(app: AppHandle, week_start: i64) -> CommandResult<Home> {
    with_library(app, move |library| {
        let now = library.now();
        home(library, week_start, now)
    })
    .await
}

#[cfg(test)]
mod tests {
    //! The view itself is tested in the core (`crates/core/tests/views*.rs`); here, that
    //! the command returns the core's view, and its error codes.
    use super::*;

    #[test]
    fn the_command_returns_the_core_view() {
        let dir = tempfile::TempDir::new().unwrap();
        let library = Library::open(dir.path()).unwrap();
        let now = library.now();
        assert_eq!(
            home(&library, 0, now).unwrap(),
            home::home(&library, 0, now).unwrap()
        );
    }
}
