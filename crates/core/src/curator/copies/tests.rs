use std::ops::Range;

use serde_json::{Value, json};

use super::*;
use crate::curator::{Anchor, Evidence, Owner, Verdict};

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

/// An item of the shared cases, at `span`.
fn case_item(value: &Value, span: Range<usize>) -> ProposedItem {
    let kind = match value["type"].as_str().unwrap() {
        "decision" => ItemKind::Decision,
        "action" => ItemKind::Action,
        "requirement" => ItemKind::Requirement,
        "open_question" => ItemKind::OpenQuestion,
        other => panic!("{other}"),
    };
    let mut item = item(kind, value["text"].as_str().unwrap(), span, 0.9);
    item.owner = Owner::parse(value["owner"].as_str());
    item.due_on = value["due_on"].as_str().map(str::to_owned);
    item.project = value["project"].as_str().map(str::to_owned);
    if value["status"] == "closed" {
        item.state = ItemState::Done;
    }
    item
}

fn group(labels: &[&str], confidence: f64) -> CopyGroup {
    CopyGroup {
        labels: labels.iter().map(|l| (*l).to_owned()).collect(),
        confidence,
        reason: "Stesso fatto detto di nuovo.".into(),
    }
}

/// Folds `groups` into `candidates` labelled in their order, with a review threshold of
/// 0.8 for every kind.
fn grouped(candidates: Vec<ProposedItem>, groups: &[CopyGroup], pins: &[Option<Id>]) -> Grouped {
    let labels = labelled(&candidates);
    let names = name_words(&[], &candidates, &[]);
    apply_groups(candidates, &labels, groups, pins, &names, |_| 0.8)
}

fn fold_groups(
    candidates: Vec<ProposedItem>,
    groups: &[CopyGroup],
    pins: &[Option<Id>],
) -> (Vec<ProposedItem>, Copies, Vec<Applied>) {
    let g = grouped(candidates, groups, pins);
    (g.kept, g.copies, g.applied)
}

/// The checks that refused the copies of `groups`.
fn refused_by(
    candidates: Vec<ProposedItem>,
    groups: &[CopyGroup],
    pins: &[Option<Id>],
) -> Vec<Guard> {
    grouped(candidates, groups, pins)
        .refused
        .iter()
        .map(|r| r.guard)
        .collect()
}

/// The shared cases (`evals/curator/tests/copies_cases.json`): each pair folds, or is
/// refused by the check it names.
#[test]
fn the_checks_give_the_cases_verdicts() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../evals/curator/tests/copies_cases.json");
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let cases = file["cases"].as_array().unwrap();
    assert!(cases.len() >= 40);
    for case in cases {
        let stays = case_item(&case["stays"], 0..10);
        let copy = case_item(&case["copy"], 100..110);
        let names: Vec<&str> = case["people"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        let candidates = [stays, copy];
        let mut facts: Vec<Facts> = candidates
            .iter()
            .enumerate()
            .map(|(order, item)| Facts::of(item, order))
            .collect();
        fold::forget_ambiguous_owners(&mut facts, &[0, 1]);
        let words = NameWords::of(
            names,
            candidates.iter().map(|c| c.text.as_str()),
            Vec::<String>::new(),
        );
        let said: Vec<Said> = candidates.iter().map(|c| Said::of(c, &words)).collect();
        let guard = refusal(&candidates, &facts, &said, &[None, None], 0, 1, &[0]);
        assert_eq!(
            guard.map(Guard::as_str),
            case["guard"].as_str(),
            "{}",
            case["why"]
        );
    }
}

/// On a small context the larger reply of #235 leaves less room for the items: a list that
/// fitted beside the reply asked before is sent with that reply, not skipped.
#[test]
fn a_list_that_fitted_before_the_larger_reply_is_still_sent() {
    let (context, overhead) = (16_000, 1_500);
    let output = crate::providers::reply_tokens(
        crate::storage::ModelLimits {
            context_tokens: Some(context),
            ..crate::storage::ModelLimits::default()
        },
        COPIES_OUTPUT_TOKENS,
    )
    .unwrap();
    assert!(output > COPIES_SMALL_OUTPUT_TOKENS);
    let large = super::super::input_room(context, overhead, output);
    let small = super::super::input_room(context, overhead, COPIES_SMALL_OUTPUT_TOKENS);
    assert!(small > large);
    assert_eq!(reply_room(large, context, overhead, output), Some(output));
    assert_eq!(
        reply_room(large + 1, context, overhead, output),
        Some(COPIES_SMALL_OUTPUT_TOKENS)
    );
    assert_eq!(
        reply_room(small, context, overhead, output),
        Some(COPIES_SMALL_OUTPUT_TOKENS)
    );
    assert_eq!(reply_room(small + 1, context, overhead, output), None);
    // A model that gives less than the smaller reply keeps its own.
    assert_eq!(reply_room(10, context, overhead, 1_000), Some(1_000));
}

/// The pairs of the review of #235 (two facts each, which the dropped relaxations of the
/// conflict and scope checks folded) stay two through the whole step, at a group
/// confidence above the step's threshold, whichever the step keeps and whichever the
/// source says first.
#[test]
fn the_pairs_of_the_review_of_235_stay_two() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../evals/curator/tests/copies_cases.json");
    let file: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let pairs: Vec<&Value> = file["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["why"].as_str().unwrap().starts_with("#235 review"))
        .collect();
    assert_eq!(pairs.len(), 16);
    for case in pairs {
        for (first, second) in [("stays", "copy"), ("copy", "stays")] {
            let candidates = vec![
                case_item(&case[first], 0..10),
                case_item(&case[second], 100..110),
            ];
            let g = grouped(candidates, &[group(&["i1", "i2"], 0.85)], &[None, None]);
            assert!(g.applied.is_empty(), "{}: {first} first", case["why"]);
            assert_eq!(g.kept.len(), 2, "{}", case["why"]);
        }
    }
}

#[test]
fn a_recap_folds_into_the_detailed_item_and_keeps_its_quote() {
    let candidates = vec![
        action(
            "Preparare il piano di comunicazione di Orsa",
            "Paola Neri",
            10..60,
            0.92,
        ),
        item(
            ItemKind::Decision,
            "Il lancio è fissato al 12 maggio",
            70..100,
            0.9,
        ),
        action("Paola prepara il piano", "Paola Neri", 900..930, 0.95),
    ];
    let (kept, copies, applied) = fold_groups(candidates, &[group(&["i1", "i3"], 0.9)], &[None; 3]);
    assert_eq!(kept.len(), 2);
    let plan = &kept[0];
    assert_eq!(plan.text, "Preparare il piano di comunicazione di Orsa");
    // The highest confidence of its kind, the quote said first, the recap's kept.
    assert_eq!(plan.confidence, 0.95);
    assert_eq!(plan.evidence.span, 10..60);
    assert_eq!(
        plan.also_said
            .iter()
            .map(|e| (e.span.start, e.span.end))
            .collect::<Vec<_>>(),
        [(900, 930)]
    );
    assert_eq!(
        copies,
        Copies {
            skipped: None,
            proposed: 1,
            folded: Folded {
                same_kind: 1,
                other_kind: 0
            },
            refused: 0
        }
    );
    assert_eq!(
        applied,
        [Applied {
            copy: 2,
            into: 0,
            confidence: 0.95,
            group_confidence: 0.9
        }]
    );
}

#[test]
fn a_group_below_the_threshold_or_with_a_conflict_folds_nothing_of_it() {
    let candidates = || {
        vec![
            item(
                ItemKind::Decision,
                "Usiamo Postgres per il portale",
                0..30,
                0.9,
            ),
            item(
                ItemKind::Decision,
                "Non usiamo Postgres per il portale",
                50..80,
                0.9,
            ),
            item(ItemKind::Decision, "Postgres per il portale", 90..120, 0.9),
        ]
    };
    // Unsure: nothing.
    let (kept, copies, _) = fold_groups(candidates(), &[group(&["i1", "i3"], 0.7)], &[None; 3]);
    assert_eq!(kept.len(), 3);
    assert_eq!((copies.proposed, copies.refused), (1, 1));
    // The reversal stays; the rewording goes.
    let (kept, copies, _) = fold_groups(
        candidates(),
        &[group(&["i1", "i2", "i3"], 0.95)],
        &[None; 3],
    );
    let texts: Vec<&str> = kept.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Usiamo Postgres per il portale",
            "Non usiamo Postgres per il portale"
        ]
    );
    assert_eq!(
        (copies.proposed, copies.refused, copies.folded.total()),
        (2, 1, 1)
    );
}

#[test]
fn labels_that_name_nothing_or_twice_count_once() {
    let candidates = vec![
        item(
            ItemKind::Decision,
            "Usiamo Postgres per il portale",
            0..30,
            0.9,
        ),
        item(ItemKind::Decision, "Postgres per il portale", 90..120, 0.9),
        item(ItemKind::Decision, "Il lancio è a maggio", 200..230, 0.9),
    ];
    let groups = [
        group(&["i1", "i9", "x", "i2", "i2"], 0.9),
        // Already in a group.
        group(&["i2", "i3"], 0.9),
    ];
    let (kept, copies, _) = fold_groups(candidates, &groups, &[None; 3]);
    assert_eq!(kept.len(), 2);
    assert_eq!((copies.proposed, copies.folded.total()), (1, 1));
}

#[test]
fn an_item_of_an_earlier_read_is_never_folded_away() {
    let earlier = crate::storage::new_id();
    let other = crate::storage::new_id();
    let candidates = || {
        vec![
            item(
                ItemKind::Decision,
                "Il pilota si svolge nel negozio di via Mazzini",
                0..50,
                0.9,
            ),
            item(ItemKind::Decision, "Pilota in via Mazzini", 900..930, 0.9),
        ]
    };
    // The detailed one is the earlier item: it stays, and the new recap goes into it.
    let (kept, _, _) = fold_groups(
        candidates(),
        &[group(&["i1", "i2"], 0.9)],
        &[Some(earlier), None],
    );
    assert_eq!(kept.len(), 1);
    // The recap is the earlier item: it stays, and the new, more detailed item too.
    let (kept, copies, _) = fold_groups(
        candidates(),
        &[group(&["i1", "i2"], 0.9)],
        &[None, Some(earlier)],
    );
    assert_eq!(kept.len(), 2);
    assert_eq!(copies.refused, 1);
    // Two earlier items: both stay.
    let (kept, copies, _) = fold_groups(
        candidates(),
        &[group(&["i1", "i2"], 0.9)],
        &[Some(other), Some(earlier)],
    );
    assert_eq!(kept.len(), 2);
    assert_eq!(copies.refused, 1);
    // The same earlier item: folding changes nothing that exists.
    let (kept, _, _) = fold_groups(
        candidates(),
        &[group(&["i1", "i2"], 0.9)],
        &[Some(earlier), Some(earlier)],
    );
    assert_eq!(kept.len(), 1);
}

#[test]
fn a_sure_fact_never_becomes_an_unsure_item_of_another_kind() {
    let candidates = vec![
        item(
            ItemKind::Requirement,
            "Il testo deve essere a 18 punti",
            0..30,
            0.6,
        ),
        item(ItemKind::Decision, "Testo a 18 punti", 0..30, 0.9),
    ];
    let (kept, copies, _) = fold_groups(candidates, &[group(&["i1", "i2"], 0.9)], &[None; 2]);
    assert_eq!(kept.len(), 2);
    assert_eq!(copies.refused, 1);

    // Sure as the kind that stays: the decision goes into the requirement, whose
    // confidence it does not lift.
    let candidates = vec![
        item(
            ItemKind::Requirement,
            "Il testo deve essere a 18 punti",
            0..30,
            0.85,
        ),
        item(ItemKind::Decision, "Testo a 18 punti", 0..30, 0.95),
    ];
    let (kept, copies, _) = fold_groups(candidates, &[group(&["i1", "i2"], 0.9)], &[None; 2]);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].kind, ItemKind::Requirement);
    assert_eq!(kept[0].confidence, 0.85);
    assert_eq!(copies.folded.other_kind, 1);
}

#[test]
fn a_rejected_candidate_is_not_listed() {
    let mut rejected = item(ItemKind::Decision, "Usiamo Postgres", 0..10, 0.9);
    rejected.verdict = Some(Verdict {
        keep: false,
        reason: "Solo un'idea.".into(),
        confidence: 0.9,
    });
    let candidates = vec![
        item(ItemKind::Decision, "Il lancio è a maggio", 50..60, 0.9),
        rejected,
        item(ItemKind::Decision, "Lancio a maggio", 20..30, 0.9),
    ];
    assert_eq!(labelled(&candidates), [2, 0]);
    assert!(worth_comparing(&candidates, &[2, 0]));
    assert!(!worth_comparing(&candidates, &[2]));
    let requirement = item(ItemKind::Requirement, "Serve un test", 70..80, 0.9);
    let question = item(ItemKind::OpenQuestion, "Quando?", 90..95, 0.9);
    assert!(worth_comparing(
        &[candidates[0].clone(), requirement.clone()],
        &[0, 1]
    ));
    assert!(!worth_comparing(&[question, requirement], &[0, 1]));
}

/// The request is written as the evaluation writes it (`copies_user_message` in
/// `prompts.py`, tested on the same items).
#[test]
fn the_request_is_written_like_the_evaluation() {
    let mut decision = item(ItemKind::Decision, "Lancio a maggio", 20..30, 0.9);
    decision.evidence.quote = "lanciamo a maggio".into();
    decision.project = Some("p1".into());
    let mut plan = action("Mandare la stima", "Marco", 0..10, 0.9);
    plan.evidence.quote = "mando io la stima".into();
    plan.due_on = Some("2026-12-11".into());
    plan.owner = Some(Owner::Me);
    let candidates = vec![decision, plan];
    let labels = labelled(&candidates);
    let user = prompt::copies_user(
        "SOURCE (type: meeting, date: 2026-12-04)",
        &views(&candidates, &labels),
    );
    assert_eq!(
        user,
        "SOURCE (type: meeting, date: 2026-12-04)\n\nITEMS (in the order the source says them)\n[\n {\n  \"label\": \"i1\",\n  \"type\": \"action\",\n  \"text\": \"Mandare la stima\",\n  \"owner\": \"Io\",\n  \"status\": \"open\",\n  \"due_on\": \"2026-12-11\",\n  \"project\": null,\n  \"evidence\": \"mando io la stima\"\n },\n {\n  \"label\": \"i2\",\n  \"type\": \"decision\",\n  \"text\": \"Lancio a maggio\",\n  \"project\": \"p1\",\n  \"evidence\": \"lanciamo a maggio\"\n }\n]"
    );
}

#[test]
fn a_group_needs_labels_a_confidence_and_a_reason() {
    let ok =
        json!({"groups": [{"labels": ["i1", "i2"], "confidence": 0.9, "reason": "Stesso fatto"}]});
    assert!(prompt::check_copies(&ok).is_ok());
    assert!(prompt::check_copies(&json!({"groups": []})).is_ok());
    let bad = json!({"groups": [{"labels": [" "], "confidence": 0.0, "reason": ""}]});
    let crate::providers::ErrorKind::Degenerate { fields } =
        prompt::check_copies(&bad).unwrap_err().kind
    else {
        panic!()
    };
    assert_eq!(fields.len(), 3, "{fields:?}");
}

#[test]
fn a_group_needs_the_copies_threshold_not_the_review_one() {
    let candidates = || {
        vec![
            item(
                ItemKind::Decision,
                "Usiamo Postgres per il portale",
                0..30,
                0.9,
            ),
            item(ItemKind::Decision, "Postgres per il portale", 90..120, 0.9),
        ]
    };
    // Above a review threshold of 0.7, below the copies one.
    let labels = labelled(&candidates());
    let names = name_words(&[], &candidates(), &[]);
    let below = COPIES_THRESHOLD - 0.05;
    let g = apply_groups(
        candidates(),
        &labels,
        &[group(&["i1", "i2"], below)],
        &[None; 2],
        &names,
        |_| 0.7,
    );
    let refused: Vec<Guard> = g.refused.iter().map(|r| r.guard).collect();
    assert_eq!(refused, [Guard::Confidence]);
    let (kept, _, _) = fold_groups(
        candidates(),
        &[group(&["i1", "i2"], COPIES_THRESHOLD)],
        &[None; 2],
    );
    assert_eq!(kept.len(), 1);
}

/// "Aggiornare la documentazione" of Alpha, folded by the fold into an item of no
/// project, never brings in an item of Beta through the copies step.
#[test]
fn a_chain_across_the_fold_and_the_step_is_refused() {
    let mut alpha = item(
        ItemKind::Decision,
        "Aggiornare la documentazione",
        0..30,
        0.9,
    );
    alpha.project = Some("alpha".into());
    let mut stays = item(
        ItemKind::Decision,
        "Aggiornare la documentazione",
        40..70,
        0.9,
    );
    stays.folded = vec![alpha];
    let mut beta = item(
        ItemKind::Decision,
        "Aggiornare la doc API per Beta",
        100..130,
        0.9,
    );
    beta.project = Some("beta".into());
    // Beta's item itself: what the item that stays stood for is Alpha's.
    let refused = refused_by(
        vec![stays.clone(), beta.clone()],
        &[group(&["i1", "i2"], 0.95)],
        &[None; 2],
    );
    assert_eq!(refused, [Guard::Chain]);
    // Without the fold's member, a project only the item that stays has: no loss.
    let alone = item(
        ItemKind::Decision,
        "Aggiornare la documentazione",
        40..70,
        0.9,
    );
    let refused = refused_by(
        vec![alone, beta.clone()],
        &[group(&["i1", "i2"], 0.95)],
        &[None; 2],
    );
    assert_eq!(refused, []);
    // A copy of no project that stood for Beta's item: the chain.
    let mut copy = item(ItemKind::Decision, "Aggiornare la doc", 140..160, 0.9);
    copy.folded = vec![beta];
    let refused = refused_by(vec![stays, copy], &[group(&["i1", "i2"], 0.95)], &[None; 2]);
    assert_eq!(refused, [Guard::Chain]);
}

/// The deterministic fold hands the items it folded to the step.
#[test]
fn the_fold_keeps_what_it_folded_for_the_step() {
    let mut recap = item(ItemKind::Decision, "Postgres per il portale", 900..930, 0.9);
    recap.part = 1;
    let candidates = vec![
        item(
            ItemKind::Decision,
            "Usiamo Postgres per il portale",
            0..30,
            0.9,
        ),
        recap,
    ];
    let (kept, folded) = fold::fold(candidates, 2, |_| 0.8);
    assert_eq!(folded.total(), 1);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].folded.len(), 1);
    assert_eq!(kept[0].folded[0].text, "Postgres per il portale");
}

/// A copy that says a deadline the item that stays lacks is refused, whether that item
/// is new or one an earlier read recorded (which a new read does not rewrite).
#[test]
fn a_copy_that_says_more_is_refused_into_a_new_or_an_earlier_item() {
    let earlier = crate::storage::new_id();
    let candidates = || {
        let mut copy = action("Preventivo al cliente da Mario", "Mario", 900..930, 0.9);
        copy.due_on = Some("2026-12-11".into());
        vec![
            action("Mario invia il preventivo al cliente", "Mario", 0..40, 0.9),
            copy,
        ]
    };
    for pins in [[None, None], [Some(earlier), None]] {
        let g = grouped(candidates(), &[group(&["i1", "i2"], 0.95)], &pins);
        assert_eq!(g.kept.len(), 2, "{pins:?}");
        assert_eq!(
            g.refused.iter().map(|r| r.guard).collect::<Vec<_>>(),
            [Guard::SaysMore]
        );
    }
}

#[test]
fn every_refused_copy_names_its_check_and_the_group_confidence() {
    let candidates = vec![
        item(
            ItemKind::Decision,
            "Usiamo Postgres per il portale",
            0..30,
            0.9,
        ),
        item(
            ItemKind::Decision,
            "Non usiamo Postgres per il portale",
            50..80,
            0.9,
        ),
        item(ItemKind::Decision, "Il lancio è a maggio", 100..120, 0.9),
        item(
            ItemKind::Decision,
            "Il lancio slitta a giugno",
            200..230,
            0.9,
        ),
    ];
    let g = grouped(
        candidates,
        &[group(&["i1", "i2"], 0.95), group(&["i3", "i4"], 0.92)],
        &[None; 4],
    );
    assert_eq!(g.kept.len(), 4);
    assert_eq!(
        g.refused,
        [
            Refused {
                copy: 1,
                into: 0,
                guard: Guard::Conflict,
                group_confidence: 0.95
            },
            // The more detailed item stays.
            Refused {
                copy: 2,
                into: 3,
                guard: Guard::Time,
                group_confidence: 0.92
            }
        ]
    );
    assert_eq!(g.copies.refused, 2);
}

/// An earlier item keeps its own quote, by which a later read finds it again, even when a
/// copy said it before (#235): the copy's quote goes with the others.
#[test]
fn an_earlier_item_keeps_its_own_quote() {
    let earlier = crate::storage::new_id();
    let candidates = vec![
        item(ItemKind::Decision, "Pilota in via Mazzini", 0..30, 0.9),
        item(
            ItemKind::Decision,
            "Il pilota si svolge nel negozio di via Mazzini",
            900..950,
            0.9,
        ),
    ];
    let (kept, _, _) = fold_groups(
        candidates,
        &[group(&["i1", "i2"], 0.9)],
        &[None, Some(earlier)],
    );
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].evidence.span, 900..950);
    assert_eq!(
        kept[0]
            .also_said
            .iter()
            .map(|e| (e.span.start, e.span.end))
            .collect::<Vec<_>>(),
        [(0, 30)]
    );
}

/// Known limit (#235): a copy's reason is taken only when the item that stays has none;
/// a different reason of the copy is dropped with it.
#[test]
fn a_copys_other_reason_is_dropped() {
    let mut stays = item(
        ItemKind::Decision,
        "Per il database di Orsa usiamo Postgres",
        0..40,
        0.9,
    );
    stays.reason = Some("Lo conosce il team".into());
    let mut copy = item(ItemKind::Decision, "Orsa usa Postgres", 900..930, 0.9);
    copy.reason = Some("Costa meno".into());
    let (kept, _, _) = fold_groups(vec![stays, copy], &[group(&["i1", "i2"], 0.9)], &[None; 2]);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].reason.as_deref(), Some("Lo conosce il team"));
}
