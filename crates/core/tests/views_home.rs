//! The knowledge tiles of Home, as the core's read model gives them (#230; moved from the
//! desktop shell).

mod common;

use common::knowledge::{create, fields, said};
use serde_json::json;

use trama_core::knowledge::views::home::{
    HOME_UNCERTAIN_LISTED, HomeChange, MeetingOutcome, NEWS_WINDOW_MS, home,
};
use trama_core::knowledge::views::search::ItemPlace;
use trama_core::storage::{
    Actor, EvidenceRole, Fields, Id, Library, NewChange, NewEvidence, NewSegment, Role, TargetKind,
};

/// A meeting transcribed into the given lines, a minute apart; its id.
fn meeting(library: &mut Library, lines: &[&str]) -> Id {
    let source = library.create_meeting("en", 1_000).unwrap();
    let segments: Vec<NewSegment> = lines
        .iter()
        .enumerate()
        .map(|(i, text)| NewSegment {
            role: Role::Others,
            start_ms: 60_000 * (i as i64 + 1),
            end_ms: 60_000 * (i as i64 + 1) + 900,
            text: (*text).to_owned(),
        })
        .collect();
    library
        .complete_transcription(source.id, "test", &segments)
        .unwrap();
    source.id
}

fn mention(library: &mut Library, person: Id, source: Id, line: usize) {
    let version = library.current_version(source).unwrap().unwrap();
    let segment = library.segments(version.id).unwrap()[line].clone();
    let mut values = Fields::new();
    values.insert("role".into(), json!("Engineer"));
    library
        .apply_change(
            NewChange::update(Actor::Curator, TargetKind::Person, person, values).with_evidence(
                vec![NewEvidence {
                    role: EvidenceRole::Mentioned,
                    version_id: version.id,
                    segment_id: Some(segment.id),
                    recording_note_id: None,
                    char_start: None,
                    char_end: None,
                    quote: segment.text,
                }],
            ),
        )
        .unwrap();
}

#[test]
fn home_counts_lists_the_curators_changes_and_the_active_projects() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let kickoff = meeting(&mut library, &["Hello"]);
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let archived = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Old"}),
    );
    let mut values = Fields::new();
    values.insert("archived_at".into(), json!(1));
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Project,
            archived,
            values,
        ))
        .unwrap();
    library
        .apply_change(NewChange::assign(Actor::Curator, kickoff, atlas, Some(0.9)))
        .unwrap();
    create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "action", "text": "Send the keys", "project_id": atlas.to_string()}),
    );
    let now = library.now();

    let page = home(&library, 0, now).unwrap();
    assert_eq!(page.meetings_this_week, 1);
    assert_eq!(page.open_actions, 1);
    // The user's own changes are not the curator's.
    assert_eq!(page.changes.len(), 2);
    assert_eq!(page.changes[0].entry.subject, "Send the keys");
    assert_eq!(page.changes[0].entry.actor, "curator");
    assert_eq!(page.projects.len(), 1);
    assert_eq!(page.projects[0].project.name, "Atlas");
    assert_eq!(page.projects[0].news, 2);
    assert!(page.projects[0].last_activity.is_some());

    // A week that starts later has no meetings yet; news older than a week is not news.
    let later = home(&library, now + 1, now + NEWS_WINDOW_MS + 1).unwrap();
    assert_eq!(later.meetings_this_week, 0);
    assert_eq!(later.projects[0].news, 0);
}

/// ADR 0010: Home counts and lists the confident items, and folds the curator's
/// changes about the others under its latest changes.
#[test]
fn home_counts_the_confident_items_and_folds_the_changes_about_the_others() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let kickoff = meeting(&mut library, &["Hello"]);
    let version = library.current_version(kickoff).unwrap().unwrap();
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let mut action = |text: &str, confidence: f64| {
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "action", "text": text,
                                  "project_id": atlas.to_string()})),
                )
                .from_curation(run, confidence),
            )
            .unwrap();
    };
    action("Send the keys", 0.95);
    action("Maybe call the vendor", 0.5);
    action("Perhaps book a room", 0.4);
    let now = library.now();

    let page = home(&library, 0, now).unwrap();
    assert_eq!(page.open_actions, 1);
    let subjects = |list: &[HomeChange]| -> Vec<String> {
        list.iter()
            .map(|change| change.entry.subject.clone())
            .collect()
    };
    assert_eq!(subjects(&page.changes), ["Send the keys"]);
    assert_eq!(
        subjects(&page.uncertain_changes),
        ["Perhaps book a room", "Maybe call the vendor"]
    );
    assert_eq!(page.projects[0].news, 1);
}

/// #213 review: a burst of less certain items after a few confident ones (a long
/// meeting) neither hides the confident changes nor caps the count it folds.
#[test]
fn a_burst_of_less_certain_items_keeps_the_confident_changes_and_their_true_count() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let kickoff = meeting(&mut library, &["Hello"]);
    let version = library.current_version(kickoff).unwrap().unwrap();
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    let mut action = |text: String, confidence: f64| {
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": "action", "text": text})),
                )
                .from_curation(run, confidence),
            )
            .unwrap();
    };
    for n in 0..3 {
        action(format!("Sure {n}"), 0.95);
    }
    for n in 0..120 {
        action(format!("Maybe {n}"), 0.4);
    }
    let now = library.now();

    let page = home(&library, 0, now).unwrap();
    let subjects: Vec<String> = page
        .changes
        .iter()
        .map(|e| e.entry.subject.clone())
        .collect();
    assert_eq!(subjects, ["Sure 2", "Sure 1", "Sure 0"]);
    assert_eq!(page.uncertain_count, 120);
    assert_eq!(page.uncertain_changes.len(), HOME_UNCERTAIN_LISTED);
    assert_eq!(page.uncertain_changes[0].entry.subject, "Maybe 119");
}

#[test]
fn recent_people_are_those_mentioned_last_with_the_minute() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let first = meeting(&mut library, &["Hello Giulia"]);
    let second = meeting(&mut library, &["Hi", "Marco joins", "Giulia agrees"]);
    let giulia = create(
        &mut library,
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Giulia"}),
    );
    let marco = create(
        &mut library,
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Marco"}),
    );
    create(
        &mut library,
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Never quoted"}),
    );
    mention(&mut library, giulia, first, 0);
    mention(&mut library, giulia, second, 2);
    mention(&mut library, marco, second, 1);

    let page = home(&library, 0, library.now()).unwrap();
    let names: Vec<&str> = page
        .people
        .iter()
        .map(|row| row.person.name.as_str())
        .collect();
    assert_eq!(names, vec!["Giulia", "Marco"]);
    assert_eq!(page.people[0].source.id, second.to_string());
    assert_eq!(page.people[0].mention.at_ms, Some(180_000));

    // A source in the trash no longer counts.
    library.trash(second).unwrap();
    let page = home(&library, 0, library.now()).unwrap();
    assert_eq!(page.people.len(), 1);
    assert_eq!(page.people[0].source.id, first.to_string());
}

/// #387: each change opens the page that shows what it is about, the item highlighted
/// there; nothing when no page shows it.
#[test]
fn each_change_opens_the_page_of_what_it_is_about() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let atlas = create(
        &mut library,
        Actor::User,
        TargetKind::Project,
        json!({"name": "Atlas"}),
    );
    let giulia = create(
        &mut library,
        Actor::Curator,
        TargetKind::Person,
        json!({"name": "Giulia"}),
    );
    let decision = create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "decision", "text": "Use the SSO", "project_id": atlas.to_string()}),
    );
    create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "action", "text": "Send the keys", "owner_id": giulia.to_string()}),
    );
    create(
        &mut library,
        Actor::Curator,
        TargetKind::Item,
        json!({"kind": "decision", "text": "Nowhere to go"}),
    );
    let hermes = create(
        &mut library,
        Actor::Curator,
        TargetKind::Project,
        json!({"name": "Hermes"}),
    );

    let page = home(&library, 0, library.now()).unwrap();
    let change = |subject: &str| -> HomeChange {
        page.changes
            .iter()
            .find(|change| change.entry.subject == subject)
            .unwrap_or_else(|| panic!("a change about {subject}"))
            .clone()
    };
    let project = |id: Id| Some(ItemPlace::Project { id: id.to_string() });
    let person = |id: Id| Some(ItemPlace::Person { id: id.to_string() });
    assert_eq!(change("Use the SSO").opens, project(atlas));
    assert_eq!(change("Use the SSO").entry.target_id, decision.to_string());
    assert_eq!(change("Send the keys").opens, person(giulia));
    assert_eq!(change("Nowhere to go").opens, None);
    assert_eq!(change("Hermes").opens, project(hermes));
    assert_eq!(change("Giulia").opens, person(giulia));

    // Removed, the item is on no page: its change opens nothing.
    library
        .apply_change(NewChange::remove(Actor::User, TargetKind::Item, decision))
        .unwrap();
    let page = home(&library, 0, library.now()).unwrap();
    let removed = page
        .changes
        .iter()
        .find(|change| change.entry.subject == "Use the SSO")
        .unwrap();
    assert_eq!(removed.opens, None);
}

/// #387: the latest meetings say what came out of them, the less certain items counted
/// apart (#336); a meeting the curator found nothing in is not listed.
#[test]
fn the_latest_meetings_count_their_decisions_and_actions() {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let kickoff = meeting(&mut library, &["We use the SSO", "Giulia sends the keys"]);
    let version = library.current_version(kickoff).unwrap().unwrap();
    let run = library
        .start_curation(version.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    let quiet = meeting(&mut library, &["Small talk"]);
    let mut found = |kind: &str, text: &str, confidence: f64, line: usize| {
        let evidence = said(&library, &version, line, EvidenceRole::Opened);
        library
            .apply_change(
                NewChange::create(
                    Actor::Curator,
                    TargetKind::Item,
                    fields(json!({"kind": kind, "text": text})),
                )
                .from_curation(run, confidence)
                .with_evidence(vec![evidence]),
            )
            .unwrap();
    };
    found("decision", "Use the SSO", 0.95, 0);
    found("action", "Send the keys", 0.95, 1);
    found("action", "Maybe call the vendor", 0.4, 1);
    found("open_question", "Who pays?", 0.95, 0);

    let page = home(&library, 0, library.now()).unwrap();
    assert_eq!(
        page.meetings,
        [MeetingOutcome {
            source_id: kickoff.to_string(),
            decisions: 1,
            actions: 1,
            less_certain: 1,
        }]
    );
    assert!(
        page.meetings
            .iter()
            .all(|outcome| outcome.source_id != quiet.to_string())
    );
}
