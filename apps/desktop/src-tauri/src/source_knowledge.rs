//! What the curator made of one source, for the meeting page and the note page (#85):
//! the projects it belongs to, which the user can change, the people it mentions, the
//! items first said in it with their quotes, and where the curator stands on it.
//!
//! Adding or removing a project is a change by the user, so it shows in the project's
//! history and can be undone; the curator does not bring back an assignment the user
//! removed (ADR 0009, "What the user can do").

use std::collections::HashSet;

use serde::Serialize;
use tauri::State;
use trama_core::jobs::lock;
use trama_core::storage::{
    Actor, CurationState, Id, JOB_ERROR_BUDGET_EXCEEDED, JOB_ERROR_NO_MODEL, Job, JobKind,
    JobState, Library, NewChange, Person,
};

use crate::jobs::Core;
use crate::knowledge::{
    Citations, ItemPayload, PersonPayload, ProjectPayload, applied_id, item_payload, live_person,
    live_project, parse_id, person_payload, project_payload, storage_error,
};

/// A project the source belongs to.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LinkedProjectPayload {
    #[serde(flatten)]
    pub project: ProjectPayload,
    /// Who linked it: `curator` or `user`.
    pub by: &'static str,
}

/// What the curator made of a source.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SourceKnowledgePayload {
    /// Where the curator stands on the source: `none` (it has not read it yet), `queued`,
    /// `running`, `waitingModel` (no model is chosen for the curator), `paused` (the
    /// monthly budget is used up), `stale` (it read an earlier version and will read the
    /// current one), `done`, `failed` or `cancelled` (the user cancelled its last read,
    /// #200).
    pub curator: &'static str,
    /// The curator's latest job on the source, if it has one: the page cancels it while
    /// it is queued or running, and retries it once cancelled or failed.
    pub curator_job_id: Option<String>,
    /// The projects it belongs to, by name.
    pub projects: Vec<LinkedProjectPayload>,
    /// The people it mentions and the owners of its actions, by name; not the user.
    pub people: Vec<PersonPayload>,
    /// Items first said in it, oldest first, each with its quotes from this source only.
    pub items: Vec<ItemPayload>,
}

/// The curator's latest job on a source, if any.
fn latest_curate_job(library: &Library, source_id: Id) -> Result<Option<Job>, String> {
    Ok(library
        .jobs_for(source_id)
        .map_err(storage_error)?
        .into_iter()
        .filter(|job| job.kind == JobKind::Curate)
        .max_by_key(|job| job.created_at))
}

/// Where the curator stands on a source, given its latest job.
fn curator_state(
    library: &Library,
    source_id: Id,
    latest: Option<&Job>,
) -> Result<&'static str, String> {
    if let Some(job) = latest {
        match job.state {
            JobState::Running => return Ok("running"),
            JobState::Queued => {
                return Ok(match job.error_code.as_deref() {
                    Some(JOB_ERROR_NO_MODEL) => "waitingModel",
                    Some(JOB_ERROR_BUDGET_EXCEEDED) => "paused",
                    _ => "queued",
                });
            }
            JobState::Failed => return Ok("failed"),
            JobState::Cancelled | JobState::Done => {}
        }
    }
    let cancelled = latest.is_some_and(|job| job.state == JobState::Cancelled);
    let Some(current) = library.current_version(source_id).map_err(storage_error)? else {
        return Ok(if cancelled { "cancelled" } else { "none" });
    };
    let runs = library.curations(current.id).map_err(storage_error)?;
    // Cancelled by the user (#200): its run wrote nothing, and is left failed. Unless the
    // version was read all the same, by an earlier run (a read again cancelled) or by
    // this one committing just before the cancel: then it says so, whatever run is last.
    if cancelled {
        let read = runs.iter().any(|run| run.state == CurationState::Done);
        return Ok(if read { "done" } else { "cancelled" });
    }
    if let Some(run) = runs.last() {
        return Ok(match run.state {
            CurationState::Running => "running",
            CurationState::Done => "done",
            CurationState::Failed => "failed",
        });
    }
    // An earlier version read, as a note edited since: what it found still shows.
    for version in library.versions(source_id).map_err(storage_error)? {
        if version.id == current.id {
            continue;
        }
        let read = library
            .curations(version.id)
            .map_err(storage_error)?
            .iter()
            .any(|run| run.state == CurationState::Done);
        if read {
            return Ok("stale");
        }
    }
    Ok("none")
}

/// A source that is not in the trash.
fn live_source(library: &Library, id: Id) -> Result<(), String> {
    let source = library
        .source(id)
        .map_err(|_| "source_not_found".to_owned())?;
    if source.deleted_at.is_some() {
        return Err("source_not_found".to_owned());
    }
    Ok(())
}

/// Everything the meeting page and the note page show of the curator's work on a source.
pub fn source_knowledge(library: &Library, id: Id) -> Result<SourceKnowledgePayload, String> {
    live_source(library, id)?;
    let source_id = id.to_string();

    let mut projects: Vec<LinkedProjectPayload> = Vec::new();
    for assignment in library.assignments(id).map_err(storage_error)? {
        let Some(project) = live_project(library, assignment.project_id)? else {
            continue;
        };
        let by = if assignment.confidence.is_some() {
            "curator"
        } else {
            "user"
        };
        match projects
            .iter_mut()
            .find(|linked| linked.project.id == project.id.to_string())
        {
            // The same project twice (one merged into the other): the user's word wins.
            Some(linked) => {
                if by == "user" {
                    linked.by = by;
                }
            }
            None => projects.push(LinkedProjectPayload {
                project: project_payload(&project),
                by,
            }),
        }
    }
    projects.sort_by(|a, b| {
        a.project
            .name
            .to_lowercase()
            .cmp(&b.project.name.to_lowercase())
            .then(a.project.id.cmp(&b.project.id))
    });

    let mut citations = Citations::new(library);
    let mut items = Vec::new();
    let mut people: Vec<Person> = Vec::new();
    let mut seen: HashSet<Id> = HashSet::new();
    let mut add = |person: Option<Person>, people: &mut Vec<Person>| {
        if let Some(person) = person
            && !person.is_me
            && seen.insert(person.id)
        {
            people.push(person);
        }
    };
    for item in library.items_from_source(id).map_err(storage_error)? {
        let entry = library.item(item.id).map_err(storage_error)?;
        let mut payload = item_payload(library, &mut citations, &entry.item, &entry.evidence)?;
        payload
            .citations
            .retain(|citation| citation.source_id == source_id);
        if let Some(owner) = entry.item.owner_id {
            add(live_person(library, owner)?, &mut people);
        }
        items.push(payload);
    }
    for person in library.source_people(id).map_err(storage_error)? {
        add(live_person(library, person)?, &mut people);
    }
    people.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });

    let latest = latest_curate_job(library, id)?;
    Ok(SourceKnowledgePayload {
        curator: curator_state(library, id, latest.as_ref())?,
        curator_job_id: latest.map(|job| job.id.to_string()),
        projects,
        people: people.iter().map(person_payload).collect(),
        items,
    })
}

/// A project the user can link a source to: neither removed nor merged.
fn linkable_project(library: &Library, id: Id) -> Result<Id, String> {
    let project = library
        .project(id)
        .map_err(|_| "project_not_found".to_owned())?;
    if project.removed_at.is_some() || project.merged_into_id.is_some() {
        return Err("project_not_found".to_owned());
    }
    Ok(project.id)
}

/// Links a source to a project. Returns the change to undo, or `None` when it already
/// belongs to it.
pub fn assign(
    library: &mut Library,
    source_id: Id,
    project_id: Id,
) -> Result<Option<String>, String> {
    live_source(library, source_id)?;
    let project_id = linkable_project(library, project_id)?;
    for assignment in library.assignments(source_id).map_err(storage_error)? {
        if live_project(library, assignment.project_id)?.is_some_and(|p| p.id == project_id) {
            return Ok(None);
        }
    }
    let outcome = library
        .apply_change(NewChange::assign(Actor::User, source_id, project_id, None))
        .map_err(storage_error)?;
    Ok(applied_id(outcome))
}

/// Takes a source out of a project (and out of the projects merged into it). Returns the
/// change to undo, or `None` when it did not belong to it.
pub fn unassign(
    library: &mut Library,
    source_id: Id,
    project_id: Id,
) -> Result<Option<String>, String> {
    live_source(library, source_id)?;
    let mut first: Option<Id> = None;
    for assignment in library.assignments(source_id).map_err(storage_error)? {
        if live_project(library, assignment.project_id)?.is_none_or(|p| p.id != project_id) {
            continue;
        }
        let mut change = NewChange::unassign(Actor::User, assignment.id);
        // Undoing the first undoes them all.
        if let Some(first) = first {
            change = change.depending_on(first);
        }
        if let Some(applied) = library
            .apply_change(change)
            .map_err(storage_error)?
            .applied()
        {
            first.get_or_insert(applied.id);
        }
    }
    Ok(first.map(|id| id.to_string()))
}

/// What the curator made of a source.
#[tauri::command]
pub fn get_source_knowledge(
    core: State<'_, Core>,
    id: String,
) -> Result<SourceKnowledgePayload, String> {
    source_knowledge(&lock(&core.library), parse_id(&id)?)
}

/// Links a source to a project; returns the change to undo.
#[tauri::command]
pub fn assign_source_project(
    core: State<'_, Core>,
    source_id: String,
    project_id: String,
) -> Result<Option<String>, String> {
    assign(
        &mut lock(&core.library),
        parse_id(&source_id)?,
        parse_id(&project_id)?,
    )
}

/// Takes a source out of a project; returns the change to undo.
#[tauri::command]
pub fn unassign_source_project(
    core: State<'_, Core>,
    source_id: String,
    project_id: String,
) -> Result<Option<String>, String> {
    unassign(
        &mut lock(&core.library),
        parse_id(&source_id)?,
        parse_id(&project_id)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use trama_core::storage::{
        EvidenceRole, Fields, NewEvidence, NewSegment, Role, TargetKind, Version,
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

    fn open() -> (tempfile::TempDir, Library) {
        let dir = tempfile::TempDir::new().unwrap();
        let library = Library::open(dir.path()).unwrap();
        (dir, library)
    }

    /// A meeting transcribed into the given lines, a minute apart.
    fn meeting(library: &mut Library, lines: &[&str]) -> (Id, Version) {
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
        let version = library
            .complete_transcription(source.id, "test", &segments)
            .unwrap();
        (source.id, version)
    }

    fn said(library: &Library, version: &Version, line: usize, role: EvidenceRole) -> NewEvidence {
        let segment = &library.segments(version.id).unwrap()[line];
        NewEvidence {
            role,
            version_id: version.id,
            segment_id: Some(segment.id),
            recording_note_id: None,
            char_start: None,
            char_end: None,
            quote: segment.text.clone(),
        }
    }

    #[test]
    fn a_meeting_shows_its_projects_people_and_items_with_the_minute() {
        let (_dir, mut library) = open();
        let atlas = create(
            &mut library,
            Actor::User,
            TargetKind::Project,
            json!({"name": "Atlas"}),
        );
        let (kickoff, version) = meeting(&mut library, &["Hello", "Giulia sends the keys"]);
        let (other, other_version) = meeting(&mut library, &["Keys sent"]);
        library
            .apply_change(NewChange::assign(Actor::Curator, kickoff, atlas, Some(0.9)))
            .unwrap();
        let giulia = create(
            &mut library,
            Actor::Curator,
            TargetKind::Person,
            json!({"name": "Giulia"}),
        );
        let action = library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "action", "text": "Send the keys",
                                  "project_id": atlas.to_string(),
                                  "owner_id": giulia.to_string()})),
                )
                .with_evidence(vec![
                    said(&library, &version, 1, EvidenceRole::Opened),
                    said(&library, &other_version, 0, EvidenceRole::Closed),
                ]),
            )
            .unwrap()
            .applied()
            .unwrap()
            .target_id;

        let page = source_knowledge(&library, kickoff).unwrap();
        assert_eq!(page.curator, "none");
        assert_eq!(page.projects.len(), 1);
        assert_eq!(page.projects[0].project.name, "Atlas");
        assert_eq!(page.projects[0].by, "curator");
        assert_eq!(page.people.len(), 1);
        assert_eq!(page.people[0].name, "Giulia");
        assert_eq!(page.items.len(), 1);
        let item = &page.items[0];
        assert_eq!(item.id, action.to_string());
        // Only the quote from this meeting, at its minute.
        assert_eq!(item.citations.len(), 1);
        assert_eq!(item.citations[0].at_ms, Some(120_000));

        // The other meeting closed it: the item was not first said there.
        let elsewhere = source_knowledge(&library, other).unwrap();
        assert!(elsewhere.items.is_empty());
        assert!(elsewhere.projects.is_empty());
    }

    #[test]
    fn the_user_links_and_unlinks_a_project_and_can_undo_it() {
        let (_dir, mut library) = open();
        let atlas = create(
            &mut library,
            Actor::User,
            TargetKind::Project,
            json!({"name": "Atlas"}),
        );
        let (kickoff, _) = meeting(&mut library, &["Hello"]);

        let change = assign(&mut library, kickoff, atlas).unwrap().unwrap();
        assert_eq!(assign(&mut library, kickoff, atlas).unwrap(), None);
        let page = source_knowledge(&library, kickoff).unwrap();
        assert_eq!(page.projects[0].by, "user");
        assert_eq!(library.project_sources(atlas).unwrap(), vec![kickoff]);

        crate::knowledge::undo(&mut library, parse_id(&change).unwrap()).unwrap();
        assert!(
            source_knowledge(&library, kickoff)
                .unwrap()
                .projects
                .is_empty()
        );
        crate::history::redo(&mut library, parse_id(&change).unwrap()).unwrap();

        let removal = unassign(&mut library, kickoff, atlas).unwrap().unwrap();
        assert!(
            source_knowledge(&library, kickoff)
                .unwrap()
                .projects
                .is_empty()
        );
        assert_eq!(unassign(&mut library, kickoff, atlas).unwrap(), None);
        crate::knowledge::undo(&mut library, parse_id(&removal).unwrap()).unwrap();
        assert_eq!(
            source_knowledge(&library, kickoff).unwrap().projects.len(),
            1
        );
    }

    #[test]
    fn a_project_merged_away_cannot_be_linked() {
        let (_dir, mut library) = open();
        let atlas = create(
            &mut library,
            Actor::User,
            TargetKind::Project,
            json!({"name": "Atlas"}),
        );
        let sso = create(
            &mut library,
            Actor::User,
            TargetKind::Project,
            json!({"name": "SSO"}),
        );
        crate::knowledge::merge_project(&mut library, sso, atlas).unwrap();
        let (kickoff, _) = meeting(&mut library, &["Hello"]);
        assert_eq!(
            assign(&mut library, kickoff, sso),
            Err("project_not_found".to_owned())
        );
    }

    /// #200: a read the user cancelled says so, with the job to try again, even though
    /// the run it started is failed; a retry makes it queued again.
    #[test]
    fn a_cancelled_read_says_so_with_its_job() {
        let (_dir, mut library) = open();
        let (kickoff, _) = meeting(&mut library, &["Hello"]);
        assert_eq!(
            source_knowledge(&library, kickoff).unwrap().curator_job_id,
            None
        );
        let job = library.enqueue_job(JobKind::Curate, kickoff).unwrap();
        library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        let version = library.current_version(kickoff).unwrap().unwrap().id;
        let run = library
            .start_curation(version, Some(job.id), "model", "curator-v4")
            .unwrap();
        library.cancel_job(job.id).unwrap();
        library
            .finish_curation(run.id, CurationState::Failed)
            .unwrap();

        let page = source_knowledge(&library, kickoff).unwrap();
        assert_eq!(page.curator, "cancelled");
        assert_eq!(page.curator_job_id, Some(job.id.to_string()));
        library.retry_job(job.id).unwrap();
        assert_eq!(
            source_knowledge(&library, kickoff).unwrap().curator,
            "queued"
        );
    }

    #[test]
    fn a_read_cancelled_after_it_committed_says_it_is_done() {
        let (_dir, mut library) = open();
        let (kickoff, _) = meeting(&mut library, &["Hello"]);
        let job = library.enqueue_job(JobKind::Curate, kickoff).unwrap();
        library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        let version = library.current_version(kickoff).unwrap().unwrap().id;
        let run = library
            .start_curation(version, Some(job.id), "model", "curator-v4")
            .unwrap();
        // The run stored what it found, then the cancel came before the job finished.
        library
            .finish_curation(run.id, CurationState::Done)
            .unwrap();
        library.cancel_job(job.id).unwrap();

        let page = source_knowledge(&library, kickoff).unwrap();
        assert_eq!(page.curator, "done");
    }

    #[test]
    fn a_read_again_cancelled_keeps_saying_the_version_is_read() {
        let (_dir, mut library) = open();
        let (kickoff, _) = meeting(&mut library, &["Hello"]);
        let version = library.current_version(kickoff).unwrap().unwrap().id;
        let first = library.enqueue_job(JobKind::Curate, kickoff).unwrap();
        library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        let run = library
            .start_curation(version, Some(first.id), "model", "curator-v4")
            .unwrap();
        library
            .finish_curation(run.id, CurationState::Done)
            .unwrap();
        library.finish_job(first.id).unwrap();
        // Read again (the pass after the backlog), cancelled: its run is left failed.
        let again = library.enqueue_job(JobKind::Curate, kickoff).unwrap();
        library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        let run = library
            .start_curation(version, Some(again.id), "model", "curator-v4")
            .unwrap();
        library.cancel_job(again.id).unwrap();
        library
            .finish_curation(run.id, CurationState::Failed)
            .unwrap();

        assert_eq!(source_knowledge(&library, kickoff).unwrap().curator, "done");
    }

    #[test]
    fn the_curator_waits_for_a_model() {
        let (_dir, mut library) = open();
        let (kickoff, _) = meeting(&mut library, &["Hello"]);
        let job = library.enqueue_job(JobKind::Curate, kickoff).unwrap();
        assert_eq!(
            source_knowledge(&library, kickoff).unwrap().curator,
            "queued"
        );
        let claimed = library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        assert_eq!(claimed.id, job.id);
        assert_eq!(
            source_knowledge(&library, kickoff).unwrap().curator,
            "running"
        );
        library
            .pause_job(
                job.id,
                trama_core::storage::JOB_WAITS_FOR_USER,
                JOB_ERROR_NO_MODEL,
                "no model",
            )
            .unwrap();
        assert_eq!(
            source_knowledge(&library, kickoff).unwrap().curator,
            "waitingModel"
        );
    }

    #[test]
    fn a_note_cites_its_stretch_and_turns_stale_once_edited() {
        let (_dir, mut library) = open();
        let body = "Roles\n\nNo local passwords: only the company SSO.";
        let note = library.create_note("Roles", body).unwrap();
        assert_eq!(source_knowledge(&library, note.id).unwrap().curator, "none");

        // The curator seals the version it reads, and quotes a stretch of it.
        let version = library.seal_current_version(note.id).unwrap().unwrap();
        let run = library
            .start_curation(version.id, None, "test", "v1")
            .unwrap();
        let quote = "No local passwords: only the company SSO.";
        let start = u32::try_from(body.find(quote).unwrap()).unwrap();
        let end = start + u32::try_from(quote.len()).unwrap();
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "decision", "text": "Sign in through the SSO"})),
                )
                .with_evidence(vec![NewEvidence {
                    role: EvidenceRole::Opened,
                    version_id: version.id,
                    segment_id: None,
                    recording_note_id: None,
                    char_start: Some(start),
                    char_end: Some(end),
                    quote: quote.to_owned(),
                }]),
            )
            .unwrap();
        library
            .finish_curation(run.id, CurationState::Done)
            .unwrap();

        let page = source_knowledge(&library, note.id).unwrap();
        assert_eq!(page.curator, "done");
        let citation = &page.items[0].citations[0];
        assert_eq!(citation.at_ms, None);
        assert_eq!(citation.char_start, Some(start));
        assert_eq!(citation.char_end, Some(end));

        // An edit after the reading starts a new version: what it found still shows.
        library
            .save_note(note.id, &format!("{body}\n\nMore."))
            .unwrap();
        let page = source_knowledge(&library, note.id).unwrap();
        assert_eq!(page.curator, "stale");
        assert_eq!(page.items.len(), 1);
    }

    #[test]
    fn a_source_in_the_trash_is_not_found() {
        let (_dir, mut library) = open();
        let (kickoff, _) = meeting(&mut library, &["Hello"]);
        library.trash(kickoff).unwrap();
        assert_eq!(
            source_knowledge(&library, kickoff),
            Err("source_not_found".to_owned())
        );
    }
}
