//! The export of the library (#388): a folder that holds what Trama knows, readable
//! without it.
//!
//! ```text
//! Trama export 2027-01-15/
//!   meetings/2027-01-15-atlas-kickoff.md   one file per meeting
//!   notes/2027-01-12-roles.md              one file per note
//!   documents/2027-01-10-offer.md          one file per document: its text
//!   documents/2027-01-10-offer.docx        the copy of its file Trama keeps
//!   projects/atlas.md                      one file per project page
//!   people/giulia-rossi.md                 one file per person page
//!   data/sources.json                      the sources: summary, transcript, text
//!   data/items.json                        items, each with its evidence
//!   data/projects.json                     projects, with their overview and sources
//!   data/people.json                       people, with their overview
//!   data/changes.json                      the history of the knowledge
//!   manifest.json                          the format, the counts, every file's SHA-256
//! ```
//!
//! **What it leaves out**: the audio, the provider keys, the settings; sources in the
//! trash and what comes only from them (their quotes, the changes they caused); removed
//! items, projects and people, and merged ones apart from the one they went into.
//!
//! **Written whole or not at all.** The files go to a hidden folder beside the
//! destination, renamed to `Trama export <date>` once the manifest is written: an export
//! that fails or is cancelled removes that folder and leaves nothing. A folder of that
//! name already there is never written into: the new one is `Trama export <date> (2)`.
//! A destination inside the library folder is refused.
//!
//! **The library is not held for the whole export.** It is read in steps, each under the
//! library's lock for one record (a meeting, a project, a person) or one page of
//! [`STEP`] changes, so the app and the job runner go on between them: the export of a
//! large library never stops a recording or the curator for longer than one step. The
//! price is that the files are not one snapshot: a change made while the export runs may
//! be in some files and not in others, as with any copy of files taken while they are in
//! use. The items are read in one step (one statement, with their quotes).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::Format;
use super::documents::{
    OverviewDoc, SummaryDoc, TranscriptLine, person_doc, project_doc, source_doc,
};
use super::names::FileNames;
use super::render::{
    Links, person_stem, project_stem, render_person, render_project, render_source, source_stem,
};
use crate::jobs::{SharedLibrary, lock};
use crate::knowledge::views::{
    Citations, Directory, PersonView, ProjectView, SourceRow, ViewError, confident_items, kind_str,
};
use crate::storage::{
    DocumentFile, Fields, Id, ItemFilter, Library, Person, Project, SourceCursor, StorageError,
    TargetKind, Timestamp,
};

/// The version of the bundle's layout and of its JSON, in `manifest.json`: it changes
/// when a field is renamed or removed, not when one is added.
pub const FORMAT_VERSION: u32 = 1;

/// Rows read under one lock of the library: sources listed, changes read.
pub const STEP: u32 = 500;

/// Why an export did not finish. Its text is the code the interface translates.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// The destination is not a folder that exists.
    #[error("export_destination")]
    Destination,
    /// The destination is inside the library folder.
    #[error("export_inside_library")]
    InsideLibrary,
    /// The user cancelled it.
    #[error("cancelled")]
    Cancelled,
    /// A file could not be written: a full disk, a folder without permission.
    #[error("export_failed")]
    Io(#[from] io::Error),
    #[error("storage")]
    Storage(#[from] StorageError),
    #[error("storage")]
    View(#[from] ViewError),
}

impl ExportError {
    /// The code the interface translates.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Destination => "export_destination",
            Self::InsideLibrary => "export_inside_library",
            Self::Cancelled => "cancelled",
            Self::Io(_) => "export_failed",
            Self::Storage(_) | Self::View(_) => "storage",
        }
    }
}

/// How many records the bundle holds.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExportCounts {
    pub meetings: u32,
    pub notes: u32,
    pub documents: u32,
    pub projects: u32,
    pub people: u32,
    pub items: u32,
    pub changes: u32,
}

/// How far an export is: `done` steps of `total`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportProgress {
    pub done: u32,
    pub total: u32,
}

/// A finished export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportReport {
    /// The bundle's folder.
    pub path: PathBuf,
    pub counts: ExportCounts,
}

/// A file of the bundle, as the manifest lists it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ManifestFile {
    /// Relative to the bundle's folder, with `/`.
    pub path: String,
    pub size: u64,
    /// Lowercase hex.
    pub sha256: String,
}

/// `manifest.json`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format_version: u32,
    pub app: &'static str,
    pub app_version: &'static str,
    /// The schema of the library it was taken from.
    pub schema_version: u32,
    /// When it was taken, in milliseconds since 1970 (UTC).
    pub exported_at: Timestamp,
    /// The language of the Markdown files.
    pub locale: String,
    pub counts: ExportCounts,
    /// Every file but the manifest, by path.
    pub files: Vec<ManifestFile>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SourceRecord {
    id: String,
    kind: &'static str,
    title: String,
    occurred_at: Timestamp,
    updated_at: Timestamp,
    /// For a meeting: `recording`, `processing`, `ready` or `failed`.
    status: Option<&'static str>,
    duration_ms: Option<i64>,
    file: String,
    project_ids: Vec<String>,
    person_ids: Vec<String>,
    summary: Option<SummaryDoc>,
    transcript: Vec<TranscriptLine>,
    text: Option<String>,
    /// For a document: the copy of its file in the bundle, when Trama keeps one.
    original: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CitationRecord {
    source_id: String,
    at_ms: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StatementRecord {
    section: String,
    text: String,
    citations: Vec<CitationRecord>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectRecord {
    id: String,
    name: String,
    description: String,
    icon: Option<String>,
    color: Option<&'static str>,
    aliases: Vec<String>,
    archived: bool,
    created_at: Timestamp,
    updated_at: Timestamp,
    file: String,
    source_ids: Vec<String>,
    overview: Vec<StatementRecord>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PersonRecord {
    id: String,
    name: String,
    role: String,
    is_me: bool,
    aliases: Vec<String>,
    created_at: Timestamp,
    updated_at: Timestamp,
    file: String,
    project_ids: Vec<String>,
    overview: Vec<StatementRecord>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EvidenceRecord {
    source_id: String,
    /// `opened`, `updated`, `closed` or `mentioned`.
    role: &'static str,
    quote: String,
    /// For a meeting: where it is said, from the start.
    at_ms: Option<i64>,
    /// For a note: the stretch quoted, in characters of the version quoted.
    char_start: Option<u32>,
    char_end: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ItemRecord {
    id: String,
    kind: &'static str,
    text: String,
    state: &'static str,
    project_id: Option<String>,
    owner_id: Option<String>,
    due_on: Option<String>,
    decided_on: Option<String>,
    replaced_by_id: Option<String>,
    closed_by: Option<&'static str>,
    confident: bool,
    created_at: Timestamp,
    updated_at: Timestamp,
    evidence: Vec<EvidenceRecord>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChangeRecord {
    id: String,
    at: Timestamp,
    actor: &'static str,
    operation: &'static str,
    target_kind: &'static str,
    target_id: String,
    /// `applied` or `undone`.
    state: &'static str,
    /// For an undo or a redo: the change it reverts.
    undoes_id: Option<String>,
    before: Option<Fields>,
    after: Fields,
    /// The source that caused it, when it is in the bundle.
    source_id: Option<String>,
    reason: Option<&'static str>,
}

/// The hidden folder an export is written to, removed unless it was kept.
struct Partial {
    path: PathBuf,
    kept: bool,
}

impl Drop for Partial {
    fn drop(&mut self) {
        if !self.kept && fs::remove_dir_all(&self.path).is_err() {
            crate::diagnostic!("WARN", "cannot remove an unfinished export");
        }
    }
}

/// The files written so far, with their size and checksum for the manifest.
struct Files {
    root: PathBuf,
    written: Vec<ManifestFile>,
}

impl Files {
    fn write(&mut self, path: &str, bytes: &[u8]) -> io::Result<()> {
        let full = path
            .split('/')
            .fold(self.root.clone(), |dir, part| dir.join(part));
        fs::write(full, bytes)?;
        self.written.push(ManifestFile {
            path: path.to_owned(),
            size: bytes.len() as u64,
            sha256: Sha256::digest(bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        });
        Ok(())
    }

    fn json(&mut self, path: &str, value: &impl Serialize) -> Result<(), ExportError> {
        let mut text = serde_json::to_string_pretty(value).map_err(io::Error::other)?;
        text.push('\n');
        Ok(self.write(path, text.as_bytes())?)
    }
}

/// Whether `dir` is `library` or inside it, once both are resolved.
pub fn is_inside(dir: &Path, library: &Path) -> bool {
    match (dir.canonicalize(), library.canonicalize()) {
        (Ok(dir), Ok(library)) => dir.starts_with(library),
        _ => false,
    }
}

/// The name of the bundle's folder in `parent`: `Trama export <day>`, or with ` (2)`,
/// ` (3)`, … when that one is there.
fn free_name(parent: &Path, day: &str) -> Result<PathBuf, ExportError> {
    let base = format!("Trama export {day}");
    (1..1000)
        .map(|n| {
            parent.join(if n == 1 {
                base.clone()
            } else {
                format!("{base} ({n})")
            })
        })
        .find(|path| !path.exists())
        .ok_or(ExportError::Destination)
}

/// Copies the file Trama keeps of a document into the bundle beside its page `page`
/// (`documents/<stem>.md`), as `documents/<stem>.<format>`. Its path in the bundle, or
/// `None` when Trama keeps none or it can't be read: the page and the text still go.
fn copy_original(
    files: &mut Files,
    root: &Path,
    id: Id,
    file: &DocumentFile,
    page: &str,
) -> Result<Option<String>, ExportError> {
    if file.original_path.is_none() || !file.format.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(None);
    }
    let kept = root
        .join(Library::document_dir(id))
        .join(format!("original.{}", file.format));
    let Ok(bytes) = fs::read(kept) else {
        crate::diagnostic!("WARN", "cannot read the original of a document to export");
        return Ok(None);
    };
    let stem = page.strip_suffix(".md").unwrap_or(page);
    let path = format!("{stem}.{}", file.format);
    files.write(&path, &bytes)?;
    Ok(Some(path))
}

/// The statements of an overview as records, their numbers read back as source ids.
fn statements(overview: &[OverviewDoc], sources: &[SourceRow]) -> Vec<StatementRecord> {
    overview
        .iter()
        .flat_map(|section| {
            section.statements.iter().map(|statement| StatementRecord {
                section: section.key.clone(),
                text: statement.text.clone(),
                citations: statement
                    .citations
                    .iter()
                    .filter_map(|citation| {
                        sources
                            .get(citation.source as usize - 1)
                            .map(|source| CitationRecord {
                                source_id: source.id.clone(),
                                at_ms: citation.at_ms,
                            })
                    })
                    .collect(),
            })
        })
        .collect()
}

/// What the export reads first, in a few steps: every source, project and person, and the
/// sources in the trash.
struct Listing {
    root: PathBuf,
    now: Timestamp,
    schema_version: u32,
    sources: Vec<SourceRow>,
    trash: HashSet<Id>,
    projects: Vec<Project>,
    people: Vec<Person>,
}

fn listing(library: &SharedLibrary) -> Result<Listing, ExportError> {
    let (root, now, schema_version, trash, projects, people) = {
        let library = lock(library);
        (
            library.root().to_path_buf(),
            library.now(),
            library.schema_version()?,
            library
                .list_trash()?
                .into_iter()
                .map(|source| source.id)
                .collect(),
            library.projects()?,
            library.people()?,
        )
    };
    let mut sources = Vec::new();
    let mut cursor = None;
    loop {
        let page = lock(library).list_source_items(None, cursor, STEP)?;
        let full = page.len() as u32 >= STEP;
        cursor = page.last().map(|item| SourceCursor::after(&item.source));
        sources.extend(page.iter().map(SourceRow::from));
        if !full {
            break;
        }
    }
    sources.sort_by(|a, b| a.occurred_at.cmp(&b.occurred_at).then(a.id.cmp(&b.id)));
    Ok(Listing {
        root,
        now,
        schema_version,
        sources,
        trash,
        projects,
        people,
    })
}

/// Exports the library into a new folder in `parent` (see the module documentation),
/// the Markdown in the language of `format`. `progress` is told after each step;
/// `cancel`, once set, stops the export at the next step and removes what it wrote.
pub fn export_library(
    library: &SharedLibrary,
    parent: &Path,
    format: &Format,
    progress: &mut dyn FnMut(ExportProgress),
    cancel: &AtomicBool,
) -> Result<ExportReport, ExportError> {
    if !parent.is_dir() {
        return Err(ExportError::Destination);
    }
    let listing = listing(library)?;
    if is_inside(parent, &listing.root) {
        return Err(ExportError::InsideLibrary);
    }

    // The hidden folder beside the destination, removed if anything below fails.
    let mut partial = None;
    for n in 0..100 {
        let path = parent.join(format!(".trama-export-{}-{n}.partial", listing.now));
        match fs::create_dir(&path) {
            Ok(()) => {
                partial = Some(Partial { path, kept: false });
                break;
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.into()),
        }
    }
    let mut partial = partial.ok_or(ExportError::Destination)?;
    for folder in [
        "meetings",
        "notes",
        "documents",
        "projects",
        "people",
        "data",
    ] {
        fs::create_dir(partial.path.join(folder))?;
    }
    let mut files = Files {
        root: partial.path.clone(),
        written: Vec::new(),
    };

    // The names of every file first, so that each file can link to the others.
    let (mut meeting_names, mut note_names) = (FileNames::new(), FileNames::new());
    let mut document_names = FileNames::new();
    let mut paths: HashMap<String, String> = HashMap::new();
    let mut links = Links::default();
    for source in &listing.sources {
        let id = Id::parse_str(&source.id).map_err(|_| ExportError::Destination)?;
        let stem = source_stem(format, source);
        let (folder, names) = match source.kind {
            "meeting" => ("meetings", &mut meeting_names),
            "document" => ("documents", &mut document_names),
            _ => ("notes", &mut note_names),
        };
        let name = names.claim(&stem, id, "md");
        paths.insert(source.id.clone(), format!("{folder}/{name}"));
        links
            .sources
            .insert(source.id.clone(), format!("../{folder}/{name}"));
    }
    let mut project_names = FileNames::new();
    let mut project_paths = HashMap::new();
    for project in &listing.projects {
        let stem = project_stem(&ProjectView::from(project));
        let name = project_names.claim(&stem, project.id, "md");
        project_paths.insert(project.id, format!("projects/{name}"));
        links
            .projects
            .insert(project.id.to_string(), format!("../projects/{name}"));
    }
    let mut person_names = FileNames::new();
    let mut person_paths = HashMap::new();
    for person in &listing.people {
        let stem = person_stem(format, &PersonView::from(person));
        let name = person_names.claim(&stem, person.id, "md");
        person_paths.insert(person.id, format!("people/{name}"));
        links
            .people
            .insert(person.id.to_string(), format!("../people/{name}"));
    }

    let total = (listing.sources.len() + listing.projects.len() + listing.people.len()) as u32 + 2;
    let mut done = 0;
    let mut step = |done: &mut u32| -> Result<(), ExportError> {
        *done += 1;
        progress(ExportProgress { done: *done, total });
        if cancel.load(Ordering::Relaxed) {
            return Err(ExportError::Cancelled);
        }
        Ok(())
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(ExportError::Cancelled);
    }

    // The sources, one under each lock.
    let mut counts = ExportCounts::default();
    let mut exported: HashSet<String> = HashSet::new();
    let mut source_records = Vec::new();
    for source in &listing.sources {
        let id = Id::parse_str(&source.id).map_err(|_| ExportError::Destination)?;
        let doc = match source_doc(&lock(library), id) {
            Ok(doc) => doc,
            // Moved to the trash since it was listed.
            Err(ViewError::SourceNotFound) => {
                step(&mut done)?;
                continue;
            }
            Err(err) => return Err(err.into()),
        };
        let path = &paths[&source.id];
        // A document's file goes beside its page, with the page's name: read outside the
        // lock, from a path built from the library and the id alone.
        let original = match &doc.file {
            Some(file) => copy_original(&mut files, &listing.root, id, file, path)?,
            None => None,
        };
        if let Some(original) = &original {
            links
                .originals
                .insert(source.id.clone(), format!("../{original}"));
        }
        files.write(path, render_source(&doc, format, &links).as_bytes())?;
        match doc.row.kind {
            "meeting" => counts.meetings += 1,
            "document" => counts.documents += 1,
            _ => counts.notes += 1,
        }
        exported.insert(source.id.clone());
        source_records.push(SourceRecord {
            id: doc.row.id.clone(),
            kind: doc.row.kind,
            title: doc.row.title.clone(),
            occurred_at: doc.row.occurred_at,
            updated_at: doc.row.updated_at,
            status: doc.row.status,
            duration_ms: doc.row.duration_ms,
            file: path.clone(),
            project_ids: doc.projects.iter().map(|p| p.id.clone()).collect(),
            person_ids: doc.people.iter().map(|p| p.id.clone()).collect(),
            summary: doc.summary,
            transcript: doc.transcript,
            text: doc.text,
            original,
        });
        step(&mut done)?;
    }

    // The project pages.
    let mut project_records = Vec::new();
    for project in &listing.projects {
        let doc = match project_doc(&lock(library), project.id) {
            Ok(doc) => doc,
            Err(ViewError::ProjectNotFound) => {
                step(&mut done)?;
                continue;
            }
            Err(err) => return Err(err.into()),
        };
        let path = &project_paths[&project.id];
        files.write(path, render_project(&doc, format, &links).as_bytes())?;
        counts.projects += 1;
        project_records.push(ProjectRecord {
            id: doc.project.id.clone(),
            name: doc.project.name.clone(),
            description: doc.project.description.clone(),
            icon: doc.project.icon.clone(),
            color: doc.project.color,
            aliases: doc.project.aliases.clone(),
            archived: doc.project.archived,
            created_at: doc.project.created_at,
            updated_at: doc.project.updated_at,
            file: path.clone(),
            source_ids: doc.sources.iter().map(|s| s.id.clone()).collect(),
            overview: statements(&doc.overview, &doc.sources),
        });
        step(&mut done)?;
    }

    // The person pages.
    let mut person_records = Vec::new();
    for person in &listing.people {
        let doc = match person_doc(&lock(library), person.id) {
            Ok(doc) => doc,
            Err(ViewError::PersonNotFound) => {
                step(&mut done)?;
                continue;
            }
            Err(err) => return Err(err.into()),
        };
        let path = &person_paths[&person.id];
        files.write(path, render_person(&doc, format, &links).as_bytes())?;
        counts.people += 1;
        person_records.push(PersonRecord {
            id: doc.person.id.clone(),
            name: doc.person.name.clone(),
            role: doc.person.role.clone(),
            is_me: doc.person.is_me,
            aliases: doc.person.aliases.clone(),
            created_at: person.created_at,
            updated_at: person.updated_at,
            file: path.clone(),
            project_ids: doc.projects.iter().map(|p| p.id.clone()).collect(),
            overview: statements(&doc.overview, &doc.sources),
        });
        step(&mut done)?;
    }

    // The items with their quotes, in one step.
    let (item_records, directory) = {
        let library = lock(library);
        let entries = library.items(&ItemFilter::default())?;
        let directory = Directory::read(&library)?;
        let mut citations = Citations::new();
        citations.read(
            &library,
            entries.iter().flat_map(|entry| entry.evidence.iter()),
        )?;
        let confident = confident_items(&library, entries.iter().map(|entry| &entry.item))?;
        let records: Vec<ItemRecord> = entries
            .iter()
            .map(|entry| {
                let item = &entry.item;
                ItemRecord {
                    id: item.id.to_string(),
                    kind: kind_str(item.kind),
                    text: item.text.clone(),
                    state: item.state.as_str(),
                    project_id: item
                        .project_id
                        .and_then(|id| directory.live_project(id))
                        .map(|project| project.id.to_string()),
                    owner_id: item
                        .owner_id
                        .and_then(|id| directory.live_person(id))
                        .map(|person| person.id.to_string()),
                    due_on: item.due_on.clone(),
                    decided_on: item.decided_on.clone(),
                    replaced_by_id: item.replaced_by_id.map(|id| id.to_string()),
                    closed_by: item.closed_by.map(|actor| actor.as_str()),
                    confident: confident.contains(&item.id),
                    created_at: item.created_at,
                    updated_at: item.updated_at,
                    evidence: entry
                        .evidence
                        .iter()
                        .filter_map(|quote| citations.citation(quote))
                        .filter(|citation| exported.contains(&citation.source_id))
                        .map(|citation| EvidenceRecord {
                            source_id: citation.source_id,
                            role: citation.role,
                            quote: citation.quote,
                            at_ms: citation.at_ms,
                            char_start: citation.char_start,
                            char_end: citation.char_end,
                        })
                        .collect(),
                }
            })
            .collect();
        (records, directory)
    };
    counts.items = item_records.len() as u32;
    let item_ids: HashSet<String> = item_records.iter().map(|item| item.id.clone()).collect();
    step(&mut done)?;

    // The history, a page under each lock. A change is left out when a source in the
    // trash caused it, or when what it changed is not in the bundle.
    let kept_record = |kind: TargetKind, id: Id| match kind {
        TargetKind::Project => directory
            .project(id)
            .is_some_and(|project| project.removed_at.is_none()),
        TargetKind::Person => directory
            .person(id)
            .is_some_and(|person| person.removed_at.is_none()),
        TargetKind::Item => item_ids.contains(&id.to_string()),
        TargetKind::Assignment | TargetKind::CuratorNote => false,
    };
    let mut change_records = Vec::new();
    let mut cursor = None;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(ExportError::Cancelled);
        }
        let (page, assignments, notes) = {
            let library = lock(library);
            let page = library.changes_after(cursor, STEP)?;
            let of = |kind: TargetKind| -> Vec<Id> {
                page.iter()
                    .filter(|(_, change)| change.target_kind == kind)
                    .map(|(_, change)| change.target_id)
                    .collect()
            };
            let assignments = library.assignments_by_ids(&of(TargetKind::Assignment))?;
            let notes = library.curator_notes_by_ids(&of(TargetKind::CuratorNote))?;
            (page, assignments, notes)
        };
        let full = page.len() as u32 >= STEP;
        cursor = page.last().map(|(position, _)| *position);
        for (_, change) in page {
            if change
                .source_id
                .is_some_and(|source| listing.trash.contains(&source))
            {
                continue;
            }
            let kept = match change.target_kind {
                TargetKind::Assignment => assignments.get(&change.target_id).is_some_and(|a| {
                    exported.contains(&a.source_id.to_string())
                        && kept_record(TargetKind::Project, a.project_id)
                }),
                TargetKind::CuratorNote => notes.get(&change.target_id).is_some_and(|note| {
                    note.removed_at.is_none() && kept_record(note.target_kind, note.target_id)
                }),
                kind => kept_record(kind, change.target_id),
            };
            if !kept {
                continue;
            }
            change_records.push(ChangeRecord {
                id: change.id.to_string(),
                at: change.at,
                actor: change.actor.as_str(),
                operation: change.operation.as_str(),
                target_kind: change.target_kind.as_str(),
                target_id: change.target_id.to_string(),
                state: change.state.as_str(),
                undoes_id: change.undoes_id.map(|id| id.to_string()),
                before: change.before,
                after: change.after,
                source_id: change
                    .source_id
                    .map(|id| id.to_string())
                    .filter(|id| exported.contains(id)),
                reason: change.reason.map(|reason| reason.as_str()),
            });
        }
        if !full {
            break;
        }
    }
    counts.changes = change_records.len() as u32;

    files.json("data/sources.json", &source_records)?;
    files.json("data/items.json", &item_records)?;
    files.json("data/projects.json", &project_records)?;
    files.json("data/people.json", &person_records)?;
    files.json("data/changes.json", &change_records)?;
    step(&mut done)?;

    let mut manifest_files = files.written.clone();
    manifest_files.sort_by(|a, b| a.path.cmp(&b.path));
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        app: "Trama",
        app_version: env!("CARGO_PKG_VERSION"),
        schema_version: listing.schema_version,
        exported_at: listing.now,
        locale: format.locale(),
        counts,
        files: manifest_files,
    };
    files.json("manifest.json", &manifest)?;

    let destination = free_name(parent, &format.day(listing.now))?;
    fs::rename(&partial.path, &destination)?;
    partial.kept = true;
    Ok(ExportReport {
        path: destination,
        counts,
    })
}
