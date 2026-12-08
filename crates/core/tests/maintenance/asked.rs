//! What the maintenance pass asks about: merges, duplicate projects, and what it leaves out.

use super::*;

#[test]
fn two_people_created_separately_are_proposed_for_merging_with_the_evidence() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    let (roberto, bob) = two_espositos(&mut setup.lib());

    assert_eq!(setup.pass().state, JobState::Done);

    let requests = server.requests();
    assert_eq!(requests.len(), 1, "one call for the candidates");
    let sent = candidates(&requests[0]);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["check"], "same_person");
    assert!(sent[0].to_string().contains("Orsa"), "{sent:?}");

    let library = setup.lib();
    let doubts = library.open_doubts().unwrap();
    assert_eq!(doubts.len(), 1, "{doubts:#?}");
    let doubt = &doubts[0];
    assert_eq!(doubt.kind, DoubtKind::SamePerson);
    assert_eq!(doubt.curation_id, None);
    assert_eq!(doubt.question.confidence, Some(0.88));
    // Bob, newer, would go into Roberto, known first.
    assert_eq!(doubt.question.proposal, format!("person:{roberto}"));
    let merge = &doubt.question.options[0].changes[0];
    assert_eq!(merge.operation, Operation::Merge);
    assert_eq!(merge.target_id, Some(bob));
    assert_eq!(merge.after["merged_into_id"], json!(roberto.to_string()));
    assert_eq!(doubt.question.options[1].key, "no");
    // The evidence of both people.
    let quotes: Vec<&str> = doubt.evidence.iter().map(|e| e.quote.as_str()).collect();
    assert_eq!(quotes, ["Bob Esposito", "Roberto Esposito"]);
}

/// #386: the pass never touches an item, so what the user corrected of one (its text,
/// owner, due date and project) stays as they made it, through the pass and through the
/// merge it asks about, accepted.
#[test]
fn the_pass_leaves_an_item_as_the_user_corrected_it() {
    use trama_core::knowledge::edits::{ItemPatch, update_item};
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    let (action, bob, faro) = {
        let mut library = setup.lib();
        let (_, bob) = two_espositos(&mut library);
        let orsa = library.projects().unwrap()[0].id;
        let faro = project(&mut library, "Faro", &[]);
        let version = meeting(
            &mut library,
            ManualClock::START + 2 * DAY,
            "Bob Esposito porta il banco.",
            Some(orsa),
        );
        let action = item(
            &mut library,
            ItemKind::Action,
            "Portare il banco",
            orsa,
            &version,
            "Bob Esposito porta il banco",
        );
        let patch = ItemPatch {
            text: Some("Portare il banco allo stand".into()),
            owner_id: Some(Some(bob)),
            due_on: Some(Some("2026-06-03".into())),
            project_id: Some(Some(faro)),
            ..ItemPatch::default()
        };
        update_item(&mut library, action, &patch).unwrap();
        (action, bob, faro)
    };
    let as_corrected = |library: &Library| {
        let item = library.item(action).unwrap().item;
        assert_eq!(
            (
                item.text.as_str(),
                item.owner_id,
                item.due_on.as_deref(),
                item.project_id,
                item.state
            ),
            (
                "Portare il banco allo stand",
                Some(bob),
                Some("2026-06-03"),
                Some(faro),
                ItemState::Open
            )
        );
    };

    assert_eq!(setup.pass().state, JobState::Done);
    let mut library = setup.lib();
    as_corrected(&library);
    let doubts = library.open_doubts().unwrap();
    assert_eq!(doubts.len(), 1, "{doubts:#?}");
    assert!(
        doubts[0].question.options[0]
            .changes
            .iter()
            .all(|change| change.target_kind != TargetKind::Item),
        "{doubts:#?}"
    );
    // Bob is Roberto: the action is read as Roberto's, its fields stay.
    let merge = doubts[0].question.options[0].key.clone();
    library
        .answer_doubt(doubts[0].id, DoubtAnswer::choose(&merge))
        .unwrap();
    as_corrected(&library);
}

#[test]
fn a_merge_refused_or_undone_is_never_proposed_again() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    let (roberto, bob) = two_espositos(&mut setup.lib());
    setup.pass();
    let doubt = setup.lib().open_doubts().unwrap()[0].id;

    // "No": they are two people. The next pass asks nothing, and calls nothing.
    setup
        .lib()
        .answer_doubt(doubt, DoubtAnswer::choose("no"))
        .unwrap();
    setup.clock.advance(2 * DAY);
    setup.pass();
    assert!(setup.lib().open_doubts().unwrap().is_empty());
    assert_eq!(server.requests().len(), 1);

    // Another library: the user merged them by hand, then undid it. Neither direction is
    // proposed, and the model is not asked.
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    let (roberto2, bob2) = two_espositos(&mut setup.lib());
    assert_ne!((roberto, bob), (roberto2, bob2));
    let merge = setup
        .lib()
        .apply_change(NewChange::merge(
            Actor::User,
            TargetKind::Person,
            roberto2,
            bob2,
        ))
        .unwrap()
        .applied()
        .unwrap();
    setup.lib().undo_change(merge.id).unwrap();
    assert_eq!(setup.lib().person(roberto2).unwrap().merged_into_id, None);
    setup.pass();
    assert!(setup.lib().open_doubts().unwrap().is_empty());
    assert!(server.requests().is_empty());
}

#[test]
fn a_candidate_the_model_dismissed_is_not_checked_again_until_it_changes() {
    let server = MockServer::start_with(deny);
    let setup = Setup::new(&server, true);
    let (_, bob) = two_espositos(&mut setup.lib());
    setup.pass();
    assert!(setup.lib().open_doubts().unwrap().is_empty());
    assert_eq!(server.requests().len(), 1);

    setup.clock.advance(2 * DAY);
    setup.pass();
    assert_eq!(server.requests().len(), 1, "nothing changed: no new call");

    // Bob gets a role: the model reads something new and is asked again.
    setup
        .lib()
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Person,
            bob,
            fields(json!({"role": "Allestimenti"})),
        ))
        .unwrap();
    setup.pass();
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn candidates_the_model_dismissed_leave_room_for_the_others() {
    const SURNAMES: [&str; 10] = [
        "Rossi", "Bianchi", "Ferrari", "Romano", "Colombo", "Ricci", "Marino", "Greco", "Bruno",
        "Gallo",
    ];
    const FIRST: [&str; 20] = [
        "Anna", "Bea", "Carlo", "Dario", "Elio", "Fabio", "Gino", "Ivo", "Lia", "Mara", "Nina",
        "Olga", "Piero", "Rita", "Sara", "Teo", "Ugo", "Vera", "Zeno", "Ada",
    ];
    let server = MockServer::start_with(deny);
    let setup = Setup::new(&server, true);
    {
        // Ten pairs who share a surname and a project, each person from their own meeting:
        // more than a pass looks at.
        let mut library = setup.lib();
        let orsa = project(&mut library, "Orsa", &[]);
        for (index, surname) in SURNAMES.iter().enumerate() {
            for first in &FIRST[index * 2..index * 2 + 2] {
                let name = format!("{first} {surname}");
                let at = library.now();
                let said = format!("{name} porta le misure.");
                let version = meeting(&mut library, at, &said, Some(orsa));
                person(&mut library, &name, "", &version, &name);
            }
        }
    }
    let sent = |request: &Recorded| -> Vec<String> {
        candidates(request)
            .iter()
            .map(|c| c["a"]["name"].as_str().unwrap().to_owned())
            .collect()
    };

    setup.pass();
    let first = sent(&server.requests()[0]);
    assert_eq!(first.len(), maintain::MAX_PEOPLE_CANDIDATES);

    // The next pass checks the two pairs the first had no room for, and only those.
    setup.clock.advance(2 * DAY);
    setup.pass();
    let requests = server.requests();
    assert_eq!(requests.len(), 2, "the pairs left out are checked");
    let second = sent(&requests[1]);
    assert_eq!(
        second.len(),
        SURNAMES.len() - maintain::MAX_PEOPLE_CANDIDATES
    );
    assert!(
        second.iter().all(|name| !first.contains(name)),
        "{second:?}"
    );

    // Every pair dismissed with what the model read: nothing more to ask.
    setup.clock.advance(2 * DAY);
    setup.pass();
    assert_eq!(server.requests().len(), 2);
    assert!(setup.lib().open_doubts().unwrap().is_empty());
}

#[test]
fn without_a_model_only_what_needs_none_is_asked() {
    let server = MockServer::start();
    let setup = Setup::new(&server, false);
    let (sara, other_sara) = {
        let mut library = setup.lib();
        two_espositos(&mut library);
        let faro = project(&mut library, "Faro", &[]);
        let first = meeting(
            &mut library,
            ManualClock::START,
            "Sara Conti apre.",
            Some(faro),
        );
        let sara = person(&mut library, "Sara Conti", "Acme", &first, "Sara Conti");
        let second = meeting(
            &mut library,
            ManualClock::START + DAY,
            "Sara Conti chiude.",
            None,
        );
        let other = person(&mut library, "Sara Conti", "Acme", &second, "Sara Conti");
        (sara, other)
    };

    assert_eq!(setup.pass().state, JobState::Done);
    assert!(server.requests().is_empty());
    let doubts = setup.lib().open_doubts().unwrap();
    // The same name is asked about; the Espositos wait for a model.
    assert_eq!(doubts.len(), 1, "{doubts:#?}");
    assert_eq!(doubts[0].kind, DoubtKind::SamePerson);
    let merge = &doubts[0].question.options[0].changes[0];
    assert_eq!(merge.target_id, Some(other_sara));
    assert_eq!(merge.after["merged_into_id"], json!(sara.to_string()));
}

/// Two projects that may be the same are asked about; two decisions that may conflict
/// are not, and the model is not asked about them (ADR 0010).
#[test]
fn duplicate_projects_become_doubts_and_conflicting_decisions_do_not() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    let (orsa, orsa_app, old, new) = {
        let mut library = setup.lib();
        let orsa = project(&mut library, "Orsa", &[]);
        let orsa_app = project(&mut library, "Orsa app", &[]);
        // An alias that is another project's name: the same project, no model needed.
        let marea = project(&mut library, "Marea", &[]);
        let dwh = project(&mut library, "Data warehouse", &["Marea"]);
        let first = meeting(
            &mut library,
            ManualClock::START,
            "Il lancio di Orsa è fissato al 12 maggio.",
            Some(orsa),
        );
        let old = item(
            &mut library,
            ItemKind::Decision,
            "Il lancio di Orsa è il 12 maggio",
            orsa,
            &first,
            "fissato al 12 maggio",
        );
        let second = meeting(
            &mut library,
            ManualClock::START + DAY,
            "Il lancio di Orsa slitta al 19 maggio.",
            Some(orsa),
        );
        let new = item(
            &mut library,
            ItemKind::Decision,
            "Il lancio di Orsa slitta al 19 maggio",
            orsa,
            &second,
            "slitta al 19 maggio",
        );
        meeting(
            &mut library,
            ManualClock::START,
            "App di Orsa.",
            Some(orsa_app),
        );
        let _ = (marea, dwh);
        (orsa, orsa_app, old, new)
    };

    assert_eq!(setup.pass().state, JobState::Done);
    let library = setup.lib();
    let doubts = library.open_doubts().unwrap();
    let kinds: Vec<DoubtKind> = doubts.iter().map(|d| d.kind).collect();
    assert_eq!(
        kinds,
        [DoubtKind::SameProject, DoubtKind::SameProject],
        "{doubts:#?}"
    );
    let merged: Vec<(Option<Id>, Value)> = doubts
        .iter()
        .map(|d| {
            let change = &d.question.options[0].changes[0];
            (change.target_id, change.after["merged_into_id"].clone())
        })
        .collect();
    // Orsa, with more sources, stays.
    assert!(
        merged.contains(&(Some(orsa_app), json!(orsa.to_string()))),
        "{merged:?}"
    );
    // The decisions were not sent to the model, and nothing changed them.
    let checks: Vec<Value> = server
        .requests()
        .iter()
        .flat_map(candidates)
        .map(|c| c["check"].clone())
        .collect();
    assert_eq!(checks, [json!("same_project")], "{checks:?}");
    for decision in [old, new] {
        assert_eq!(
            library.item(decision).unwrap().item.state,
            ItemState::Active
        );
    }
}

/// An action nobody mentions any more, while its project goes on, is not asked about:
/// its state is the curator's to keep, from what sources say (ADR 0010).
#[test]
fn an_action_never_mentioned_again_is_not_asked_about() {
    let server = MockServer::start_with(deny);
    let setup = Setup::new(&server, true);
    let action = {
        let mut library = setup.lib();
        let orsa = project(&mut library, "Orsa", &[]);
        let first = meeting(
            &mut library,
            ManualClock::START,
            "Preparo io il piano di comunicazione.",
            Some(orsa),
        );
        item(
            &mut library,
            ItemKind::Action,
            "Preparare il piano di comunicazione",
            orsa,
            &first,
            "Preparo io il piano di comunicazione",
        )
    };
    // Two months of silence about it, while the project goes on.
    setup.clock.advance(60 * DAY);
    {
        let mut library = setup.lib();
        let orsa = library.projects().unwrap()[0].id;
        let now = setup.clock.now();
        meeting(&mut library, now, "Parliamo del budget.", Some(orsa));
    }
    assert_eq!(setup.pass().state, JobState::Done);
    let library = setup.lib();
    assert!(library.open_doubts().unwrap().is_empty());
    assert!(server.requests().is_empty());
    assert_eq!(library.item(action).unwrap().item.state, ItemState::Open);
}
