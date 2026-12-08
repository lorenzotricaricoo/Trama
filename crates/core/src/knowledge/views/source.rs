//! What the curator made of one source, for the meeting page and the note page (#85):
//! the projects it belongs to, the people it mentions, the items first said in it with
//! their quotes, and where the curator stands on it.

use std::collections::HashSet;

use serde::Serialize;

use super::{
    Citations, Directory, ItemView, PersonView, ProjectView, ViewError, ViewResult,
    confident_items, item_view, push_once,
};
use crate::storage::{
    CurationState, Id, JOB_ERROR_BUDGET_EXCEEDED, JOB_ERROR_NO_MODEL, Job, JobKind, JobState,
    Library, Person, Result, compare_names,
};
/// A project the source belongs to.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct LinkedProject {
    #[serde(flatten)]
    pub project: ProjectView,
    /// Who linked it: `curator` or `user`.
    #[cfg_attr(feature = "specta", specta(type = super::unions::Actor))]
    pub by: &'static str,
}

/// What the curator made of a source.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct SourceKnowledge {
    /// Where the curator stands on the source: `none` (it has not read it yet), `queued`,
    /// `running`, `waitingModel` (no model is chosen for the curator), `paused` (the
    /// monthly budget is used up), `stale` (it read an earlier version and will read the
    /// current one), `done`, `failed` or `cancelled` (the user cancelled its last read,
    /// #200).
    #[cfg_attr(feature = "specta", specta(type = super::unions::CuratorState))]
    pub curator: &'static str,
    /// The curator's latest job on the source, if it has one: the page cancels it while
    /// it is queued or running, and retries it once cancelled or failed.
    pub curator_job_id: Option<String>,
    /// Why the curator's last reading failed, when `curator` is `failed` and its job
    /// failed: the job's error code, which the interface translates (#380). Stored with
    /// the job, so it is known after a restart too.
    pub curator_error_code: Option<String>,
    /// Why the latest summary job of the source failed, when it did and nothing replaced
    /// it since: its error code (#380). Empty while it is queued, running or done.
    pub summary_error_code: Option<String>,
    /// The projects it belongs to, by name.
    pub projects: Vec<LinkedProject>,
    /// The people it mentions and the owners of its actions, by name; not the user.
    pub people: Vec<PersonView>,
    /// Items first said in it, oldest first, each with its quotes from this source only.
    pub items: Vec<ItemView>,
}

/// The latest job of `kind` on a source, if any.
fn latest_job(jobs: &[Job], kind: JobKind) -> Option<&Job> {
    jobs.iter()
        .filter(|job| job.kind == kind)
        .max_by_key(|job| (job.created_at, job.id))
}

/// The error code of `job` when it failed.
fn failure(job: Option<&Job>) -> Option<String> {
    job.filter(|job| job.state == JobState::Failed)
        .and_then(|job| job.error_code.clone())
}

/// Whether a failed `curate` job was the read that places the items of a source with
/// several projects (#335): it started no run of its own, and the last run on the
/// current version was done.
fn failed_placing_items(library: &Library, source_id: Id, job: &Job) -> Result<bool> {
    let Some(current) = library.current_version(source_id)? else {
        return Ok(false);
    };
    let runs = library.curations(current.id)?;
    Ok(runs
        .last()
        .is_some_and(|run| run.state == CurationState::Done)
        && !runs.iter().any(|run| run.job_id == Some(job.id)))
}

/// Where the curator stands on a source, given its latest job.
pub fn curator_state(
    library: &Library,
    source_id: Id,
    latest: Option<&Job>,
) -> Result<&'static str> {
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
            // Unless the job failed placing the items of a source read already (#335):
            // the source was read, and says so below.
            JobState::Failed if !failed_placing_items(library, source_id, job)? => {
                return Ok("failed");
            }
            JobState::Failed | JobState::Cancelled | JobState::Done => {}
        }
    }
    let cancelled = latest.is_some_and(|job| job.state == JobState::Cancelled);
    let Some(current) = library.current_version(source_id)? else {
        return Ok(if cancelled { "cancelled" } else { "none" });
    };
    let versions = library.versions(source_id)?;
    let ids: Vec<Id> = versions.iter().map(|version| version.id).collect();
    let mut runs = library.curations_of_versions(&ids)?;
    let current_runs = runs.remove(&current.id).unwrap_or_default();
    // Cancelled by the user (#200): its run wrote nothing, and is left failed. Unless the
    // version was read all the same, by an earlier run (a read again cancelled) or by
    // this one committing just before the cancel: then it says so, whatever run is last.
    if cancelled {
        let read = current_runs
            .iter()
            .any(|run| run.state == CurationState::Done);
        return Ok(if read { "done" } else { "cancelled" });
    }
    if let Some(run) = current_runs.last() {
        return Ok(match run.state {
            CurationState::Running => "running",
            CurationState::Done => "done",
            CurationState::Failed => "failed",
        });
    }
    // An earlier version read, as a note edited since: what it found still shows.
    let earlier_read = runs
        .values()
        .flatten()
        .any(|run| run.state == CurationState::Done);
    Ok(if earlier_read { "stale" } else { "none" })
}

/// Everything the meeting page and the note page show of the curator's work on a source.
/// A source in the trash, or unknown, is [`ViewError::SourceNotFound`].
pub fn source_knowledge(library: &Library, id: Id) -> ViewResult<SourceKnowledge> {
    library
        .live_source(id)
        .map_err(|_| ViewError::SourceNotFound)?;
    let source_id = id.to_string();

    // What the page shows, read first so the directory can be narrowed to it.
    let assignments = library.assignments(id)?;
    let found = library.items_from_source(id)?;
    let source_people = library.source_people(id)?;
    let ids: Vec<Id> = found.iter().map(|item| item.id).collect();
    let mut evidence = library.items_evidence(&ids)?;
    let mut citations = Citations::new();
    citations.read(library, evidence.values().flatten())?;
    let confident = confident_items(library, &found)?;

    // The records this page resolves: the projects it and its items belong to, and the
    // people its items or the source mention (`Directory::read_for` adds those they were
    // merged into).
    let mut project_ids: HashSet<Id> = HashSet::new();
    for assignment in &assignments {
        project_ids.insert(assignment.project_id);
    }
    for item in &found {
        if let Some(project_id) = item.project_id {
            project_ids.insert(project_id);
        }
    }
    let mut person_ids: HashSet<Id> = HashSet::new();
    for item in &found {
        if let Some(owner) = item.owner_id {
            person_ids.insert(owner);
        }
    }
    person_ids.extend(source_people.iter().copied());
    let directory = Directory::read_for(
        library,
        &project_ids.into_iter().collect::<Vec<_>>(),
        &person_ids.into_iter().collect::<Vec<_>>(),
    )?;

    let mut projects: Vec<LinkedProject> = Vec::new();
    for assignment in &assignments {
        let Some(project) = directory.live_project(assignment.project_id) else {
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
            None => projects.push(LinkedProject {
                project: ProjectView::from(project),
                by,
            }),
        }
    }
    projects.sort_by(|a, b| {
        compare_names(&a.project.name, &b.project.name).then(a.project.id.cmp(&b.project.id))
    });

    let mut items = Vec::new();
    let mut people: Vec<&Person> = Vec::new();
    for item in &found {
        let quotes = evidence.remove(&item.id).unwrap_or_default();
        let mut view = item_view(&directory, &citations, &confident, item, &quotes);
        view.citations
            .retain(|citation| citation.source_id == source_id);
        if let Some(owner) = item.owner_id.and_then(|id| directory.live_person(id))
            && !owner.is_me
        {
            push_once(&mut people, owner, |p| p.id);
        }
        items.push(view);
    }
    for person in &source_people {
        if let Some(person) = directory.live_person(*person)
            && !person.is_me
        {
            push_once(&mut people, person, |p| p.id);
        }
    }
    people.sort_by(|a, b| compare_names(&a.name, &b.name).then(a.id.cmp(&b.id)));

    let jobs = library.jobs_for(id)?;
    let latest = latest_job(&jobs, JobKind::Curate);
    let curator = curator_state(library, id, latest)?;
    Ok(SourceKnowledge {
        curator,
        curator_job_id: latest.map(|job| job.id.to_string()),
        curator_error_code: if curator == "failed" {
            failure(latest)
        } else {
            None
        },
        summary_error_code: failure(latest_job(&jobs, JobKind::Summarize)),
        projects,
        people: people.into_iter().map(PersonView::from).collect(),
        items,
    })
}
