//! Bridge between the core's pages and the frontend: the cited overview of a project or a
//! person, and its past versions (ADR 0009, "Pages").
//!
//! A statement cites items and quotes; the frontend gets them as citations it can open,
//! each item as the quotes it has (a meeting at the minute, a note at the passage).

use std::collections::HashSet;

use serde::Serialize;
use tauri::State;
use trama_core::curator::pages::{PERSON_SECTIONS, PROJECT_SECTIONS, parse_body};
use trama_core::jobs::lock;
use trama_core::storage::{
    Id, Library, ModelTask, Page, PageCitation, PageSubject, PageVersion, StorageError, Timestamp,
};

use crate::jobs::Core;
use crate::knowledge::{CitationPayload, Citations, sources_oldest_first};
use crate::notes::SourcePayload;

/// A statement of an overview with what backs it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OverviewSentencePayload {
    pub text: String,
    pub citations: Vec<CitationPayload>,
}

/// A section of an overview: `goal`, `state`, `role`, `work` or `actions`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OverviewSectionPayload {
    pub key: String,
    pub sentences: Vec<OverviewSentencePayload>,
}

/// A version of a page, as the overview slot shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OverviewPayload {
    pub page_id: String,
    pub version_id: String,
    pub number: u32,
    /// How many versions the page has.
    pub versions: u32,
    pub written_at: Timestamp,
    pub language: String,
    pub model: String,
    /// Something changed since: a newer version is on its way.
    pub stale: bool,
    pub sections: Vec<OverviewSectionPayload>,
    /// Every statement, in reading order.
    pub sentences: Vec<OverviewSentencePayload>,
}

/// The versions of a page that shows no overview: a page whose sources are gone keeps its
/// earlier versions, and this is how the frontend reaches them.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OverviewVersionsPayload {
    pub page_id: String,
    /// The newest version, the one that has nothing left to say.
    pub version_id: String,
    /// How many versions the page has.
    pub versions: u32,
}

/// Why a page has no overview to show.
pub mod overview_status {
    /// A version exists.
    pub const READY: &str = "ready";
    /// No model is chosen for the `page_writing` task.
    pub const NO_MODEL: &str = "no_model";
    /// The page is stale and will be written soon.
    pub const WRITING: &str = "writing";
    /// Nothing to write yet: no item has a citation to give.
    pub const EMPTY: &str = "empty";
}

/// A row of the version list.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PageVersionRowPayload {
    pub id: String,
    pub number: u32,
    pub written_at: Timestamp,
    pub model: String,
    pub language: String,
    /// How many statements it has.
    pub sentences: u32,
}

/// A past version with the sources it cites, oldest first.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PageVersionPayload {
    pub overview: OverviewPayload,
    pub sources: Vec<SourcePayload>,
}

fn storage_error(err: StorageError) -> String {
    trama_core::diagnostic!("WARN", "cannot read the pages: {}", err.code());
    "storage".to_owned()
}

fn parse_id(id: &str) -> Result<Id, String> {
    Id::parse_str(id).map_err(|_| format!("invalid id {id:?}"))
}

/// The citations a statement points to: the quotes of an item, or one quote.
fn citations_of(
    library: &Library,
    citations: &mut Citations<'_>,
    cited: &[PageCitation],
) -> Result<Vec<CitationPayload>, String> {
    let mut out = Vec::new();
    for citation in cited {
        match *citation {
            PageCitation::Item(id) => {
                let Ok(item) = library.item(id) else {
                    continue;
                };
                out.extend(item.evidence.iter().filter_map(|q| citations.citation(q)));
            }
            PageCitation::Evidence(id) => {
                if let Some(quote) = library.visible_quote(id).map_err(storage_error)? {
                    out.extend(citations.citation(&quote));
                }
            }
        }
    }
    Ok(out)
}

/// A version as the frontend shows it, its sections in the page's order.
fn version_payload(
    library: &Library,
    citations: &mut Citations<'_>,
    page: &Page,
    version: &PageVersion,
    versions: u32,
) -> Result<OverviewPayload, String> {
    let order = match page.subject_kind {
        PageSubject::Project => PROJECT_SECTIONS,
        PageSubject::Person => PERSON_SECTIONS,
    };
    let mut body = parse_body(&version.body);
    body.sort_by_key(|s| {
        order
            .iter()
            .position(|k| *k == s.key)
            .unwrap_or(order.len())
    });
    let mut sections = Vec::new();
    for section in body {
        let mut sentences = Vec::new();
        for sentence in section.sentences {
            let cited = citations_of(library, citations, &sentence.citations)?;
            // A statement whose every source went to the trash is not shown.
            if !cited.is_empty() {
                sentences.push(OverviewSentencePayload {
                    text: sentence.text,
                    citations: cited,
                });
            }
        }
        if !sentences.is_empty() {
            sections.push(OverviewSectionPayload {
                key: section.key,
                sentences,
            });
        }
    }
    Ok(OverviewPayload {
        page_id: page.id.to_string(),
        version_id: version.id.to_string(),
        number: version.number,
        versions,
        written_at: version.created_at,
        language: version.language.clone(),
        model: version.model.clone(),
        stale: page.stale_since.is_some(),
        sentences: sections.iter().flat_map(|s| s.sentences.clone()).collect(),
        sections,
    })
}

/// The current overview of a subject and its status (see [`overview_status`]).
pub(crate) fn overview(
    library: &Library,
    citations: &mut Citations<'_>,
    kind: PageSubject,
    subject_id: Id,
) -> Result<(Option<OverviewPayload>, &'static str), String> {
    let page = library.page_for(kind, subject_id).map_err(storage_error)?;
    if let Some(page) = &page {
        let versions = library.page_versions(page.id).map_err(storage_error)?;
        if let Some(latest) = versions.first() {
            let payload = version_payload(library, citations, page, latest, versions.len() as u32)?;
            if !payload.sentences.is_empty() {
                return Ok((Some(payload), overview_status::READY));
            }
        }
    }
    let writer = library
        .task_model(ModelTask::PageWriting)
        .map_err(storage_error)?;
    let status = if writer.is_none() {
        overview_status::NO_MODEL
    } else if page.is_some_and(|p| p.stale_since.is_some()) {
        overview_status::WRITING
    } else {
        overview_status::EMPTY
    };
    Ok((None, status))
}

/// The versions of a page with no overview to show, `None` when it never had one.
pub(crate) fn overview_versions(
    library: &Library,
    kind: PageSubject,
    subject_id: Id,
) -> Result<Option<OverviewVersionsPayload>, String> {
    let Some(page) = library.page_for(kind, subject_id).map_err(storage_error)? else {
        return Ok(None);
    };
    let versions = library.page_versions(page.id).map_err(storage_error)?;
    Ok(versions.first().map(|latest| OverviewVersionsPayload {
        page_id: page.id.to_string(),
        version_id: latest.id.to_string(),
        versions: versions.len() as u32,
    }))
}

/// Keeps the citations to the page's sources (those not in the trash), and the statements
/// that still have one.
pub(crate) fn keep_sources(
    overview: &mut Option<OverviewPayload>,
    status: &mut &'static str,
    live: &HashSet<&str>,
) {
    let Some(payload) = overview else {
        return;
    };
    for section in &mut payload.sections {
        for sentence in &mut section.sentences {
            sentence
                .citations
                .retain(|c| live.contains(c.source_id.as_str()));
        }
        section.sentences.retain(|s| !s.citations.is_empty());
    }
    payload.sections.retain(|s| !s.sentences.is_empty());
    payload.sentences = payload
        .sections
        .iter()
        .flat_map(|s| s.sentences.clone())
        .collect();
    if payload.sentences.is_empty() {
        *overview = None;
        // Nothing is left to cite until the page is written again.
        *status = overview_status::EMPTY;
    }
}

/// The versions of a page, the newest first.
pub fn page_versions(library: &Library, page_id: Id) -> Result<Vec<PageVersionRowPayload>, String> {
    Ok(library
        .page_versions(page_id)
        .map_err(storage_error)?
        .into_iter()
        .map(|version| PageVersionRowPayload {
            id: version.id.to_string(),
            number: version.number,
            written_at: version.created_at,
            sentences: parse_body(&version.body)
                .iter()
                .map(|s| s.sentences.len() as u32)
                .sum(),
            model: version.model,
            language: version.language,
        })
        .collect())
}

/// One version of a page, with the sources it cites.
pub fn page_version(library: &Library, version_id: Id) -> Result<PageVersionPayload, String> {
    let version = library
        .page_version(version_id)
        .map_err(|_| "page_version_not_found".to_owned())?;
    let page = library.page(version.page_id).map_err(storage_error)?;
    let versions = library.page_versions(page.id).map_err(storage_error)?.len() as u32;
    let mut citations = Citations::new(library);
    let overview = version_payload(library, &mut citations, &page, &version, versions)?;
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for citation in overview.sentences.iter().flat_map(|s| &s.citations) {
        if seen.insert(citation.source_id.clone()) {
            ids.push(parse_id(&citation.source_id)?);
        }
    }
    let sources = sources_oldest_first(library, &ids)?;
    let live: HashSet<&str> = sources.iter().map(|s| s.id.as_str()).collect();
    let mut overview = Some(overview);
    let mut status = overview_status::READY;
    keep_sources(&mut overview, &mut status, &live);
    let overview = match overview {
        Some(overview) => overview,
        // Every source it cited is in the trash: an empty version.
        None => {
            version_payload(library, &mut citations, &page, &version, versions).map(|mut o| {
                o.sections.clear();
                o.sentences.clear();
                o
            })?
        }
    };
    Ok(PageVersionPayload { overview, sources })
}

/// The versions of a page, for its history.
#[tauri::command]
pub fn list_page_versions(
    core: State<'_, Core>,
    page_id: String,
) -> Result<Vec<PageVersionRowPayload>, String> {
    page_versions(&lock(&core.library), parse_id(&page_id)?)
}

/// A past version of a page.
#[tauri::command]
pub fn get_page_version(
    core: State<'_, Core>,
    version_id: String,
) -> Result<PageVersionPayload, String> {
    page_version(&lock(&core.library), parse_id(&version_id)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use trama_core::storage::{
        Actor, EvidenceRole, Fields, NewChange, NewEvidence, NewPageVersion, NewProvider,
        NewSegment, Role, TargetKind,
    };

    fn fields(value: Value) -> Fields {
        value.as_object().unwrap().clone()
    }

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::TempDir::new().unwrap();
        let library = Library::open(dir.path()).unwrap();
        (dir, library)
    }

    /// A project with one decision quoted from a meeting at 1:00.
    fn project(library: &mut Library) -> (Id, Id, Id) {
        let meeting = library.create_meeting("it", 1_000).unwrap().id;
        let version = library
            .add_transcription(
                meeting,
                "fake",
                &[
                    NewSegment {
                        role: Role::Others,
                        start_ms: 0,
                        end_ms: 5_000,
                        text: "Buongiorno".into(),
                    },
                    NewSegment {
                        role: Role::Others,
                        start_ms: 60_000,
                        end_ms: 65_000,
                        text: "Usiamo OAuth".into(),
                    },
                ],
            )
            .unwrap();
        let segment = library.segments(version.id).unwrap()[1].id;
        let project = library
            .apply_change(NewChange::create(
                Actor::User,
                TargetKind::Project,
                fields(json!({"name": "Atlas"})),
            ))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        let item = library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "decision", "text": "OAuth",
                                  "project_id": project.to_string()})),
                )
                .with_evidence(vec![NewEvidence {
                    role: EvidenceRole::Opened,
                    version_id: version.id,
                    segment_id: Some(segment),
                    recording_note_id: None,
                    char_start: None,
                    char_end: None,
                    quote: "Usiamo OAuth".into(),
                }]),
            )
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        (project, item, meeting)
    }

    /// Chooses a model for the page writer.
    fn with_writer(library: &mut Library) {
        let provider = library
            .add_provider(&NewProvider {
                name: "Local".into(),
                base_url: "http://127.0.0.1:9/v1".into(),
                needs_key: false,
            })
            .unwrap();
        library
            .replace_catalog(
                provider.id,
                &[trama_core::storage::CatalogEntry {
                    model_id: "strong".into(),
                    limits: Default::default(),
                }],
            )
            .unwrap();
        library
            .set_task_model(ModelTask::PageWriting, provider.id, "strong")
            .unwrap();
    }

    #[test]
    fn without_a_page_writer_the_overview_says_why() {
        let (_dir, mut library) = library();
        let (project, _, _) = project(&mut library);
        let mut citations = Citations::new(&library);
        let (overview, status) =
            super::overview(&library, &mut citations, PageSubject::Project, project).unwrap();
        assert!(overview.is_none());
        assert_eq!(status, overview_status::NO_MODEL);
    }

    #[test]
    fn a_written_page_opens_its_citations_at_the_minute() {
        let (_dir, mut library) = library();
        let (project, item, meeting) = project(&mut library);
        let page = library
            .page_for(PageSubject::Project, project)
            .unwrap()
            .unwrap();
        let body = format!(
            "## state\nSi usa OAuth. [item:{item}]\n## goal\nAtlas è un portale. [item:{item}]\n"
        );
        for _ in 0..2 {
            library
                .add_page_version(
                    page.id,
                    &NewPageVersion {
                        body: body.clone(),
                        language: "it".into(),
                        model: "strong".into(),
                        prompt_version: "pages-v1".into(),
                        sections: Default::default(),
                        citations: vec![PageCitation::Item(item)],
                    },
                )
                .unwrap();
        }
        let mut citations = Citations::new(&library);
        let (overview, status) =
            super::overview(&library, &mut citations, PageSubject::Project, project).unwrap();
        assert_eq!(status, overview_status::READY);
        let written = overview.unwrap();
        assert_eq!(written.number, 2);
        assert_eq!(written.versions, 2);
        // The goal comes first, whatever the order of the body.
        assert_eq!(written.sections[0].key, "goal");
        assert_eq!(written.sentences[0].text, "Atlas è un portale.");
        let cite = &written.sentences[0].citations[0];
        assert_eq!(cite.source_id, meeting.to_string());
        assert_eq!(cite.at_ms, Some(60_000));

        let rows = page_versions(&library, page.id).unwrap();
        assert_eq!(
            rows.iter().map(|r| r.number).collect::<Vec<_>>(),
            vec![2, 1]
        );
        assert_eq!(rows[0].sentences, 2);
        let old = page_version(&library, parse_id(&rows[1].id).unwrap()).unwrap();
        assert_eq!(old.overview.number, 1);
        assert_eq!(old.sources.len(), 1);
        assert_eq!(old.sources[0].id, meeting.to_string());

        // Once its source is in the trash, nothing is left to cite.
        library
            .set_meeting_status(
                meeting,
                trama_core::storage::MeetingStatus::Ready,
                Some(60_000),
            )
            .unwrap();
        library.trash(meeting).unwrap();
        let mut citations = Citations::new(&library);
        let (overview, _) =
            super::overview(&library, &mut citations, PageSubject::Project, project).unwrap();
        assert!(overview.is_none());
    }

    #[test]
    fn a_page_with_nothing_left_to_say_still_reaches_its_versions() {
        let (_dir, mut library) = library();
        let (project, item, _) = project(&mut library);
        with_writer(&mut library);
        // A page that never had a version has nothing to reach.
        assert!(
            overview_versions(&library, PageSubject::Project, project)
                .unwrap()
                .is_none()
        );
        let page = library
            .page_for(PageSubject::Project, project)
            .unwrap()
            .unwrap();
        let written = |body: &str, citations: Vec<PageCitation>| NewPageVersion {
            body: body.into(),
            language: "it".into(),
            model: "strong".into(),
            prompt_version: "pages-v1".into(),
            sections: Default::default(),
            citations,
        };
        let body = format!("## state\nSi usa OAuth. [item:{item}]\n");
        library
            .add_page_version(page.id, &written(&body, vec![PageCitation::Item(item)]))
            .unwrap();
        // What #191 stores is an empty body; until it lands, a body with no statement stands
        // in for it (the shell reads both the same way).
        let empty = library
            .add_page_version(page.id, &written("## state\n", vec![]))
            .unwrap();
        // The job took the page's staleness when it wrote.
        library.take_page_stale(page.id).unwrap();
        let mut citations = Citations::new(&library);
        let (overview, status) =
            super::overview(&library, &mut citations, PageSubject::Project, project).unwrap();
        assert!(overview.is_none());
        assert_eq!(status, overview_status::EMPTY);
        let reach = overview_versions(&library, PageSubject::Project, project)
            .unwrap()
            .unwrap();
        assert_eq!(reach.page_id, page.id.to_string());
        assert_eq!(reach.version_id, empty.id.to_string());
        assert_eq!(reach.versions, 2);
        // Both versions are listed; the empty one has no statement and opens without an error.
        let rows = page_versions(&library, page.id).unwrap();
        assert_eq!(rows.iter().map(|r| r.sentences).collect::<Vec<_>>(), [0, 1]);
        let read = page_version(&library, empty.id).unwrap();
        assert!(read.overview.sentences.is_empty());
        assert!(read.sources.is_empty());
    }

    #[test]
    fn a_stale_page_with_a_writer_is_being_written() {
        let (_dir, mut library) = library();
        with_writer(&mut library);
        let (project, _, _) = project(&mut library);
        let mut citations = Citations::new(&library);
        let (_, status) =
            super::overview(&library, &mut citations, PageSubject::Project, project).unwrap();
        assert_eq!(status, overview_status::WRITING);
    }
}
