//! Pages keep only sentences that cite a fact the writer was given: the ones that do not
//! are dropped, asked again or leave a section out.

use super::*;

/// #250: a sentence the body would read back as a heading, or as a citation the model
/// never gave, is dropped before the page is stored, however well it is cited.
#[test]
fn a_sentence_that_reads_back_as_a_heading_or_a_citation_is_dropped() {
    let planted = Arc::new(Mutex::new(String::new()));
    let marker = Arc::clone(&planted);
    let server = MockServer::start_with(move |request| {
        let input = request_input(request);
        let marker = marker.lock().unwrap().clone();
        let sections: Vec<Value> = input["sections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|section| {
                let fact = section["facts"][0]["id"].clone();
                json!({"key": section["key"], "sentences": [
                    {"text": "Il portale clienti si usa con l'SSO aziendale.", "citations": [fact]},
                    {"text": "## state\nIl progetto è fermo da settimane.", "citations": [fact]},
                    {"text": "# Il budget annuale è stato approvato dal cliente.", "citations": [fact]},
                    {"text": format!("Le chiavi sono già state mandate {marker}"), "citations": [fact]},
                    {"text": "Lo dice la fonte [Evidence:0190 qualcosa].", "citations": [fact]}
                ]})
            })
            .collect();
        chat(&json!({"sections": sections}))
    });
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    *planted.lock().unwrap() = format!("[item:{}]", atlas.action);
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Done);
    assert_eq!(events.page_written().state, JobState::Done);

    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    let version = &library.page_versions(page.id).unwrap()[0];
    let body = parse_body(&version.body);
    assert_eq!(
        body.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
        vec!["goal", "state"],
        "{}",
        version.body
    );
    for section in &body {
        assert_eq!(section.sentences.len(), 1, "{}", version.body);
        assert_eq!(section.sentences[0].citations.len(), 1, "{}", version.body);
    }
    assert!(!version.body.contains("budget"), "{}", version.body);
    assert!(!version.body.contains("fermo"), "{}", version.body);
    assert!(
        !version.body.contains("già state mandate"),
        "{}",
        version.body
    );
    assert!(!version.body.contains("[Evidence"), "{}", version.body);
    // The goal never cites the action it did not have.
    assert!(
        !body[0].sentences[0]
            .citations
            .contains(&PageCitation::Item(atlas.action))
    );
}

#[test]
fn a_reply_without_a_valid_citation_is_asked_again() {
    let calls = Arc::new(AtomicU32::new(0));
    let counter = Arc::clone(&calls);
    let server = MockServer::start_with(move |request| {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            let sections: Vec<Value> = keys(request)
                .iter()
                .map(|key| {
                    json!({"key": key, "sentences": [
                        {"text": "Una frase che cita un fatto inventato.", "citations": ["f77"]}
                    ]})
                })
                .collect();
            chat(&json!({"sections": sections}))
        } else {
            chat(&good_reply(request))
        }
    });
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    // Only the project page: leave Giulia's page alone.
    {
        let library = setup.lib();
        let giulia = library
            .page_for(PageSubject::Person, atlas.giulia)
            .unwrap()
            .unwrap();
        let job = library
            .jobs_for(giulia.id)
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        drop(library);
        setup.lib().cancel_job(job.id).unwrap();
    }
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Done);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    let version = library.latest_page_version(page.id).unwrap().unwrap();
    assert!(!version.body.contains("inventato"), "{}", version.body);
}

/// Like [`good_reply`], but the sections in `uncited` get only a sentence without a
/// citation, as a model does when it has nothing to cite there.
fn reply_without(request: &Recorded, uncited: &[&str]) -> Value {
    let mut reply = good_reply(request);
    for section in reply["sections"].as_array_mut().unwrap() {
        if uncited.contains(&section["key"].as_str().unwrap()) {
            section["sentences"] = json!([
                {"text": "Lavora a diversi progetti importanti per l'azienda.", "citations": []}
            ]);
        }
    }
    reply
}

#[test]
fn a_section_without_a_cited_sentence_is_left_out_not_the_whole_page() {
    let server = MockServer::start_with(|request| chat(&reply_without(request, &["work"])));
    let setup = Setup::new(&server, true);
    let marco = mentioned_only(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    let job = events.page_written();
    assert_eq!(job.state, JobState::Done, "{job:#?}");
    // A well-formed reply is not asked again because a section has nothing to cite.
    assert_eq!(server.requests().len(), 1);
    assert_eq!(keys(&server.requests()[0]), vec!["role", "work"]);

    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Person, marco)
        .unwrap()
        .unwrap();
    assert_eq!(page.stale_since, None);
    let version = library.latest_page_version(page.id).unwrap().unwrap();
    assert_eq!(version.prompt_version, PAGE_PROMPT_VERSION);
    let body = parse_body(&version.body);
    assert_eq!(
        body.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
        vec!["role"],
        "{}",
        version.body
    );
    assert!(!version.body.contains("progetti"), "{}", version.body);
    assert_eq!(version.sections.keys().collect::<Vec<_>>(), vec!["role"]);
}

#[test]
fn a_reply_with_no_cited_sentence_writes_nothing_and_is_not_tried_again_at_once() {
    let server = MockServer::start_with(|request| chat(&reply_without(request, &["role", "work"])));
    let setup = Setup::new(&server, true);
    let marco = mentioned_only(&mut setup.lib());
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (runner, events) = setup.start();
    let job = events.page_written();
    assert_eq!(job.state, JobState::Failed, "{job:#?}");
    assert_eq!(job.attempts, 1);
    assert_eq!(job.error_code.as_deref(), Some("degenerate_output"));
    assert_eq!(server.requests().len(), 1);

    let page = setup
        .lib()
        .page_for(PageSubject::Person, marco)
        .unwrap()
        .unwrap();
    assert!(setup.lib().page_versions(page.id).unwrap().is_empty());
    // Still stale, but not queued again on the next passes: only after an hour, a few
    // times (`failures::a_failed_write_is_tried_again_a_few_times_then_waits_for_a_change`).
    assert!(page.stale_since.is_some());
    setup.clock.advance(PAGE_RETRY_BASE_MS - 1);
    assert!(setup.lib().pages_to_write().unwrap().is_empty());
    runner.request_sweep();
    assert!(runner.wait_idle(PATIENCE));
    assert_eq!(server.requests().len(), 1);
}
