use std::path::Path;

use serde_json::Value;

use super::super::evidence::{Anchor, Evidence};
use super::super::{Owner, Verdict};
use super::*;

/// Parts of a long source: the fold runs.
const LONG: usize = 3;

/// The review threshold of the calibrated models, for every kind.
const THRESHOLD: f64 = 0.8;

/// [`super::fold`] with the threshold of a calibrated model.
fn fold(items: Vec<ProposedItem>, parts: usize) -> (Vec<ProposedItem>, Folded) {
    super::fold(items, parts, |_| THRESHOLD)
}

fn item(kind: ItemKind, text: &str, span: Range<usize>, confidence: f64) -> ProposedItem {
    ProposedItem {
        kind,
        text: text.into(),
        state: kind.initial_state(),
        owner: None,
        due_on: None,
        decided_on: None,
        reason: None,
        supersedes: None,
        project: None,
        evidence: Evidence {
            quote: format!("{text} ({}..{})", span.start, span.end),
            anchor: Anchor::Segment(i64::try_from(span.start).unwrap()),
            span,
        },
        confidence,
        verdict: None,
        also_said: Vec::new(),
        folded: Vec::new(),
        part: 0,
    }
}

fn action(text: &str, owner: &str, span: Range<usize>, confidence: f64) -> ProposedItem {
    ProposedItem {
        owner: Some(Owner::Named(owner.into())),
        ..item(ItemKind::Action, text, span, confidence)
    }
}

fn decision(text: &str, span: Range<usize>) -> ProposedItem {
    item(ItemKind::Decision, text, span, 0.9)
}

fn texts(items: &[ProposedItem]) -> Vec<&str> {
    items.iter().map(|i| i.text.as_str()).collect()
}

/// Folds `items` as a long source and checks that folding again changes nothing.
fn fold_twice(items: Vec<ProposedItem>) -> (Vec<ProposedItem>, Folded) {
    let (items, folded) = fold(items, LONG);
    let (again, none) = fold(items.clone(), LONG);
    assert_eq!(again, items, "a second fold changes nothing");
    assert_eq!(none, Folded::default());
    (items, folded)
}

/// Whether the two decisions, `earlier` said first, stay apart.
fn kept_apart(earlier: &str, later: &str) -> bool {
    let (items, _) = fold_twice(vec![decision(earlier, 100..150), decision(later, 800..850)]);
    items.len() == 2
}

#[test]
fn a_recap_is_folded_into_the_detailed_item_with_the_highest_confidence() {
    let first = action("Tommaso ordina i sei portatili", "Tommaso", 100..140, 0.7);
    let mut recap = action("Ordinare i sei portatili", "Tommaso", 900..925, 0.95);
    recap.due_on = Some("2026-12-11".into());
    recap.part = 3;
    let other = decision("Lancio a maggio", 300..320);
    let (items, folded) = fold_twice(vec![first.clone(), other, recap]);
    assert_eq!(
        texts(&items),
        ["Tommaso ordina i sei portatili", "Lancio a maggio"]
    );
    assert_eq!(
        folded,
        Folded {
            same_kind: 1,
            other_kind: 0
        }
    );
    // The confidence of the copy, its deadline, and the quote said first.
    assert_eq!(items[0].confidence, 0.95);
    assert_eq!(items[0].due_on.as_deref(), Some("2026-12-11"));
    assert_eq!(items[0].evidence, first.evidence);
    assert_eq!(items[0].part, 0);
}

#[test]
fn the_most_detailed_text_stays_even_when_the_recap_is_more_confident() {
    let detailed = decision(
        "Pilota con gli ingressi di gennaio solo per Milano e Roma",
        50..110,
    );
    let mut recap = decision("Pilota con gli ingressi di gennaio", 800..830);
    recap.confidence = 0.97;
    let (items, _) = fold_twice(vec![detailed, recap]);
    assert_eq!(
        texts(&items),
        ["Pilota con gli ingressi di gennaio solo per Milano e Roma"]
    );
    assert_eq!(items[0].confidence, 0.97);
}

#[test]
fn a_later_item_with_a_word_of_its_own_is_another_item() {
    for (earlier, later) in [
        (
            "Pilota con gli ingressi di gennaio",
            "Pilota con gli ingressi di gennaio solo per Milano e Roma",
        ),
        (
            "Rilasciamo la app iOS al cliente Acme venerdì",
            "Rilasciamo la app Android al cliente Acme venerdì",
        ),
        (
            "Il rilascio in staging è fissato a fine mese",
            "Il rilascio in produzione è fissato a fine mese",
        ),
        (
            "La consegna è fissata a fine mese",
            "La consegna è fissata a venerdì",
        ),
        ("La demo si fa lunedì", "La demo si fa martedì"),
        (
            "Mandare ad Acme il contratto",
            "Mandare ad Acme il contratto firmato",
        ),
        ("Demo al cliente Acme", "Demo al cliente Beta"),
    ] {
        assert!(kept_apart(earlier, later), "{earlier} / {later}");
    }
}

#[test]
fn words_that_only_look_alike_are_two_words() {
    for (one, two) in [
        (
            "Rivedere il contratto del fornitore",
            "Rivedere il contrasto del fornitore",
        ),
        (
            "Controllare la fattura di Acme",
            "Controllare il fatturato di Acme",
        ),
        (
            "Preparare il report trimestrale",
            "Preparare il reporting trimestrale",
        ),
        (
            "Aggiornare la documentazione del portale",
            "Aggiornare il documento del portale",
        ),
    ] {
        assert!(kept_apart(one, two), "{one} / {two}");
    }
    // An ending is not a word: a plural, an infinitive.
    let (items, _) = fold_twice(vec![
        decision("Rivedere i contratti dei fornitori", 100..150),
        decision("Rivedere il contratto dei fornitori", 800..850),
    ]);
    assert_eq!(items.len(), 1);
}

#[test]
fn the_same_words_in_another_order_are_another_item() {
    for (one, two) in [
        (
            "Migriamo i dati da Postgres a MySQL",
            "Migriamo i dati da MySQL a Postgres",
        ),
        (
            "Migrate the data from Postgres to MySQL",
            "Migrate the data from MySQL to Postgres",
        ),
        ("Marco sostituisce Luca", "Luca sostituisce Marco"),
        ("Usiamo Postgres, non MySQL", "Usiamo MySQL, non Postgres"),
        (
            "Rilasciamo in staging, non in produzione",
            "Rilasciamo in produzione, non in staging",
        ),
    ] {
        assert!(kept_apart(one, two), "{one} / {two}");
        assert!(kept_apart(two, one), "{two} / {one}");
    }
    // Of two kinds on one stretch too.
    let requirement = item(
        ItemKind::Requirement,
        "I dati vanno migrati da Postgres a MySQL",
        100..150,
        0.9,
    );
    let decided = item(
        ItemKind::Decision,
        "Migrati da MySQL a Postgres",
        100..150,
        0.9,
    );
    let (items, _) = fold_twice(vec![requirement, decided]);
    assert_eq!(items.len(), 2);
}

#[test]
fn a_word_said_twice_is_in_order_where_either_is_said() {
    let (items, _) = fold_twice(vec![
        decision(
            "Il primo giorno degli ingressi di gennaio è mercoledì 13 gennaio, non più lunedì 11",
            100..180,
        ),
        decision(
            "Il primo giorno è mercoledì 13 gennaio, non più lunedì 11",
            800..850,
        ),
    ]);
    assert_eq!(items.len(), 1);
}

#[test]
fn two_items_that_negate_two_words_are_two_items() {
    for (one, two) in [
        ("Non usiamo Postgres ma MySQL", "Usiamo Postgres, non MySQL"),
        (
            "We do not use Postgres but MySQL",
            "We use Postgres, not MySQL",
        ),
    ] {
        assert!(kept_apart(one, two), "{one} / {two}");
        assert!(kept_apart(two, one), "{two} / {one}");
    }
    // The same word negated is the same negation.
    let (items, _) = fold_twice(vec![
        decision("Non usiamo Postgres per il portale clienti", 100..150),
        decision("Non usiamo Postgres per il portale", 800..850),
    ]);
    assert_eq!(items.len(), 1);
}

#[test]
fn a_short_word_keeps_its_ending() {
    for (one, two) in [
        (
            "Consegna dei pacchi alla porta del magazzino",
            "Consegna dei pacchi al porto del magazzino",
        ),
        ("Publish the news page", "Publish the new page"),
    ] {
        assert!(kept_apart(one, two), "{one} / {two}");
        assert!(kept_apart(two, one), "{two} / {one}");
    }
}

#[test]
fn a_word_of_another_language_is_not_a_common_word() {
    // "IT", the department, is not the English "it".
    assert!(kept_apart(
        "La spedizione la paga il cliente",
        "La spedizione la paga l'IT"
    ));
}

#[test]
fn a_negation_in_any_form_is_another_item() {
    for (yes, no) in [
        (
            "We will migrate the database",
            "We won't migrate the database",
        ),
        (
            "The app can store the data",
            "The app cannot store the data",
        ),
        (
            "The client does sign the contract",
            "The client doesn't sign the contract",
        ),
        (
            "Everybody reviews the release notes",
            "Nobody reviews the release notes",
        ),
        (
            "Si usa Postgres per il portale",
            "Né Postgres per il portale",
        ),
        ("Si fa la demo del portale", "Neanche la demo del portale"),
        (
            "Si usa Postgres per il portale",
            "Si usa mica Postgres per il portale",
        ),
    ] {
        assert!(kept_apart(yes, no), "{yes} / {no}");
        assert!(kept_apart(no, yes), "{no} / {yes}");
    }
}

#[test]
fn a_number_with_a_separator_is_one_number() {
    for (one, two) in [
        (
            "Il budget del progetto è 2.1 milioni",
            "Il budget del progetto è 2.2 milioni",
        ),
        ("Il kit costa 1.500 euro", "Il kit costa 500 euro"),
        ("The budget is 1,500 dollars", "The budget is 500 dollars"),
        ("Il budget è 2,5 milioni", "Il budget è 5 milioni"),
    ] {
        assert!(kept_apart(one, two), "{one} / {two}");
        assert!(kept_apart(two, one), "{two} / {one}");
    }
}

#[test]
fn copies_in_the_overlap_of_two_parts_are_folded() {
    let first = item(
        ItemKind::Requirement,
        "Il contratto va firmato in digitale",
        400..440,
        0.8,
    );
    let mut second = item(
        ItemKind::Requirement,
        "Il contratto va firmato in digitale",
        405..440,
        0.9,
    );
    second.part = 1;
    let (items, folded) = fold_twice(vec![first.clone(), second]);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].confidence, 0.9);
    assert_eq!(items[0].evidence, first.evidence);
    assert_eq!(folded.same_kind, 1);
}

#[test]
fn a_source_read_in_one_part_is_left_as_it_is() {
    let items = vec![
        action("Tommaso ordina i sei portatili", "Tommaso", 100..140, 0.7),
        action("Ordinare i sei portatili", "Tommaso", 900..925, 0.95),
    ];
    let (folded_items, folded) = fold(items.clone(), 1);
    assert_eq!(folded_items, items);
    assert_eq!(folded, Folded::default());
}

#[test]
fn a_requirement_and_a_decision_on_one_stretch_are_one_item() {
    let decision = item(
        ItemKind::Decision,
        "Il portatile arriva a casa tre giorni lavorativi prima",
        200..260,
        0.95,
    );
    let requirement = item(
        ItemKind::Requirement,
        "Il portatile deve arrivare a casa tre giorni lavorativi prima",
        200..260,
        0.8,
    );
    let (items, folded) = fold_twice(vec![decision, requirement]);
    assert_eq!(
        texts(&items),
        ["Il portatile deve arrivare a casa tre giorni lavorativi prima"]
    );
    assert_eq!(items[0].kind, ItemKind::Requirement);
    // The decision's confidence does not lift the requirement's.
    assert_eq!(items[0].confidence, 0.8);
    assert_eq!(folded.other_kind, 1);
}

#[test]
fn a_copy_of_another_kind_never_lifts_the_confidence() {
    let requirement = item(
        ItemKind::Requirement,
        "Servono i portatili nuovi per il team mobile",
        100..150,
        0.7,
    );
    let order = action("Servono i portatili nuovi", "Tommaso", 100..150, 0.4);
    let (items, folded) = fold_twice(vec![requirement, order]);
    assert_eq!(texts(&items), ["Servono i portatili nuovi"]);
    assert_eq!(items[0].kind, ItemKind::Action);
    assert_eq!(items[0].confidence, 0.4);
    assert_eq!(folded.other_kind, 1);
}

#[test]
fn a_sure_copy_never_becomes_an_uncertain_item_of_another_kind() {
    let requirement = item(
        ItemKind::Requirement,
        "Servono i portatili nuovi per il team mobile",
        100..150,
        0.95,
    );
    let order = action("Servono i portatili nuovi", "Tommaso", 100..150, 0.4);
    let (items, folded) = fold_twice(vec![requirement.clone(), order.clone()]);
    assert_eq!(items, [requirement.clone(), order.clone()], "both stay");
    assert_eq!(folded.total(), 0);

    // A copy of the uncertain kind is still folded; the sure one stays.
    let mut recap = action("Servono i portatili", "Tommaso", 800..850, 0.5);
    recap.part = 2;
    let (items, folded) = fold_twice(vec![requirement.clone(), order, recap]);
    let kinds: Vec<ItemKind> = items.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [ItemKind::Requirement, ItemKind::Action]);
    assert_eq!(items[0], requirement);
    assert_eq!(
        folded,
        Folded {
            same_kind: 1,
            other_kind: 0
        }
    );
}

#[test]
fn a_repeated_fold_never_chains_two_items_that_are_not_one_fact() {
    // The decision is the requirement, the action is the requirement, but a decision is
    // never an action: once the decision is in the requirement, the action may not take
    // the requirement in a later pass.
    let requirement = item(
        ItemKind::Requirement,
        "Servono i portatili nuovi per il team mobile",
        100..150,
        0.95,
    );
    let decided = item(
        ItemKind::Decision,
        "Portatili nuovi per il team mobile",
        100..150,
        0.9,
    );
    let order = action("Servono i portatili nuovi", "Tommaso", 100..150, 0.6);
    // Folding the result again would compare the requirement alone: the fold runs once
    // on a curation's candidates.
    let (items, folded) = fold(vec![requirement, decided, order], LONG);
    let kinds: Vec<ItemKind> = items.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [ItemKind::Requirement, ItemKind::Action]);
    assert_eq!(items[0].confidence, 0.95);
    assert_eq!(items[1].confidence, 0.6);
    assert_eq!(folded.other_kind, 1);
}

#[test]
fn a_question_is_never_folded_into_what_answers_it() {
    let question = item(
        ItemKind::OpenQuestion,
        "Chi manda il preventivo ad Acme",
        500..560,
        0.9,
    );
    let ask = action("Mandare il preventivo ad Acme", "Sara", 510..560, 0.8);
    let answer = item(
        ItemKind::Decision,
        "Il preventivo ad Acme lo manda Sara",
        500..560,
        0.8,
    );
    let (items, folded) = fold_twice(vec![question, ask, answer]);
    assert_eq!(items.len(), 3);
    assert_eq!(folded.total(), 0);
}

#[test]
fn every_copy_of_a_group_is_the_same_fact_as_every_other() {
    // The action may not join the requirement the decision joined.
    let requirement = item(
        ItemKind::Requirement,
        "Servono i sei portatili ordinati",
        100..140,
        0.95,
    );
    let decision = item(
        ItemKind::Decision,
        "Si ordinano i sei portatili",
        100..140,
        0.9,
    );
    let order = action("Ordinare i sei portatili", "Tommaso", 100..140, 0.6);
    let (items, _) = fold_twice(vec![requirement, decision, order]);
    let kinds: Vec<ItemKind> = items.iter().map(|i| i.kind).collect();
    assert!(kinds.contains(&ItemKind::Action), "{kinds:?}");
    assert!(kinds.len() >= 2, "{kinds:?}");
}

#[test]
fn a_short_name_two_people_share_is_nobody_s() {
    let ricci = action("Mandare il preventivo", "Marco Ricci", 100..130, 0.9);
    let bianchi = action("Mandare il preventivo", "Marco Bianchi", 300..330, 0.9);
    let marco = action("Mandare il preventivo", "Marco", 600..630, 0.95);
    let (items, folded) = fold_twice(vec![ricci.clone(), bianchi, marco.clone()]);
    assert_eq!(items.len(), 3);
    assert_eq!(folded.total(), 0);
    // With one Marco, the short name is his.
    let (items, _) = fold_twice(vec![ricci, marco]);
    assert_eq!(items.len(), 1);
}

#[test]
fn actions_of_two_owners_deadlines_or_states_stay() {
    let federico = action("Mandare il preventivo", "Federico", 100..130, 0.9);
    let sara = action("Mandare il preventivo", "Sara", 600..630, 0.9);
    let nobody = item(ItemKind::Action, "Mandare il preventivo", 700..730, 0.9);
    let (items, _) = fold_twice(vec![federico.clone(), sara, nobody]);
    assert_eq!(items.len(), 3, "two owners, or an owner and none");

    let mut monday = federico.clone();
    monday.due_on = Some("2026-12-07".into());
    let mut friday = action("Mandare il preventivo", "Federico", 600..630, 0.9);
    friday.due_on = Some("2026-12-11".into());
    let (items, _) = fold_twice(vec![monday, friday]);
    assert_eq!(items.len(), 2, "two deadlines");

    let mut done = action("Mandare il preventivo", "Federico", 600..630, 0.9);
    done.state = ItemState::Done;
    let (items, _) = fold_twice(vec![federico, done]);
    assert_eq!(items.len(), 2, "one done, one open");
}

#[test]
fn another_project_is_another_item_and_a_project_is_never_grafted() {
    let mut one = decision("Il pilota parte a gennaio", 100..130);
    one.project = Some("p1".into());
    let mut two = decision("Il pilota parte a gennaio", 800..830);
    two.project = Some("p2".into());
    let (items, _) = fold_twice(vec![one, two]);
    assert_eq!(items.len(), 2, "two projects");

    let detailed = decision("Il pilota parte a gennaio a Milano", 100..140);
    let mut recap = decision("Il pilota parte a gennaio", 800..830);
    recap.project = Some("p1".into());
    let (items, _) = fold_twice(vec![detailed, recap]);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].project, None);
}

#[test]
fn items_the_filter_rejected_are_left_as_they_are() {
    let kept = action("Mandare il preventivo", "Federico", 100..130, 0.9);
    let mut rejected = action("Mandare il preventivo", "Federico", 600..630, 0.95);
    rejected.verdict = Some(Verdict {
        keep: false,
        reason: "a wish".into(),
        confidence: 0.9,
    });
    let (items, folded) = fold_twice(vec![kept, rejected.clone()]);
    assert_eq!(items.len(), 2);
    assert_eq!(items[1], rejected);
    assert_eq!(folded.total(), 0);
}

/// Text with every run of white space made one space.
fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The items of a truth file of the evaluation set, optional ones included, placed where
/// their quote is in the source.
fn truth_items(truth: &Value, source: &str) -> Vec<(String, ProposedItem)> {
    let mut items = Vec::new();
    for (kind, name) in [
        (ItemKind::Decision, "decisions"),
        (ItemKind::Action, "actions"),
        (ItemKind::Requirement, "requirements"),
        (ItemKind::OpenQuestion, "open_questions"),
    ] {
        for (at, e) in truth["entities"][name]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let quote = squash(e["evidence"].as_str().unwrap());
            let start = source.find(&quote).expect("a verbatim quote");
            let mut proposed = item(kind, e["text"].as_str().unwrap(), 0..0, 0.9);
            proposed.evidence.quote = quote.clone();
            proposed.evidence.span = start..start + quote.len();
            proposed.owner = match e["owner"].as_str() {
                Some("Io") => Some(Owner::Me),
                Some(name) => Some(Owner::Named(name.into())),
                None => None,
            };
            proposed.due_on = match &e["due_on"] {
                Value::Array(values) => values.first().and_then(Value::as_str),
                other => other.as_str(),
            }
            .map(str::to_owned);
            if e["status"] == "closed" {
                proposed.state = ItemState::Done;
            }
            proposed.project = e["project"].as_str().map(str::to_owned);
            let id = e["id"]
                .as_str()
                .map_or_else(|| format!("{name}[{at}]"), str::to_owned);
            items.push((id, proposed));
        }
    }
    items
}

/// The ground truth of every source of the evaluation set, optional items included,
/// folded as a long source: no truth item is a copy of another, but the two the truth
/// accepts either way.
#[test]
fn the_ground_truth_never_folds_into_itself() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/curator/data");
    let mut folded_away = Vec::new();
    let mut paths: Vec<_> = std::fs::read_dir(data.join("truth"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    assert!(paths.len() >= 25);
    for path in paths {
        let truth: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let source =
            squash(&std::fs::read_to_string(data.join(truth["file"].as_str().unwrap())).unwrap());
        let items = truth_items(&truth, &source);
        let (left, _) = fold(items.iter().map(|(_, i)| i.clone()).collect(), LONG);
        for (id, item) in &items {
            if !left
                .iter()
                .any(|l| l.evidence == item.evidence && l.kind == item.kind)
            {
                folded_away.push(format!("{} {id}", truth["id"].as_str().unwrap()));
            }
        }
    }
    assert_eq!(folded_away, Vec::<String>::new());
}

/// Italian negative concord (#235): "non … nulla" and "senza … nulla" negate one word, as
/// the English "not … anything" does; a reversal stays a reversal.
#[test]
fn a_negation_repeated_in_its_clause_negates_nothing_new() {
    let facts = |text: &str| {
        Facts::new(
            ItemKind::Requirement,
            text,
            None,
            None,
            false,
            None,
            0..1,
            text,
            0,
        )
    };
    for (a, b) in [
        (
            "Il cassiere non deve digitare nulla per applicare il coupon",
            "Il cassiere scansiona il codice, senza digitare nulla",
        ),
        (
            "Il cassiere non deve digitare nulla",
            "Alla cassa il cassiere non deve digitare nulla: deve solo scansionare il codice",
        ),
    ] {
        assert!(compatible_in_concord(&facts(a), &facts(b)), "{a} / {b}");
        // The fold, which no model checks, keeps the strict reading.
        assert!(!compatible(&facts(a), &facts(b)), "{a} / {b}");
    }
    for (a, b) in [
        (
            "Usiamo Postgres per il portale",
            "Non usiamo Postgres per il portale",
        ),
        ("Non usiamo Postgres ma MySQL", "Usiamo Postgres, non MySQL"),
        (
            "Il testo è a 18 punti solo nell'onboarding",
            "Il testo è a 18 punti non solo nell'onboarding",
        ),
        (
            "Non si cambia mai il fornitore",
            "Non si cambia il fornitore, mai la data",
        ),
    ] {
        assert!(!compatible(&facts(a), &facts(b)), "{a} / {b}");
        assert!(!compatible_in_concord(&facts(a), &facts(b)), "{a} / {b}");
    }
}

/// The fold, with no model, never reads a repeated negation as a copy (#235, third
/// review): a negation of another object stays another fact.
#[test]
fn the_fold_keeps_a_repeated_negation_apart() {
    let facts = |text: &str, order: usize| {
        Facts::new(
            ItemKind::Decision,
            text,
            None,
            None,
            false,
            None,
            order * 100..order * 100 + 50,
            text,
            order,
        )
    };
    for (earlier, later) in [
        (
            "Non serve nessuna modifica al contratto",
            "Non serve il contratto",
        ),
        (
            "Non facciamo nessun test sul portale",
            "Non facciamo il portale",
        ),
    ] {
        let (a, b) = (facts(earlier, 0), facts(later, 1));
        assert!(!covers(&a, &b), "{earlier} / {later}");
        assert!(!same_fact(&a, &b), "{earlier} / {later}");
    }
}
