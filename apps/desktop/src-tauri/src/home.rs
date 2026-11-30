//! The tiles of Home that phase 2 adds (#85): the counts in the header, the curator's
//! latest changes with *Undo*, the active projects and the people seen most recently.
//! The latest meetings and notes still come from the Sources list, the doubts from the
//! Doubts queue.

use std::collections::HashMap;

use serde::Serialize;
use tauri::State;
use trama_core::jobs::lock;
use trama_core::storage::{
    Actor, Change, ChangeState, Id, ItemFilter, ItemKind, ItemState, Library, SourceKind,
    TargetKind, Timestamp,
};

use crate::history::{HistoryEntryPayload, entries};
use crate::jobs::Core;
use crate::knowledge::{
    CitationPayload, Citations, PersonPayload, ProjectPayload, is_confident, person_payload,
    project_payload, storage_error,
};
use crate::notes::{SourcePayload, source_payload};

/// Curator's changes Home lists, besides those about less certain items.
const HOME_CHANGES: usize = 6;
/// Curator's changes read at a time to find them: a long meeting records many less
/// certain items at once, so the reading goes on until the tile is full or the history
/// ends.
const HOME_CHANGES_READ: u32 = 100;
/// Changes about less certain items Home lists when they are open; they are all counted.
const HOME_UNCERTAIN_LISTED: usize = 100;
/// Active projects Home lists.
const HOME_PROJECTS: usize = 5;
/// People Home lists.
const HOME_PEOPLE: usize = 4;
/// Meetings read to count those of this week: more than anyone holds in a week.
const WEEK_MEETINGS_READ: u32 = 500;
/// How far back a project's changes count as news.
const NEWS_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// A project of the *Active projects* tile.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HomeProjectPayload {
    #[serde(flatten)]
    pub project: ProjectPayload,
    /// The latest of its sources and of the changes to its page; `None` before either.
    pub last_activity: Option<Timestamp>,
    /// The curator's changes to its page in the last seven days that are in place, but
    /// those about less certain items.
    pub news: u32,
}

/// A person of the *Recent people* tile, with where they were last mentioned.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HomePersonPayload {
    #[serde(flatten)]
    pub person: PersonPayload,
    /// The first quote that mentions them in their most recent source.
    pub mention: CitationPayload,
    pub source: SourcePayload,
}

/// What the phase 2 tiles of Home show. Counts are of confident items (ADR 0010).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HomePayload {
    /// Meetings that took place since the start of the week (local, sent by the window).
    pub meetings_this_week: u32,
    pub open_actions: u32,
    /// The curator's latest changes in place, newest first, but those about an item that
    /// is not confident.
    pub changes: Vec<HistoryEntryPayload>,
    /// The curator's changes about items that are not confident, made since the oldest
    /// of `changes` (since the start, when it has fewer than the tile lists), newest
    /// first, at most [`HOME_UNCERTAIN_LISTED`]: the tile folds them under the others.
    pub uncertain_changes: Vec<HistoryEntryPayload>,
    /// How many there are, those not listed included.
    pub uncertain_count: u32,
    /// Projects not archived, the most recently active first.
    pub projects: Vec<HomeProjectPayload>,
    /// People other than the user, the most recently mentioned first.
    pub people: Vec<HomePersonPayload>,
}

/// Reads each source's list row once.
struct Sources<'a> {
    library: &'a Library,
    rows: HashMap<Id, Option<SourcePayload>>,
}

impl Sources<'_> {
    /// The source's row, or `None` when it is in the trash or gone.
    fn get(&mut self, id: Id) -> Result<Option<SourcePayload>, String> {
        if let Some(row) = self.rows.get(&id) {
            return Ok(row.clone());
        }
        let row = self
            .library
            .source_items(&[id])
            .map_err(storage_error)?
            .first()
            .map(source_payload);
        self.rows.insert(id, row.clone());
        Ok(row)
    }
}

/// Whether a change is about an item that is not confident, reading each item once.
struct Uncertain<'a> {
    library: &'a Library,
    items: HashMap<Id, bool>,
}

impl Uncertain<'_> {
    fn about(&mut self, change: &Change) -> Result<bool, String> {
        if change.target_kind != TargetKind::Item {
            return Ok(false);
        }
        if let Some(known) = self.items.get(&change.target_id) {
            return Ok(*known);
        }
        // An item that is gone is not folded: its change still reads as it did.
        let uncertain = match self.library.item(change.target_id) {
            Ok(entry) => !is_confident(self.library, &entry.item)?,
            Err(_) => false,
        };
        self.items.insert(change.target_id, uncertain);
        Ok(uncertain)
    }
}

fn projects(
    library: &Library,
    sources: &mut Sources<'_>,
    uncertain: &mut Uncertain<'_>,
    now: Timestamp,
) -> Result<Vec<HomeProjectPayload>, String> {
    let mut rows = Vec::new();
    for project in library.projects().map_err(storage_error)? {
        if project.archived_at.is_some() {
            continue;
        }
        let latest_source = match library
            .project_sources(project.id)
            .map_err(storage_error)?
            .first()
        {
            Some(id) => sources.get(*id)?.map(|row| row.occurred_at),
            None => None,
        };
        let history = library.project_history(project.id).map_err(storage_error)?;
        let latest_change = history.first().map(|change| change.at);
        let mut news = 0;
        for change in &history {
            if change.actor == Actor::Curator
                && change.state == ChangeState::Applied
                && change.at >= now - NEWS_WINDOW_MS
                && !uncertain.about(change)?
            {
                news += 1;
            }
        }
        rows.push(HomeProjectPayload {
            project: project_payload(&project),
            last_activity: latest_source.max(latest_change),
            news,
        });
    }
    rows.sort_by(|a, b| {
        b.last_activity
            .cmp(&a.last_activity)
            .then_with(|| {
                a.project
                    .name
                    .to_lowercase()
                    .cmp(&b.project.name.to_lowercase())
            })
            .then_with(|| a.project.id.cmp(&b.project.id))
    });
    rows.truncate(HOME_PROJECTS);
    Ok(rows)
}

fn people(library: &Library, sources: &mut Sources<'_>) -> Result<Vec<HomePersonPayload>, String> {
    let mut citations = Citations::new(library);
    let mut rows = Vec::new();
    for person in library.people().map_err(storage_error)? {
        if person.is_me {
            continue;
        }
        let mut latest: Option<(CitationPayload, SourcePayload)> = None;
        for quote in library.person_evidence(person.id).map_err(storage_error)? {
            let Some(citation) = citations.citation(&quote) else {
                continue;
            };
            let Ok(id) = Id::parse_str(&citation.source_id) else {
                continue;
            };
            let Some(source) = sources.get(id)? else {
                continue;
            };
            let newer = latest.as_ref().is_none_or(|(known, row)| {
                // Ids grow with time: they order sources that took place together.
                (source.occurred_at, &source.id) > (row.occurred_at, &row.id)
                    || (source.id == row.id && citation.at_ms < known.at_ms)
            });
            if newer {
                latest = Some((citation, source));
            }
        }
        if let Some((mention, source)) = latest {
            rows.push(HomePersonPayload {
                person: person_payload(&person),
                mention,
                source,
            });
        }
    }
    rows.sort_by(|a, b| {
        (b.source.occurred_at, &b.source.id)
            .cmp(&(a.source.occurred_at, &a.source.id))
            .then_with(|| {
                a.person
                    .name
                    .to_lowercase()
                    .cmp(&b.person.name.to_lowercase())
            })
    });
    rows.truncate(HOME_PEOPLE);
    Ok(rows)
}

/// What the phase 2 tiles of Home show, with the week starting at `week_start` and the
/// news counted back from `now`.
pub fn home(
    library: &Library,
    week_start: Timestamp,
    now: Timestamp,
) -> Result<HomePayload, String> {
    let meetings_this_week = library
        .list_sources(Some(SourceKind::Meeting), None, WEEK_MEETINGS_READ)
        .map_err(storage_error)?
        .iter()
        .take_while(|source| source.occurred_at >= week_start)
        .count() as u32;
    let mut open_actions = 0;
    for entry in library
        .items(&ItemFilter {
            kind: Some(ItemKind::Action),
            state: Some(ItemState::Open),
            ..ItemFilter::default()
        })
        .map_err(storage_error)?
    {
        if is_confident(library, &entry.item)? {
            open_actions += 1;
        }
    }
    let mut uncertain = Uncertain {
        library,
        items: HashMap::new(),
    };
    // Newest first: the confident changes up to the tile's length, read page after page
    // until there are enough or the history ends, and the changes about less certain
    // items made in the same stretch of time, all counted, the latest listed.
    let mut sure = Vec::new();
    let mut unsure = Vec::new();
    let mut unsure_count: u32 = 0;
    let mut offset = 0;
    'reading: loop {
        let page = library
            .recent_changes_from(Actor::Curator, offset, HOME_CHANGES_READ)
            .map_err(storage_error)?;
        let read = page.len() as u32;
        for change in page {
            if uncertain.about(&change)? {
                unsure_count += 1;
                if unsure.len() < HOME_UNCERTAIN_LISTED {
                    unsure.push(change);
                }
            } else {
                sure.push(change);
                if sure.len() == HOME_CHANGES {
                    break 'reading;
                }
            }
        }
        if read < HOME_CHANGES_READ {
            break;
        }
        offset += read;
    }
    let mut sources = Sources {
        library,
        rows: HashMap::new(),
    };
    Ok(HomePayload {
        meetings_this_week,
        open_actions,
        changes: entries(library, &sure)?,
        uncertain_changes: entries(library, &unsure)?,
        uncertain_count: unsure_count,
        projects: projects(library, &mut sources, &mut uncertain, now)?,
        people: people(library, &mut sources)?,
    })
}

/// The phase 2 tiles of Home; `week_start` is the start of this week in the user's zone.
#[tauri::command]
pub fn get_home(core: State<'_, Core>, week_start: i64) -> Result<HomePayload, String> {
    let library = lock(&core.library);
    let now = library.now();
    home(&library, week_start, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use trama_core::storage::{
        EvidenceRole, Fields, NewChange, NewEvidence, NewSegment, Role, TargetKind,
    };

    fn fields(value: Value) -> Fields {
        match value {
            Value::Object(map) => map,
            _ => panic!("fields are an object"),
        }
    }

    fn create(library: &mut Library, actor: Actor, kind: TargetKind, values: Value) -> Id {
        library
            .apply_change(NewChange::create(actor, kind, fields(values)))
            .unwrap()
            .applied()
            .unwrap()
            .target_id
    }

    /// A meeting transcribed into the given lines, a minute apart; its id.
    fn meeting(library: &mut Library, lines: &[&str]) -> Id {
        let source = library.create_meeting("en", 1_000).unwrap();
        let segments: Vec<NewSegment> = lines
            .iter()
            .enumerate()
            .map(|(i, text)| NewSegment {
                role: Role::Others,
                start_ms: 60_000 * (i as i64 + 1),
                end_ms: 60_000 * (i as i64 + 1) + 900,
                text: (*text).to_owned(),
            })
            .collect();
        library
            .complete_transcription(source.id, "test", &segments)
            .unwrap();
        source.id
    }

    fn mention(library: &mut Library, person: Id, source: Id, line: usize) {
        let version = library.current_version(source).unwrap().unwrap();
        let segment = library.segments(version.id).unwrap()[line].clone();
        let mut values = Fields::new();
        values.insert("role".into(), json!("Engineer"));
        library
            .apply_change(
                NewChange::update(Actor::Curator, TargetKind::Person, person, values)
                    .with_evidence(vec![NewEvidence {
                        role: EvidenceRole::Mentioned,
                        version_id: version.id,
                        segment_id: Some(segment.id),
                        recording_note_id: None,
                        char_start: None,
                        char_end: None,
                        quote: segment.text,
                    }]),
            )
            .unwrap();
    }

    #[test]
    fn home_counts_lists_the_curators_changes_and_the_active_projects() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let kickoff = meeting(&mut library, &["Hello"]);
        let atlas = create(
            &mut library,
            Actor::User,
            TargetKind::Project,
            json!({"name": "Atlas"}),
        );
        let archived = create(
            &mut library,
            Actor::User,
            TargetKind::Project,
            json!({"name": "Old"}),
        );
        let mut values = Fields::new();
        values.insert("archived_at".into(), json!(1));
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Project,
                archived,
                values,
            ))
            .unwrap();
        library
            .apply_change(NewChange::assign(Actor::Curator, kickoff, atlas, Some(0.9)))
            .unwrap();
        create(
            &mut library,
            Actor::Curator,
            TargetKind::Item,
            json!({"kind": "action", "text": "Send the keys", "project_id": atlas.to_string()}),
        );
        let now = library.now();

        let page = home(&library, 0, now).unwrap();
        assert_eq!(page.meetings_this_week, 1);
        assert_eq!(page.open_actions, 1);
        // The user's own changes are not the curator's.
        assert_eq!(page.changes.len(), 2);
        assert_eq!(page.changes[0].subject, "Send the keys");
        assert_eq!(page.changes[0].actor, "curator");
        assert_eq!(page.projects.len(), 1);
        assert_eq!(page.projects[0].project.name, "Atlas");
        assert_eq!(page.projects[0].news, 2);
        assert!(page.projects[0].last_activity.is_some());

        // A week that starts later has no meetings yet; news older than a week is not news.
        let later = home(&library, now + 1, now + NEWS_WINDOW_MS + 1).unwrap();
        assert_eq!(later.meetings_this_week, 0);
        assert_eq!(later.projects[0].news, 0);
    }

    /// ADR 0010: Home counts and lists the confident items, and folds the curator's
    /// changes about the others under its latest changes.
    #[test]
    fn home_counts_the_confident_items_and_folds_the_changes_about_the_others() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let kickoff = meeting(&mut library, &["Hello"]);
        let version = library.current_version(kickoff).unwrap().unwrap();
        let run = library
            .start_curation(version.id, None, "claude-haiku-5-5", "test")
            .unwrap()
            .id;
        let atlas = create(
            &mut library,
            Actor::User,
            TargetKind::Project,
            json!({"name": "Atlas"}),
        );
        let mut action = |text: &str, confidence: f64| {
            library
                .apply_change(
                    NewChange::create(
                        Actor::Curator,
                        TargetKind::Item,
                        fields(json!({"kind": "action", "text": text,
                                      "project_id": atlas.to_string()})),
                    )
                    .from_curation(run, confidence),
                )
                .unwrap();
        };
        action("Send the keys", 0.95);
        action("Maybe call the vendor", 0.5);
        action("Perhaps book a room", 0.4);
        let now = library.now();

        let page = home(&library, 0, now).unwrap();
        assert_eq!(page.open_actions, 1);
        let subjects = |list: &[HistoryEntryPayload]| -> Vec<String> {
            list.iter().map(|entry| entry.subject.clone()).collect()
        };
        assert_eq!(subjects(&page.changes), ["Send the keys"]);
        assert_eq!(
            subjects(&page.uncertain_changes),
            ["Perhaps book a room", "Maybe call the vendor"]
        );
        assert_eq!(page.projects[0].news, 1);
    }

    /// #213 review: a burst of less certain items after a few confident ones (a long
    /// meeting) neither hides the confident changes nor caps the count it folds.
    #[test]
    fn a_burst_of_less_certain_items_keeps_the_confident_changes_and_their_true_count() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let kickoff = meeting(&mut library, &["Hello"]);
        let version = library.current_version(kickoff).unwrap().unwrap();
        let run = library
            .start_curation(version.id, None, "claude-haiku-5-5", "test")
            .unwrap()
            .id;
        let mut action = |text: String, confidence: f64| {
            library
                .apply_change(
                    NewChange::create(
                        Actor::Curator,
                        TargetKind::Item,
                        fields(json!({"kind": "action", "text": text})),
                    )
                    .from_curation(run, confidence),
                )
                .unwrap();
        };
        for n in 0..3 {
            action(format!("Sure {n}"), 0.95);
        }
        for n in 0..120 {
            action(format!("Maybe {n}"), 0.4);
        }
        let now = library.now();

        let page = home(&library, 0, now).unwrap();
        let subjects: Vec<String> = page.changes.iter().map(|e| e.subject.clone()).collect();
        assert_eq!(subjects, ["Sure 2", "Sure 1", "Sure 0"]);
        assert_eq!(page.uncertain_count, 120);
        assert_eq!(page.uncertain_changes.len(), HOME_UNCERTAIN_LISTED);
        assert_eq!(page.uncertain_changes[0].subject, "Maybe 119");
    }

    #[test]
    fn recent_people_are_those_mentioned_last_with_the_minute() {
        let dir = tempfile::TempDir::new().unwrap();
        let mut library = Library::open(dir.path()).unwrap();
        let first = meeting(&mut library, &["Hello Giulia"]);
        let second = meeting(&mut library, &["Hi", "Marco joins", "Giulia agrees"]);
        let giulia = create(
            &mut library,
            Actor::Curator,
            TargetKind::Person,
            json!({"name": "Giulia"}),
        );
        let marco = create(
            &mut library,
            Actor::Curator,
            TargetKind::Person,
            json!({"name": "Marco"}),
        );
        create(
            &mut library,
            Actor::Curator,
            TargetKind::Person,
            json!({"name": "Never quoted"}),
        );
        mention(&mut library, giulia, first, 0);
        mention(&mut library, giulia, second, 2);
        mention(&mut library, marco, second, 1);

        let page = home(&library, 0, library.now()).unwrap();
        let names: Vec<&str> = page
            .people
            .iter()
            .map(|row| row.person.name.as_str())
            .collect();
        assert_eq!(names, vec!["Giulia", "Marco"]);
        assert_eq!(page.people[0].source.id, second.to_string());
        assert_eq!(page.people[0].mention.at_ms, Some(180_000));

        // A source in the trash no longer counts.
        library.trash(second).unwrap();
        let page = home(&library, 0, library.now()).unwrap();
        assert_eq!(page.people.len(), 1);
        assert_eq!(page.people[0].source.id, first.to_string());
    }
}
