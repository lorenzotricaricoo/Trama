//! The methods of version 1, each built on a read model and rendered in English.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::{Answer, ApiError, ErrorCode, excerpt_markdown, excerpt_plain};
use crate::curator::job::local_utc_offset_minutes;
use crate::knowledge::brief::markdown::{
    cites, clock, entry_line, person_name, source_lines, source_name, stale_overview,
};
use crate::knowledge::brief::{
    self, BriefEntry, entry_of, overview_stale_since, overview_statements, plain_markdown,
    render_markdown, source_numbers,
};
use crate::knowledge::views::lists::project_rows;
use crate::knowledge::views::pages::person_page;
use crate::knowledge::views::search::{knowledge_hits, matched_str};
use crate::knowledge::views::{ItemView, PersonView, ProjectView, SourceRow};
use crate::storage::{
    HitTarget, Id, Library, Matched, SourceKind, StorageError, Timestamp, date_of,
};

/// The most results of each kind [`search`] gives.
pub const MAX_SEARCH_LIMIT: u32 = 50;
/// The most characters of content a page of [`read_source`] holds.
pub const PAGE_CHARS: usize = 8_000;
/// The most words of a task [`task_brief`] searches for.
pub const MAX_TASK_WORDS: usize = 12;
/// The shortest word of a task [`task_brief`] searches for.
pub const MIN_TASK_WORD_CHARS: usize = 3;
/// The most passages [`task_brief`] gives.
pub const MAX_TASK_PASSAGES: usize = 10;
/// The items read per word by [`task_brief`].
const TASK_ITEM_HITS: u32 = 200;
/// The sources read per word by [`task_brief`].
const TASK_SOURCE_HITS: u32 = 50;

fn day(at: Timestamp) -> String {
    date_of(at, local_utc_offset_minutes(at))
}

fn to_data(value: &impl serde::Serialize) -> Result<Value, ApiError> {
    serde_json::to_value(value)
        .map_err(|_| ApiError::new(ErrorCode::Internal, "The answer could not be written."))
}

/// The text of `lines`, without trailing blank lines. [`super::handle`] puts the data note
/// before it.
fn finish(mut lines: Vec<String>) -> String {
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    format!("{}\n", lines.join("\n"))
}

/// The brief's line for `entry`; a less certain one names its kind and says so.
fn entry_with_confidence(entry: &BriefEntry) -> String {
    let line = entry_line(entry, !entry.confident, &day);
    if entry.confident {
        line
    } else {
        format!("{line} (less certain: mentioned, not confirmed)")
    }
}

/// " (+N less certain)" beside a count, nothing when there are none (#336).
fn less_certain(count: u32) -> String {
    if count == 0 {
        String::new()
    } else {
        format!(" (+{count} less certain)")
    }
}

/// The projects, archived ones included, by name, with their counts.
pub fn list_projects(library: &Library) -> Result<Answer, ApiError> {
    let rows = project_rows(library)?;
    let mut lines = vec!["# Projects".to_string(), String::new()];
    if rows.is_empty() {
        lines.push("No projects yet.".into());
    }
    for row in &rows {
        let project = &row.project;
        let mut line = format!("- {} (id `{}`)", plain_markdown(&project.name), project.id);
        if project.archived {
            line.push_str(", archived");
        }
        if !project.description.trim().is_empty() {
            line.push_str(&format!(" — {}", plain_markdown(&project.description)));
        }
        line.push_str(&format!(
            " · {} decisions{}, {} open actions{}, {} sources",
            row.decisions,
            less_certain(row.less_certain_decisions),
            row.open_actions,
            less_certain(row.less_certain_open_actions),
            row.sources
        ));
        lines.push(line);
    }
    Ok(Answer {
        text: finish(lines),
        data: json!({ "projects": to_data(&rows)? }),
    })
}

/// The brief of a project ([`brief::project_brief`]).
pub fn project_brief(library: &Library, project: Id) -> Result<Answer, ApiError> {
    let brief = brief::project_brief(library, project)?;
    Ok(Answer {
        text: render_markdown(&brief),
        data: to_data(&brief)?,
    })
}

/// The words of a task [`task_brief`] searches for: runs of letters and digits, lower
/// case, of [`MIN_TASK_WORD_CHARS`] or more, each once, the first [`MAX_TASK_WORDS`].
pub fn task_words(task: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in task.split(|c: char| !c.is_alphanumeric()) {
        let word = word.to_lowercase();
        if word.chars().count() >= MIN_TASK_WORD_CHARS && !words.contains(&word) {
            words.push(word);
            if words.len() == MAX_TASK_WORDS {
                break;
            }
        }
    }
    words
}

/// What [`task_brief`] keeps of a passage.
struct Passage {
    source: u32,
    source_id: String,
    at_ms: Option<i64>,
    excerpt: String,
    rank: f64,
    words: Vec<String>,
}

/// For a project and a task described in words, what of the project matches the task.
///
/// What it does, exactly: the task is cut into words ([`task_words`]). Each word is
/// searched alone with the full-text search of the knowledge
/// ([`Library::search_knowledge`]: item text, as a word prefix, ignoring case and accents)
/// and of the sources ([`Library::search_sources`]: titles, transcripts, notes, notes
/// typed while recording and summaries). Kept are the entries of the project's brief whose item any
/// word found, most words first, then in the brief's order; and the passages of the
/// brief's sources any word found (titles left out), most words first, then by the
/// search's rank, at most [`MAX_TASK_PASSAGES`]. Nothing else ranks them: no synonyms, no
/// stemming beyond the prefix, no vectors (#287 measures whether this is enough).
pub fn task_brief(library: &Library, project: Id, task: &str) -> Result<Answer, ApiError> {
    let words = task_words(task);
    if words.is_empty() {
        return Err(ApiError::new(
            ErrorCode::InvalidParams,
            format!("`task` has no word of {MIN_TASK_WORD_CHARS} letters or more."),
        ));
    }
    let brief = brief::project_brief(library, project)?;
    let numbers = source_numbers(&brief.sources);

    let mut item_words: HashMap<String, Vec<String>> = HashMap::new();
    let mut passages: HashMap<(String, String), Passage> = HashMap::new();
    for word in &words {
        for found in library.search_knowledge(word, TASK_ITEM_HITS)?.items {
            item_words
                .entry(found.record.id.to_string())
                .or_default()
                .push(word.clone());
        }
        for result in library.search_sources(word, None, TASK_SOURCE_HITS)? {
            let source_id = result.item.source.id.to_string();
            let Some(&source) = numbers.get(source_id.as_str()) else {
                continue;
            };
            for hit in result.hits {
                let place = match hit.target {
                    HitTarget::Title => continue,
                    HitTarget::Segment { segment_id, .. } => format!("segment {segment_id}"),
                    HitTarget::RecordingNote { note_id } => format!("note {note_id}"),
                    // A note's hits are all in its text: each excerpt is a passage.
                    HitTarget::Note { .. } => format!("text {}", excerpt_plain(&hit.excerpt)),
                    // So is a summary's: one per part (its text, each key point).
                    HitTarget::Summary { .. } => {
                        format!("summary {}", excerpt_plain(&hit.excerpt))
                    }
                };
                let passage = passages
                    .entry((source_id.clone(), place))
                    .or_insert_with(|| Passage {
                        source,
                        source_id: source_id.clone(),
                        at_ms: hit.at_ms,
                        excerpt: hit.excerpt.clone(),
                        rank: hit.rank,
                        words: Vec::new(),
                    });
                if !passage.words.contains(word) {
                    passage.words.push(word.clone());
                }
                passage.rank = passage.rank.min(hit.rank);
            }
        }
    }

    let mut entries: Vec<(&BriefEntry, &Vec<String>)> = brief
        .sections
        .iter()
        .flat_map(|section| section.entries.iter())
        .chain(brief.less_certain.iter())
        .filter_map(|entry| item_words.get(&entry.id).map(|words| (entry, words)))
        .collect();
    entries.sort_by_key(|(_, words)| std::cmp::Reverse(words.len()));
    let mut passages: Vec<Passage> = passages.into_values().collect();
    passages.sort_by(|a, b| {
        b.words
            .len()
            .cmp(&a.words.len())
            .then(a.rank.total_cmp(&b.rank))
            .then(a.source.cmp(&b.source))
    });
    passages.truncate(MAX_TASK_PASSAGES);

    let mut lines = vec![
        format!("# Task brief: {}", plain_markdown(&brief.name)),
        String::new(),
        format!(
            "Found by full-text search of the words: {}. Only what matches is here; \
             `project_brief` has the whole project.",
            words.join(", ")
        ),
        String::new(),
        "## Items".to_string(),
        String::new(),
    ];
    if entries.is_empty() {
        lines.push("No item matches.".into());
    }
    for (entry, _) in &entries {
        lines.push(entry_with_confidence(entry));
    }
    lines.extend([String::new(), "## Passages".to_string(), String::new()]);
    if passages.is_empty() {
        lines.push("No passage matches.".into());
    }
    for passage in &passages {
        let mark = match passage.at_ms {
            Some(at) => format!("[{} · {}]", passage.source, clock(at)),
            None => format!("[{}]", passage.source),
        };
        lines.push(format!("- {mark} {}", excerpt_markdown(&passage.excerpt)));
    }
    if !brief.sources.is_empty() {
        lines.extend([String::new(), "## Sources".to_string(), String::new()]);
        lines.extend(source_lines(&brief.sources, &day));
    }

    let data = json!({
        "project": { "id": brief.project_id, "name": brief.name },
        "words": words,
        "entries": entries.iter().map(|(entry, words)| {
            Ok(json!({ "entry": to_data(entry)?, "matchedWords": words }))
        }).collect::<Result<Vec<_>, ApiError>>()?,
        "passages": passages.iter().map(|passage| json!({
            "source": passage.source,
            "sourceId": passage.source_id,
            "atMs": passage.at_ms,
            "excerpt": excerpt_plain(&passage.excerpt),
            "matchedWords": passage.words,
        })).collect::<Vec<_>>(),
        "sources": to_data(&brief.sources)?,
    });
    Ok(Answer {
        text: finish(lines),
        data,
    })
}

const fn hit_place(target: &HitTarget) -> &'static str {
    match target {
        HitTarget::Segment { .. } => "transcript",
        HitTarget::Note { .. } => "text",
        HitTarget::RecordingNote { .. } => "recordingNote",
        HitTarget::Title => "title",
        HitTarget::Summary { .. } => "summary",
    }
}

/// What the Markdown says above results that have only some of the words.
const SOME_WORDS: &str = "Nothing has every word of the query: these results have some \
    of its words, those with more words first.";

/// Full-text search on the sources (titles, transcripts, notes, summaries) and on the
/// knowledge (projects, people, items), at most `limit` of each, best first: the search
/// of the app ([`Library::find_sources`], [`Library::find_knowledge`]), which needs every
/// word and, when that finds nothing, takes any of the words. `matched` says which.
pub fn search(library: &Library, query: &str, limit: u32) -> Result<Answer, ApiError> {
    let found = library.find_sources(query, None, limit)?;
    let sources = found.results;
    let knowledge = knowledge_hits(library, &library.find_knowledge(query, limit)?)?;

    let mut lines = vec!["# Search".to_string(), String::new()];
    let mut source_data = Vec::new();
    lines.extend(["## Sources".to_string(), String::new()]);
    if sources.is_empty() {
        lines.push("No source matches.".into());
    } else if found.matched == Matched::SomeWords {
        lines.extend([SOME_WORDS.to_string(), String::new()]);
    }
    for result in &sources {
        let row = SourceRow::from(&result.item);
        lines.push(format!(
            "- {} (id `{}`), {}, {}",
            plain_markdown(&source_name(&row, &day)),
            row.id,
            row.kind,
            day(row.occurred_at)
        ));
        let mut hits = Vec::new();
        for hit in &result.hits {
            let at = hit
                .at_ms
                .map(|at| format!("[{}] ", clock(at)))
                .unwrap_or_default();
            lines.push(format!("  - {at}{}", excerpt_markdown(&hit.excerpt)));
            hits.push(json!({
                "in": hit_place(&hit.target),
                "atMs": hit.at_ms,
                "excerpt": excerpt_plain(&hit.excerpt),
            }));
        }
        source_data.push(json!({ "source": to_data(&row)?, "hits": hits }));
    }

    lines.extend([String::new(), "## Knowledge".to_string(), String::new()]);
    if knowledge.projects.is_empty() && knowledge.people.is_empty() && knowledge.items.is_empty() {
        lines.push("No project, person or item matches.".into());
    } else if knowledge.matched == matched_str(Matched::SomeWords) {
        lines.extend([SOME_WORDS.to_string(), String::new()]);
    }
    for hit in &knowledge.projects {
        lines.push(format!(
            "- Project: {} (id `{}`)",
            excerpt_markdown(&hit.excerpt),
            hit.project.id
        ));
    }
    for hit in &knowledge.people {
        lines.push(format!(
            "- Person: {} (id `{}`)",
            excerpt_markdown(&hit.excerpt),
            hit.person.id
        ));
    }
    for hit in &knowledge.items {
        let kind = crate::knowledge::brief::markdown::kind_name(hit.item.kind);
        let less = if hit.item.confident {
            ""
        } else {
            " (less certain)"
        };
        let project = hit
            .project
            .as_ref()
            .map(|project| {
                format!(
                    " — project {} (id `{}`)",
                    plain_markdown(&project.name),
                    project.id
                )
            })
            .unwrap_or_default();
        lines.push(format!(
            "- {kind}{less}: {}{project}",
            excerpt_markdown(&hit.excerpt)
        ));
    }

    let items: Vec<Value> = knowledge
        .items
        .iter()
        .map(|hit| {
            Ok(json!({
                "item": to_data(&hit.item)?,
                "project": hit.project.as_ref().map(|project| {
                    json!({ "id": project.id, "name": project.name })
                }),
                "excerpt": excerpt_plain(&hit.excerpt),
            }))
        })
        .collect::<Result<_, ApiError>>()?;
    let data = json!({
        // `all`: every word of the query; `some`: every word found nothing, and these
        // have some of the words.
        "matched": {
            "sources": matched_str(found.matched),
            "knowledge": knowledge.matched,
        },
        "sources": source_data,
        "projects": knowledge.projects.iter().map(|hit| json!({
            "id": hit.project.id, "name": hit.project.name, "excerpt": excerpt_plain(&hit.excerpt),
        })).collect::<Vec<_>>(),
        "people": knowledge.people.iter().map(|hit| json!({
            "id": hit.person.id, "name": hit.person.name, "excerpt": excerpt_plain(&hit.excerpt),
        })).collect::<Vec<_>>(),
        "items": items,
    });
    Ok(Answer {
        text: finish(lines),
        data,
    })
}

/// A piece of a source's content: a transcript segment or a line of a note.
struct Chunk {
    at_ms: Option<i64>,
    speaker: Option<&'static str>,
    text: String,
}

/// `chunks` cut in pages of at most [`PAGE_CHARS`] characters of text; a chunk longer
/// than a page is cut first.
fn pages(chunks: Vec<Chunk>) -> Vec<Vec<Chunk>> {
    let mut pages: Vec<Vec<Chunk>> = Vec::new();
    let mut size = 0;
    for chunk in chunks {
        let chars: Vec<char> = chunk.text.chars().collect();
        for (index, piece) in chars.chunks(PAGE_CHARS).enumerate() {
            let len = piece.len();
            if pages.is_empty() || size + len > PAGE_CHARS {
                pages.push(Vec::new());
                size = 0;
            }
            size += len;
            pages.last_mut().expect("a page").push(Chunk {
                at_ms: if index == 0 { chunk.at_ms } else { None },
                speaker: chunk.speaker,
                text: piece.iter().collect(),
            });
        }
    }
    pages
}

/// A fence of backticks longer than any run of backticks in `lines`, so nothing in them
/// closes it.
fn fence<'a>(lines: impl IntoIterator<Item = &'a str>) -> String {
    let longest = lines
        .into_iter()
        .flat_map(|line| line.split(|c| c != '`'))
        .map(str::len)
        .max()
        .unwrap_or(0);
    "`".repeat((longest + 1).max(3))
}

/// `lines` as a fenced block of quoted text.
fn fenced(lines: &[String]) -> Vec<String> {
    let fence = fence(lines.iter().map(String::as_str));
    let mut out = vec![format!("{fence}text")];
    out.extend(lines.iter().cloned());
    out.push(fence);
    out
}

/// One source: its summary (on the first page) and its transcript or text, in pages of at
/// most [`PAGE_CHARS`] characters, from 1. A source in the trash is `not_found`.
pub fn read_source(library: &Library, id: Id, page: u32) -> Result<Answer, ApiError> {
    let source = match library.live_source(id) {
        Ok(source) => source,
        Err(StorageError::NotFound { .. }) => {
            return Err(ApiError::new(ErrorCode::NotFound, "No such source."));
        }
        Err(err) => return Err(err.into()),
    };
    let row = library
        .source_items(&[id])?
        .first()
        .map(SourceRow::from)
        .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "No such source."))?;
    let summary = library.latest_summary(id)?;
    let version = library.current_version(id)?;
    let chunks: Vec<Chunk> = match (source.kind, &version) {
        (SourceKind::Meeting, Some(version)) => library
            .segments(version.id)?
            .into_iter()
            .map(|segment| Chunk {
                at_ms: Some(segment.start_ms),
                speaker: Some(segment.role.as_str()),
                text: segment.text,
            })
            .collect(),
        (SourceKind::Note | SourceKind::Document, Some(version)) => version
            .body
            .as_deref()
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| Chunk {
                at_ms: None,
                speaker: None,
                text: line.to_string(),
            })
            .collect(),
        (_, None) => Vec::new(),
    };
    let mut all = pages(chunks);
    let count = all.len().max(1) as u32;
    if page > count {
        return Err(ApiError::new(
            ErrorCode::InvalidParams,
            format!("`page` goes up to {count}."),
        ));
    }
    let chunks = if all.is_empty() {
        Vec::new()
    } else {
        all.swap_remove(page as usize - 1)
    };
    let next_page = (page < count).then_some(page + 1);

    let name = source_name(&row, &day);
    let mut lines = vec![
        format!("# {}", plain_markdown(&name)),
        String::new(),
        format!(
            "A {}, {} (id `{}`) · page {page} of {count}",
            row.kind,
            day(row.occurred_at),
            row.id
        ),
        String::new(),
    ];
    let first = page == 1;
    if first && let Some(summary) = &summary {
        let body: Vec<String> = summary.body.lines().map(str::to_string).collect();
        lines.extend(["## Summary".to_string(), String::new()]);
        lines.extend(fenced(&body));
        lines.push(String::new());
    }
    let content: Vec<String> = chunks
        .iter()
        .map(|chunk| match (chunk.at_ms, chunk.speaker) {
            (Some(at), Some(speaker)) => format!("[{}] {speaker}: {}", clock(at), chunk.text),
            (None, Some(speaker)) => format!("{speaker}: {}", chunk.text),
            _ => chunk.text.clone(),
        })
        .collect();
    lines.extend([
        if source.kind == SourceKind::Meeting {
            "## Transcript".to_string()
        } else {
            "## Text".to_string()
        },
        String::new(),
    ]);
    if content.is_empty() {
        lines.push("Nothing yet.".into());
    } else {
        lines.extend(fenced(&content));
    }
    if let Some(next) = next_page {
        lines.extend([
            String::new(),
            format!("More: `read_source` with page {next}."),
        ]);
    }

    let data = json!({
        "source": to_data(&row)?,
        "summary": if first {
            summary.as_ref().map(|summary| json!({ "title": summary.title, "body": summary.body }))
        } else {
            None
        },
        "page": page,
        "pages": count,
        "nextPage": next_page,
        "content": chunks.iter().map(|chunk| json!({
            "atMs": chunk.at_ms,
            "speaker": chunk.speaker,
            "text": chunk.text,
        })).collect::<Vec<_>>(),
    });
    Ok(Answer {
        text: finish(lines),
        data,
    })
}

/// `{id, name}` of the project `id` among `projects`; null for none.
fn project_of(projects: &[ProjectView], id: Option<&str>) -> Value {
    id.and_then(|id| projects.iter().find(|project| project.id == id))
        .map_or(
            Value::Null,
            |project| json!({ "id": project.id, "name": project.name }),
        )
}

/// What is known about a person: role, other names, the overview the page writer keeps
/// (and since when it misses the latest changes, #380), projects, open actions with their
/// citations, and the sources those point to. A removed person is `not_found`.
pub fn person(library: &Library, id: Id) -> Result<Answer, ApiError> {
    let page = person_page(library, id)?;
    let stale_since = overview_stale_since(library, page.overview.as_ref())?;
    let numbers = source_numbers(&page.sources);
    let overview = overview_statements(page.overview.as_ref(), &numbers);
    // They own every action of the page: the data says so on each, as a brief does.
    let owner: HashMap<&str, &PersonView> =
        HashMap::from([(page.person.id.as_str(), &page.person)]);
    let open: Vec<&ItemView> = page
        .actions
        .iter()
        .filter(|item| item.state == "open")
        .collect();
    let actions: Vec<BriefEntry> = open
        .iter()
        .map(|item| entry_of(item, &numbers, &owner))
        .collect();
    let cited: HashSet<u32> = actions
        .iter()
        .flat_map(|entry| entry.citations.iter())
        .chain(
            overview
                .iter()
                .flat_map(|statement| statement.citations.iter()),
        )
        .map(|citation| citation.source)
        .collect();

    let person = &page.person;
    let mut lines = vec![
        format!("# {}", plain_markdown(person_name(person))),
        String::new(),
    ];
    if !person.role.is_empty() {
        lines.extend([
            format!("Role: {}", plain_markdown(&person.role)),
            String::new(),
        ]);
    }
    if !person.aliases.is_empty() {
        let aliases: Vec<String> = person.aliases.iter().map(|a| plain_markdown(a)).collect();
        lines.extend([
            format!("Also called: {}", aliases.join(", ")),
            String::new(),
        ]);
    }
    if !overview.is_empty() {
        let statements: Vec<String> = overview
            .iter()
            .map(|statement| plain_markdown(&statement.text) + &cites(&statement.citations))
            .collect();
        lines.extend([statements.join(" "), String::new()]);
        if let Some(since) = stale_since {
            lines.extend([stale_overview(&day(since)), String::new()]);
        }
    }
    lines.extend(["## Projects".to_string(), String::new()]);
    if page.projects.is_empty() {
        lines.push("None yet.".into());
    }
    for project in &page.projects {
        lines.push(format!(
            "- {} (id `{}`)",
            plain_markdown(&project.name),
            project.id
        ));
    }
    lines.extend([String::new(), "## Open actions".to_string(), String::new()]);
    if actions.is_empty() {
        lines.push("None.".into());
    }
    for entry in &actions {
        // The page is theirs: the text does not repeat their name on each action.
        lines.push(entry_with_confidence(&BriefEntry {
            owner: None,
            ..entry.clone()
        }));
    }
    if !cited.is_empty() {
        lines.extend([String::new(), "## Sources".to_string(), String::new()]);
        lines.extend(source_lines(&page.sources, &day));
    }

    let data = json!({
        "person": to_data(person)?,
        "overview": to_data(&overview)?,
        "overviewStaleSince": stale_since,
        "projects": to_data(&page.projects)?,
        "openActions": open
            .iter()
            .zip(&actions)
            .map(|(item, entry)| {
                let mut data = to_data(entry)?;
                data["project"] = project_of(&page.projects, item.project_id.as_deref());
                Ok(data)
            })
            .collect::<Result<Vec<_>, ApiError>>()?,
        "sources": to_data(&page.sources)?,
        "meetings": page.meetings,
    });
    Ok(Answer {
        text: finish(lines),
        data,
    })
}
