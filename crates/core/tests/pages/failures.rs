//! Pages the writer cannot write: replies that are cut or malformed, cancelled and failed
//! writes, and when the job is tried again.

use super::*;

#[test]
fn a_malformed_reply_is_asked_again_once_and_the_job_is_not_retried() {
    let server = MockServer::start_with(|_| chat(&json!("not the object asked for")));
    let setup = Setup::new(&server, true);
    let marco = mentioned_only(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    let job = events.page_written();
    assert_eq!(job.state, JobState::Failed, "{job:#?}");
    assert_eq!(job.attempts, 1);
    assert_eq!(server.requests().len(), 2);
    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Person, marco)
        .unwrap()
        .unwrap();
    assert!(library.page_versions(page.id).unwrap().is_empty());
}

#[test]
fn a_reply_still_cut_fails_for_good_naming_the_step() {
    let server = MockServer::start_with(|_| {
        Reply::json(
            200,
            json!({
                "model": "m",
                "choices": [{"message": {"content": "{\"sections\": ["}, "finish_reason": "length"}],
                "usage": {"prompt_tokens": 300, "completion_tokens": 60}
            })
            .to_string(),
        )
    });
    let setup = Setup::new(&server, true);
    mentioned_only(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    let job = events.page_written();
    assert_eq!(job.state, JobState::Failed, "{job:#?}");
    assert_eq!(job.attempts, 1);
    assert_eq!(job.error_code.as_deref(), Some("truncated"));
    let detail = job.error_detail.unwrap_or_default();
    assert!(
        detail.contains("the page reply is still cut after raising the output limit"),
        "{detail}"
    );
}

/// #200: a page write the user cancels while the model writes it stores no version: the
/// page stays stale, its job cancelled; the next page is written as usual.
#[test]
fn a_cancelled_write_stores_no_version() {
    let gate = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicU32::new(0));
    let (open, count) = (Arc::clone(&gate), Arc::clone(&calls));
    // The first request waits until the test has cancelled its job.
    let server = MockServer::start_with(move |request| {
        if count.fetch_add(1, Ordering::SeqCst) == 0 {
            let deadline = Instant::now() + PATIENCE;
            while !open.load(Ordering::SeqCst) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        chat(&good_reply(request))
    });
    let setup = Setup::new(&server, true);
    atlas(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (runner, events) = setup.start();
    let running = loop {
        let event = events.next_within(PATIENCE).expect("no page job ran");
        if event.job.kind == JobKind::WritePage && event.job.state == JobState::Running {
            break event.job;
        }
    };
    let deadline = Instant::now() + PATIENCE;
    while calls.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "the model was not asked");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        runner.cancel(running.id).unwrap().state,
        JobState::Cancelled
    );
    gate.store(true, Ordering::SeqCst);
    // The worker takes the other page only once the cancelled write has returned.
    let other = events.page_written();
    assert_ne!(other.id, running.id);
    assert_eq!(other.state, JobState::Done);
    runner.stop();

    let library = setup.lib();
    let page = running.target_id.unwrap();
    assert!(library.page_versions(page).unwrap().is_empty());
    assert!(library.page(page).unwrap().stale_since.is_some());
    assert_eq!(library.job(running.id).unwrap().state, JobState::Cancelled);
    let written = other.target_id.unwrap();
    assert_eq!(library.page_versions(written).unwrap().len(), 1);
}

#[test]
fn a_failed_write_leaves_the_page_stale() {
    let server = MockServer::start_with(|_| Reply::json(400, r#"{"error":"bad request"}"#));
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    let job = events.page_written();
    assert_ne!(job.state, JobState::Done);
    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    assert!(page.stale_since.is_some());
    assert!(library.page_versions(page.id).unwrap().is_empty());
}

#[test]
fn a_failed_write_is_tried_again_a_few_times_then_waits_for_a_change() {
    let server = MockServer::start_with(|_| Reply::json(400, r#"{"error":"bad request"}"#));
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Failed);
    // Giulia's page fails too.
    assert_eq!(events.page_written().state, JobState::Failed);
    let page = setup
        .lib()
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();

    // #380: still stale, and tried again after an hour, then two, then four; not on
    // every pass, so a page that keeps failing is not paid for every quarter of an hour.
    for failures in 1..PAGE_WRITE_MAX_FAILURES {
        setup.clock.advance(page_retry_delay(failures) - 1);
        assert!(setup.lib().pages_to_write().unwrap().is_empty());
        setup.clock.advance(1);
        let due = setup.lib().pages_to_write().unwrap();
        assert_eq!(due.len(), 2, "after {failures} failures");
        assert!(due.contains(&page.id));
        runner.request_sweep();
        assert_eq!(events.page_written().state, JobState::Failed);
        assert_eq!(events.page_written().state, JobState::Failed);
    }
    let calls = server.requests().len();
    // The stale mark is kept through the retries: since when it is stale is the same.
    assert_eq!(
        setup.lib().page(page.id).unwrap().stale_since,
        page.stale_since
    );

    // After the last one the sweep leaves it alone: it waits for a change.
    setup.clock.advance(30 * 24 * 60 * MINUTE);
    assert!(setup.lib().pages_to_write().unwrap().is_empty());
    runner.request_sweep();
    assert!(runner.wait_idle(PATIENCE));
    assert_eq!(server.requests().len(), calls);
    let active = |lib: &Library| {
        lib.jobs_for(page.id)
            .unwrap()
            .into_iter()
            .filter(|j| j.state == JobState::Queued)
            .count()
    };
    assert_eq!(active(&setup.lib()), 0);

    // A change to one of its items marks it stale anew and queues it once more.
    {
        let mut library = setup.lib();
        create_with(
            &mut library,
            TargetKind::Item,
            json!({"kind": "requirement", "text": "Ruoli dai gruppi del provider",
                   "project_id": atlas.project.to_string()}),
            Vec::new(),
        );
    }
    let library = setup.lib();
    let stale = library.page(page.id).unwrap().stale_since.unwrap();
    assert!(stale > page.stale_since.unwrap());
    assert_eq!(active(&library), 1);
    drop(library);
    drop(runner);
}

#[test]
fn a_failed_write_is_not_tried_again_without_a_writer_or_past_the_budget() {
    let server = MockServer::start_with(|_| Reply::json(400, r#"{"error":"bad request"}"#));
    let setup = Setup::new(&server, true);
    atlas(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Failed);
    assert_eq!(events.page_written().state, JobState::Failed);
    runner.stop();
    setup.clock.advance(page_retry_delay(1));
    assert_eq!(setup.lib().pages_to_write().unwrap().len(), 2);

    // The monthly budget refuses every call: a retry would only wait in the queue.
    let mut library = setup.lib();
    let mut settings = library.library_settings().unwrap();
    settings.usage.monthly_budget_micros = Some(0);
    settings.usage.enforce_budget = true;
    library.set_library_settings(&settings).unwrap();
    assert!(library.pages_to_write().unwrap().is_empty());
    settings.usage.enforce_budget = false;
    library.set_library_settings(&settings).unwrap();
    assert_eq!(library.pages_to_write().unwrap().len(), 2);

    // Without a page writer nothing is written, retried or not.
    library.clear_task_model(ModelTask::PageWriting).unwrap();
    assert!(library.pages_to_write().unwrap().is_empty());
}
