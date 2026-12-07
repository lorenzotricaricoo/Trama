//! ADR 0010: how the confidence of an item shapes a page, and how a change of it plans the
//! page again.

use super::*;

/// A project with a decision the curator recorded at `sure` and one at `unsure`, both
/// with `claude-haiku-5-5` (threshold 0.8).
fn two_decisions(library: &mut Library, sure: f64, unsure: f64) -> (Id, Id, Id) {
    let (version, segments) = meeting(
        library,
        &[
            "Usiamo OAuth, con SAML come riserva",
            "Forse spostiamo il rilascio a gennaio",
        ],
    );
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "curator-test")
        .unwrap()
        .id;
    let project = create(
        library,
        TargetKind::Project,
        json!({"name": "Atlas", "description": "Portale clienti"}),
    );
    let mut decision = |text: &str, segment: usize, confidence: f64| {
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "decision", "text": text,
                                  "project_id": project.to_string()})),
                )
                .with_evidence(vec![quote(&version, segments[segment], text)])
                .from_curation(run, confidence),
            )
            .unwrap()
            .applied()
            .unwrap()
            .target_id
    };
    let confident = decision("OAuth per l'SSO, SAML come riserva", 0, sure);
    let uncertain = decision("Rilascio spostato a gennaio", 1, unsure);
    (project, confident, uncertain)
}

/// ADR 0010: the page writer states as fact only what comes from confident items, and
/// may say the others only as something that was mentioned, with their citation.
#[test]
fn a_page_states_confident_items_as_fact_and_the_others_as_mentioned() {
    let server = MockServer::start_with(|request| chat(&good_reply(request)));
    let setup = Setup::new(&server, true);
    two_decisions(&mut setup.lib(), 0.92, 0.5);
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Done);

    let request = server
        .requests()
        .into_iter()
        .find(|r| request_input(r)["page"]["kind"] == "project")
        .unwrap();
    let system = request.json()["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        system.contains("\"uncertain\": true") && system.contains("mentioned"),
        "the prompt says how to read a less certain fact: {system}"
    );
    let input = request_input(&request);
    let goal = input["sections"][0]["facts"].as_array().unwrap();
    let fact = |text: &str| {
        goal.iter()
            .find(|f| f["text"] == text)
            .unwrap_or_else(|| panic!("{text} is not a fact: {goal:#?}"))
            .clone()
    };
    let sure = fact("OAuth per l'SSO, SAML come riserva");
    let unsure = fact("Rilascio spostato a gennaio");
    // A confident fact reads as before, so the sections it backs keep their fingerprint.
    assert!(sure.get("uncertain").is_none(), "{sure}");
    assert_eq!(unsure["uncertain"], true, "{unsure}");
    // The less certain one keeps its quote, to be cited when it is mentioned.
    assert_eq!(unsure["quotes"].as_array().unwrap().len(), 1);
}

/// A section holds at most `MAX_FACTS`: the confident facts are kept first, so a hundred
/// less certain items from the latest meetings never push out a decision in force.
#[test]
fn a_full_section_keeps_its_confident_facts_before_the_less_certain_ones() {
    let (_dir, _clock, mut library) = library();
    let (project, confident, _) = two_decisions(&mut library, 0.95, 0.4);
    let (version, segments) = meeting(&mut library, &["Domande varie"]);
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "curator-test")
        .unwrap()
        .id;
    for n in 0..pages::input::MAX_FACTS + 5 {
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(
                        json!({"kind": "open_question", "text": format!("Domanda {n}"),
                                  "project_id": project.to_string()}),
                    ),
                )
                .with_evidence(vec![quote(&version, segments[0], "Domande varie")])
                .from_curation(run, 0.5),
            )
            .unwrap();
    }
    let page = library
        .page_for(PageSubject::Project, project)
        .unwrap()
        .unwrap();
    let built = pages::input::build(&library, &page, |_| 0)
        .unwrap()
        .unwrap();
    let state = &built.input.sections[1];
    assert_eq!(state.key, "state");
    assert_eq!(state.facts.len(), pages::input::MAX_FACTS);
    assert!(
        state.facts.iter().any(|f| f.id == confident.to_string()),
        "the confident decision is kept"
    );
    assert_eq!(state.facts.iter().filter(|f| !f.uncertain).count(), 1);
}

/// The work recently done is the latest closed actions, the confident ones first, like
/// every other part of a section (#213 review): five less certain actions closed later
/// do not push out a confident one.
#[test]
fn the_work_recently_done_keeps_its_confident_actions_first() {
    let (_dir, clock, mut library) = library();
    let (project, _, _) = two_decisions(&mut library, 0.95, 0.4);
    let (version, segments) = meeting(&mut library, &["Lavori chiusi"]);
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "curator-test")
        .unwrap()
        .id;
    let closed_action = |library: &mut Library, text: &str, confidence: f64| {
        let id = library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "action", "text": text,
                                  "project_id": project.to_string()})),
                )
                .with_evidence(vec![quote(&version, segments[0], "Lavori chiusi")])
                .from_curation(run, confidence),
            )
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        clock.advance(1000);
        library
            .apply_change(NewChange::close(Actor::Curator, id, ItemState::Done))
            .unwrap();
        id
    };
    let sure = closed_action(&mut library, "Mandare il contratto", 0.95);
    for n in 0..5 {
        closed_action(&mut library, &format!("Lavoro {n}"), 0.4);
    }
    let page = library
        .page_for(PageSubject::Project, project)
        .unwrap()
        .unwrap();
    let built = pages::input::build(&library, &page, |_| 0)
        .unwrap()
        .unwrap();
    let state = &built.input.sections[1];
    assert!(
        state.facts.iter().any(|f| f.id == sure.to_string()),
        "the confident closed action is kept"
    );
    let done = state
        .facts
        .iter()
        .filter(|f| f.state.as_deref() == Some("done"))
        .count();
    assert_eq!(done, 5, "still five closed actions");
}

/// An item that becomes confident, or less certain again, gets its page planned again
/// (#213 review): the page goes stale and the section's fingerprint changes, with the
/// fact's `uncertain` following the item.
#[test]
fn a_page_is_planned_again_when_an_item_becomes_confident_or_not() {
    let (_dir, _clock, mut library) = library();
    let (project, _, _) = two_decisions(&mut library, 0.95, 0.95);
    let (version, segments) = meeting(&mut library, &["Rivedere i testi"]);
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "curator-test")
        .unwrap()
        .id;
    let action = library
        .apply_change(
            NewChange::create(
                Actor::Curator,
                TargetKind::Item,
                fields(json!({"kind": "action", "text": "Rivedere i testi",
                              "project_id": project.to_string()})),
            )
            .with_evidence(vec![quote(&version, segments[0], "Rivedere i testi")])
            .from_curation(run, 0.4),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let page = library
        .page_for(PageSubject::Project, project)
        .unwrap()
        .unwrap();
    // The state section's fingerprint and whether the action reads as uncertain, once the
    // page was marked stale by the step before.
    let read = |library: &mut Library| -> (String, bool) {
        assert!(
            library.take_page_stale(page.id).unwrap().is_some(),
            "the page is stale"
        );
        let built = pages::input::build(library, &page, |_| 0).unwrap().unwrap();
        let state = &built.input.sections[1];
        let fact = state
            .facts
            .iter()
            .find(|f| f.id == action.to_string())
            .unwrap();
        (state.fingerprint(&built.input.page), fact.uncertain)
    };
    let (before, uncertain) = read(&mut library);
    assert!(uncertain);

    let edit = library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            action,
            fields(json!({"text": "Rivedere i testi della home"})),
        ))
        .unwrap()
        .applied()
        .unwrap();
    let (edited, uncertain) = read(&mut library);
    assert!(!uncertain, "the user's edit makes it confident");
    assert_ne!(edited, before);

    library.undo_change(edit.id).unwrap();
    let (undone, uncertain) = read(&mut library);
    assert!(uncertain, "the edit was undone");
    assert_ne!(undone, edited);

    library
        .apply_change(NewChange::close(Actor::User, action, ItemState::Done))
        .unwrap();
    let (closed, uncertain) = read(&mut library);
    assert!(!uncertain, "closing it by hand makes it confident");
    assert_ne!(closed, undone);
}
