//! A full run of the curator on a source that already has several projects: the items
//! it finds again keep the project they had (none), so they are still read.

use std::sync::atomic::{AtomicBool, Ordering};

use common::llm::{keep_all, links};

use super::*;

fn action(text: &str, evidence: &str, project: Value) -> Value {
    json!({"text": text, "owner": null, "status": "open", "due_on": null, "evidence": evidence,
           "confidence": 0.95, "project": project})
}

/// The note is read, its assignment is a doubt and its items get no project; the user
/// answers with the proposed project and a new one, then edits the note before any
/// sweep. The next run finds both items again, naming their projects; they keep none,
/// and the run must not record the source as read: the placement read places them.
#[test]
fn items_found_again_by_a_later_run_are_still_placed() {
    let second = Arc::new(AtomicBool::new(false));
    let place = placer(vec![
        (SLIDES, Says::Project("Orion", 0.95)),
        (LOGO, Says::Project("Vega", 0.95)),
    ]);
    let server = MockServer::start_with({
        let second = Arc::clone(&second);
        move |request: &Recorded| -> Reply {
            let second = second.load(Ordering::SeqCst);
            match step(request).as_str() {
                "assignment" => {
                    let rows = if second {
                        vec![]
                    } else {
                        vec![json!({"project_id": prompt_id(request, "Orion"),
                                    "confidence": 0.85, "reason": "said"})]
                    };
                    chat(&json!({"assignments": rows, "decision_confidence": 0.9,
                                 "new_project": null}))
                }
                "extraction" => {
                    let (p1, p2) = if second {
                        (
                            json!(prompt_id(request, "Orion")),
                            json!(prompt_id(request, "Vega")),
                        )
                    } else {
                        (Value::Null, Value::Null)
                    };
                    chat(&json!({"people": [], "decisions": [], "requirements": [],
                        "open_questions": [],
                        "actions": [action(SLIDES, "send the slides to the client", p1),
                                    action(LOGO, "draw the new logo", p2)]}))
                }
                "filter" => keep_all(request),
                "linking" => links(&[]),
                "placement" => place(request),
                _ => Reply::json(500, "{}"),
            }
        }
    });
    let setup = Setup::new(server);
    let (orion, note) = {
        let mut library = setup.lib();
        let orion = project(&mut library, "Orion", "The client portal");
        let note = library
            .import_note(
                "Work",
                "We send the slides to the client. Then we draw the new logo.",
                ManualClock::START,
            )
            .unwrap()
            .unwrap()
            .id;
        (orion, note)
    };
    let (runner, events) = setup.start();
    setup.clock.advance(10 * MINUTE);
    trama_core::curator::job::enqueue(&runner, note).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    {
        let mut library = setup.lib();
        let doubt = library
            .open_doubts()
            .unwrap()
            .into_iter()
            .find(|d| d.kind == DoubtKind::Assignment)
            .expect("an assignment doubt");
        setup.clock.advance(MINUTE);
        library
            .answer_doubt(
                doubt.id,
                DoubtAnswer::other(vec![orion], Some("Vega".into())),
            )
            .unwrap();
        assert_eq!(library.source_project_ids(note).unwrap().len(), 2);
        library
            .save_note(
                note,
                "We send the slides to the client. Then we draw the new logo. Done.",
            )
            .unwrap();
    }
    second.store(true, Ordering::SeqCst);
    setup.clock.advance(10 * MINUTE);
    trama_core::curator::job::enqueue(&runner, note).unwrap();
    assert_eq!(events.curation_settles().state, JobState::Done);
    assert_eq!(setup.lib().sources_to_place().unwrap(), [note]);
    runner.request_sweep();
    assert!(runner.wait_idle(PATIENCE));
    runner.stop();

    let library = setup.lib();
    let items = library.items(&ItemFilter::default()).unwrap();
    assert_eq!(items.len(), 2);
    assert!(
        items.iter().all(|i| i.item.project_id.is_some()),
        "no item left without a project"
    );
    assert!(setup.requests().iter().any(|r| step(r) == "placement"));
    assert!(library.sources_to_place().unwrap().is_empty());
}
