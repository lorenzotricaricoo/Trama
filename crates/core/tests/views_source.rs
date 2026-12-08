//! What the curator made of one source, as the core's read model gives it (#230; moved
//! from the desktop shell).

mod common;

use common::knowledge::{create, fields, meeting, said};
use common::open;
use serde_json::json;

use trama_core::knowledge::edits;
use trama_core::knowledge::views::source::source_knowledge;
use trama_core::storage::{
    Actor, CurationState, EvidenceRole, JOB_ERROR_NO_MODEL, JobKind, NewChange, NewEvidence,
    TargetKind,
};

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

/// The rules of linking are the core's (`crates/core/tests/edits.rs`); here, how the
/// page shows a project the user linked.
#[test]
fn a_project_the_user_links_shows_as_theirs() {
    let (_dir, mut library) = open();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let (kickoff, _) = meeting(&mut library, &["Hello"]);

    let change = edits::assign(&mut library, kickoff, atlas)
        .unwrap()
        .unwrap();
    let page = source_knowledge(&library, kickoff).unwrap();
    assert_eq!(page.projects[0].by, "user");
    library.undo_change(change.id).unwrap();
    assert!(
        source_knowledge(&library, kickoff)
            .unwrap()
            .projects
            .is_empty()
    );
    library.redo_change(change.id).unwrap();

    let removal = edits::unassign(&mut library, kickoff, atlas)
        .unwrap()
        .unwrap();
    assert!(
        source_knowledge(&library, kickoff)
            .unwrap()
            .projects
            .is_empty()
    );
    library.undo_change(removal.id).unwrap();
    assert_eq!(
        source_knowledge(&library, kickoff).unwrap().projects.len(),
        1
    );
}

/// #380: why the last reading and the last summary failed is in the read model, from the
/// jobs, so a page says it after a restart too; a retry clears it.
#[test]
fn a_failed_read_and_summary_say_why_from_their_jobs() {
    let dir = tempfile::TempDir::new().unwrap();
    let kickoff = {
        let mut library = trama_core::storage::Library::open(dir.path()).unwrap();
        let (kickoff, _) = meeting(&mut library, &["Hello"]);
        let page = source_knowledge(&library, kickoff).unwrap();
        assert_eq!(
            (page.curator_error_code, page.summary_error_code),
            (None, None)
        );
        for (kind, code) in [
            (JobKind::Summarize, "invalid_json"),
            (JobKind::Curate, "auth_failed"),
        ] {
            let job = library.enqueue_job(kind, kickoff).unwrap();
            library.claim_job(&[kind]).unwrap().unwrap();
            library
                .fail_job(job.id, code, "the model said something", false)
                .unwrap();
        }
        kickoff
    };

    // After a restart.
    let mut library = trama_core::storage::Library::open(dir.path()).unwrap();
    let page = source_knowledge(&library, kickoff).unwrap();
    assert_eq!(page.curator, "failed");
    assert_eq!(page.curator_error_code.as_deref(), Some("auth_failed"));
    assert_eq!(page.summary_error_code.as_deref(), Some("invalid_json"));
    let json = serde_json::to_value(&page).unwrap();
    assert_eq!(json["curatorErrorCode"], "auth_failed");
    assert_eq!(json["summaryErrorCode"], "invalid_json");
    assert!(!json.to_string().contains("the model said"));

    let curate = page.curator_job_id.unwrap().parse().unwrap();
    library.retry_job(curate).unwrap();
    let page = source_knowledge(&library, kickoff).unwrap();
    assert_eq!(page.curator, "queued");
    assert_eq!(page.curator_error_code, None);
    assert_eq!(page.summary_error_code.as_deref(), Some("invalid_json"));
    // A new summary asked for replaces the failed one.
    library.enqueue_job(JobKind::Summarize, kickoff).unwrap();
    let page = source_knowledge(&library, kickoff).unwrap();
    assert_eq!(page.summary_error_code, None);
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
        source_knowledge(&library, kickoff).map_err(|err| err.to_string()),
        Err("source_not_found".to_owned())
    );
}
