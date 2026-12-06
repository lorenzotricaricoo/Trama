//! The pages the writer stores: a project page and a person page, cited and complete.

use super::*;

#[test]
fn a_project_page_is_written_with_only_cited_sentences() {
    let server = MockServer::start_with(|request| chat(&good_reply(request)));
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    let knowledge_events = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&knowledge_events);
    setup
        .lib()
        .observe_knowledge(move |revision, kinds| observed.lock().unwrap().push((revision, kinds)))
        .unwrap();
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    assert_eq!(events.page_written().state, JobState::Done);
    assert_eq!(events.page_written().state, JobState::Done);
    let knowledge_events = knowledge_events.lock().unwrap();
    assert!(
        knowledge_events
            .iter()
            .any(|(_, kinds)| kinds.contains(&KnowledgeKind::Pages)),
        "page writer should publish a pages revision; got {knowledge_events:#?}"
    );
    assert!(
        knowledge_events
            .windows(2)
            .all(|pair| pair[0].0 < pair[1].0)
    );
    drop(knowledge_events);

    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Project, atlas.project)
        .unwrap()
        .unwrap();
    assert_eq!(page.stale_since, None);
    let versions = library.page_versions(page.id).unwrap();
    assert_eq!(versions.len(), 1);
    let version = &versions[0];
    assert_eq!(version.number, 1);
    assert_eq!(version.language, "it");
    assert_eq!(version.model, WRITER);
    assert_eq!(version.prompt_version, PAGE_PROMPT_VERSION);
    assert_eq!(
        version.sections.keys().collect::<Vec<_>>(),
        vec!["goal", "state"]
    );

    let body = parse_body(&version.body);
    assert_eq!(
        body.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
        vec!["goal", "state"]
    );
    for section in &body {
        assert_eq!(section.sentences.len(), 1, "{}", version.body);
        assert!(!section.sentences[0].citations.is_empty());
    }
    assert!(!version.body.contains("budget"), "{}", version.body);
    assert!(!version.body.contains("molto bene"), "{}", version.body);
    // The goal cites the requirement and its quote.
    let goal = &body[0].sentences[0];
    assert!(goal.text.contains("SSO"), "{}", goal.text);
    assert!(matches!(goal.citations[0], PageCitation::Item(_)));
    assert!(matches!(goal.citations[1], PageCitation::Evidence(_)));
    // Every citation of the body is stored once.
    let stored = library.page_citations(version.id).unwrap();
    assert_eq!(stored, pages::citations_of(&body));

    // The system prompt asks for the app's language; the request lists the facts with
    // short labels, never the ids of the library.
    let request = &server.requests()[0];
    let system = request.json()["messages"][0]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(system.contains("Write in Italian."));
    let user = request.json()["messages"][1]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!user.contains(&atlas.project.to_string()));
    assert!(user.contains("\"id\":\"f1\""));
}

#[test]
fn a_person_page_says_their_role_work_and_open_actions() {
    let server = MockServer::start_with(|request| chat(&good_reply(request)));
    let setup = Setup::new(&server, true);
    let atlas = atlas(&mut setup.lib());
    {
        let mut library = setup.lib();
        let (version, segments) = meeting(&mut library, &["Giulia segue l'integrazione SSO"]);
        library
            .apply_change(
                NewChange::update(
                    Actor::Curator,
                    TargetKind::Person,
                    atlas.giulia,
                    fields(json!({"role": "Sviluppatrice backend"})),
                )
                .with_evidence(vec![NewEvidence {
                    role: EvidenceRole::Mentioned,
                    ..quote(&version, segments[0], "Giulia segue l'integrazione SSO")
                }]),
            )
            .unwrap();
    }
    setup.clock.advance(PAGE_WRITE_DELAY_MS);
    let (_runner, events) = setup.start();
    events.page_written();
    events.page_written();
    let library = setup.lib();
    let page = library
        .page_for(PageSubject::Person, atlas.giulia)
        .unwrap()
        .unwrap();
    let version = library.latest_page_version(page.id).unwrap().unwrap();
    let body = parse_body(&version.body);
    assert_eq!(
        body.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
        vec!["role", "work", "actions"],
        "{}",
        version.body
    );
    let person_request = server
        .requests()
        .into_iter()
        .find(|r| request_input(r)["page"]["kind"] == "person")
        .unwrap();
    let input = request_input(&person_request);
    assert_eq!(input["page"]["description"], "Sviluppatrice backend");
    let actions = &input["sections"][2]["facts"][0];
    assert_eq!(actions["type"], "action");
    assert_eq!(actions["project"], "Atlas");
    assert_eq!(actions["due"], "2026-12-04");
}
