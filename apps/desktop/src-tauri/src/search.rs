//! Bridge between the core's knowledge search and the command bar: projects, people and
//! items whose names or text contain what is typed, each with what a click opens (see
//! `docs/design/information-architecture.md`, the command bar).

use serde::Serialize;
use tauri::State;
use trama_core::jobs::lock;
use trama_core::storage::{
    Item, ItemKind, ItemState, KnowledgeMatch, KnowledgeResults, Library, MatchedField,
};

use crate::jobs::Core;
use crate::knowledge::{
    CitationPayload, Citations, ItemPayload, PersonPayload, ProjectPayload, item_payload,
    live_person, live_project, person_payload, project_payload,
};
use crate::notes::{SourcePayload, source_payload};

/// Results of each kind returned when the caller does not say.
const DEFAULT_RESULTS: u32 = 5;

/// Most results of each kind returned by one call.
const MAX_RESULTS: u32 = 20;

/// Longest search accepted, in characters; longer input is cut.
const MAX_QUERY_CHARS: usize = 200;

/// A project found by its name or another name.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectHitPayload {
    pub project: ProjectPayload,
    /// `name` or `alias`: what matched.
    pub field: &'static str,
    /// The name or other name that matched; each match is between U+0002 and U+0003.
    pub excerpt: String,
}

/// A person found by their name or another name.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PersonHitPayload {
    pub person: PersonPayload,
    /// `name` or `alias`: what matched.
    pub field: &'static str,
    pub excerpt: String,
}

/// Where an item found by a search is shown.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "page", rename_all = "camelCase")]
pub enum ItemPlacePayload {
    /// The page of its project, which lists it.
    Project { id: String },
    /// The page of the person who owns the action, for an action without a project.
    Person { id: String },
    /// The source it was found in, at the quote: no page lists it (a replaced decision,
    /// an answered question, an item without a project).
    Source {
        source: Box<SourcePayload>,
        citation: Box<CitationPayload>,
    },
}

/// A decision, an action, a requirement or an open question found by its text.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ItemHitPayload {
    pub item: ItemPayload,
    /// The text around the match; each match is between U+0002 and U+0003.
    pub excerpt: String,
    /// Its project, to show next to it.
    pub project: Option<ProjectPayload>,
    /// What opening it shows.
    pub opens: ItemPlacePayload,
}

/// What the knowledge search found, best first in each kind.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct KnowledgeResultsPayload {
    pub projects: Vec<ProjectHitPayload>,
    pub people: Vec<PersonHitPayload>,
    pub items: Vec<ItemHitPayload>,
}

const fn field_str(field: MatchedField) -> &'static str {
    match field {
        MatchedField::Name => "name",
        MatchedField::Alias => "alias",
        MatchedField::Text => "text",
    }
}

/// Whether the page of an item's project lists it: every action, and the decisions,
/// requirements and questions still in force.
fn listed_on_project_page(item: &Item) -> bool {
    match item.kind {
        ItemKind::Action => true,
        ItemKind::Decision | ItemKind::Requirement => item.state == ItemState::Active,
        ItemKind::OpenQuestion => item.state == ItemState::Open,
    }
}

fn item_hit(
    library: &Library,
    citations: &mut Citations<'_>,
    found: &KnowledgeMatch<Item>,
) -> Result<Option<ItemHitPayload>, String> {
    let item = &found.record;
    let full = library.item(item.id).map_err(|err| err.to_string())?;
    let payload = item_payload(library, citations, item, &full.evidence)?;
    let project = match item.project_id {
        Some(id) => live_project(library, id)?,
        None => None,
    };
    let owner = match item.owner_id {
        Some(id) => live_person(library, id)?,
        None => None,
    };
    let opens = match (&project, &owner) {
        (Some(project), _) if listed_on_project_page(item) => ItemPlacePayload::Project {
            id: project.id.to_string(),
        },
        (_, Some(owner)) if item.kind == ItemKind::Action => ItemPlacePayload::Person {
            id: owner.id.to_string(),
        },
        _ => {
            // The first quote whose source is not in the trash.
            let mut place = None;
            for citation in &payload.citations {
                let Ok(id) = trama_core::storage::Id::parse_str(&citation.source_id) else {
                    continue;
                };
                let items = library.source_items(&[id]).map_err(|err| err.to_string())?;
                if let Some(source) = items.first() {
                    place = Some(ItemPlacePayload::Source {
                        source: Box::new(source_payload(source)),
                        citation: Box::new(citation.clone()),
                    });
                    break;
                }
            }
            match place {
                Some(place) => place,
                None => return Ok(None),
            }
        }
    };
    Ok(Some(ItemHitPayload {
        item: payload,
        excerpt: found.excerpt.clone(),
        project: project.as_ref().map(project_payload),
        opens,
    }))
}

/// The payload of what the core found. Items that nothing can show (no page lists them
/// and their sources are in the trash) are left out.
pub fn results_payload(
    library: &Library,
    results: &KnowledgeResults,
) -> Result<KnowledgeResultsPayload, String> {
    let mut citations = Citations::new(library);
    let mut items = Vec::new();
    for found in &results.items {
        if let Some(hit) = item_hit(library, &mut citations, found)? {
            items.push(hit);
        }
    }
    Ok(KnowledgeResultsPayload {
        projects: results
            .projects
            .iter()
            .map(|found| ProjectHitPayload {
                project: project_payload(&found.record),
                field: field_str(found.field),
                excerpt: found.excerpt.clone(),
            })
            .collect(),
        people: results
            .people
            .iter()
            .map(|found| PersonHitPayload {
                person: person_payload(&found.record),
                field: field_str(found.field),
                excerpt: found.excerpt.clone(),
            })
            .collect(),
        items,
    })
}

/// Projects, people and items whose name, other name or text contains every word of
/// `query` (ignoring case and accents), best first, at most `limit` of each kind. Used by
/// the command bar.
#[tauri::command]
pub fn search_knowledge(
    core: State<'_, Core>,
    query: String,
    limit: Option<u32>,
) -> Result<KnowledgeResultsPayload, String> {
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
    use serde_json::{Value, json};
    use trama_core::storage::{Actor, ChangeOutcome, Fields, Id, NewChange, TargetKind};

    use super::*;

    fn create(library: &mut Library, kind: TargetKind, values: Value) -> Id {
        let Value::Object(fields) = values else {
            panic!("fields are an object");
        };
        let fields: Fields = fields;
        match library
            .apply_change(NewChange::create(Actor::User, kind, fields))
            .unwrap()
        {
            ChangeOutcome::Applied(change) => change.target_id,
            ChangeOutcome::Skipped(reason) => panic!("skipped: {reason:?}"),
        }
    }

    #[test]
    fn each_item_opens_where_it_is_shown() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let note = library
            .create_note("Weekly", "Budget: si decide il budget del lancio.")
            .unwrap();
        let version = library.current_version(note.id).unwrap().unwrap();
        let atlas = create(
            &mut library,
            TargetKind::Project,
            json!({"name": "Atlas", "aliases": ["ATL"]}),
        );
        let sara = create(
            &mut library,
            TargetKind::Person,
            json!({"name": "Sara Neri", "aliases": ["Sarina"]}),
        );
        let in_project = create(
            &mut library,
            TargetKind::Item,
            json!({"kind": "decision", "text": "Budget del lancio approvato", "project_id": atlas.to_string()}),
        );
        let owned = create(
            &mut library,
            TargetKind::Item,
            json!({"kind": "action", "text": "Budget da rivedere", "owner_id": sara.to_string()}),
        );
        let quoted = library
            .apply_change(
                NewChange::create(
                    Actor::User,
                    TargetKind::Item,
                    json!({"kind": "requirement", "text": "Budget sotto la soglia"})
                        .as_object()
                        .unwrap()
                        .clone(),
                )
                .with_evidence(vec![trama_core::storage::NewEvidence {
                    role: trama_core::storage::EvidenceRole::Opened,
                    version_id: version.id,
                    segment_id: None,
                    recording_note_id: None,
                    char_start: Some(0),
                    char_end: Some(6),
                    quote: "Budget".into(),
                }]),
            )
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        create(
            &mut library,
            TargetKind::Item,
            json!({"kind": "open_question", "text": "Budget senza fonte?"}),
        );

        let results = library.search_knowledge("budget", 10).unwrap();
        let payload = results_payload(&library, &results).unwrap();
        let opens = |id: Id| {
            payload
                .items
                .iter()
                .find(|hit| hit.item.id == id.to_string())
                .map(|hit| hit.opens.clone())
        };
        assert_eq!(
            opens(in_project),
            Some(ItemPlacePayload::Project {
                id: atlas.to_string()
            })
        );
        assert_eq!(
            opens(owned),
            Some(ItemPlacePayload::Person {
                id: sara.to_string()
            })
        );
        match opens(quoted) {
            Some(ItemPlacePayload::Source { source, citation }) => {
                assert_eq!(source.id, note.id.to_string());
                assert_eq!(citation.char_start, Some(0));
            }
            other => panic!("unexpected place {other:?}"),
        }
        assert_eq!(payload.items.len(), 3, "an item nothing shows is left out");
        let item = payload
            .items
            .iter()
            .find(|hit| hit.item.id == in_project.to_string())
            .unwrap();
        assert_eq!(item.project.as_ref().unwrap().name, "Atlas");

        let people = results_payload(&library, &library.search_knowledge("sarina", 10).unwrap())
            .unwrap()
            .people;
        assert_eq!(people[0].person.name, "Sara Neri");
        assert_eq!(people[0].field, "alias");
        let json = serde_json::to_value(&payload).unwrap();
        let pages: Vec<&str> = json["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|hit| hit["opens"]["page"].as_str().unwrap())
            .collect();
        assert!(pages.contains(&"project") && pages.contains(&"person"));
        assert!(pages.contains(&"source"));
    }

    /// ADR 0010: search finds every item, the less certain ones too, with the same mark
    /// the lists read.
    #[test]
    fn search_finds_the_less_certain_items_and_marks_them() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let meeting = library.create_meeting("it", 1_000).unwrap();
        let version = library
            .complete_transcription(
                meeting.id,
                "test",
                &[trama_core::storage::NewSegment {
                    role: trama_core::storage::Role::Others,
                    start_ms: 0,
                    end_ms: 900,
                    text: "Forse rivediamo il budget".into(),
                }],
            )
            .unwrap();
        let run = library
            .start_curation(version.id, None, "claude-haiku-5-5", "test")
            .unwrap()
            .id;
        let atlas = create(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
        let mut item = |text: &str, confidence: f64| {
            let Value::Object(fields) =
                json!({"kind": "action", "text": text, "project_id": atlas.to_string()})
            else {
                unreachable!()
            };
            library
                .apply_change(
                    NewChange::create(Actor::Curator, TargetKind::Item, fields)
                        .from_curation(run, confidence),
                )
                .unwrap()
                .applied()
                .unwrap()
                .target_id
        };
        let sure = item("Budget da approvare", 0.9);
        let unsure = item("Budget forse da rivedere", 0.4);
        let payload =
            results_payload(&library, &library.search_knowledge("budget", 10).unwrap()).unwrap();
        let confident = |id: Id| {
            payload
                .items
                .iter()
                .find(|hit| hit.item.id == id.to_string())
                .map(|hit| hit.item.confident)
        };
        assert_eq!(confident(sure), Some(true));
        assert_eq!(confident(unsure), Some(false));
    }
}
