//! Bridge between the core's notes and sources and the frontend: Tauri commands that wrap
//! the storage API. Notes are saved automatically by the editor; the core decides when an
//! edit updates the open version and when it starts a new one.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use trama_core::import::{DOCUMENT_EXTENSIONS, ImportReport, NOTE_EXTENSIONS, import_files};
use trama_core::knowledge::views::SourceRow;
use trama_core::knowledge::views::search::matched_str;
use trama_core::knowledge::views::trash::{self, SourceCounts};
use trama_core::storage::{
    HitTarget, Id, Library, ProjectFilter, SearchHit, Source, SourceCursor, SourceKind,
    SourceListItem, SourceResult, SourceResults, Timestamp, TitleOrigin, Version, title_line,
};

use crate::command::{
    CommandError, CommandResult, NOT_FOUND, blocking, parse_id, with_core, with_library,
};

/// Most sources returned by one call to [`list_sources`].
const MAX_SOURCES: u32 = 500;

/// Most sources returned by one call to [`search_sources`].
const MAX_RESULTS: u32 = 100;

/// Longest search accepted, in characters; longer input is cut.
const MAX_QUERY_CHARS: usize = 200;

/// A note as the editor sees it: its current text.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct NotePayload {
    pub id: String,
    pub title: String,
    /// Markdown text of the current version.
    pub body: String,
    pub version_number: u32,
    /// When the note happened: when it was written, or for an imported note when its
    /// file was last modified.
    pub occurred_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Its name as lists show it (see `trama_core::knowledge::views::note_name`); `None`
    /// for an untitled note without text.
    pub name: Option<String>,
}

impl NotePayload {
    fn new(source: &Source, version: Option<&Version>) -> Self {
        let body = version.and_then(|v| v.body.clone()).unwrap_or_default();
        Self {
            id: source.id.to_string(),
            name: trama_core::knowledge::views::note_name(&source.title, &body),
            title: source.title.clone(),
            body,
            version_number: version.map_or(0, |v| v.number),
            occurred_at: source.occurred_at,
            created_at: source.created_at,
            updated_at: source.updated_at,
        }
    }
}

/// What a save stored: the version holding the text and when it was written.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SavedPayload {
    pub version_number: u32,
    pub saved_at: Timestamp,
}

/// A row of the Sources list: the core's (`trama_core::knowledge::views::SourceRow`).
pub type SourcePayload = SourceRow;

/// One place a search found, in a source.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct HitPayload {
    /// `title`, `transcript`, `note` (the text of a note), `recordingNote` or `summary`
    /// (the title, text or a key point of the source's summary).
    #[cfg_attr(test, specta(type = crate::bindings::unions::SearchHitKind))]
    pub kind: &'static str,
    /// The text around the match; each match is between U+0002 and U+0003.
    pub excerpt: String,
    /// Where it is in a meeting, from its start (for a key point of the summary, its
    /// time when it has one).
    pub at_ms: Option<i64>,
}

/// A source found by a search, with its best hits.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SearchResultPayload {
    pub source: SourcePayload,
    pub hits: Vec<HitPayload>,
}

/// What a search of the sources found.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SourceSearchPayload {
    pub results: Vec<SearchResultPayload>,
    /// `all` when they have every word typed; `some` when every word found nothing and
    /// they have only some of the words (the interface says so).
    #[cfg_attr(
        test,
        specta(type = trama_core::knowledge::views::unions::SearchMatched)
    )]
    pub matched: &'static str,
}

/// Where a page of sources ends; passed back as `before` to get the next page.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct CursorPayload {
    pub occurred_at: Timestamp,
    pub id: String,
}

/// A page of the Sources list.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SourcePagePayload {
    pub sources: Vec<SourcePayload>,
    /// The cursor of the next page; `None` on the last one.
    pub next: Option<CursorPayload>,
}

pub(crate) fn source_payload(item: &SourceListItem) -> SourcePayload {
    SourceRow::from(item)
}

/// Fills in the projects of each source, read in one query.
pub(crate) fn with_projects<'a>(
    library: &Library,
    sources: impl IntoIterator<Item = &'a mut SourcePayload>,
) -> CommandResult<()> {
    let mut sources: Vec<&mut SourcePayload> = sources.into_iter().collect();
    let ids: Vec<Id> = sources
        .iter()
        .filter_map(|source| Id::parse_str(&source.id).ok())
        .collect();
    let projects = library.source_projects(&ids)?;
    for source in &mut sources {
        let of_source = Id::parse_str(&source.id)
            .ok()
            .and_then(|id| projects.get(&id));
        source.project_ids = Some(
            of_source
                .map(|ids| ids.iter().map(Id::to_string).collect())
                .unwrap_or_default(),
        );
    }
    Ok(())
}

/// A project filter as the Sources screen sends it: a project's id, or sources without
/// a project.
/// A kind of source that is neither `meeting` nor `note`.
pub const INVALID_KIND: &str = "invalid_kind";
/// A project and "without a project" asked together.
pub const INVALID_PROJECT_FILTER: &str = "invalid_project_filter";
/// A link whose scheme is not `https`, `http` or `mailto`, or with control characters.
pub const UNSUPPORTED_LINK: &str = "unsupported_link";
/// macOS did not open a link.
pub const LINK_NOT_OPENED: &str = "link_not_opened";

fn project_filter(
    project: Option<String>,
    without_project: Option<bool>,
) -> CommandResult<ProjectFilter> {
    match (project, without_project.unwrap_or(false)) {
        (Some(_), true) => Err(CommandError::new(INVALID_PROJECT_FILTER)),
        (Some(id), false) => Ok(ProjectFilter::In(parse_id(&id)?)),
        (None, true) => Ok(ProjectFilter::Without),
        (None, false) => Ok(ProjectFilter::Any),
    }
}

/// A kind of source as the frontend sends it (`meeting` or `note`); `invalid_kind` if it
/// is neither.
fn source_kind(kind: Option<String>) -> CommandResult<Option<SourceKind>> {
    kind.map(|kind| kind.parse::<SourceKind>())
        .transpose()
        .map_err(|_| CommandError::new(INVALID_KIND))
}

fn hit_payload(hit: &SearchHit) -> HitPayload {
    HitPayload {
        kind: match hit.target {
            HitTarget::Title => "title",
            HitTarget::Segment { .. } => "transcript",
            HitTarget::Note { .. } => "note",
            HitTarget::RecordingNote { .. } => "recordingNote",
            HitTarget::Summary { .. } => "summary",
        },
        excerpt: hit.excerpt.clone(),
        at_ms: hit.at_ms,
    }
}

fn result_payload(result: &SourceResult) -> SearchResultPayload {
    SearchResultPayload {
        source: source_payload(&result.item),
        hits: result.hits.iter().map(hit_payload).collect(),
    }
}

/// A note that is not in the trash (`Library::live_source`). A source in the trash, an
/// unknown id and a meeting are all `not_found`.
fn live_note(library: &Library, id: Id) -> CommandResult<Source> {
    let source = library.live_source(id)?;
    if source.kind != SourceKind::Note {
        return Err(CommandError::new(NOT_FOUND));
    }
    Ok(source)
}

/// Creates a note with its first title and text, typed before the note existed. An empty
/// title is left to the summary.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn create_note(
    app: AppHandle,
    title: Option<String>,
    body: String,
) -> CommandResult<NotePayload> {
    let title = title_line(title.as_deref().unwrap_or_default());
    with_library(app, move |library| {
        let source = library.create_note(&title, &body)?;
        let version = library.current_version(source.id)?;
        Ok(NotePayload::new(&source, version.as_ref()))
    })
    .await
}

/// Saves the text of a note (autosave). The write is committed before this returns. The
/// editor sends one save at a time (`notes/autosave.ts`), so saves land in order.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn save_note(app: AppHandle, id: String, body: String) -> CommandResult<SavedPayload> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        let version = library.save_note(id, &body)?;
        Ok(SavedPayload {
            version_number: version.number,
            saved_at: version.edited_at,
        })
    })
    .await
}

/// Renames a note. An empty title gives the title back to the summary.
pub fn rename_note(library: &mut Library, id: Id, title: &str) -> CommandResult<Source> {
    // A document's title is renamed as a note's (#433); its text is not edited.
    let source = library.live_source(id)?;
    if !matches!(source.kind, SourceKind::Note | SourceKind::Document) {
        return Err(CommandError::new(NOT_FOUND));
    }
    let title = title_line(title);
    let renamed = if title.is_empty() {
        library.reset_title(id)
    } else {
        library.set_title(id, &title, TitleOrigin::User)
    };
    Ok(renamed?)
}

/// Sets the title of a note or a document, as typed above its text; returns the title kept.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn set_note_title(app: AppHandle, id: String, title: String) -> CommandResult<String> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        Ok(rename_note(library, id, &title)?.title)
    })
    .await
}

/// Whether a link may be handed to the system: a web or mail link with something after the
/// scheme, and no control characters. `get` returns `None` instead of panicking when a
/// multi-byte character straddles the end of the scheme.
fn is_openable_link(url: &str) -> bool {
    let has_scheme = ["https://", "http://", "mailto:"].iter().any(|scheme| {
        url.len() > scheme.len()
            && url
                .get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    });
    has_scheme && !url.chars().any(char::is_control)
}

/// The command that hands a link to the default browser or mail app on Windows: Explorer,
/// with the link as its only argument. Never a shell, so the link is not parsed for commands;
/// and only a link that passed [`is_openable_link`] reaches it, so Explorer is not asked to
/// open a file or a program. A link with a quote or a space is not one (they are written
/// `%22` and `%20`), and a quote could end the argument for Explorer, which reads its own
/// command line: such a link is refused rather than quoted.
#[cfg(any(windows, test))]
fn link_command(url: &str) -> Option<std::process::Command> {
    if url.chars().any(|c| c == '"' || c.is_whitespace()) {
        return None;
    }
    let mut command = std::process::Command::new("explorer.exe");
    command.arg(url);
    Some(command)
}

/// Opens a link of a note's preview in the default browser or mail app. Only web and mail
/// links: anything else could start a program.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn open_link(url: String) -> CommandResult<()> {
    if !is_openable_link(&url) {
        return Err(CommandError::new(UNSUPPORTED_LINK));
    }
    #[cfg(target_os = "macos")]
    let opened = std::process::Command::new("/usr/bin/open")
        .arg("--")
        .arg(&url)
        .status()
        .map(|status| status.success());
    // explorer.exe reports failure (exit code 1) even when it opened the link, so only a
    // program that could not start counts as a failure here.
    #[cfg(windows)]
    let opened = link_command(&url).map_or(Ok(false), |mut command| command.spawn().map(|_| true));
    #[cfg(not(any(target_os = "macos", windows)))]
    let opened: std::io::Result<bool> =
        Err(std::io::Error::other("not supported on this platform yet"));
    match opened {
        Ok(true) => Ok(()),
        _ => {
            trama_core::diagnostic!("WARN", "cannot open a link");
            Err(CommandError::new(LINK_NOT_OPENED))
        }
    }
}

/// A note with the text of its current version; `not_found` when it is unknown, in the
/// trash or not a note.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn get_note(app: AppHandle, id: String) -> CommandResult<NotePayload> {
    let id = parse_id(&id)?;
    with_library(app, move |library| {
        let source = live_note(library, id)?;
        let version = library.current_version(id)?;
        Ok(NotePayload::new(&source, version.as_ref()))
    })
    .await
}

/// Sources not in the trash, newest first: all of them, or one `kind` (`meeting` or
/// `note`), a page of at most `limit`. `before` is the `next` cursor of the previous page.
/// `project` keeps the sources of one project, `withoutProject` those of none. Each source
/// comes with its projects. Used by the Sources screen.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn list_sources(
    app: AppHandle,
    kind: Option<String>,
    before: Option<CursorPayload>,
    limit: Option<u32>,
    project: Option<String>,
    without_project: Option<bool>,
) -> CommandResult<SourcePagePayload> {
    let kind = source_kind(kind)?;
    let before = before
        .map(|cursor| {
            Ok::<_, CommandError>(SourceCursor {
                occurred_at: cursor.occurred_at,
                id: parse_id(&cursor.id)?,
            })
        })
        .transpose()?;
    let project = project_filter(project, without_project)?;
    let limit = limit.unwrap_or(MAX_SOURCES).clamp(1, MAX_SOURCES);
    with_library(app, move |library| {
        let items = library.list_source_items_in(kind, project, before, limit)?;
        let mut page = page(&items, limit);
        with_projects(library, &mut page.sources)?;
        Ok(page)
    })
    .await
}

/// What a search of the sources found, with its projects.
fn search_payload(library: &Library, found: &SourceResults) -> CommandResult<SourceSearchPayload> {
    let mut results: Vec<SearchResultPayload> = found.results.iter().map(result_payload).collect();
    with_projects(library, results.iter_mut().map(|result| &mut result.source))?;
    Ok(SourceSearchPayload {
        results,
        matched: matched_str(found.matched),
    })
}

/// Sources containing every word of `query` (in the title, the text, the transcript, the
/// notes typed while recording or the summary), best first, optionally of one `kind`, at
/// most `limit`; when there are none, those with some of its words, and `matched` says so
/// (`Library::find_sources`). Used by Sources and the command bar.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn search_sources(
    app: AppHandle,
    query: String,
    kind: Option<String>,
    limit: Option<u32>,
) -> CommandResult<SourceSearchPayload> {
    let kind = source_kind(kind)?;
    let query: String = query.chars().take(MAX_QUERY_CHARS).collect();
    let limit = limit.unwrap_or(MAX_RESULTS).clamp(1, MAX_RESULTS);
    with_library(app, move |library| {
        let found = library.find_sources(&query, kind, limit)?;
        search_payload(library, &found)
    })
    .await
}

/// How many meetings and notes are not in the trash (of one `project`, when given), how
/// many sources belong to no project, and how many are in the trash.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn source_counts(app: AppHandle, project: Option<String>) -> CommandResult<SourceCounts> {
    let project = project_filter(project, None)?;
    with_library(app, move |library| {
        Ok(trash::source_counts(library, project)?)
    })
    .await
}

/// A note or a document created by an import.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ImportedNotePayload {
    pub id: String,
    pub title: String,
    /// `note` or `document`.
    #[cfg_attr(test, specta(type = trama_core::knowledge::views::unions::SourceKind))]
    pub kind: &'static str,
    /// How many pages of a PDF stayed with no text in them; 0 for anything else.
    pub empty_pages: u32,
    /// How many pages of a PDF were read with OCR from their image; 0 for anything else.
    pub ocr_pages: u32,
}

/// A file an import left out, by name, with the reason as a code the interface translates
/// (`trama_core::import::SkipReason`).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SkippedFilePayload {
    pub name: String,
    #[cfg_attr(test, specta(type = crate::bindings::unions::SkipReason))]
    pub reason: &'static str,
}

/// What an import did.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ImportPayload {
    pub imported: Vec<ImportedNotePayload>,
    pub skipped: Vec<SkippedFilePayload>,
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn import_payload(report: &ImportReport) -> ImportPayload {
    ImportPayload {
        imported: report
            .imported
            .iter()
            .map(|note| ImportedNotePayload {
                id: note.id.to_string(),
                title: note.title.clone(),
                kind: note.kind.as_str(),
                empty_pages: u32::try_from(note.empty_pages).unwrap_or(u32::MAX),
                ocr_pages: u32::try_from(note.ocr_pages).unwrap_or(u32::MAX),
            })
            .collect(),
        skipped: report
            .skipped
            .iter()
            .map(|file| SkippedFilePayload {
                name: file_name(&file.path),
                reason: file.reason.as_str(),
            })
            .collect(),
    }
}

/// The program that reads a PDF in a child process: the app's own executable, whose
/// `main` answers the reader's flag first (`main.rs`). Found once, at start.
pub struct PdfReader(PathBuf);

impl PdfReader {
    /// This app's executable. When the system cannot say which it is, the path is empty:
    /// every PDF is then skipped as one the reader could not read, and the rest imports.
    pub fn of_this_app() -> Self {
        Self(tauri::utils::platform::current_exe().unwrap_or_default())
    }
}

/// Imports Markdown and text files as notes and Word files and PDFs as documents: files
/// and folders dropped on the window or chosen with [`choose_notes_to_import`]. Runs away
/// from the main thread; the library is held only while each batch is stored.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn import_notes(app: AppHandle, paths: Vec<String>) -> CommandResult<ImportPayload> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    with_core(app, move |app, core| {
        let reader = app.state::<PdfReader>();
        let report = import_files(&paths, &core.library, &reader.0).inspect_err(|err| {
            trama_core::diagnostic!("WARN", "cannot import notes: {}", err.code());
        })?;
        trama_core::import::queue_curations(&core.runner, &report);
        Ok(import_payload(&report))
    })
    .await
}

/// Asks for Markdown files to import, in the system's open panel; empty when cancelled.
/// `title` and `filter` are the panel's title and the name of its file type, translated
/// by the frontend.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn choose_notes_to_import(
    app: AppHandle,
    title: String,
    filter: String,
) -> CommandResult<Vec<String>> {
    blocking(app, move |app| {
        use tauri_plugin_dialog::DialogExt;
        let picked = app
            .dialog()
            .file()
            .set_title(title)
            .add_filter(filter, &[NOTE_EXTENSIONS, DOCUMENT_EXTENSIONS].concat())
            .blocking_pick_files();
        Ok(picked
            .unwrap_or_default()
            .into_iter()
            .filter_map(|path| path.into_path().ok())
            .map(|path| path.to_string_lossy().into_owned())
            .collect())
    })
    .await
}

fn page(items: &[SourceListItem], limit: u32) -> SourcePagePayload {
    let full = u32::try_from(items.len()).is_ok_and(|len| len >= limit);
    SourcePagePayload {
        sources: items.iter().map(source_payload).collect(),
        next: items.last().filter(|_| full).map(|item| CursorPayload {
            occurred_at: item.source.occurred_at,
            id: item.source.id.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_library;

    #[test]
    fn search_results_say_where_each_hit_is() {
        let (_dir, mut library) = test_library();
        let meeting = library.create_meeting("it", 0).unwrap();
        library
            .add_recording_note(meeting.id, 42_000, "budget")
            .unwrap();
        library.create_note("Budget", "").unwrap();
        let results: Vec<_> = library
            .search_sources("budget", None, 10)
            .unwrap()
            .iter()
            .map(result_payload)
            .collect();
        assert_eq!(results[0].source.kind, "note");
        assert_eq!(results[0].hits[0].kind, "title");
        assert_eq!(results[0].source.status, None);
        assert_eq!(results[1].source.kind, "meeting");
        assert_eq!(results[1].source.status, Some("recording"));
        assert_eq!(results[1].hits[0].kind, "recordingNote");
        assert_eq!(results[1].hits[0].at_ms, Some(42_000));
    }

    #[test]
    fn a_search_says_a_summary_hit_and_when_it_has_some_of_the_words() {
        use trama_core::storage::{KeyPoint, NewSummary};

        let (_dir, mut library) = test_library();
        let note = library.create_note("Riunione", "").unwrap();
        let version = library.current_version(note.id).unwrap().unwrap();
        library
            .add_summary(
                version.id,
                &NewSummary {
                    title: "Riunione".into(),
                    body: "Si rimanda il lancio.".into(),
                    key_points: vec![KeyPoint::at("Il fornitore raddoppia", 7_000)],
                    language: "it".into(),
                    model: "m".into(),
                    prompt_version: "1".into(),
                },
            )
            .unwrap();

        let all = library.find_sources("fornitore", None, 10).unwrap();
        let payload = search_payload(&library, &all).unwrap();
        assert_eq!(payload.matched, "all");
        assert_eq!(payload.results[0].hits[0].kind, "summary");
        assert_eq!(payload.results[0].hits[0].at_ms, Some(7_000));
        assert_eq!(payload.results[0].source.project_ids, Some(vec![]));

        let some = library.find_sources("quando il lancio?", None, 10).unwrap();
        assert_eq!(search_payload(&library, &some).unwrap().matched, "some");
    }

    #[test]
    fn sources_come_with_their_projects() {
        use trama_core::storage::{Actor, ChangeOutcome, NewChange, TargetKind};

        let (_dir, mut library) = test_library();
        let kickoff = library.create_note("Kickoff", "").unwrap();
        library.create_note("Ideas", "").unwrap();
        let mut fields = serde_json::Map::new();
        fields.insert("name".into(), "Atlas".into());
        let ChangeOutcome::Applied(created) = library
            .apply_change(NewChange::create(Actor::User, TargetKind::Project, fields))
            .unwrap()
        else {
            panic!("project not created");
        };
        let atlas = created.target_id;
        library
            .apply_change(NewChange::assign(Actor::User, kickoff.id, atlas, None))
            .unwrap();

        let items = library
            .list_source_items_in(None, ProjectFilter::Any, None, 10)
            .unwrap();
        let mut rows: Vec<SourcePayload> = items.iter().map(source_payload).collect();
        assert_eq!(rows[0].project_ids, None);
        with_projects(&library, &mut rows).unwrap();
        assert_eq!(rows[0].title, "Ideas");
        assert_eq!(rows[0].project_ids, Some(vec![]));
        assert_eq!(rows[1].project_ids, Some(vec![atlas.to_string()]));

        assert_eq!(project_filter(None, None), Ok(ProjectFilter::Any));
        assert_eq!(project_filter(None, Some(true)), Ok(ProjectFilter::Without));
        assert_eq!(
            project_filter(Some(atlas.to_string()), Some(false)),
            Ok(ProjectFilter::In(atlas))
        );
        assert!(project_filter(Some(atlas.to_string()), Some(true)).is_err());
        assert!(project_filter(Some("nope".into()), None).is_err());
    }

    #[test]
    fn renaming_a_note_and_clearing_the_title() {
        let (_dir, mut library) = test_library();
        let note = library.create_note("", "text").unwrap();
        let renamed = rename_note(&mut library, note.id, "  Piano Q1 ").unwrap();
        assert_eq!(renamed.title, "Piano Q1");
        assert_eq!(renamed.title_origin, TitleOrigin::User);
        let cleared = rename_note(&mut library, note.id, " ").unwrap();
        assert_eq!(cleared.title, "");
        assert_eq!(cleared.title_origin, TitleOrigin::Auto);
        assert!(rename_note(&mut library, Id::now_v7(), "x").is_err());
    }

    /// The note page tells a note that is gone from a read that failed by the code alone.
    #[test]
    fn a_note_that_is_not_there_is_not_found() {
        let (_dir, mut library) = test_library();
        let not_found = Err(CommandError::new(NOT_FOUND));
        assert_eq!(live_note(&library, Id::now_v7()).map(drop), not_found);
        let meeting = library.create_meeting("it", 0).unwrap();
        assert_eq!(live_note(&library, meeting.id).map(drop), not_found);
        let note = library.create_note("Kickoff", "text").unwrap();
        assert!(live_note(&library, note.id).is_ok());
        library.trash(note.id).unwrap();
        assert_eq!(live_note(&library, note.id).map(drop), not_found);

        assert_eq!(
            source_kind(Some("video".into())),
            Err(CommandError::new("invalid_kind"))
        );
        assert_eq!(source_kind(Some("note".into())), Ok(Some(SourceKind::Note)));
        assert_eq!(
            project_filter(Some("nope".into()), None),
            Err(CommandError::new("invalid_id"))
        );
    }

    #[test]
    fn links_that_break_a_character_do_not_panic() {
        // A multi-byte character straddles the end of a scheme (8, 7 and 7 bytes long).
        for url in [
            "é…",
            "é",
            "ht–tps://x",
            "https:/é/x",
            "https:/é",
            "http–://x",
            "ht–p://x",
            "mailt–:a@b.c",
            "mail–to:a@b.c",
            "mailtoé",
            "😀😀😀😀",
            "",
            "h",
            "mailto",
        ] {
            assert!(!is_openable_link(url), "{url:?}");
            assert_eq!(
                open_link(url.into()).unwrap_err().code(),
                "unsupported_link"
            );
        }
    }

    #[test]
    fn web_and_mail_links_pass_the_check() {
        for url in [
            "https://example.com",
            "http://example.com/é",
            "HTTPS://EXAMPLE.COM",
            "Http://x",
            "mailto:a@b.c",
            "MAILTO:a@b.c",
            "mailto:é",
        ] {
            assert!(is_openable_link(url), "{url:?}");
        }
        for url in [
            "https://",
            "http://",
            "mailto:",
            "https://a\nb",
            "https://a\u{7f}",
            " https://x",
            "ftp://x",
        ] {
            assert!(!is_openable_link(url), "{url:?}");
        }
    }

    #[test]
    fn on_windows_a_link_goes_to_explorer_as_one_argument() {
        let command = link_command("https://example.com/a?b=1&c=2").unwrap();
        assert_eq!(command.get_program(), "explorer.exe");
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, ["https://example.com/a?b=1&c=2"]);
        let mail = link_command("mailto:a@b.c").unwrap();
        assert_eq!(mail.get_args().collect::<Vec<_>>(), ["mailto:a@b.c"]);
        // A quote or a space is not part of a link: refused, not quoted.
        for url in [
            "https://x/\" /e,C:\\Windows",
            "https://x/a b",
            "https://x/\u{a0}b",
        ] {
            assert!(link_command(url).is_none(), "{url:?}");
        }
    }

    #[test]
    fn only_web_and_mail_links_open() {
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://",
            "ssh://h",
            "x",
        ] {
            assert_eq!(
                open_link(url.into()).unwrap_err().code(),
                "unsupported_link"
            );
        }
    }

    #[test]
    fn payloads_use_the_frontend_names() {
        let saved = serde_json::to_value(SavedPayload {
            version_number: 2,
            saved_at: 5,
        })
        .unwrap();
        assert_eq!(saved["versionNumber"], 2);
        assert_eq!(saved["savedAt"], 5);

        let source = serde_json::to_value(SourcePayload {
            id: "x".into(),
            kind: "note",
            title: String::new(),
            occurred_at: 1,
            updated_at: 2,
            preview: Some("Weekly sync".into()),
            status: Some("ready"),
            duration_ms: Some(60_000),
            project_ids: Some(vec!["p".into()]),
            trash_blocked: Some("transcribing"),
        })
        .unwrap();
        assert_eq!(source["durationMs"], 60_000);
        assert_eq!(source["trashBlocked"], "transcribing");
        assert_eq!(source["projectIds"][0], "p");
        assert_eq!(source["status"], "ready");
        assert_eq!(source["occurredAt"], 1);
        assert_eq!(source["updatedAt"], 2);
        assert_eq!(source["preview"], "Weekly sync");
    }

    #[test]
    fn pages_end_with_a_cursor_until_the_last() {
        let (_dir, mut library) = test_library();
        for i in 0..3 {
            library.create_note("", &format!("note {i}")).unwrap();
        }
        let first = page(&library.list_source_items(None, None, 2).unwrap(), 2);
        let next = first.next.clone().expect("a full page has a next cursor");
        let json = serde_json::to_value(&first).unwrap();
        assert_eq!(json["next"]["occurredAt"], next.occurred_at);
        let before = SourceCursor {
            occurred_at: next.occurred_at,
            id: Id::parse_str(&next.id).unwrap(),
        };
        let last = page(
            &library.list_source_items(None, Some(before), 2).unwrap(),
            2,
        );
        assert_eq!(last.sources.len(), 1);
        assert_eq!(last.next, None);
    }

    #[test]
    fn import_results_name_the_files_and_the_reasons() {
        let files = tempfile::TempDir::new().unwrap();
        let note = files.path().join("Piano.md");
        std::fs::write(&note, "testo").unwrap();
        let image = files.path().join("foto.png");
        std::fs::write(&image, "png").unwrap();
        let (_dir, mut library) = test_library();
        let report = trama_core::import::import_into(
            &mut library,
            &[note, image],
            std::path::Path::new("no-pdf-reader"),
        )
        .unwrap();
        let json = serde_json::to_value(import_payload(&report)).unwrap();
        assert_eq!(json["imported"][0]["title"], "Piano");
        assert_eq!(json["skipped"][0]["name"], "foto.png");
        assert_eq!(json["skipped"][0]["reason"], "unsupported");
    }

    #[test]
    fn the_frontend_knows_the_import_limits() {
        use trama_core::import::{MAX_DOCUMENT_BYTES, MAX_FILE_BYTES, MAX_FILES};
        let frontend = include_str!("../../src/notes/importNotes.ts");
        let mb = MAX_FILE_BYTES / (1024 * 1024);
        assert_eq!(
            mb * 1024 * 1024,
            MAX_FILE_BYTES,
            "a whole number of megabytes"
        );
        assert!(frontend.contains(&format!("MAX_FILE_MB = {mb};")));
        assert!(frontend.contains(&format!("MAX_FILES = {MAX_FILES};")));
        let document_mb = MAX_DOCUMENT_BYTES / (1024 * 1024);
        assert_eq!(document_mb * 1024 * 1024, MAX_DOCUMENT_BYTES);
        assert!(frontend.contains(&format!("MAX_DOCUMENT_MB = {document_mb};")));
    }

    #[test]
    fn notes_round_trip_through_the_payloads() {
        let (_dir, mut library) = test_library();
        let note = library.create_note("", "# First").unwrap();
        library.save_note(note.id, "# First\n\nmore").unwrap();
        let version = library.current_version(note.id).unwrap();
        let payload = NotePayload::new(&library.source(note.id).unwrap(), version.as_ref());
        assert_eq!(payload.body, "# First\n\nmore");
        assert_eq!(payload.version_number, 1);
        assert_eq!(payload.name.as_deref(), Some("First"));
        let items = library.list_source_items(None, None, 10).unwrap();
        let row = source_payload(&items[0]);
        assert_eq!(row.kind, "note");
        assert_eq!(row.preview.as_deref(), Some("First"));
    }
}
