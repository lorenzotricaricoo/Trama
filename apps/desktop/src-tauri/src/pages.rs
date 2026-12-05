//! Bridge between the core's pages and the frontend: the cited overview of a project or a
//! person, and its past versions (ADR 0009, "Pages").
//!
//! A statement cites items and quotes; the frontend gets them as citations it can open,
//! each item as the quotes it has (a meeting at the minute, a note at the passage).

use tauri::AppHandle;
use trama_core::knowledge::views::pages::{self, PageVersionRow, PageVersionView};
use trama_core::storage::{Id, Library};

use crate::command::{CommandResult, parse_id, with_library};

/// The versions of a page, the newest first: the core's read model
/// (`trama_core::knowledge::views::pages`).
pub fn page_versions(library: &Library, page_id: Id) -> CommandResult<Vec<PageVersionRow>> {
    Ok(pages::page_versions(library, page_id)?)
}

/// One version of a page, with the sources it cites (`page_version_not_found` when it is
/// unknown).
pub fn page_version(library: &Library, version_id: Id) -> CommandResult<PageVersionView> {
    Ok(pages::page_version(library, version_id)?)
}

/// The versions of a page, for its history.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn list_page_versions(
    app: AppHandle,
    page_id: String,
) -> CommandResult<Vec<PageVersionRow>> {
    let id = parse_id(&page_id)?;
    with_library(app, move |library| page_versions(library, id)).await
}

/// A past version of a page.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_page_version(
    app: AppHandle,
    version_id: String,
) -> CommandResult<PageVersionView> {
    let id = parse_id(&version_id)?;
    with_library(app, move |library| page_version(library, id)).await
}

#[cfg(test)]
mod tests {
    //! The view itself is tested in the core (`crates/core/tests/views*.rs`); here, that
    //! the command returns the core's view, and its error codes.
    use super::*;
    use crate::command::CommandError;

    #[test]
    fn the_commands_return_the_core_views() {
        let dir = tempfile::TempDir::new().unwrap();
        let library = Library::open(dir.path()).unwrap();
        let unknown = Id::now_v7();
        assert_eq!(page_versions(&library, unknown), Ok(Vec::new()));
        assert_eq!(
            page_version(&library, unknown),
            Err(CommandError::new("page_version_not_found"))
        );
        assert_eq!(parse_id("x"), Err(CommandError::new("invalid_id")));
    }
}
