//! #377: the actions across projects, the user's or everyone's, open or closed, with what
//! their rows show. Synthetic data only; the payload itself is pinned in
//! `tests/golden/views.json` (`actions:*`).

mod common;

use common::knowledge::{fields, meeting, note, quote_as, said, user_creates};
use serde_json::json;

use trama_core::knowledge::edits;
use trama_core::knowledge::views::ViewError;
use trama_core::knowledge::views::actions::{ActionsFilter, ActionsView, Whose, actions};
use trama_core::storage::{Actor, EvidenceRole, Id, Library, NewChange, NewEvidence, TargetKind};

struct World {
    _dir: tempfile::TempDir,
    library: Library,
    me: Id,
    marco: Id,
    marco_alias: Id,
    atlas: Id,
    orbit: Id,
    mine_dated: Id,
    mine_unsure: Id,
    mine_closed: Id,
    marcos: Id,
    aliases: Id,
    nobodys: Id,
    both_sources: Id,
    note_source: Id,
}

/// An action `actor` records with `values`, quoting `evidence`; at `confidence` from
/// `run` when given.
fn action(
    library: &mut Library,
    values: serde_json::Value,
    evidence: Vec<NewEvidence>,
    run: Option<(Id, f64)>,
) -> Id {
    let mut values = values;
    values["kind"] = json!("action");
    let actor = if run.is_some() {
        Actor::Curator
    } else {
        Actor::User
    };
    let mut change = NewChange::create(actor, TargetKind::Item, fields(values));
    if !evidence.is_empty() {
        change = change.with_evidence(evidence);
    }
    if let Some((run, confidence)) = run {
        change = change.from_curation(run, confidence);
    }
    library
        .apply_change(change)
        .unwrap()
        .applied()
        .unwrap()
        .target_id
}

fn world() -> World {
    let dir = tempfile::TempDir::new().unwrap();
    let mut library = Library::open(dir.path()).unwrap();
    let me = library.me().unwrap().id;
    edits::update_person(&mut library, me, Some("Nora Valli"), None).unwrap();
    let marco = user_creates(
        &mut library,
        TargetKind::Person,
        json!({"name": "Marco Pini"}),
    );
    let marco_alias = user_creates(&mut library, TargetKind::Person, json!({"name": "M. Pini"}));
    let atlas = user_creates(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
    let orbit = user_creates(&mut library, TargetKind::Project, json!({"name": "Orbit"}));
    let (_, call) = meeting(
        &mut library,
        &["Nora sends the plan", "Maybe Nora books", "Marco tests"],
    );
    let (weekly, weekly_version) = note(&mut library, "Nora calls the bank. Nora pays.");
    let run = library
        .start_curation(call.id, None, "claude-haiku-5-5", "test")
        .unwrap()
        .id;
    let line = |n: usize, role| said(&library, &call, n, role);
    let (plan, booking, tests, bank) = (
        line(0, EvidenceRole::Opened),
        line(1, EvidenceRole::Opened),
        line(2, EvidenceRole::Opened),
        line(0, EvidenceRole::Mentioned),
    );

    let mine_dated = action(
        &mut library,
        json!({"text": "Send the plan", "project_id": atlas.to_string(),
               "owner_id": me.to_string(), "due_on": "2027-03-01"}),
        vec![plan],
        None,
    );
    let mine_unsure = action(
        &mut library,
        json!({"text": "Book the room", "project_id": orbit.to_string(),
               "owner_id": me.to_string()}),
        vec![booking],
        Some((run, 0.4)),
    );
    let mine_closed = action(
        &mut library,
        json!({"text": "Write the brief", "project_id": atlas.to_string(),
               "owner_id": me.to_string()}),
        vec![],
        None,
    );
    edits::close_action(&mut library, mine_closed, true).unwrap();
    let mine_dropped = action(
        &mut library,
        json!({"text": "Print the slides", "owner_id": me.to_string()}),
        vec![],
        None,
    );
    library
        .apply_change(NewChange::update(
            Actor::User,
            TargetKind::Item,
            mine_dropped,
            fields(json!({"state": "dropped"})),
        ))
        .unwrap();
    let mine_removed = action(
        &mut library,
        json!({"text": "A removed action", "owner_id": me.to_string()}),
        vec![],
        None,
    );
    library
        .apply_change(NewChange::remove(
            Actor::User,
            TargetKind::Item,
            mine_removed,
        ))
        .unwrap();
    let marcos = action(
        &mut library,
        json!({"text": "Test the build", "project_id": atlas.to_string(),
               "owner_id": marco.to_string()}),
        vec![tests],
        None,
    );
    let aliases = action(
        &mut library,
        json!({"text": "Check the logs", "owner_id": marco_alias.to_string()}),
        vec![],
        None,
    );
    let nobodys = action(
        &mut library,
        json!({"text": "Find a venue", "project_id": orbit.to_string()}),
        vec![],
        None,
    );
    // One backed by the meeting and the note, one by the note only: the note goes to the
    // trash.
    let both_sources = action(
        &mut library,
        json!({"text": "Call the bank", "owner_id": me.to_string(), "due_on": "2027-01-15"}),
        vec![
            bank,
            quote_as(
                &weekly_version,
                EvidenceRole::Opened,
                "Nora calls the bank.",
            ),
        ],
        Some((run, 0.95)),
    );
    action(
        &mut library,
        json!({"text": "Pay the invoice", "owner_id": me.to_string()}),
        vec![quote_as(
            &weekly_version,
            EvidenceRole::Opened,
            "Nora pays.",
        )],
        Some((run, 0.95)),
    );
    edits::add_note(&mut library, TargetKind::Item, marcos, "Staging first").unwrap();
    edits::merge_person(&mut library, marco_alias, marco).unwrap();
    library.trash(weekly.id).unwrap();

    World {
        _dir: dir,
        library,
        me,
        marco,
        marco_alias,
        atlas,
        orbit,
        mine_dated,
        mine_unsure,
        mine_closed,
        marcos,
        aliases,
        nobodys,
        both_sources,
        note_source: weekly.id,
    }
}

fn read(world: &World, whose: Whose, closed: bool, project_id: Option<Id>) -> ActionsView {
    actions(
        &world.library,
        &ActionsFilter {
            whose,
            closed,
            project_id,
        },
    )
    .unwrap()
}

fn ids(view: &ActionsView) -> Vec<String> {
    view.actions
        .iter()
        .map(|action| action.id.clone())
        .collect()
}

fn s(id: Id) -> String {
    id.to_string()
}

#[test]
fn mine_lists_my_open_actions_oldest_first_and_counts_the_closed() {
    let w = world();
    let view = read(&w, Whose::Mine, false, None);
    assert_eq!(
        ids(&view),
        [s(w.mine_dated), s(w.mine_unsure), s(w.both_sources)]
    );
    assert!(view.actions.iter().all(|a| a.state == "open"));
    // Less certain ones are listed, and say so: the screen folds them.
    let confident: Vec<bool> = view.actions.iter().map(|a| a.confident).collect();
    assert_eq!(confident, [true, false, true]);
    // Done and dropped, counted before they are read; the removed one is not.
    assert_eq!(view.closed, 2);
    assert_eq!(view.me.id, s(w.me));
    assert_eq!(view.me.name, "Nora Valli");
    // The rows' projects, by name; the owners, the user first.
    let projects: Vec<&str> = view.projects.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(projects, ["Atlas", "Orbit"]);
    assert_eq!(view.people.len(), 1);
    assert!(view.people[0].is_me);
}

#[test]
fn closed_lists_the_done_and_dropped_ones() {
    let w = world();
    let view = read(&w, Whose::Mine, true, None);
    assert_eq!(view.actions.len(), 2);
    assert_eq!(view.actions[0].id, s(w.mine_closed));
    assert_eq!(view.actions[0].state, "done");
    assert_eq!(view.actions[0].closed_by, Some("user"));
    assert_eq!(view.actions[1].state, "dropped");
    assert_eq!(view.closed, 2);
}

#[test]
fn everyone_lists_every_owner_and_none() {
    let w = world();
    let view = read(&w, Whose::Everyone, false, None);
    assert_eq!(
        ids(&view),
        [
            s(w.mine_dated),
            s(w.mine_unsure),
            s(w.marcos),
            s(w.aliases),
            s(w.nobodys),
            s(w.both_sources)
        ]
    );
    // The action of the person merged away is Marco's now.
    let aliases = view.actions.iter().find(|a| a.id == s(w.aliases)).unwrap();
    assert_eq!(aliases.owner_id, Some(s(w.marco)));
    assert_eq!(aliases.project_id, None);
    let owners: Vec<&str> = view.people.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(owners, ["Nora Valli", "Marco Pini"]);
    assert_eq!(view.noted, [s(w.marcos)]);
}

#[test]
fn a_person_and_a_project_narrow_the_list() {
    let w = world();
    let marco = read(&w, Whose::Person(w.marco), false, None);
    assert_eq!(ids(&marco), [s(w.marcos), s(w.aliases)]);
    // A person merged away reads as the one they went into.
    assert_eq!(read(&w, Whose::Person(w.marco_alias), false, None), marco);
    assert_eq!(marco.closed, 0);

    let orbit = read(&w, Whose::Everyone, false, Some(w.orbit));
    assert_eq!(ids(&orbit), [s(w.mine_unsure), s(w.nobodys)]);
    let atlas_mine = read(&w, Whose::Mine, false, Some(w.atlas));
    assert_eq!(ids(&atlas_mine), [s(w.mine_dated)]);
    assert_eq!(atlas_mine.closed, 1);
}

#[test]
fn the_trash_hides_what_only_it_backs_and_its_quotes() {
    let w = world();
    let view = read(&w, Whose::Mine, false, None);
    // "Pay the invoice" was backed by the note alone: removed when it went to the trash.
    assert!(view.actions.iter().all(|a| a.text != "Pay the invoice"));
    // "Call the bank" stays, cited by the meeting only.
    let bank = view
        .actions
        .iter()
        .find(|a| a.id == s(w.both_sources))
        .unwrap();
    assert_eq!(bank.citations.len(), 1);
    assert_ne!(bank.citations[0].source_id, s(w.note_source));
    assert_eq!(bank.citations[0].at_ms, Some(60_000));
    assert!(view.sources.iter().all(|src| src.id != s(w.note_source)));
    assert_eq!(view.sources.len(), 1);
}

#[test]
fn an_unknown_person_or_project_is_not_found() {
    let mut w = world();
    w.library
        .apply_change(NewChange::remove(Actor::User, TargetKind::Person, w.marco))
        .unwrap();
    w.library
        .apply_change(NewChange::remove(Actor::User, TargetKind::Project, w.orbit))
        .unwrap();
    let person = actions(
        &w.library,
        &ActionsFilter {
            whose: Whose::Person(w.marco),
            ..ActionsFilter::default()
        },
    );
    assert!(matches!(person, Err(ViewError::PersonNotFound)));
    let project = actions(
        &w.library,
        &ActionsFilter {
            whose: Whose::Everyone,
            closed: false,
            project_id: Some(w.orbit),
        },
    );
    assert!(matches!(project, Err(ViewError::ProjectNotFound)));
}

#[test]
fn an_empty_library_has_no_actions_and_a_user_without_a_name() {
    let dir = tempfile::TempDir::new().unwrap();
    let library = Library::open(dir.path()).unwrap();
    let view = actions(&library, &ActionsFilter::default()).unwrap();
    assert!(view.actions.is_empty());
    assert_eq!(view.closed, 0);
    assert!(view.me.is_me);
    assert_eq!(view.me.name, "");
}
