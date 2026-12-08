//! The sources in the trash, as the Trash filter of Sources lists them, and the counts of
//! the filters of Sources.

use serde::Serialize;

use super::SourceRow;
use crate::storage::{
    Library, ProjectFilter, Result, TRASH_RETENTION_DAYS, Timestamp, trash_expires_at,
};

/// A source in the trash, as the Trash filter of Sources lists it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TrashedSource {
    #[serde(flatten)]
    pub source: SourceRow,
    /// When it was moved to the trash.
    pub deleted_at: Timestamp,
    /// When it goes for good, unless restored first.
    pub expires_at: Timestamp,
}

/// How many sources there are of each kind, for the filters of Sources.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SourceCounts {
    pub meetings: u32,
    pub notes: u32,
    pub documents: u32,
    /// Sources of every kind that belong to no project.
    pub without_project: u32,
    /// Sources in the trash, of every kind and project.
    pub trash: u32,
    /// How many days a source stays in the trash before it goes for good.
    pub trash_retention_days: i64,
}

/// The sources in the trash, most recently trashed first: one statement.
pub fn trash_list(library: &Library) -> Result<Vec<TrashedSource>> {
    Ok(library
        .trashed_source_items()?
        .iter()
        .map(|item| {
            let deleted_at = item.source.deleted_at.unwrap_or_default();
            TrashedSource {
                source: SourceRow::from(item),
                deleted_at,
                expires_at: trash_expires_at(deleted_at),
            }
        })
        .collect())
}

/// How many meetings and notes are not in the trash (of the sources `project` keeps),
/// how many belong to no project, and how many are in the trash: three statements.
pub fn source_counts(library: &Library, project: ProjectFilter) -> Result<SourceCounts> {
    let counts = library.source_counts_in(project)?;
    let without = library.source_counts_in(ProjectFilter::Without)?;
    Ok(SourceCounts {
        meetings: counts.meetings,
        notes: counts.notes,
        documents: counts.documents,
        without_project: without.meetings + without.notes + without.documents,
        trash: library.trash_count()?,
        trash_retention_days: TRASH_RETENTION_DAYS,
    })
}
