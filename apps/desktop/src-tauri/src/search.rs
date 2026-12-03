//! Bridge between the core's knowledge search and the command bar: projects, people and
//! items whose names or text contain what is typed, each with what a click opens (see
//! `docs/design/information-architecture.md`, the command bar).

use tauri::State;
use trama_core::jobs::lock;
use trama_core::knowledge::views::search::{self, KnowledgeHits};
use trama_core::storage::{KnowledgeResults, Library};

use crate::jobs::Core;
use crate::knowledge::storage_error;

/// Results of each kind returned when the caller does not say.
const DEFAULT_RESULTS: u32 = 5;

/// Most results of each kind returned by one call.
const MAX_RESULTS: u32 = 20;

/// Longest search accepted, in characters; longer input is cut.
const MAX_QUERY_CHARS: usize = 200;

/// What the command bar shows of what the core found: the core's read model
/// (`trama_core::knowledge::views::search`).
pub fn results_payload(
    library: &Library,
    results: &KnowledgeResults,
) -> Result<KnowledgeHits, String> {
    search::knowledge_hits(library, results).map_err(storage_error)
}

/// Projects, people and items whose name, other name or text contains every word of
/// `query` (ignoring case and accents), best first, at most `limit` of each kind. Used by
/// the command bar.
#[tauri::command]
pub fn search_knowledge(
    core: State<'_, Core>,
    query: String,
    limit: Option<u32>,
) -> Result<KnowledgeHits, String> {
    let query: String = query.chars().take(MAX_QUERY_CHARS).collect();
    let limit = limit.unwrap_or(DEFAULT_RESULTS).clamp(1, MAX_RESULTS);
    let library = lock(&core.library);
    let results = library
        .search_knowledge(&query, limit)
        .map_err(|err| err.to_string())?;
    results_payload(&library, &results)
}

#[cfg(test)]
mod tests {
    //! The view itself is tested in the core (`crates/core/tests/views*.rs`); here, that
    //! the command returns the core's view.
    use super::*;

    #[test]
    fn the_command_returns_the_core_view() {
        let dir = tempfile::TempDir::new().unwrap();
        let library = Library::open(dir.path()).unwrap();
        let results = library.search_knowledge("atlas", DEFAULT_RESULTS).unwrap();
        assert_eq!(
            results_payload(&library, &results).unwrap(),
            search::knowledge_hits(&library, &results).unwrap()
        );
    }
}
