//! The read itself: the threshold, the replies it refuses, failures, no loop, undo.

use super::*;

const BELOW: &str = "Book the room";
const NONE: &str = "Ask about the budget";
const FOREIGN: &str = "Call the printer";
const OTHER: &str = "Plan the party";

/// A library holding a source in two projects with items without one, as before the
/// fix: nothing records a read, and the first sweep places them. Below the threshold
/// (0.9 for an uncalibrated model), with no project, or with an id that is not one of
/// the source's projects, the item stays without a project. Then the source is not
/// read again until its projects change, and only the items still to place are.
#[test]
fn an_existing_library_is_read_once_and_only_confident_placements_are_made() {
    let setup = Setup::new(MockServer::start_with(placer(vec![
        (SLIDES, Says::Project("Orion", 0.95)),
        (LOGO, Says::Project("Vega", 0.9)),
        (BELOW, Says::Project("Orion", 0.85)),
        (NONE, Says::Null(0.8)),
        (FOREIGN, Says::Id("p9", 0.99)),
        (OTHER, Says::Id("Lyra", 0.99)),
    ])));
    let (two, lyra) = {
        let mut library = setup.lib();
        let lyra = project(&mut library, "Lyra", "The party");
        let two = two_projects(&mut library, &[SLIDES, LOGO, BELOW, NONE, FOREIGN, OTHER]);
        assert_eq!(library.sources_to_place().unwrap(), [two.source]);
        (two, lyra)
    };
    setup.settle();
    let [slides, logo, below, none, foreign, other] = two.items[..] else {
        unreachable!()
    };
    {
        let library = setup.lib();
        assert_eq!(project_of(&library, slides), Some(two.orion));
        assert_eq!(project_of(&library, logo), Some(two.vega));
        for item in [below, none, foreign, other] {
            assert_eq!(project_of(&library, item), None);
        }
        assert!(
            library.open_doubts().unwrap().is_empty(),
            "nothing is asked"
        );
        assert!(library.sources_to_place().unwrap().is_empty());
        assert!(library.items_to_place(two.source).unwrap().is_none());
    }
    let requests = setup.requests();
    assert_eq!(requests.len(), 1);
    // The request lists the source's projects only.
    assert!(!common::llm::system(&requests[0]).contains("Lyra"));

    // No loop: sweeps leave it alone while its projects stay the same.
    setup.settle();
    setup.settle();
    assert_eq!(setup.requests().len(), 1);

    // A third project: read again, only what is still to place.
    setup.lib().assign_source_project_for_test(two.source, lyra);
    setup.settle();
    let requests = setup.requests();
    assert_eq!(requests.len(), 2);
    let mut again = listed(&requests[1]);
    again.sort();
    let mut want = vec![BELOW, NONE, FOREIGN, OTHER];
    want.sort();
    assert_eq!(again, want);
    // This time Lyra is one of them, but the reply named it by name, not by id.
    assert_eq!(project_of(&setup.lib(), other), None);
    setup.settle();
    assert_eq!(setup.requests().len(), 2);
}

/// Undoing a placement keeps the item out of the project, and the curator never places
/// it again; undoing the assignment takes its placements back with it.
#[test]
fn undone_placements_stay_undone() {
    let setup = Setup::new(MockServer::start_with(placer(vec![
        (SLIDES, Says::Project("Orion", 0.95)),
        (LOGO, Says::Project("Vega", 0.95)),
    ])));
    let two = two_projects(&mut setup.lib(), &[SLIDES, LOGO]);
    let [slides, logo] = two.items[..] else {
        unreachable!()
    };
    setup.settle();
    {
        let mut library = setup.lib();
        assert_eq!(project_of(&library, slides), Some(two.orion));
        let change = placement(&library, slides);
        setup.clock.advance(MINUTE);
        library.undo_change(change.id).unwrap();
        assert_eq!(project_of(&library, slides), None);
        // The user took it out: not one to place any more.
        assert!(library.items_to_place(two.source).unwrap().is_none());

        // Undoing the assignment of Vega undoes the placement resting on it.
        let assignment = placement(&library, logo).depends_on_id.unwrap();
        setup.clock.advance(MINUTE);
        library.undo_change(assignment).unwrap();
        assert_eq!(project_of(&library, logo), None);
        assert_eq!(library.source_project_ids(two.source).unwrap(), [two.orion]);
    }
    // A new project for the source: the item the user took out is not read again; the
    // one that lost its project with the assignment is.
    let lyra = project(&mut setup.lib(), "Lyra", "The party");
    setup.lib().assign_source_project_for_test(two.source, lyra);
    setup.settle();
    let requests = setup.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(listed(&requests[1]), [LOGO]);
    assert_eq!(project_of(&setup.lib(), slides), None);
    assert_eq!(project_of(&setup.lib(), logo), None);
}

/// A reply that is not JSON, still after the client asked again, fails the job for
/// good: nothing is placed, and the source is not queued again by itself.
#[test]
fn a_malformed_reply_places_nothing_and_is_not_asked_again() {
    let setup = Setup::new(MockServer::start_with(|_: &Recorded| {
        chat_reply("m", "the slides go to Orion", "stop", 400, 20)
    }));
    let two = two_projects(&mut setup.lib(), &[SLIDES, LOGO]);
    let (runner, events) = setup.start();
    let job = events.curation_settles();
    assert_eq!(job.state, JobState::Failed);
    assert!(runner.wait_idle(PATIENCE));
    runner.stop();
    let asked = setup.requests().len();
    assert!(asked >= 1);
    {
        let library = setup.lib();
        for &item in &two.items {
            assert_eq!(project_of(&library, item), None);
        }
        assert!(library.sources_to_place().unwrap().is_empty());
        // Still to place: the user's retry reads it.
        assert!(library.items_to_place(two.source).unwrap().is_some());
        // The source itself was read: its page does not say its reading failed.
        let view =
            trama_core::knowledge::views::source::source_knowledge(&library, two.source).unwrap();
        assert_eq!(view.curator, "done");
        assert_eq!(view.curator_job_id, Some(job.id.to_string()));
    }
    setup.settle();
    assert_eq!(setup.requests().len(), asked);
}

/// Without a model for the curator's task, the job waits for one; nothing is placed.
#[test]
fn without_a_model_the_read_waits() {
    let setup = Setup::with(MockServer::start_with(placer(vec![])), false);
    let two = two_projects(&mut setup.lib(), &[SLIDES, LOGO]);
    let (runner, events) = setup.start();
    let job = events.curation_settles();
    runner.stop();
    assert_eq!(job.state, JobState::Queued);
    assert_eq!(job.error_code.as_deref(), Some(JOB_ERROR_NO_MODEL));
    assert!(setup.requests().is_empty());
    let library = setup.lib();
    assert!(library.items_to_place(two.source).unwrap().is_some());
    for &item in &two.items {
        assert_eq!(project_of(&library, item), None);
    }
}

/// A run of the curator that leaves the source with several projects records them as
/// read only when it created every item still to place (its extraction chose no project
/// for them); an item found earlier is still read.
#[test]
fn a_run_records_the_read_only_for_the_items_it_created() {
    let (_dir, _clock, mut library) = library();
    let two = two_projects(&mut library, &[SLIDES, LOGO]);
    let version = library.current_version(two.source).unwrap().unwrap();
    let run = library
        .start_curation(version.id, None, MODEL, "curator-v6")
        .unwrap();
    // The items were found before this run: not recorded.
    library
        .record_placement_after_curation(two.source, run.id, MODEL)
        .unwrap();
    assert!(library.items_to_place(two.source).unwrap().is_some());
    assert_eq!(library.sources_to_place().unwrap(), [two.source]);

    // The user places the old items; the run created another one without a project.
    for &item in &two.items {
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Item,
                item,
                fields(json!({"project_id": two.orion.to_string()})),
            ))
            .unwrap();
    }
    let mut created = NewChange::create(
        Actor::Curator,
        TargetKind::Item,
        fields(json!({"kind": "decision", "text": LOGO})),
    )
    .with_evidence(vec![quote_as(&version, EvidenceRole::Opened, LOGO)]);
    created.curation_id = Some(run.id);
    let logo = library
        .apply_change(created)
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    assert_eq!(project_of(&library, logo), None);
    let to_place = library.items_to_place(two.source).unwrap().unwrap();
    assert_eq!(to_place.items.len(), 1);
    assert_eq!(to_place.items[0].item.id, logo);
    library
        .record_placement_after_curation(two.source, run.id, MODEL)
        .unwrap();
    assert!(library.items_to_place(two.source).unwrap().is_none());
    assert!(library.sources_to_place().unwrap().is_empty());
}

/// Not due: a source in the trash, a source whose current version the curator has not
/// read, and an item the user gave no project on purpose.
#[test]
fn what_is_not_read() {
    let (_dir, clock, mut library) = library();
    let two = two_projects(&mut library, &[SLIDES]);
    library.trash(two.source).unwrap();
    assert!(library.items_to_place(two.source).unwrap().is_none());
    assert!(library.sources_to_place().unwrap().is_empty());

    let orion = project(&mut library, "Orion 2", "");
    let vega = project(&mut library, "Vega 2", "");
    let (unread, version) = note(&mut library, "Book the room.");
    library.assign_source_project_for_test(unread.id, orion);
    library.assign_source_project_for_test(unread.id, vega);
    let room = item(&mut library, &version, "action", "Book the room");
    assert!(library.items_to_place(unread.id).unwrap().is_none());

    read(&mut library, &version);
    assert!(library.items_to_place(unread.id).unwrap().is_some());
    for project in [json!(orion.to_string()), Value::Null] {
        clock.advance(MINUTE);
        library
            .apply_change(NewChange::update(
                Actor::User,
                TargetKind::Item,
                room,
                fields(json!({ "project_id": project })),
            ))
            .unwrap();
    }
    assert!(library.items_to_place(unread.id).unwrap().is_none());
}
