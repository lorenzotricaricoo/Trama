//! The fixture with the edge cases, and every payload of the screens on it.

use super::*;

/// The fixture with what the first one leaves out: names beyond ASCII, merges of more
/// than one step and into removed records, undone changes, every state of the curator
/// on a source, the overview being written or empty, items the user edited or moved,
/// and Home with more than 100 changes to fold.
pub fn edges() -> Fixture {
    let dir = tempfile::TempDir::new().unwrap();
    let mut b = builder(&dir);
    let me = b.library.me().unwrap().id;
    b.name("me", me);

    // Names beyond ASCII, in both cases.
    for (key, name) in [
        ("emile", "Émile"),
        ("elodie", "élodie"),
        ("zeta", "Zeta"),
        ("offnung", "Öffnung"),
    ] {
        b.create(
            key,
            Actor::User,
            TargetKind::Project,
            json!({ "name": name }),
        );
    }
    let v = b.meeting(
        "call",
        T0 + 1_000,
        &["Örn and öberg talk", "Åsa decides", "Émile ships", "Later"],
    );
    let call = b.id("call");
    for (key, name, line) in [("orn", "Örn", 0), ("oberg", "öberg", 0), ("asa", "Åsa", 1)] {
        let quote = b.said(&v, line, EvidenceRole::Mentioned);
        b.create_with(
            key,
            NewChange::create(
                Actor::Curator,
                TargetKind::Person,
                fields(json!({ "name": name })),
            )
            .with_evidence(vec![quote]),
        );
    }
    for project in ["emile", "elodie"] {
        let project = b.id(project);
        b.library
            .apply_change(NewChange::assign(Actor::User, call, project, None))
            .unwrap();
    }
    let zeta = b.id("zeta");
    b.library
        .apply_change(NewChange::assign(Actor::Curator, call, zeta, Some(0.9)))
        .unwrap();

    // The curator's read of the call: two confident items, then more than a Home page of
    // less certain ones.
    let run = b
        .library
        .start_curation(v.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    let quote = b.said(&v, 2, EvidenceRole::Opened);
    let (emile, orn) = (b.id("emile"), b.id("orn"));
    b.create_with(
        "sure_action",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "action", "text": "Émile ships the build",
                          "project_id": emile.to_string(), "owner_id": orn.to_string()})),
        )
        .with_evidence(vec![quote])
        .from_curation(run, 0.95),
    );
    let quote = b.said(&v, 1, EvidenceRole::Opened);
    let elodie = b.id("elodie");
    b.create_with(
        "sure_decision",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "decision", "text": "Åsa's way",
                          "project_id": elodie.to_string()})),
        )
        .with_evidence(vec![quote])
        .from_curation(run, 0.95),
    );
    for i in 0..105 {
        b.library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(
                        json!({"kind": "open_question", "text": format!("Maybe {i}?"),
                                  "project_id": zeta.to_string()}),
                    ),
                )
                .from_curation(run, 0.3),
            )
            .unwrap();
    }
    b.library.finish_curation(run, CurationState::Done).unwrap();

    // Items the user edited, and moved to another project.
    let sure_action = b.id("sure_action");
    b.update(
        Actor::User,
        TargetKind::Item,
        sure_action,
        json!({"text": "Émile ships the build, edited"}),
    );
    let (sure_decision, offnung) = (b.id("sure_decision"), b.id("offnung"));
    b.update(
        Actor::User,
        TargetKind::Item,
        sure_decision,
        json!({"project_id": offnung.to_string()}),
    );

    // Merges of two steps, for projects and people.
    for key in ["chain_a", "chain_b", "chain_c"] {
        b.create(
            key,
            Actor::User,
            TargetKind::Project,
            json!({ "name": key }),
        );
    }
    let chain_a = b.id("chain_a");
    b.create(
        "chain_item",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "requirement", "text": "Kept through the chain",
               "project_id": chain_a.to_string()}),
    );
    let (chain_b, chain_c) = (b.id("chain_b"), b.id("chain_c"));
    edits::merge_project(&mut b.library, chain_a, chain_b).unwrap();
    edits::merge_project(&mut b.library, chain_b, chain_c).unwrap();
    for key in ["pa", "pb", "pc"] {
        b.create(key, Actor::User, TargetKind::Person, json!({ "name": key }));
    }
    let pa = b.id("pa");
    b.create(
        "pa_action",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "action", "text": "Owned through the chain",
               "owner_id": pa.to_string()}),
    );
    let (pb, pc) = (b.id("pb"), b.id("pc"));
    edits::merge_person(&mut b.library, pa, pb).unwrap();
    edits::merge_person(&mut b.library, pb, pc).unwrap();

    // Merged into a record removed since.
    for key in ["into_gone_from", "into_gone"] {
        b.create(
            key,
            Actor::User,
            TargetKind::Project,
            json!({ "name": key }),
        );
    }
    let (into_gone_from, into_gone) = (b.id("into_gone_from"), b.id("into_gone"));
    edits::merge_project(&mut b.library, into_gone_from, into_gone).unwrap();
    b.remove(TargetKind::Project, into_gone);
    for key in ["q_from", "q_gone"] {
        b.create(key, Actor::User, TargetKind::Person, json!({ "name": key }));
    }
    let (q_from, q_gone) = (b.id("q_from"), b.id("q_gone"));
    edits::merge_person(&mut b.library, q_from, q_gone).unwrap();
    b.remove(TargetKind::Person, q_gone);

    // Undone: an edit of an item, and a merge.
    b.create(
        "undone_item",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "decision", "text": "Before", "project_id": emile.to_string()}),
    );
    let undone_item = b.id("undone_item");
    let edit = b
        .library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            undone_item,
            fields(json!({"text": "After"})),
        ))
        .unwrap()
        .applied()
        .unwrap();
    b.library.undo_change(edit.id).unwrap();
    for key in ["m_from", "m_into"] {
        b.create(
            key,
            Actor::User,
            TargetKind::Project,
            json!({ "name": key }),
        );
    }
    let (m_from, m_into) = (b.id("m_from"), b.id("m_into"));
    let merge = edits::merge_project(&mut b.library, m_from, m_into).unwrap();
    b.library.undo_change(merge.id).unwrap();

    // Every state of the curator on a source.
    let read = |b: &mut Builder, name: &'static str| {
        b.meeting(name, T0 + 2_000, &["Hello"]);
        b.id(name)
    };
    let s = read(&mut b, "st_cancelled");
    let job = b.library.enqueue_job(JobKind::Curate, s).unwrap();
    b.library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    let version = b.library.current_version(s).unwrap().unwrap().id;
    let run = b
        .library
        .start_curation(version, Some(job.id), "model", "curator-v4")
        .unwrap();
    b.library.cancel_job(job.id).unwrap();
    b.library
        .finish_curation(run.id, CurationState::Failed)
        .unwrap();
    let s = read(&mut b, "st_failed");
    let version = b.library.current_version(s).unwrap().unwrap().id;
    let run = b
        .library
        .start_curation(version, None, "model", "curator-v4")
        .unwrap();
    b.library
        .finish_curation(run.id, CurationState::Failed)
        .unwrap();
    let s = read(&mut b, "st_stale");
    let version = b.library.current_version(s).unwrap().unwrap().id;
    let run = b
        .library
        .start_curation(version, None, "model", "curator-v4")
        .unwrap();
    b.library
        .finish_curation(run.id, CurationState::Done)
        .unwrap();
    b.library
        .add_transcription(
            s,
            "again",
            &[NewSegment {
                role: Role::Others,
                start_ms: 0,
                end_ms: 900,
                text: "Hello again".into(),
            }],
        )
        .unwrap();
    for (name, code) in [
        ("st_waiting", JOB_ERROR_NO_MODEL),
        ("st_paused", JOB_ERROR_BUDGET_EXCEEDED),
    ] {
        let s = read(&mut b, name);
        let job = b.library.enqueue_job(JobKind::Curate, s).unwrap();
        let claimed = b.library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
        assert_eq!(claimed.id, job.id);
        b.library
            .pause_job(job.id, JOB_WAITS_FOR_USER, code, "waits")
            .unwrap();
    }
    let s = read(&mut b, "st_running");
    let job = b.library.enqueue_job(JobKind::Curate, s).unwrap();
    let claimed = b.library.claim_job(&[JobKind::Curate]).unwrap().unwrap();
    assert_eq!(claimed.id, job.id);
    let s = read(&mut b, "st_trashed");
    b.library.trash(s).unwrap();

    // A page writer: the pages waiting to be written say so, the others are empty.
    let provider = b
        .library
        .add_provider(&NewProvider {
            name: "Local".into(),
            base_url: "http://127.0.0.1:9/v1".into(),
            needs_key: false,
        })
        .unwrap();
    b.library
        .replace_catalog(
            provider.id,
            &[CatalogEntry {
                model_id: "strong".into(),
                limits: Default::default(),
            }],
        )
        .unwrap();
    b.library
        .set_task_model(ModelTask::PageWriting, provider.id, "strong")
        .unwrap();
    if let Some(page) = b.library.page_for(PageSubject::Project, offnung).unwrap() {
        b.library.take_page_stale(page.id).unwrap();
    }

    let now = b.library.now();
    let names = b
        .ids
        .iter()
        .map(|(name, id)| (*id, (*name).to_owned()))
        .collect();
    Fixture {
        _dir: dir,
        library: b.library,
        names,
        ids: b.ids,
        now,
    }
}

#[test]
fn the_edge_cases_are_pinned() {
    let f = edges();
    let payloads = payloads(
        &f,
        &[
            "emile",
            "elodie",
            "zeta",
            "offnung",
            "chain_a",
            "chain_b",
            "chain_c",
            "into_gone_from",
            "into_gone",
            "m_from",
            "m_into",
        ],
        &[
            "me", "orn", "oberg", "asa", "pa", "pb", "pc", "q_from", "q_gone",
        ],
        &[
            "call",
            "st_cancelled",
            "st_failed",
            "st_stale",
            "st_waiting",
            "st_paused",
            "st_running",
            "st_trashed",
        ],
    );
    let golden =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/views_edges.json");
    check_golden(&golden, payloads);
}
