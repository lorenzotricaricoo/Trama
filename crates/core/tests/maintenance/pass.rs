//! The pass itself: what goes to the model, when it is due, and what it tells the screens.

use super::*;

#[test]
fn the_candidates_sent_together_fit_the_context_of_the_model() {
    let server = MockServer::start_with(deny);
    // A model with a small window: 4,000 tokens, a quarter of them for the reply.
    let setup = Setup::with_context(&server, true, 4_000);
    {
        let mut library = setup.lib();
        let orsa = project(&mut library, "Orsa", &[]);
        // Four Espositos, each from a meeting of their own, all quoted at length: six
        // pairs the model must check.
        for (day, first) in ["Roberto", "Bob", "Carla", "Dario"].iter().enumerate() {
            let line = format!(
                "{first} Esposito racconta per filo e per segno come sono andate le misure \
                 dello stand, cosa manca ancora al progetto, chi deve portare i pannelli, \
                 quando arrivano i materiali dal fornitore e perché il budget non basta \
                 per tutto quello che il cliente ha chiesto nella riunione di lunedì."
            );
            let at = ManualClock::START + day as i64 * DAY;
            let version = meeting(&mut library, at, &line, Some(orsa));
            person(
                &mut library,
                &format!("{first} Esposito"),
                "",
                &version,
                &line,
            );
        }
    }

    assert_eq!(setup.pass().state, JobState::Done);

    let requests = server.requests();
    let sent: Vec<usize> = requests.iter().map(|r| candidates(r).len()).collect();
    assert_eq!(sent.iter().sum::<usize>(), 6, "{sent:?}");
    assert!(
        sent.len() > 1,
        "six long candidates in one request: {sent:?}"
    );
    for request in &requests {
        let tokens = providers::estimate_tokens(&request.json()["messages"].to_string());
        // The window, less the reply asked for.
        assert!(tokens <= 3_000, "{tokens} tokens sent");
    }
}

#[test]
fn a_doubt_that_no_longer_applies_becomes_obsolete() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    let (roberto, bob) = two_espositos(&mut setup.lib());
    setup.pass();
    assert_eq!(setup.lib().open_doubts().unwrap().len(), 1);
    // The user merges them by hand.
    setup
        .lib()
        .apply_change(NewChange::merge(
            Actor::User,
            TargetKind::Person,
            bob,
            roberto,
        ))
        .unwrap();
    setup.pass();
    assert!(setup.lib().open_doubts().unwrap().is_empty());
}

#[test]
fn a_pass_is_due_once_a_day_after_new_curations_and_only_when_idle() {
    let server = MockServer::start();
    let setup = Setup::new(&server, false);
    // Nothing curated yet: nothing to look at.
    assert!(!maintain::pass_due(&setup.lib()).unwrap());
    let orsa = project(&mut setup.lib(), "Orsa", &[]);
    let source = {
        let mut library = setup.lib();
        let version = meeting(&mut library, ManualClock::START, "Ciao.", Some(orsa));
        version.source_id
    };
    assert!(maintain::pass_due(&setup.lib()).unwrap());
    // Busy: a job due.
    let job = setup.lib().enqueue_job(JobKind::Summarize, source).unwrap();
    assert!(!maintain::pass_due(&setup.lib()).unwrap());
    setup.lib().cancel_job(job.id).unwrap();
    assert!(maintain::pass_due(&setup.lib()).unwrap());
    // Never two at once.
    let first = setup.lib().enqueue_pass(JobKind::Maintain).unwrap();
    let second = setup.lib().enqueue_pass(JobKind::Maintain).unwrap();
    assert_eq!(first.id, second.id);
    assert!(setup.lib().enqueue_job(JobKind::Maintain, source).is_err());
    setup.lib().cancel_job(first.id).unwrap();

    setup.pass();
    // Just ran: not again today, nor without anything new.
    assert!(!maintain::pass_due(&setup.lib()).unwrap());
    setup.clock.advance(DAY + 1);
    assert!(!maintain::pass_due(&setup.lib()).unwrap());
    {
        let mut library = setup.lib();
        let now = setup.clock.now();
        meeting(&mut library, now, "Di nuovo.", Some(orsa));
    }
    setup.clock.advance(1);
    assert!(maintain::pass_due(&setup.lib()).unwrap());

    // Many curations bring it forward.
    setup.pass();
    assert!(!maintain::pass_due(&setup.lib()).unwrap());
    setup.clock.advance(1);
    for i in 0..MAINTAIN_AFTER_CURATIONS {
        let mut library = setup.lib();
        let now = setup.clock.now();
        meeting(&mut library, now, &format!("Riunione {i}."), Some(orsa));
    }
    setup.clock.advance(1);
    assert!(maintain::pass_due(&setup.lib()).unwrap());
}

/// The fake model of [`judge`], whose reply is cut at any limit while it has more than
/// one candidate to judge.
fn judge_one_at_a_time(request: &Recorded) -> Reply {
    if candidates(request).len() > 1 {
        return Reply::json(
            200,
            json!({
                "model": "m",
                "choices": [{"message": {"content": "{\"verdicts\": ["}, "finish_reason": "length"}],
                "usage": {"prompt_tokens": 300, "completion_tokens": 60}
            })
            .to_string(),
        );
    }
    judge(request)
}

#[test]
fn a_maintenance_reply_still_cut_is_asked_again_in_halves() {
    let server = MockServer::start_with(judge_one_at_a_time);
    let setup = Setup::new(&server, true);
    {
        let mut library = setup.lib();
        two_espositos(&mut library);
        let orsa_app = project(&mut library, "Orsa app", &[]);
        meeting(
            &mut library,
            ManualClock::START,
            "App di Orsa.",
            Some(orsa_app),
        );
    }

    assert_eq!(setup.pass().state, JobState::Done);

    // Cut at every raise, then the two halves at the limit it was cut at.
    let requests = server.requests();
    let limits: Vec<u64> = requests
        .iter()
        .map(|r| r.json()["max_tokens"].as_u64().unwrap())
        .collect();
    let first = u64::from(maintain::MAINTENANCE_OUTPUT_TOKENS);
    assert_eq!(limits, [first, first * 2, first * 4, first * 4, first * 4]);
    assert_eq!(candidates(&requests[0]).len(), 2);
    let checks: Vec<String> = requests[3..]
        .iter()
        .map(|r| {
            let sent = candidates(r);
            assert_eq!(sent.len(), 1);
            sent[0]["check"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(checks, ["same_person", "same_project"]);

    // Both become doubts.
    let kinds: Vec<DoubtKind> = setup
        .lib()
        .open_doubts()
        .unwrap()
        .iter()
        .map(|d| d.kind)
        .collect();
    assert_eq!(kinds, [DoubtKind::SamePerson, DoubtKind::SameProject]);
}

/// The maintenance pass tells the screens about the doubts it asks (#197).
#[test]
fn the_pass_tells_the_screens_about_its_doubts() {
    let server = MockServer::start_with(judge);
    let setup = Setup::new(&server, true);
    two_espositos(&mut setup.lib());
    let seen = observe_knowledge(&mut setup.lib());

    assert_eq!(setup.pass().state, JobState::Done);

    let seen = seen.lock().unwrap();
    assert!(
        seen.iter()
            .any(|(_, kinds)| kinds.contains(&KnowledgeKind::Doubts)),
        "{seen:#?}"
    );
}
