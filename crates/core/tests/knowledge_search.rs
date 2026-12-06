//! Search over the knowledge (project and person names, other names and item text), and
//! the Sources list by project, driven headless through the core API.

mod common;

use common::knowledge::{fields, user_creates};
use common::{MINUTE, library};
use serde_json::json;
use trama_core::storage::*;

fn apply(library: &mut Library, change: NewChange) -> Change {
    match library.apply_change(change).unwrap() {
        ChangeOutcome::Applied(change) => *change,
        ChangeOutcome::Skipped(reason) => panic!("change skipped: {reason:?}"),
    }
}

/// The excerpt with its matches between brackets.
fn marked(excerpt: &str) -> String {
    excerpt
        .replace(HIGHLIGHT_START, "[")
        .replace(HIGHLIGHT_END, "]")
}

fn names<T>(found: &[KnowledgeMatch<T>], name: impl Fn(&T) -> &str) -> Vec<String> {
    found.iter().map(|m| name(&m.record).to_owned()).collect()
}

#[test]
fn finds_projects_people_and_items_ignoring_case_and_accents() {
    let (_dir, _clock, mut library) = library();
    let project = user_creates(
        &mut library,
        TargetKind::Project,
        json!({"name": "Città Nuova", "aliases": ["CN-2"]}),
    );
    let giulia = user_creates(
        &mut library,
        TargetKind::Person,
        json!({"name": "Giulia Ricci", "aliases": ["Giuli", "Gigi"]}),
    );
    user_creates(
        &mut library,
        TargetKind::Item,
        json!({"kind": "decision", "text": "Si spiega il perché del budget", "project_id": project.to_string()}),
    );
    user_creates(
        &mut library,
        TargetKind::Item,
        json!({"kind": "open_question", "text": "Quale città ospita il lancio?"}),
    );

    let found = library.search_knowledge("CITTA", 10).unwrap();
    assert_eq!(names(&found.projects, |p| &p.name), ["Città Nuova"]);
    assert_eq!(found.projects[0].field, MatchedField::Name);
    assert_eq!(marked(&found.projects[0].excerpt), "[Città] Nuova");
    assert_eq!(found.items.len(), 1, "the question mentions a city");
    assert_eq!(found.items[0].record.kind, ItemKind::OpenQuestion);
    assert!(found.people.is_empty());

    // A name typed in part finds the person by their name, not by the other name.
    let found = library.search_knowledge("giuli", 10).unwrap();
    assert_eq!(found.people.len(), 1);
    assert_eq!(found.people[0].record.id, giulia);
    assert_eq!(found.people[0].field, MatchedField::Name);
    assert_eq!(marked(&found.people[0].excerpt), "[Giuli]a Ricci");

    // Another name alone finds them through it.
    let found = library.search_knowledge("gigi", 10).unwrap();
    assert_eq!(found.people[0].record.name, "Giulia Ricci");
    assert_eq!(found.people[0].field, MatchedField::Alias);
    assert_eq!(marked(&found.people[0].excerpt), "[Gigi]");
    let found = library.search_knowledge("cn", 10).unwrap();
    assert_eq!(found.projects[0].field, MatchedField::Alias);

    // Items match on their text, every word typed as a prefix.
    let found = library.search_knowledge("perche bud", 10).unwrap();
    assert_eq!(found.items.len(), 1);
    assert_eq!(found.items[0].record.project_id, Some(project));
    assert_eq!(found.items[0].field, MatchedField::Text);
    assert_eq!(
        marked(&found.items[0].excerpt),
        "Si spiega il [perché] del [budget]"
    );

    assert_eq!(
        library.search_knowledge("giulia nuova", 10).unwrap(),
        KnowledgeResults::default(),
        "every word must match the same name"
    );
    assert_eq!(
        library.search_knowledge(" \" * ", 10).unwrap(),
        KnowledgeResults::default()
    );
}

#[test]
fn the_index_follows_renames_aliases_removals_and_merges() {
    let (_dir, clock, mut library) = library();
    let atlas = user_creates(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
    let marco = user_creates(
        &mut library,
        TargetKind::Person,
        json!({"name": "Marco Bianchi"}),
    );
    let mb = user_creates(
        &mut library,
        TargetKind::Person,
        json!({"name": "Marco B."}),
    );
    let item = user_creates(
        &mut library,
        TargetKind::Item,
        json!({"kind": "action", "text": "Mandare il preventivo", "owner_id": mb.to_string()}),
    );

    clock.advance(MINUTE);
    apply(
        &mut library,
        NewChange::update(
            Actor::User,
            TargetKind::Project,
            atlas,
            fields(json!({"name": "Orione", "aliases": ["ORN"]})),
        ),
    );
    assert!(
        library
            .search_knowledge("atlas", 10)
            .unwrap()
            .projects
            .is_empty()
    );
    assert_eq!(
        library.search_knowledge("orio", 10).unwrap().projects[0]
            .record
            .id,
        atlas
    );
    assert_eq!(
        library.search_knowledge("orn", 10).unwrap().projects[0].field,
        MatchedField::Alias
    );
    apply(
        &mut library,
        NewChange::update(
            Actor::User,
            TargetKind::Project,
            atlas,
            fields(json!({"aliases": []})),
        ),
    );
    assert!(
        library
            .search_knowledge("orn", 10)
            .unwrap()
            .projects
            .is_empty()
    );

    apply(
        &mut library,
        NewChange::update(
            Actor::User,
            TargetKind::Item,
            item,
            fields(json!({"text": "Inviare il preventivo firmato"})),
        ),
    );
    assert!(
        library
            .search_knowledge("mandare", 10)
            .unwrap()
            .items
            .is_empty()
    );
    assert_eq!(
        library.search_knowledge("firmato", 10).unwrap().items.len(),
        1
    );

    // Both people match; after the merge, the one merged is read as the other, once.
    assert_eq!(
        library.search_knowledge("marco", 10).unwrap().people.len(),
        2
    );
    let merge = apply(
        &mut library,
        NewChange::merge(Actor::User, TargetKind::Person, mb, marco),
    );
    let found = library.search_knowledge("marco", 10).unwrap();
    assert_eq!(names(&found.people, |p| &p.name), ["Marco Bianchi"]);
    let found = library.search_knowledge("marco b.", 10).unwrap();
    assert_eq!(names(&found.people, |p| &p.name), ["Marco Bianchi"]);
    library.undo_change(merge.id).unwrap();
    assert_eq!(
        library.search_knowledge("marco", 10).unwrap().people.len(),
        2
    );

    // Removed records are left out, and come back with an undo.
    let removed = apply(
        &mut library,
        NewChange::remove(Actor::User, TargetKind::Item, item),
    );
    assert!(
        library
            .search_knowledge("firmato", 10)
            .unwrap()
            .items
            .is_empty()
    );
    library.undo_change(removed.id).unwrap();
    assert_eq!(
        library.search_knowledge("firmato", 10).unwrap().items.len(),
        1
    );

    // The user is found once they give a name.
    let me = library.me().unwrap();
    assert!(
        library
            .search_knowledge("lorena", 10)
            .unwrap()
            .people
            .is_empty()
    );
    apply(
        &mut library,
        NewChange::update(
            Actor::User,
            TargetKind::Person,
            me.id,
            fields(json!({"name": "Lorena Conti"})),
        ),
    );
    assert!(
        library.search_knowledge("lorena", 10).unwrap().people[0]
            .record
            .is_me
    );
}

#[test]
fn each_kind_keeps_at_most_the_limit() {
    let (_dir, _clock, mut library) = library();
    for name in ["Sara Neri", "Sara Gallo", "Sara Fontana", "Sarah Moretti"] {
        user_creates(&mut library, TargetKind::Person, json!({"name": name}));
    }
    user_creates(
        &mut library,
        TargetKind::Project,
        json!({"name": "Saragozza"}),
    );
    let found = library.search_knowledge("sara", 2).unwrap();
    assert_eq!(found.people.len(), 2);
    assert_eq!(found.projects.len(), 1);
}

#[test]
fn sources_are_listed_and_counted_by_project() {
    let (_dir, clock, mut library) = library();
    let atlas = user_creates(&mut library, TargetKind::Project, json!({"name": "Atlas"}));
    let orion = user_creates(&mut library, TargetKind::Project, json!({"name": "Orion"}));
    let billing = user_creates(
        &mut library,
        TargetKind::Project,
        json!({"name": "Billing"}),
    );
    let mut note = |title: &str| {
        clock.advance(MINUTE);
        library.create_note(title, "text").unwrap().id
    };
    let kickoff = note("Kickoff");
    let both = note("Atlas and Orion");
    let loose = note("Loose ideas");
    let invoice = note("Invoices");
    let trashed = note("Old");
    for (source, project) in [
        (kickoff, atlas),
        (both, atlas),
        (both, orion),
        (invoice, billing),
        (trashed, atlas),
    ] {
        apply(
            &mut library,
            NewChange::assign(Actor::Curator, source, project, Some(0.9)),
        );
    }
    library.trash(trashed).unwrap();

    let listed = |library: &Library, filter: ProjectFilter| -> Vec<Id> {
        library
            .list_source_items_in(None, filter, None, 50)
            .unwrap()
            .into_iter()
            .map(|item| item.source.id)
            .collect()
    };
    assert_eq!(
        listed(&library, ProjectFilter::Any),
        [invoice, loose, both, kickoff]
    );
    assert_eq!(listed(&library, ProjectFilter::Without), [loose]);
    assert_eq!(listed(&library, ProjectFilter::In(atlas)), [both, kickoff]);
    assert_eq!(listed(&library, ProjectFilter::In(orion)), [both]);
    assert_eq!(
        library.source_counts_in(ProjectFilter::Without).unwrap(),
        SourceCounts {
            meetings: 0,
            notes: 1
        }
    );
    assert_eq!(
        library
            .source_counts_in(ProjectFilter::In(atlas))
            .unwrap()
            .notes,
        2
    );
    assert_eq!(library.source_counts().unwrap().notes, 4);

    let projects = library
        .source_projects(&[kickoff, both, loose, invoice])
        .unwrap();
    assert_eq!(projects[&kickoff], [atlas]);
    assert_eq!(projects[&both], [atlas, orion], "by name");
    assert!(!projects.contains_key(&loose));

    // Billing merged into Orion: its sources are Orion's.
    let merge = apply(
        &mut library,
        NewChange::merge(Actor::User, TargetKind::Project, billing, orion),
    );
    assert_eq!(listed(&library, ProjectFilter::In(orion)), [invoice, both]);
    assert!(listed(&library, ProjectFilter::In(billing)).is_empty());
    assert_eq!(
        library.source_projects(&[invoice]).unwrap()[&invoice],
        [orion]
    );
    library.undo_change(merge.id).unwrap();

    // A removed project counts as none, and so does an unassigned source.
    apply(
        &mut library,
        NewChange::remove(Actor::User, TargetKind::Project, billing),
    );
    assert_eq!(listed(&library, ProjectFilter::Without), [invoice, loose]);
    let assignment = library.assignments(kickoff).unwrap()[0].id;
    apply(&mut library, NewChange::unassign(Actor::User, assignment));
    assert_eq!(
        listed(&library, ProjectFilter::Without),
        [invoice, loose, kickoff]
    );
    assert!(
        library
            .source_projects(&[invoice, kickoff])
            .unwrap()
            .is_empty()
    );

    // Pages and the kind filter work with the project filter.
    let first = library
        .list_source_items_in(None, ProjectFilter::Without, None, 2)
        .unwrap();
    assert_eq!(first.len(), 2);
    let rest = library
        .list_source_items_in(
            Some(SourceKind::Note),
            ProjectFilter::Without,
            Some(SourceCursor::after(&first[1].source)),
            10,
        )
        .unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].source.id, kickoff);
    assert!(
        library
            .list_source_items_in(Some(SourceKind::Meeting), ProjectFilter::Without, None, 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn any_word_finds_what_shares_a_word_with_a_question_best_first() {
    let (_dir, _clock, mut library) = library();
    let kevin = user_creates(
        &mut library,
        TargetKind::Person,
        json!({"name": "Kevin Walsh"}),
    );
    let budget = user_creates(
        &mut library,
        TargetKind::Item,
        json!({"kind": "decision", "text": "Budget del kit approvato: 80 euro"}),
    );
    let kit = user_creates(
        &mut library,
        TargetKind::Item,
        json!({"kind": "action", "text": "Il kit di benvenuto arriva il primo giorno"}),
    );
    for n in 0..3 {
        user_creates(
            &mut library,
            TargetKind::Item,
            json!({"kind": "decision", "text": format!("Il budget di marketing {n}")}),
        );
    }
    let question = "Chi è Kevin, e qual è il budget del kit?";

    // The search box needs every word of the question: nothing has them all.
    let typed = library.search_knowledge(question, 10).unwrap();
    assert!(typed.items.is_empty() && typed.people.is_empty());

    let found = library
        .search_knowledge_any(question, AnyWord::default(), 10)
        .unwrap();
    assert_eq!(found.people.len(), 1);
    assert_eq!(found.people[0].record.id, kevin);
    assert_eq!(marked(&found.people[0].excerpt), "[Kevin] Walsh");
    // Every item with a word of the question; the one with both words first, then the
    // one with the rarer word ("kit"), then those with "budget" only.
    let items: Vec<Id> = found.items.iter().map(|m| m.record.id).collect();
    assert_eq!(items.len(), 5);
    assert_eq!(&items[..2], [budget, kit]);
    assert_eq!(
        library
            .search_knowledge_any(question, AnyWord::default(), 2)
            .unwrap()
            .items
            .len(),
        2
    );

    // Query syntax in the question is read as words, and never fails.
    let found = library
        .search_knowledge_any("kit\" OR NEAR(walsh", AnyWord::default(), 10)
        .unwrap();
    assert_eq!(found.people.len(), 1);
    assert_eq!(found.items.len(), 2);
    let nothing = library
        .search_knowledge_any("\" * ( ) :", AnyWord::default(), 10)
        .unwrap();
    assert_eq!(nothing, KnowledgeResults::default());
}
