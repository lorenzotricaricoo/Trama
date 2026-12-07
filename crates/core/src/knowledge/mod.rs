//! The knowledge as its clients use it: the user's edits ([`edits`]), the answers to the
//! doubts ([`doubts`]), the read models ([`views`]), the project brief for an assistant
//! ([`brief`]) and how a project or a person is found again after a merge.
//!
//! The storage layer ([`crate::storage`]) holds the rows and the changes; this module
//! holds the rules every client follows when the user changes them, so the desktop
//! shell, and later the CLI and the MCP server, only translate (principle A1).

pub mod brief;
pub mod doubts;
pub mod edits;
pub mod views;

use crate::storage::{Id, Library, Person, Project, Result, StorageError};

/// The project a merged one now lives in, following the chain of merges; `None` if it,
/// or the one it went into, was removed. An unknown id is
/// [`StorageError::NotFound`].
pub fn live_project(library: &Library, id: Id) -> Result<Option<Project>> {
    let mut project = library.project(id)?;
    for _ in 0..crate::storage::MAX_MERGE_DEPTH {
        if project.removed_at.is_some() {
            return Ok(None);
        }
        match project.merged_into_id {
            Some(into) => project = library.project(into)?,
            None => return Ok(Some(project)),
        }
    }
    Ok(None)
}

/// The person a merged one now is, following the chain of merges; `None` if they, or
/// the one they went into, were removed. An unknown id is [`StorageError::NotFound`].
pub fn live_person(library: &Library, id: Id) -> Result<Option<Person>> {
    let mut person = library.person(id)?;
    for _ in 0..crate::storage::MAX_MERGE_DEPTH {
        if person.removed_at.is_some() {
            return Ok(None);
        }
        match person.merged_into_id {
            Some(into) => person = library.person(into)?,
            None => return Ok(Some(person)),
        }
    }
    Ok(None)
}

/// Whether an error is the library's "no such record".
pub(crate) fn is_not_found(err: &StorageError) -> bool {
    matches!(err, StorageError::NotFound { .. })
}
