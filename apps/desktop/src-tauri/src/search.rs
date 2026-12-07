//! Bridge between the core's knowledge search and the command bar: projects, people and
//! items whose names or text contain what is typed, each with what a click opens (see
//! `docs/design/information-architecture.md`, the command bar).

use tauri::AppHandle;
use trama_core::knowledge::views::search::{self, KnowledgeHits};
use trama_core::storage::{KnowledgeResults, Library};

use crate::command::{CommandResult, with_library};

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
) -> CommandResult<KnowledgeHits> {
    Ok(search::knowledge_hits(library, results)?)
}

/// Projects, people and items whose name, other name or text contains every word of
/// `query` (ignoring case and accents), best first, at most `limit` of each kind; when
/// there are none, those with some of its words, and `matched` says so
/// (`Library::find_knowledge`). Used by the command bar.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn search_knowledge(
    app: AppHandle,
    query: String,
    limit: Option<u32>,
) -> CommandResult<KnowledgeHits> {
    let query: String = query.chars().take(MAX_QUERY_CHARS).collect();
    let limit = limit.unwrap_or(DEFAULT_RESULTS).clamp(1, MAX_RESULTS);
    with_library(app, move |library| {
        let results = library.find_knowledge(&query, limit)?;
        results_payload(library, &results)
    })
    .await
}

#[cfg(test)]
mod tests {
    //! The view itself is tested in the core (`crates/core/tests/views*.rs`); here, that
    //! the command returns the core's view.
    use super::*;
    use crate::test_support::test_library;

    #[test]
    fn the_command_returns_the_core_view() {
        let (_dir, library) = test_library();
        let results = library.search_knowledge("atlas", DEFAULT_RESULTS).unwrap();
        assert_eq!(
            results_payload(&library, &results).unwrap(),
            search::knowledge_hits(&library, &results).unwrap()
        );
    }
}
