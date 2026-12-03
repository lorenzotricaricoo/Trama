//! The tiles of Home that phase 2 adds (#85): the counts in the header, the curator's
//! latest changes with *Undo*, the active projects and the people seen most recently.
//! The latest meetings and notes still come from the Sources list, the doubts from the
//! Doubts queue.

use tauri::State;
use trama_core::jobs::lock;
use trama_core::knowledge::views::home::{self, Home};
use trama_core::storage::{Library, Timestamp};

use crate::jobs::Core;
use crate::knowledge::storage_error;

/// What the knowledge tiles of Home show: the core's read model
/// (`trama_core::knowledge::views::home`).
pub fn home(library: &Library, week_start: Timestamp, now: Timestamp) -> Result<Home, String> {
    home::home(library, week_start, now).map_err(storage_error)
}

/// The phase 2 tiles of Home; `week_start` is the start of this week in the user's zone.
#[tauri::command]
pub fn get_home(core: State<'_, Core>, week_start: i64) -> Result<Home, String> {
    let library = lock(&core.library);
    let now = library.now();
    home(&library, week_start, now)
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
