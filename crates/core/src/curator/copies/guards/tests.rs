//! Each check on its own, on the pairs the review of #255 tried. A pair named "refused"
//! must stay two items.

use super::*;
use crate::curator::{Anchor, Evidence};

fn nobody() -> NameWords {
    NameWords::default()
}

/// The words of `stays` and `copy`, with the names their texts tell.
fn pair(stays: &str, copy: &str) -> (Said, Said) {
    let names = NameWords::of(Vec::<String>::new(), [stays, copy], Vec::<String>::new());
    (said(stays, &names), said(copy, &names))
}

fn item(text: &str) -> ProposedItem {
    ProposedItem {
        kind: ItemKind::Decision,
        text: text.into(),
        state: ItemKind::Decision.initial_state(),
        owner: None,
        due_on: None,
        decided_on: None,
        reason: None,
        supersedes: None,
        project: None,
        evidence: Evidence {
            quote: text.into(),
            anchor: Anchor::Segment(0),
            span: 0..10,
        },
        confidence: 0.9,
        verdict: None,
        also_said: Vec::new(),
        folded: Vec::new(),
        part: 0,
    }
}

#[test]
fn numbers_are_read_one_way_whatever_their_format() {
    for (text, expected) in [
        ("1.500", "1500"),
        ("1500", "1500"),
        ("1,500", "1500"),
        ("2,5", "2.5"),
        ("2.5", "2.5"),
        ("1.250.000", "1250000"),
        ("40k", "40k"),
        ("007", "7"),
        ("quaranta", "40"),
        ("quarantamila", "40000"),
        ("duemila", "2000"),
        ("thousand", "1000"),
        ("terza", "3rd"),
        ("second", "2nd"),
    ] {
        assert_eq!(number(text).as_deref(), Some(expected), "{text}");
    }
    for text in ["un", "una", "primo", "piano", "k40"] {
        assert_eq!(number(text), None, "{text}");
    }
}

#[test]
fn numbers_refuses_a_number_the_item_that_stays_does_not_say() {
    for (stays, copy) in [
        ("Budget campagna 40k", "Budget campagna 50k"),
        (
            "Budget della campagna di quarantamila euro",
            "Budget della campagna di cinquantamila euro",
        ),
        (
            "La seconda fase parte a settembre",
            "La terza fase parte a settembre",
        ),
        ("Il lancio è fissato al 12 maggio", "Lancio al 19 maggio"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!numbers(&s, &c), "refused: {stays} / {copy}");
    }
    for (stays, copy) in [
        ("Budget di 1.500 euro", "Budget di 1500 euro"),
        ("Sconto del 2,5 per cento", "Sconto del 2.5 per cento"),
        ("Il lancio è fissato al 12 maggio", "Lancio a maggio"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(numbers(&s, &c), "folds: {stays} / {copy}");
    }
}

#[test]
fn order_refuses_names_and_numbers_said_the_other_way_round() {
    for (stays, copy) in [
        (
            "Migriamo i dati da Postgres a MySQL entro gennaio",
            "Migriamo i dati da MySQL a Postgres",
        ),
        ("Marco sostituisce Luca", "Luca sostituisce Marco"),
        (
            "Il turno passa da 8 a 10 ore",
            "Il turno passa da 10 a 8 ore",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!order(&s, &c), "refused: {stays} / {copy}");
    }
    for (stays, copy) in [
        (
            "Migriamo i dati da Postgres a MySQL entro gennaio",
            "Dati da Postgres a MySQL",
        ),
        // A name only one says is no order.
        ("Il pilota si fa a Milano e Roma", "Pilota a Milano"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(order(&s, &c), "folds: {stays} / {copy}");
    }
}

#[test]
fn time_refuses_a_copy_that_says_when_another_way() {
    for (stays, copy) in [
        (
            "La release esce entro venerdì",
            "La release esce venerdì prossimo",
        ),
        (
            "La release esce venerdì prossimo",
            "La release esce entro venerdì",
        ),
        (
            "Il rilascio è previsto a fine mese",
            "Il rilascio è previsto la settimana prossima",
        ),
        ("Il lancio è a maggio", "Il lancio slitta a giugno"),
        ("Ship it by Friday", "Ship it next Friday"),
        // Part of the words of time is another time: "by Friday" is not "on Friday".
        ("La release esce entro venerdì", "La release esce venerdì"),
        (
            "La release esce venerdì prossimo",
            "La release esce venerdì",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!time(&s, &c), "refused: {stays} / {copy}");
    }
    for (stays, copy) in [
        (
            "La release esce venerdì prossimo",
            "Release venerdì prossima",
        ),
        ("La release esce entro venerdì", "La release esce"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(time(&s, &c), "folds: {stays} / {copy}");
    }
}

#[test]
fn scope_refuses_a_word_of_scope_of_the_copy_only() {
    let (s, c) = pair(
        "Il pilota si fa a Milano e Roma",
        "Il pilota si fa solo a Milano",
    );
    assert!(!scope(&s, &c));
    let (s, c) = pair("Ogni lunedì il report", "Il report ogni lunedì");
    assert!(scope(&s, &c));
}

#[test]
fn change_words_refuse_two_changes_or_one_on_one_side() {
    for (stays, copy) in [
        (
            "Approvato il budget della campagna di primavera",
            "Bocciato il budget della campagna di primavera",
        ),
        (
            "Aumentare il budget del marketing per il 2027",
            "Ridurre il budget del marketing per il 2027",
        ),
        (
            "Il contratto con il fornitore viene confermato",
            "Il contratto con il fornitore viene disdetto",
        ),
        (
            "Il prezzo del piano base sale a 20 euro",
            "Il prezzo del piano base scende a 20 euro",
        ),
        (
            "Il lancio è fissato per marzo con il nuovo fornitore",
            "Il lancio viene rimandato",
        ),
        ("We approve the budget", "We reject the budget"),
        ("Add the export button", "Drop the export button"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!change_words(&s, &c), "refused: {stays} / {copy}");
    }
    let (s, c) = pair(
        "Il lancio viene rimandato ad aprile",
        "Lancio rimandato ad aprile",
    );
    assert!(change_words(&s, &c));
}

#[test]
fn change_words_are_whole_where_a_start_would_match_other_words() {
    let changes = |text: &str| said(text, &nobody()).change;
    for text in [
        "Salvare il file nella cartella condivisa",
        "Il salone resta prenotato",
        "La taglia della felpa è la M",
        "Ordine di approvvigionamento della carta",
        "Address the issue",
    ] {
        assert!(changes(text).is_empty(), "{text}: {:?}", changes(text));
    }
    for (text, change) in [
        ("Il prezzo sale", "sale"),
        ("Taglio del budget", "taglio"),
        ("Cancellare la riunione", "cancel"),
        ("Cancel the meeting", "cancel"),
        ("Rinviato a lunedì", "rinvi"),
    ] {
        assert!(changes(text).contains(change), "{text}");
    }
}

#[test]
fn names_refuse_a_name_of_the_copy_only_and_two_lists() {
    for (stays, copy) in [
        ("Il pilota si fa a Milano", "Il pilota si fa a Roma"),
        (
            "Il pilota parte con Acme, Beta e Gamma",
            "Il pilota parte con Acme e Beta",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!names(&s, &c), "refused: {stays} / {copy}");
    }
    let (s, c) = pair("Il pilota si fa a Milano e Roma", "Pilota a Milano");
    assert!(names(&s, &c));
}

#[test]
fn a_capitalised_first_word_is_a_name_when_the_source_writes_it_so_elsewhere() {
    let stays = "Il servizio ordini userà Postgres come database principale";
    let copy = "Mongo come database del servizio ordini";
    // Written with a capital in another item of the source, or the name of a project.
    for names_of in [
        NameWords::of(
            Vec::<String>::new(),
            [stays, copy, "Valutare Mongo per i log"],
            Vec::<String>::new(),
        ),
        NameWords::of(Vec::<String>::new(), [stays, copy], ["Mongo"]),
        NameWords::of(["Mongo"], [stays, copy], Vec::<String>::new()),
    ] {
        assert!(!names(&said(stays, &names_of), &said(copy, &names_of)));
    }
    // Known limit: a first word the source never writes otherwise is read as a word.
    let (s, c) = pair(stays, copy);
    assert!(names(&s, &c));
}

#[test]
fn says_more_refuses_a_deadline_project_or_owner_only_the_copy_has() {
    let stays = || item("Mario invia il preventivo al cliente");
    let with = |f: fn(&mut ProposedItem)| {
        let mut copy = item("Preventivo al cliente da Mario");
        f(&mut copy);
        copy
    };
    let deadline = with(|c| c.due_on = Some("2026-12-11".into()));
    let project = with(|c| c.project = Some("p1".into()));
    let owner = with(|c| c.owner = Some(Owner::Named("Mario".into())));
    let reason = with(|c| c.reason = Some("Lo chiede il cliente".into()));
    for pinned in [false, true] {
        assert!(says_more(&stays(), &deadline, pinned));
        assert!(says_more(&stays(), &project, pinned));
        assert!(says_more(&stays(), &owner, pinned));
    }
    // A project on the side that stays only is one side only too.
    let mut with_project = stays();
    with_project.project = Some("p1".into());
    assert!(says_more(
        &with_project,
        &item("Preventivo al cliente"),
        false
    ));
    // A reason is taken into a new item, never into an earlier one.
    assert!(!says_more(&stays(), &reason, false));
    assert!(says_more(&stays(), &reason, true));
    // What the item that stays has too is no more.
    let mut full = stays();
    full.due_on = Some("2026-12-18".into());
    full.project = Some("p1".into());
    full.owner = Some(Owner::Named("Mario Rossi".into()));
    let mut copy = item("Preventivo al cliente");
    copy.project = Some("p1".into());
    assert!(!says_more(&full, &copy, true));
}

#[test]
fn chain_refuses_what_either_side_stood_for() {
    let facts = |item: &ProposedItem| Facts::of(item, 0);
    let mut alpha = item("Aggiornare la documentazione");
    alpha.project = Some("alpha".into());
    let stays = item("Aggiornare la documentazione");
    let mut beta = item("Aggiornare la doc API per Beta");
    beta.project = Some("beta".into());
    let copy = item("Aggiornare la doc");
    // The item that stays stood for Alpha's; the copy for Beta's.
    let stays_side = [(&stays, facts(&stays)), (&alpha, facts(&alpha))];
    let copy_side = [(&copy, facts(&copy)), (&beta, facts(&beta))];
    assert!(chain(&stays_side, &copy_side));
    assert!(!chain(&stays_side[..1], &copy_side[..1]));
    // A reversal folded earlier into the copy is a conflict too.
    let not = item("Non aggiornare la documentazione");
    assert!(chain(
        &stays_side[..1],
        &[(&copy, facts(&copy)), (&not, facts(&not))]
    ));
}

#[test]
fn kinds_and_conflict_follow_the_fold() {
    assert!(kinds(ItemKind::Action, ItemKind::Requirement));
    assert!(!kinds(ItemKind::Action, ItemKind::Decision));
    assert!(!kinds(ItemKind::Requirement, ItemKind::OpenQuestion));
    let yes = item("Usiamo Postgres per il portale");
    let no = item("Non usiamo Postgres per il portale");
    assert!(conflict(&Facts::of(&yes, 0), &Facts::of(&no, 1)));
    assert!(!conflict(&Facts::of(&yes, 0), &Facts::of(&yes, 1)));
}

#[test]
fn every_guard_has_a_name() {
    let names: BTreeSet<&str> = Guard::ALL.iter().map(|g| g.as_str()).collect();
    assert_eq!(names.len(), Guard::ALL.len());
}
