//! What leaves a source with several projects and its items to place: an answer with
//! another project besides the proposed one, a plain yes on a second project, the user
//! adding one from the source's page.

use super::*;

/// A note in the projects `already`, read by the curator, with two items found after
/// those were given (so without a project), and the curator's doubt whether it belongs
/// to `proposed_project` (its "yes" also moves the first item).
fn assignment_doubt(
    library: &mut Library,
    proposed_project: Id,
    already: &[Id],
) -> (Doubt, Source, Id, Id) {
    let (source, version) = note(library, &format!("{SLIDES}. {LOGO}."));
    for &project in already {
        library.assign_source_project_for_test(source.id, project);
    }
    let slides = item(library, &version, "action", SLIDES);
    let logo = item(library, &version, "action", LOGO);
    read(library, &version);
    let assign = proposed(
        Operation::Assign,
        TargetKind::Assignment,
        None,
        json!({"source_id": source.id.to_string(), "project_id": proposed_project.to_string()}),
    );
    let mut moves = proposed(
        Operation::Update,
        TargetKind::Item,
        Some(slides),
        json!({"project_id": proposed_project.to_string()}),
    );
    moves.depends_on = Some(0);
    let doubt = common::knowledge::ask(
        library,
        DoubtKind::Assignment,
        vec![
            DoubtOption {
                key: "yes".into(),
                changes: vec![assign, moves],
            },
            DoubtOption {
                key: "no".into(),
                changes: vec![],
            },
        ],
        vec![quote(&version, SLIDES)],
    );
    (doubt, source, slides, logo)
}

/// The bug of #335: the user answers the assignment doubt with the proposed project and
/// a new one; the items stayed without a project, on no page and in no brief.
#[test]
fn answering_with_the_proposed_project_and_a_new_one_places_the_items() {
    let setup = Setup::new(MockServer::start_with(placer(vec![
        (SLIDES, Says::Project("Orion", 0.95)),
        (LOGO, Says::Project("Vega", 0.92)),
    ])));
    let (orion, slides, logo, source) = {
        let mut library = setup.lib();
        let orion = project(&mut library, "Orion", "The client portal");
        let (doubt, source, slides, logo) = assignment_doubt(&mut library, orion, &[]);
        setup.clock.advance(MINUTE);
        library
            .answer_doubt(
                doubt.id,
                DoubtAnswer::other(vec![orion], Some("Vega".into())),
            )
            .unwrap();
        assert_eq!(library.source_project_ids(source.id).unwrap().len(), 2);
        assert_eq!(project_of(&library, slides), None);
        assert_eq!(project_of(&library, logo), None);
        (orion, slides, logo, source.id)
    };
    setup.settle();

    let library = setup.lib();
    let vega = library
        .projects()
        .unwrap()
        .into_iter()
        .find(|p| p.name == "Vega")
        .unwrap()
        .id;
    assert_eq!(project_of(&library, slides), Some(orion));
    assert_eq!(project_of(&library, logo), Some(vega));
    assert_eq!(setup.requests().len(), 1, "one request, nothing else");

    // A change by the curator, with its confidence, recorded with the source, resting on
    // the assignment that brought the project.
    let change = placement(&library, slides);
    assert_eq!(change.confidence, Some(0.95));
    assert_eq!(change.source_id, Some(source));
    assert_eq!(change.curation_id, None);
    assert_eq!(change.doubt_id, None);
    let assignment = library.change(change.depends_on_id.unwrap()).unwrap();
    assert_eq!(assignment.operation, Operation::Assign);

    // The project's page and its brief show the items.
    let page = trama_core::knowledge::views::pages::project_page(&library, orion).unwrap();
    assert!(page.items.iter().any(|i| i.text == SLIDES));
    assert!(!page.items.iter().any(|i| i.text == LOGO));
    let brief = trama_core::knowledge::brief::project_brief(&library, vega).unwrap();
    assert!(trama_core::knowledge::brief::render_markdown(&brief).contains(LOGO));
    drop(library);
    // And the model that placed it.
    assert_eq!(setup.change_model(change.id).as_deref(), Some(MODEL));
}

#[test]
fn a_plain_yes_on_a_second_project_places_the_other_items() {
    let setup = Setup::new(MockServer::start_with(placer(vec![(
        LOGO,
        Says::Project("Vega", 0.95),
    )])));
    let (orion, vega, slides, logo) = {
        let mut library = setup.lib();
        let orion = project(&mut library, "Orion", "The client portal");
        let vega = project(&mut library, "Vega", "The new brand");
        let (doubt, _, slides, logo) = assignment_doubt(&mut library, orion, &[vega]);
        assert_eq!(project_of(&library, logo), None);
        setup.clock.advance(MINUTE);
        library
            .answer_doubt(doubt.id, DoubtAnswer::choose("yes"))
            .unwrap();
        (orion, vega, slides, logo)
    };
    setup.settle();
    let library = setup.lib();
    // The yes moved its item; the read placed the other one.
    assert_eq!(project_of(&library, slides), Some(orion));
    assert_eq!(project_of(&library, logo), Some(vega));
    let requests = setup.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(listed(&requests[0]), [LOGO]);
}

#[test]
fn the_user_adding_a_second_project_places_the_items() {
    let setup = Setup::new(MockServer::start_with(placer(vec![
        (SLIDES, Says::Project("Orion", 0.95)),
        (LOGO, Says::Project("Vega", 0.95)),
    ])));
    let (orion, vega, slides, logo, source) = {
        let mut library = setup.lib();
        let orion = project(&mut library, "Orion", "The client portal");
        let vega = project(&mut library, "Vega", "The new brand");
        let (source, version) = note(&mut library, &format!("{SLIDES}. {LOGO}."));
        library.assign_source_project_for_test(source.id, orion);
        let slides = item(&mut library, &version, "action", SLIDES);
        let logo = item(&mut library, &version, "action", LOGO);
        read(&mut library, &version);
        (orion, vega, slides, logo, source.id)
    };
    // With one project there is nothing to read.
    setup.settle();
    assert!(setup.requests().is_empty());
    setup.lib().assign_source_project_for_test(source, vega);
    setup.settle();
    let library = setup.lib();
    assert_eq!(setup.requests().len(), 1);
    assert_eq!(project_of(&library, slides), Some(orion));
    assert_eq!(project_of(&library, logo), Some(vega));
}
