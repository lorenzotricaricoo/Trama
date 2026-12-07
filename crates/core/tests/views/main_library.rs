//! The fixture library, and every payload of the screens on it.

use super::*;

/// The fixture library.
pub fn fixture() -> Fixture {
    let dir = tempfile::TempDir::new().unwrap();
    let clock = Ticking(Arc::new(AtomicI64::new(T0)));
    let library = Library::open_with_clock(dir.path(), Box::new(clock)).unwrap();
    let mut b = Builder {
        library,
        ids: HashMap::new(),
    };

    // The user, with a name.
    let me = b.library.me().unwrap().id;
    b.name("me", me);
    edits::update_person(&mut b.library, me, Some("Sara Conti"), None).unwrap();

    // Projects: one live, one merged into it, one archived, one removed, one never used.
    let atlas = b.create(
        "atlas",
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas", "icon": "globe-hemisphere-west", "color": "pc1",
               "aliases": ["Portal"]}),
    );
    let sso = b.create(
        "sso",
        Actor::User,
        TargetKind::Project,
        json!({"name": "SSO login", "aliases": ["Login"]}),
    );
    let old = b.create(
        "old",
        Actor::User,
        TargetKind::Project,
        json!({"name": "Old archive"}),
    );
    b.update(
        Actor::User,
        TargetKind::Project,
        old,
        json!({"archived_at": T0}),
    );
    let gone = b.create(
        "gone",
        Actor::Curator,
        TargetKind::Project,
        json!({"name": "Gone"}),
    );
    b.create(
        "quiet",
        Actor::User,
        TargetKind::Project,
        json!({"name": "Quiet", "color": "pc4"}),
    );

    // Sources: two meetings, a note, a meeting that goes to the trash.
    let kickoff = b.meeting(
        "kickoff",
        T0 + 3_600_000,
        &[
            "Hello everyone",
            "We go with OAuth",
            "Marco sends the keys",
            "Giulia agrees",
        ],
    );
    let note = b
        .library
        .add_recording_note(b.ids["kickoff"], 30_000, "Which budget?")
        .unwrap();
    let review = b.meeting(
        "review",
        T0 + 7_200_000,
        &["G. Rossi objects", "The keys are sent"],
    );
    let trashed = b.meeting(
        "trashed",
        T0 + 10_800_000,
        &["Only here: call the vendor", "Giulia joins"],
    );
    let body = "Roles\n\nNo local passwords: only the company SSO.";
    let roles = b.library.create_note("Roles", body).unwrap().id;
    b.name("roles", roles);
    let roles_version = b.library.seal_current_version(roles).unwrap().unwrap();
    b.library.create_note("", "# Draft\n\nFirst line").unwrap();

    let (kickoff_id, review_id, trashed_id) = (b.ids["kickoff"], b.ids["review"], b.ids["trashed"]);
    for (source, project, confidence) in [
        (kickoff_id, atlas, Some(0.9)),
        (trashed_id, atlas, Some(0.8)),
        (roles, old, Some(0.7)),
        (kickoff_id, gone, Some(0.6)),
    ] {
        b.library
            .apply_change(NewChange::assign(
                Actor::Curator,
                source,
                project,
                confidence,
            ))
            .unwrap();
    }
    edits::assign(&mut b.library, review_id, sso).unwrap();
    b.remove(TargetKind::Project, gone);

    // People: mentioned, merged, removed, never quoted.
    let mention = b.said(&kickoff, 3, EvidenceRole::Mentioned);
    let giulia = b.create_with(
        "giulia",
        NewChange::create(
            Actor::Curator,
            TargetKind::Person,
            fields(json!({"name": "Giulia Rossi", "role": "Acme"})),
        )
        .with_evidence(vec![mention]),
    );
    let mention = b.said(&review, 0, EvidenceRole::Mentioned);
    let g_rossi = b.create_with(
        "g_rossi",
        NewChange::create(
            Actor::Curator,
            TargetKind::Person,
            fields(json!({"name": "G. Rossi"})),
        )
        .with_evidence(vec![mention]),
    );
    let mention = b.said(&kickoff, 2, EvidenceRole::Mentioned);
    let marco = b.create_with(
        "marco",
        NewChange::create(
            Actor::Curator,
            TargetKind::Person,
            fields(json!({"name": "Marco Bassi"})),
        )
        .with_evidence(vec![mention]),
    );
    let mention = b.said(&trashed, 1, EvidenceRole::Mentioned);
    let removed = b.create_with(
        "removed_person",
        NewChange::create(
            Actor::Curator,
            TargetKind::Person,
            fields(json!({"name": "Removed Person"})),
        )
        .with_evidence(vec![mention]),
    );
    b.remove(TargetKind::Person, removed);
    let mention = b.said(&trashed, 1, EvidenceRole::Mentioned);
    b.library
        .apply_change(
            NewChange::update(
                Actor::Curator,
                TargetKind::Person,
                giulia,
                fields(json!({"role": "Acme legal"})),
            )
            .with_evidence(vec![mention]),
        )
        .unwrap();
    b.create(
        "unrelated",
        Actor::User,
        TargetKind::Person,
        json!({"name": "Unrelated"}),
    );

    // Items, from one run of the curator on the kickoff: confident and less certain.
    let run = b
        .library
        .start_curation(kickoff.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    let quote = b.said(&kickoff, 0, EvidenceRole::Opened);
    let d_old = b.create_with(
        "d_old",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(
                json!({"kind": "decision", "text": "Passwords for the portal",
                          "project_id": atlas.to_string()}),
            ),
        )
        .with_evidence(vec![quote])
        .from_curation(run, 0.95),
    );
    let quote = b.said(&kickoff, 1, EvidenceRole::Opened);
    let d_oauth = b.create_with(
        "d_oauth",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "decision", "text": "OAuth for the SSO",
                          "project_id": atlas.to_string(), "decided_on": "2027-01-10"})),
        )
        .with_evidence(vec![quote])
        .from_curation(run, 0.95),
    );
    b.update(
        Actor::Curator,
        TargetKind::Item,
        d_old,
        json!({"state": "replaced", "replaced_by_id": d_oauth.to_string()}),
    );
    let opened = b.said(&kickoff, 2, EvidenceRole::Opened);
    let updated = b.said(&review, 1, EvidenceRole::Updated);
    let a_keys = b.create_with(
        "a_keys",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "action", "text": "Send the keys",
                          "project_id": atlas.to_string(), "owner_id": marco.to_string(),
                          "due_on": "2027-02-01"})),
        )
        .with_evidence(vec![opened, updated])
        .from_curation(run, 0.9),
    );
    let quote = b.said(&trashed, 0, EvidenceRole::Opened);
    let a_vendor = b.create_with(
        "a_vendor",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(json!({"kind": "action", "text": "Maybe call the vendor",
                          "project_id": atlas.to_string(), "owner_id": g_rossi.to_string()})),
        )
        .with_evidence(vec![quote])
        .from_curation(run, 0.4),
    );
    let passage = "No local passwords: only the company SSO.";
    let start = u32::try_from(body.find(passage).unwrap()).unwrap();
    let end = start + u32::try_from(passage.len()).unwrap();
    b.create_with(
        "r_sso",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(
                json!({"kind": "requirement", "text": "Perhaps company SSO only",
                          "project_id": atlas.to_string()}),
            ),
        )
        .with_evidence(vec![NewEvidence {
            role: EvidenceRole::Opened,
            version_id: roles_version.id,
            segment_id: None,
            recording_note_id: None,
            char_start: Some(start),
            char_end: Some(end),
            quote: passage.to_owned(),
        }])
        .from_curation(run, 0.5),
    );
    b.create_with(
        "q_budget",
        NewChange::create(
            Actor::Curator,
            TargetKind::Item,
            fields(
                json!({"kind": "open_question", "text": "Which budget for the launch?",
                          "project_id": atlas.to_string()}),
            ),
        )
        .with_evidence(vec![NewEvidence {
            role: EvidenceRole::Opened,
            version_id: kickoff.id,
            segment_id: None,
            recording_note_id: Some(note.id),
            char_start: None,
            char_end: None,
            quote: "Which budget?".to_owned(),
        }])
        .from_curation(run, 0.85),
    );
    b.library.finish_curation(run, CurationState::Done).unwrap();
    let removed_item = b.create(
        "removed_item",
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "decision", "text": "A removed decision", "project_id": atlas.to_string()}),
    );
    b.remove(TargetKind::Item, removed_item);
    b.create(
        "r_company",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "requirement", "text": "Company accounts only", "project_id": sso.to_string()}),
    );
    let a_room = b.create(
        "a_room",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "action", "text": "Book the room", "project_id": atlas.to_string(),
               "owner_id": me.to_string()}),
    );
    edits::close_action(&mut b.library, a_room, true).unwrap();
    b.create(
        "a_contract",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "action", "text": "Send the contract", "owner_id": giulia.to_string()}),
    );
    b.create(
        "q_orphan",
        Actor::User,
        TargetKind::Item,
        json!({"kind": "open_question", "text": "Who keeps the keys?"}),
    );

    // Notes to the curator, then the merges.
    let change = edits::add_note(
        &mut b.library,
        TargetKind::Project,
        atlas,
        "Ask about budget",
    )
    .unwrap();
    b.name("note_atlas", change.target_id);
    let change =
        edits::add_note(&mut b.library, TargetKind::Item, a_keys, "Keys for staging").unwrap();
    b.name("note_keys", change.target_id);
    let change =
        edits::add_note(&mut b.library, TargetKind::Person, giulia, "Prefers mail").unwrap();
    b.name("note_giulia", change.target_id);
    edits::merge_project(&mut b.library, sso, atlas).unwrap();
    edits::merge_person(&mut b.library, g_rossi, giulia).unwrap();

    // The overview of Atlas: two versions, the second citing the trashed meeting too.
    let page = b
        .library
        .page_for(PageSubject::Project, atlas)
        .unwrap()
        .unwrap();
    b.name("page_atlas", page.id);
    let keys_quote = b.library.item(a_keys).unwrap().evidence[0].id;
    let first = b
        .library
        .add_page_version(
            page.id,
            &NewPageVersion {
                body: format!(
                    "## state\nKeys pending. [evidence:{keys_quote}]\n\
                     ## goal\nAtlas is a portal. [item:{d_oauth}]\n"
                ),
                language: "en".into(),
                model: "strong".into(),
                prompt_version: "pages-v1".into(),
                sections: Default::default(),
                citations: vec![
                    PageCitation::Item(d_oauth),
                    PageCitation::Evidence(keys_quote),
                ],
            },
        )
        .unwrap();
    b.name("page_v1", first.id);
    let second = b
        .library
        .add_page_version(
            page.id,
            &NewPageVersion {
                body: format!(
                    "## goal\nAtlas is a portal. [item:{d_oauth}]\n\
                     ## actions\nSomeone calls the vendor. [item:{a_vendor}]\n"
                ),
                language: "en".into(),
                model: "strong".into(),
                prompt_version: "pages-v1".into(),
                sections: Default::default(),
                citations: vec![PageCitation::Item(d_oauth), PageCitation::Item(a_vendor)],
            },
        )
        .unwrap();
    b.name("page_v2", second.id);

    // The trash, and a queued read of the review.
    b.library.trash(trashed_id).unwrap();
    b.library.enqueue_job(JobKind::Curate, review_id).unwrap();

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
fn every_payload_the_knowledge_screens_show_is_pinned() {
    let f = fixture();
    let library = &f.library;
    let mut out = serde_json::Map::new();
    let mut put = |key: &str, value: Value| {
        out.insert(key.to_owned(), named(value, &f.names));
    };

    put("projects", outcome(lists::project_rows(library)));
    for name in ["atlas", "sso", "old", "gone", "quiet"] {
        put(
            &format!("project_page:{name}"),
            outcome(pages::project_page(library, f.id(name))),
        );
        put(
            &format!("project_history:{name}"),
            outcome(history::project_history(library, f.id(name))),
        );
    }
    put("people", outcome(lists::person_rows(library)));
    for name in [
        "me",
        "giulia",
        "g_rossi",
        "marco",
        "removed_person",
        "unrelated",
    ] {
        put(
            &format!("person_page:{name}"),
            outcome(pages::person_page(library, f.id(name))),
        );
        put(
            &format!("person_history:{name}"),
            outcome(history::person_history(library, f.id(name))),
        );
    }
    for (name, whose, project) in [
        ("mine", Whose::Mine, None),
        ("everyone", Whose::Everyone, None),
        ("giulia", Whose::Person(f.id("giulia")), None),
        ("g_rossi", Whose::Person(f.id("g_rossi")), None),
        ("marco", Whose::Person(f.id("marco")), None),
        (
            "removed_person",
            Whose::Person(f.id("removed_person")),
            None,
        ),
        ("atlas", Whose::Everyone, Some(f.id("atlas"))),
        ("sso", Whose::Everyone, Some(f.id("sso"))),
        ("gone", Whose::Everyone, Some(f.id("gone"))),
    ] {
        for closed in [false, true] {
            let filter = ActionsFilter {
                whose,
                closed,
                project_id: project,
            };
            let state = if closed { "closed" } else { "open" };
            put(
                &format!("actions:{name}:{state}"),
                outcome(actions::actions(library, &filter)),
            );
        }
    }
    put("home", outcome(home::home(library, T0, f.now)));
    put(
        "home:next_week",
        outcome(home::home(
            library,
            f.now + 1,
            f.now + 8 * 24 * 60 * 60 * 1000,
        )),
    );
    for name in ["kickoff", "review", "trashed", "roles"] {
        put(
            &format!("source_knowledge:{name}"),
            outcome(source::source_knowledge(library, f.id(name))),
        );
    }
    for query in [
        "keys", "rossi", "portal", "budget", "oauth", "company", "who",
    ] {
        let results = library.search_knowledge(query, 10).unwrap();
        put(
            &format!("search:{query}"),
            outcome(search::knowledge_hits(library, &results)),
        );
    }
    put("trash", outcome(trash::trash_list(library)));
    for (name, filter) in [
        ("any", ProjectFilter::Any),
        ("atlas", ProjectFilter::In(f.id("atlas"))),
        ("sso", ProjectFilter::In(f.id("sso"))),
        ("old", ProjectFilter::In(f.id("old"))),
    ] {
        put(
            &format!("source_counts:{name}"),
            outcome(trash::source_counts(library, filter)),
        );
    }
    // The trash counted as the Trash filter lists it.
    assert_eq!(
        trash::source_counts(library, ProjectFilter::Any)
            .unwrap()
            .trash as usize,
        library.list_trash().unwrap().len()
    );
    put(
        "page_versions",
        outcome(pages::page_versions(library, f.id("page_atlas"))),
    );
    for name in ["page_v1", "page_v2"] {
        put(
            &format!("page_version:{name}"),
            outcome(pages::page_version(library, f.id(name))),
        );
    }

    let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/views.json");
    check_golden(&golden, Value::Object(out));
}
