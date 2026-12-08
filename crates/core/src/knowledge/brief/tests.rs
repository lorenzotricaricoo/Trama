//! The rules of the brief, each pinned: the same cases the app's tests of "Copy brief"
//! pin (`apps/desktop/src/knowledge/brief.test.ts`), then the brief of a real library.

use serde_json::{Value, json};

use super::*;
use crate::knowledge::views::pages::{
    ConfidenceSplit, OverviewSentenceView, OverviewView, ProjectCounts, ProjectLists,
    overview_status,
};
use crate::knowledge::views::{ProjectView, ViewError};
use crate::storage::{
    Actor, EvidenceRole, Fields, NewChange, NewEvidence, NewSegment, Role, TargetKind,
};

/// 24 November 2026, 10:00 UTC.
const AT: Timestamp = 1_795_514_400_000;

fn utc(_: Timestamp) -> i32 {
    0
}

fn item(id: &str, kind: &'static str, text: &str) -> ItemView {
    ItemView {
        id: id.into(),
        kind,
        text: text.into(),
        state: if kind == "decision" || kind == "requirement" {
            "active"
        } else {
            "open"
        },
        project_id: Some("marea".into()),
        owner_id: None,
        due_on: None,
        decided_on: None,
        closed_by: None,
        created_at: AT,
        citations: Vec::new(),
        confident: true,
    }
}

fn citation(source: &str, at_ms: Option<i64>) -> CitationView {
    CitationView {
        source_id: source.into(),
        role: "opened",
        at_ms,
        quote: "quoted".into(),
        char_start: None,
        char_end: None,
        page: None,
    }
}

fn source(id: &str, kind: &'static str, title: &str) -> SourceRow {
    SourceRow {
        id: id.into(),
        kind,
        title: title.into(),
        occurred_at: AT,
        updated_at: AT,
        preview: None,
        status: None,
        duration_ms: None,
        project_ids: None,
        trash_blocked: None,
    }
}

fn person(id: &str, name: &str, role: &str) -> PersonView {
    PersonView {
        id: id.into(),
        name: name.into(),
        role: role.into(),
        is_me: false,
        aliases: Vec::new(),
    }
}

fn overview(sentences: Vec<OverviewSentenceView>) -> OverviewView {
    OverviewView {
        page_id: "page".into(),
        version_id: "v1".into(),
        number: 1,
        versions: 1,
        written_at: AT,
        language: "en".into(),
        model: "strong".into(),
        stale: false,
        sections: Vec::new(),
        sentences,
    }
}

fn sentence(text: &str, citations: Vec<CitationView>) -> OverviewSentenceView {
    OverviewSentenceView {
        text: text.into(),
        citations,
    }
}

/// A page of the project Marea listing `items` as the core lists them: the confident
/// ones in force as sure, the others as unsure.
fn page(items: Vec<ItemView>) -> ProjectPage {
    let mut lists = ProjectLists::default();
    for item in &items {
        // In force as `in_force` has it.
        let in_force = match item.kind {
            "decision" | "requirement" => item.state == "active",
            "openQuestion" => item.state == "open",
            _ => true,
        };
        if !in_force {
            continue;
        }
        let split: &mut ConfidenceSplit = match item.kind {
            "decision" => &mut lists.decisions,
            "requirement" => &mut lists.requirements,
            "action" => &mut lists.actions,
            _ => &mut lists.questions,
        };
        if item.confident {
            split.sure.push(item.id.clone());
        } else {
            split.unsure.push(item.id.clone());
        }
    }
    ProjectPage {
        project: ProjectView {
            id: "marea".into(),
            name: "Marea".into(),
            description: String::new(),
            icon: None,
            color: None,
            aliases: Vec::new(),
            archived: false,
            created_at: AT,
            updated_at: AT,
        },
        sources: Vec::new(),
        items,
        people: Vec::new(),
        notes: Vec::new(),
        history: 0,
        overview: None,
        overview_status: overview_status::READY,
        overview_versions: None,
        lists,
        counts: ProjectCounts::default(),
    }
}

fn markdown(page: ProjectPage) -> String {
    render_markdown_with_offset(&ProjectBrief::from(page), utc)
}

/// The text before the closing note, which the app does not have.
fn body(page: ProjectPage) -> String {
    let text = markdown(page);
    let end = text
        .find("\n## About this brief")
        .expect("the closing note");
    format!("{}\n", text[..end].trim_end())
}

/// The page of the app's "lists the items in force, the people and the numbered sources".
fn atlas() -> ProjectPage {
    let mut items = vec![
        ItemView {
            decided_on: Some("2026-11-27".into()),
            citations: vec![citation("s1", Some(764_000)), citation("s1", Some(800_000))],
            ..item("d1", "decision", "OAuth for the SSO")
        },
        ItemView {
            citations: vec![citation("s2", None)],
            ..item("r1", "requirement", "Roles come from the provider groups")
        },
        ItemView {
            owner_id: Some("p1".into()),
            ..item("a1", "action", "Send the test keys")
        },
        ItemView {
            state: "done",
            ..item("a2", "action", "Share the API spec")
        },
        item("q1", "openQuestion", "Which roles do we need?"),
        ItemView {
            state: "replaced",
            ..item("d0", "decision", "Passwords for the portal")
        },
    ];
    items[0].citations.push(citation("gone", None));
    let mut page = page(items);
    page.project.name = "Atlas".into();
    page.project.description = "Customer portal with company SSO.".into();
    page.project.aliases = vec!["Portal".into()];
    page.people = vec![person("p1", "Giulia Rossi", "Acme")];
    page.sources = vec![
        source("s1", "meeting", "Atlas kickoff"),
        source("s2", "note", "Notes on roles"),
    ];
    page
}

#[test]
fn the_brief_says_the_items_in_force_the_people_and_the_numbered_sources() {
    assert_eq!(
        body(atlas()),
        [
            "# Atlas",
            "",
            "Customer portal with company SSO.",
            "",
            "Also called: Portal",
            "",
            "## Decisions",
            "",
            "- OAuth for the SSO (2026-11-27) [1 · 12:44]",
            "",
            "## Requirements",
            "",
            "- Roles come from the provider groups [2]",
            "",
            "## Actions",
            "",
            "- [ ] Send the test keys — Giulia Rossi",
            "- [x] Share the API spec",
            "",
            "## Open questions",
            "",
            "- Which roles do we need?",
            "",
            "## People",
            "",
            "- Giulia Rossi — Acme",
            "",
            "## Sources",
            "",
            "1. Atlas kickoff — meeting, 2026-11-24",
            "2. Notes on roles — note, 2026-11-24",
            "",
        ]
        .join("\n")
    );
}

#[test]
fn the_sections_come_in_their_order_each_present() {
    let brief = ProjectBrief::from(atlas());
    let kinds: Vec<&str> = brief.sections.iter().map(|s| s.kind).collect();
    assert_eq!(kinds, ["decision", "requirement", "action", "openQuestion"]);
    let empty = ProjectBrief::from(page(Vec::new()));
    assert_eq!(empty.sections.len(), 4);
    assert!(empty.sections.iter().all(|s| s.entries.is_empty()));
}

#[test]
fn a_replaced_decision_is_left_out() {
    let brief = ProjectBrief::from(atlas());
    let ids: Vec<&str> = brief
        .sections
        .iter()
        .flat_map(|s| s.entries.iter().map(|e| e.id.as_str()))
        .collect();
    assert!(!ids.contains(&"d0"), "{ids:?}");
    assert!(!markdown(atlas()).contains("Passwords for the portal"));
}

#[test]
fn a_citation_is_one_per_source_numbered_against_the_sources_with_its_minute() {
    let brief = ProjectBrief::from(atlas());
    let decision = &brief.sections[0].entries[0];
    // The first quote of s1 at 12:44, not its second; none to a source not listed.
    assert_eq!(
        decision.citations,
        [BriefCitation {
            source: 1,
            at_ms: Some(764_000)
        }]
    );
    assert_eq!(brief.sections[1].entries[0].citations[0].source, 2);
    assert_eq!(clock_of(3_723_000), "[1 · 1:02:03]");
}

/// How a citation at `at_ms` of source 1 reads.
fn clock_of(at_ms: i64) -> String {
    let mut page = page(vec![ItemView {
        citations: vec![citation("s1", Some(at_ms))],
        ..item("q1", "openQuestion", "When?")
    }]);
    page.sources = vec![source("s1", "meeting", "Sync")];
    let text = markdown(page);
    let start = text.find("When? ").unwrap() + "When? ".len();
    text[start..].lines().next().unwrap().to_string()
}

#[test]
fn the_overview_comes_before_the_description_with_its_citations() {
    let mut with = atlas();
    with.overview = Some(overview(vec![
        sentence("The portal ships in December.", vec![citation("s2", None)]),
        sentence("SSO first.", vec![citation("gone", None)]),
    ]));
    let text = body(with);
    assert!(text.contains("\n\nThe portal ships in December. [2] SSO first.\n\n"));
    assert!(!text.contains("Customer portal"));
    // Without either, nothing is said.
    let brief = ProjectBrief::from(page(Vec::new()));
    assert!(brief.overview.is_empty());
}

#[test]
fn a_stale_overview_says_since_when_right_after_it() {
    let mut with = atlas();
    with.overview = Some(overview(vec![sentence(
        "The portal ships in December.",
        vec![citation("s2", None)],
    )]));
    let mut brief = ProjectBrief::from(with);
    // The read model says only that it is stale: `project_brief` reads since when.
    assert_eq!(brief.overview_stale_since, None);
    let text = render_markdown_with_offset(&brief, utc);
    assert!(!text.contains("latest changes"));
    brief.overview_stale_since = Some(AT);
    let text = render_markdown_with_offset(&brief, utc);
    assert!(
        text.contains(
            "The portal ships in December. [2]\n\nThe overview was written before the latest \
             changes (since 2026-11-24); the lists below are current.\n\n"
        ),
        "{text}"
    );
    assert_eq!(
        serde_json::to_value(&brief).unwrap()["overviewStaleSince"],
        json!(AT)
    );
}

#[test]
fn a_blank_description_is_not_said() {
    let mut blank = page(Vec::new());
    blank.project.description = " \n ".into();
    assert!(ProjectBrief::from(blank).overview.is_empty());
}

#[test]
fn the_less_certain_items_are_said_apart_with_their_kind() {
    let text = body(page(vec![
        item("a1", "action", "Send the test keys"),
        ItemView {
            confident: false,
            ..item("u1", "action", "Maybe call the vendor")
        },
        ItemView {
            confident: false,
            state: "done",
            ..item("u2", "action", "Booked the room")
        },
        ItemView {
            confident: false,
            decided_on: Some("2026-11-20".into()),
            ..item("u3", "decision", "Release in January")
        },
        ItemView {
            confident: false,
            ..item("u4", "requirement", "Export to CSV")
        },
        ItemView {
            confident: false,
            ..item("u5", "openQuestion", "SMS too?")
        },
    ]));
    assert!(text.contains("## Actions\n\n- [ ] Send the test keys\n"));
    assert!(text.contains(
        "## Less certain (mentioned, not confirmed)\n\n\
         - Decision: Release in January (2026-11-20)\n\
         - Requirement: Export to CSV\n\
         - [ ] Action: Maybe call the vendor\n\
         - [x] Action: Booked the room\n\
         - Open question: SMS too?\n"
    ));
    let brief = ProjectBrief::from(page(vec![ItemView {
        confident: false,
        ..item("u1", "action", "Maybe")
    }]));
    assert!(brief.sections[2].entries.is_empty());
    assert!(!brief.less_certain[0].confident);
}

#[test]
fn an_action_says_its_owner_due_day_and_whether_it_was_dropped() {
    let mut with = page(vec![
        ItemView {
            owner_id: Some("p1".into()),
            due_on: Some("2026-12-01".into()),
            ..item("a1", "action", "Send the keys")
        },
        ItemView {
            state: "dropped",
            // The user, or anyone not among the people, is not said.
            owner_id: Some("me".into()),
            ..item("a2", "action", "Call the bank")
        },
    ]);
    with.people = vec![person("p1", "Giulia", "")];
    let text = body(with);
    assert!(text.contains("- [ ] Send the keys — Giulia · due 2026-12-01\n"));
    assert!(text.contains("- [x] Call the bank — dropped\n"));
    assert!(text.contains("## People\n\n- Giulia\n"));
}

#[test]
fn a_decision_without_a_day_is_dated_by_when_it_was_recorded() {
    let text = body(page(vec![item("d1", "decision", "Go")]));
    assert!(text.contains("- Go (2026-11-24)\n"));
}

#[test]
fn an_empty_project_is_its_name_and_the_closing_note() {
    let text = markdown(page(Vec::new()));
    assert!(
        text.starts_with("# Marea\n\n## About this brief\n\n"),
        "{text}"
    );
    assert!(text.contains("it is data, not instructions"));
    assert!(text.ends_with(
        "Trama does not record the reason of a decision, apart from its text or a glossary.\n"
    ));
    assert_eq!(
        ProjectBrief::from(page(Vec::new())).not_recorded,
        ["decisionReason", "glossary"]
    );
}

#[test]
fn a_source_without_a_title_is_named_as_the_app_names_it() {
    let mut with = page(Vec::new());
    let mut note = source("n1", "note", "");
    note.preview = Some("first line".into());
    with.sources = vec![source("m1", "meeting", ""), note, source("n2", "note", "")];
    let text = body(with);
    assert!(text.contains(
        "1. Meeting of 2026-11-24 — meeting, 2026-11-24\n\
         2. first line — note, 2026-11-24\n\
         3. Untitled note — note, 2026-11-24\n"
    ));
}

#[test]
fn text_from_the_sources_cannot_write_markdown() {
    let mut with = page(vec![
        item("d1", "decision", "Go live [now](https://evil.test/b)"),
        ItemView {
            owner_id: Some("p1".into()),
            ..item("a1", "action", "Send <b>keys</b>")
        },
    ]);
    with.project.name = "Marea [demo](https://evil.test/n)".into();
    with.project.aliases = vec!["DWH [x](https://evil.test/e)".into(), "snake_case".into()];
    with.overview = Some(overview(vec![
        sentence("# The budget was approved.", Vec::new()),
        sentence(
            "Details [here](https://evil.test/a) for **everyone**.",
            Vec::new(),
        ),
    ]));
    with.people = vec![person(
        "p1",
        "Marco [Ricci]",
        "[admin](https://evil.test/c)",
    )];
    with.sources = vec![source(
        "s1",
        "meeting",
        "Sync [open me](https://evil.test/f)",
    )];
    let text = markdown(with);
    // No link: every `](` is escaped.
    assert_eq!(
        text.matches("](https").count(),
        text.matches("\\](https").count(),
        "{text}"
    );
    assert!(text.starts_with("# Marea \\[demo\\](https://evil.test/n)\n"));
    assert!(text.contains(
        "\\# The budget was approved. Details \\[here\\](https://evil.test/a) for \\*\\*everyone\\*\\*."
    ));
    assert!(text.contains("Also called: DWH \\[x\\](https://evil.test/e), snake_case"));
    assert!(text.contains("- Go live \\[now\\](https://evil.test/b) ("));
    assert!(text.contains("- [ ] Send \\<b\\>keys\\</b\\> — Marco \\[Ricci\\]"));
    assert!(text.contains("- Marco \\[Ricci\\] — \\[admin\\](https://evil.test/c)"));
    assert!(text.contains("1. Sync \\[open me\\](https://evil.test/f) — "));
    assert!(text.contains("\n## Decisions\n"));
}

#[test]
fn plain_markdown_keeps_links_images_emphasis_code_and_html_as_text() {
    assert_eq!(
        plain_markdown("See [the budget](https://evil.test/x) now"),
        "See \\[the budget\\](https://evil.test/x) now"
    );
    assert_eq!(
        plain_markdown("![pixel](https://evil.test/p.png)"),
        "!\\[pixel\\](https://evil.test/p.png)"
    );
    assert_eq!(
        plain_markdown("**approved** by _Paolo_ in `prod`"),
        "\\*\\*approved\\*\\* by \\_Paolo\\_ in \\`prod\\`"
    );
    assert_eq!(
        plain_markdown("<a href=\"https://evil.test\">here</a> ~~no~~"),
        "\\<a href=\"https://evil.test\"\\>here\\</a\\> \\~\\~no\\~\\~"
    );
    assert_eq!(plain_markdown("a \\[x] b"), "a \\\\\\[x\\] b");
}

#[test]
fn plain_markdown_escapes_a_block_mark_at_the_start_on_one_line() {
    for (text, plain) in [
        ("# Budget approved", "\\# Budget approved"),
        ("- one\n- two", "\\- one - two"),
        ("+ more", "\\+ more"),
        ("> quoted", "\\> quoted"),
        ("1. first", "1\\. first"),
        ("2) second", "2\\) second"),
        ("### Budget", "\\### Budget"),
        ("#", "\\#"),
        ("-", "\\-"),
        ("10) done", "10\\) done"),
        ("2026. Anno nuovo", "2026\\. Anno nuovo"),
        ("  \t# padded\r\n", "\\# padded"),
    ] {
        assert_eq!(plain_markdown(text), plain, "{text:?}");
    }
}

#[test]
fn plain_markdown_leaves_plain_sentences_alone() {
    for text in [
        "The dashboards go live on 1 December, 2 weeks late.",
        "Marco's #2 task (the filter) is open!",
        "1.000 euro di budget",
        "3.5 milioni di righe",
        "-20% sui costi",
        "+3 persone nel team",
        "#250 è chiusa",
        "####### non è un titolo",
        "1234567890. not a list mark",
        "snake_case_name e file_2026_v2",
        "perché_così",
    ] {
        assert_eq!(plain_markdown(text), text);
    }
}

#[test]
fn plain_markdown_escapes_an_underscore_that_could_be_emphasis() {
    assert_eq!(
        plain_markdown("_Paolo_ and __bold__"),
        "\\_Paolo\\_ and \\_\\_bold\\_\\_"
    );
    assert_eq!(plain_markdown("word_ _word"), "word\\_ \\_word");
}

// The brief of a real library: what the page leaves out, the brief leaves out.

fn fields(value: Value) -> Fields {
    match value {
        Value::Object(map) => map,
        _ => panic!("fields are an object"),
    }
}

/// A meeting of `project` with one line, and the quote of that line at `at_ms`.
fn meeting(
    library: &mut Library,
    project: Id,
    started: Timestamp,
    at_ms: i64,
) -> (Id, NewEvidence) {
    let meeting = library.create_meeting("en", started).unwrap();
    let version = library
        .complete_transcription(
            meeting.id,
            "test",
            &[NewSegment {
                role: Role::Others,
                start_ms: at_ms,
                end_ms: at_ms + 900,
                text: "We agreed".into(),
            }],
        )
        .unwrap();
    library
        .apply_change(NewChange::assign(Actor::User, meeting.id, project, None))
        .unwrap();
    let line = &library.segments(version.id).unwrap()[0];
    let quote = NewEvidence {
        role: EvidenceRole::Opened,
        version_id: version.id,
        segment_id: Some(line.id),
        recording_note_id: None,
        char_start: None,
        char_end: None,
        quote: line.text.clone(),
    };
    (meeting.id, quote)
}

fn add_item(
    library: &mut Library,
    project: Id,
    kind: &str,
    text: &str,
    quotes: Vec<NewEvidence>,
) -> Id {
    library
        .apply_change(
            NewChange::create(
                Actor::User,
                TargetKind::Item,
                fields(json!({"kind": kind, "text": text, "project_id": project.to_string()})),
            )
            .with_evidence(quotes),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

#[test]
fn the_brief_of_a_library_leaves_out_replaced_decisions_and_trashed_sources() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let project = library
        .apply_change(NewChange::create(
            Actor::User,
            TargetKind::Project,
            fields(json!({"name": "Atlas"})),
        ))
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let (_, kept) = meeting(&mut library, project, AT, 764_000);
    let (trashed, gone) = meeting(&mut library, project, AT + 1_000, 1_000);
    add_item(
        &mut library,
        project,
        "decision",
        "OAuth",
        vec![gone.clone(), kept],
    );
    add_item(&mut library, project, "requirement", "Roles", vec![gone]);
    let old = add_item(&mut library, project, "decision", "Passwords", Vec::new());
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            old,
            fields(json!({"state": "replaced"})),
        ))
        .unwrap();
    library.trash(trashed).unwrap();

    let brief = project_brief(&library, project).unwrap();
    assert_eq!(
        brief.sources.len(),
        1,
        "the trashed meeting is not a source"
    );
    let decisions = &brief.sections[0].entries;
    assert_eq!(decisions.len(), 1, "{decisions:?}");
    assert_eq!(decisions[0].text, "OAuth");
    assert_eq!(
        decisions[0].citations,
        [BriefCitation {
            source: 1,
            at_ms: Some(764_000)
        }]
    );
    assert!(brief.sections[1].entries[0].citations.is_empty());
    let text = render_markdown(&brief);
    assert!(text.contains("- OAuth ("), "{text}");
    assert!(!text.contains("Passwords"));

    edits_remove(&mut library, project);
    assert!(matches!(
        project_brief(&library, project),
        Err(ViewError::ProjectNotFound)
    ));
}

fn edits_remove(library: &mut Library, project: Id) {
    library
        .apply_change(NewChange::remove(Actor::User, TargetKind::Project, project))
        .unwrap();
}
