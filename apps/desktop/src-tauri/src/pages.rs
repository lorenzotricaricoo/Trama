//! Bridge between the core's pages and the frontend: the cited overview of a project or a
//! person, and its past versions (ADR 0009, "Pages").
//!
//! A statement cites items and quotes; the frontend gets them as citations it can open,
//! each item as the quotes it has (a meeting at the minute, a note at the passage).

use tauri::State;
use trama_core::jobs::lock;
use trama_core::knowledge::views::ViewError;
use trama_core::knowledge::views::pages::{self, PageVersionRow, PageVersionView};
use trama_core::storage::{Id, Library};

use crate::jobs::Core;

fn view_error(err: ViewError) -> String {
    match err {
        ViewError::Storage(err) | ViewError::Page(err) => {
            trama_core::diagnostic!("WARN", "cannot read the pages: {}", err.code());
            "storage".to_owned()
        }
        other => other.to_string(),
    }
}

fn parse_id(id: &str) -> Result<Id, String> {
    Id::parse_str(id).map_err(|_| format!("invalid id {id:?}"))
}

/// The versions of a page, the newest first: the core's read model
/// (`trama_core::knowledge::views::pages`).
pub fn page_versions(library: &Library, page_id: Id) -> Result<Vec<PageVersionRow>, String> {
    pages::page_versions(library, page_id).map_err(|err| view_error(err.into()))
}

/// One version of a page, with the sources it cites.
pub fn page_version(library: &Library, version_id: Id) -> Result<PageVersionView, String> {
    pages::page_version(library, version_id).map_err(view_error)
}

/// The versions of a page, for its history.
#[tauri::command]
pub fn list_page_versions(
    core: State<'_, Core>,
    page_id: String,
) -> Result<Vec<PageVersionRow>, String> {
    page_versions(&lock(&core.library), parse_id(&page_id)?)
}

/// A past version of a page.
#[tauri::command]
pub fn get_page_version(
    core: State<'_, Core>,
    version_id: String,
) -> Result<PageVersionView, String> {
    page_version(&lock(&core.library), parse_id(&version_id)?)
}

#[cfg(test)]
mod tests {
    //! The view itself is tested in the core (`crates/core/tests/views*.rs`); here, that
    //! the command returns the core's view, and its error codes.
    use super::*;

    #[test]
    fn the_commands_return_the_core_views() {
        let dir = tempfile::TempDir::new().unwrap();
        let library = Library::open(dir.path()).unwrap();
        let unknown = Id::now_v7();
        assert_eq!(page_versions(&library, unknown), Ok(Vec::new()));
        assert_eq!(
            page_version(&library, unknown),
            Err("page_version_not_found".to_owned())
        );
        assert_eq!(parse_id("x"), Err("invalid id \"x\"".to_owned()));
    }
}
