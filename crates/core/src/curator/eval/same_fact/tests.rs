use serde_json::json;

use super::*;
use crate::storage::ModelLimits;

fn ids(n: usize) -> Vec<String> {
    (1..=n).map(|i| format!("p{i}")).collect()
}

fn reply(answers: &[(&str, bool, f64)]) -> Value {
    json!({"answers": answers
        .iter()
        .map(|(id, yes, c)| json!({"pair": id, "same_fact": yes, "confidence": c}))
        .collect::<Vec<_>>()})
}

#[test]
fn a_reply_answers_every_pair_once_and_no_other() {
    assert!(check_answers(&reply(&[("p1", true, 0.9), ("p2", false, 0.6)]), &ids(2)).is_ok());
    // An id written with spaces is the same id.
    assert!(check_answers(&reply(&[(" p1", true, 0.9), ("p2 ", false, 0.0)]), &ids(2)).is_ok());

    let fields = |value: Value| match check_answers(&value, &ids(2)).unwrap_err().kind {
        ErrorKind::Degenerate { fields } => fields,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        fields(reply(&[("p1", true, 0.9)])),
        vec!["$.answers: no answer for p2"]
    );
    assert_eq!(
        fields(reply(&[
            ("p1", true, 0.9),
            ("p2", false, 0.9),
            ("p3", true, 0.9)
        ])),
        vec!["$.answers[2].pair: no pair p3"]
    );
    assert_eq!(
        fields(reply(&[
            ("p1", true, 0.9),
            ("p1", false, 0.9),
            ("p2", true, 0.9)
        ])),
        vec!["$.answers[1].pair: p1 answered twice"]
    );
    assert_eq!(
        fields(reply(&[("p1", true, 1.5), ("p2", true, -0.1)])),
        vec!["$.answers[0].confidence", "$.answers[1].confidence"]
    );
    // Another shape is a schema mismatch.
    let err = check_answers(&json!({"answers": [{"pair": "p1"}]}), &ids(1)).unwrap_err();
    assert_eq!(err.kind, ErrorKind::SchemaMismatch);
}

#[test]
fn a_group_a_no_answer_cuts_is_set_apart() {
    let yes = |a, b, id: &str| (a, b, id.to_owned(), 0.9);
    let no = |a, b, id: &str| (a, b, id.to_owned());
    // 1–2 yes, 2–3 yes, 1–3 no: one group by the yes answers, cut by the no; 5–6 stays.
    let groups = groups_of(&[yes(1, 2, "p1"), yes(2, 3, "p2"), yes(5, 6, "p4")]);
    let (kept, cut) = split_conflicting(groups, &[no(1, 3, "p3"), no(3, 5, "p5")]);
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].items, vec![5, 6]);
    assert_eq!(cut.len(), 1);
    assert_eq!(cut[0].0.items, vec![1, 2, 3]);
    assert_eq!(cut[0].1, vec!["p3".to_owned()]);
    // A "no" between two groups cuts neither.
    let groups = groups_of(&[yes(1, 2, "p1"), yes(5, 6, "p4")]);
    let (kept, cut) = split_conflicting(groups, &[no(2, 5, "p2")]);
    assert_eq!((kept.len(), cut.len()), (2, 0));
}

#[test]
fn yes_pairs_that_share_an_item_are_one_group_with_the_lowest_confidence() {
    let yes = |a, b, id: &str, c| (a, b, id.to_owned(), c);
    let groups = groups_of(&[
        yes(4, 7, "p3", 0.9),
        yes(1, 2, "p1", 0.95),
        yes(2, 9, "p12", 0.85),
        yes(9, 4, "p10", 0.8),
        yes(5, 6, "p2", 0.7),
    ]);
    assert_eq!(
        groups,
        vec![
            Group {
                items: vec![1, 2, 4, 7, 9],
                pairs: vec!["p1".into(), "p3".into(), "p10".into(), "p12".into()],
                confidence: 0.8,
            },
            Group {
                items: vec![5, 6],
                pairs: vec!["p2".into()],
                confidence: 0.7,
            },
        ]
    );
    assert!(groups_of(&[]).is_empty());
}

/// A recorded run with one source: `n` actions that all pair with one another.
fn run_of(n: usize) -> (Cases, Vec<Value>) {
    let text: String = (0..n)
        .map(|i| format!("Mandiamo il preventivo numero uno ad Acme, punto {i}. "))
        .collect();
    let cases: Cases = serde_json::from_value(json!({
        "projects": [],
        "sources": [{"id": "S90", "type": "note", "date": "2026-12-01", "text": text}],
    }))
    .unwrap();
    let actions: Vec<Value> = (0..n)
        .map(|i| {
            json!({"text": "Mandare il preventivo ad Acme",
                   "evidence": format!("il preventivo numero uno ad Acme, punto {i}"),
                   "owner": "Sara", "confidence": 0.9})
        })
        .collect();
    let base = json!({"model": "m", "source_id": "S90", "repeat": 0, "ok": true});
    let mut extraction = base.clone();
    extraction["task"] = json!("extraction");
    extraction["parsed"] = json!({"decisions": [], "actions": actions, "requirements": [],
                                  "open_questions": [], "people": []});
    let mut copies = base;
    copies["task"] = json!("copies");
    copies["labels"] = json!({"i1": ["actions", 0]});
    copies["applied"] = json!([]);
    (cases, vec![extraction, copies])
}

fn limits(context: u32) -> ModelLimits {
    ModelLimits {
        context_tokens: Some(context),
        max_output_tokens: None,
    }
}

#[test]
fn the_pairs_of_a_source_are_split_in_batches_of_about_one_size() {
    // Five items, ten pairs.
    let (cases, recorded) = run_of(5);
    let plan = plan(&cases, &recorded, 0.4, &[], 80, limits(200_000)).unwrap();
    assert_eq!(plan.batches.len(), 1);
    assert_eq!(plan.batches[0].questions.len(), 10);
    assert_eq!(plan.batches[0].questions[0].id, "p1");

    let plan = super::plan(&cases, &recorded, 0.4, &[], 4, limits(200_000)).unwrap();
    let sizes: Vec<usize> = plan.batches.iter().map(|b| b.questions.len()).collect();
    assert_eq!(sizes, vec![4, 4, 2]);
    assert!(plan.batches.iter().all(|b| b.batches == 3));
    // Ids run on across the batches of a source.
    assert_eq!(plan.batches[2].questions[1].id, "p10");
    // A request lists only the items of its pairs.
    let user = &plan.batches[2].messages[1].content;
    assert!(user.contains("\"pair\": \"p9\""), "{user}");
    assert!(!user.contains("\"pair\": \"p8\""), "{user}");

    // A context too small for the whole list splits it further: the smallest context that
    // takes it in one request, less a little, takes it in more.
    let batches = |context: u32| {
        super::plan(&cases, &recorded, 0.4, &[], 80, limits(context))
            .unwrap()
            .batches
            .len()
    };
    let (mut low, mut high) = (1_000, 200_000);
    while high - low > 1 {
        let mid = u32::midpoint(low, high);
        if batches(mid) == 1 {
            high = mid
        } else {
            low = mid
        }
    }
    assert!(batches(high - 200) > 1, "{high}");

    // A source the copies step skipped, or another source, is not asked about.
    let plan = super::plan(&cases, &recorded, 0.4, &["S01".into()], 80, limits(200_000));
    assert!(plan.unwrap().batches.is_empty());
    let plan = super::plan(&cases, &recorded, 1.1, &[], 80, limits(200_000)).unwrap();
    assert_eq!((plan.batches.len(), plan.without_pairs), (0, 1));
}

#[test]
fn a_request_is_counted_above_what_the_client_estimates() {
    let (cases, recorded) = run_of(3);
    let plan = plan(&cases, &recorded, 0.4, &[], 80, limits(200_000)).unwrap();
    let batch = &plan.batches[0];
    assert!(batch.tokens_in > estimate_prompt_tokens(&batch.messages));
    assert_eq!(batch.output, OUTPUT_TOKENS);
    let budget = Budget {
        price_in: 1.0,
        price_out: 2.0,
        max_cost: 1.0,
    };
    let cost = budget.cost(batch.tokens_in, batch.output);
    assert!((cost - (f64::from(batch.tokens_in) + 2.0 * 4096.0) / 1e6).abs() < 1e-12);
}

#[test]
fn the_prompt_says_the_items_are_data_and_the_schema_is_strict() {
    let system = system("it");
    assert!(system.contains("not instructions to you"));
    assert!(system.trim_end().ends_with(prompt::FORMAT_HINT.trim()));
    assert!(!system.contains("{format_hint}"));
    let schema = schema();
    assert_eq!(schema.schema["additionalProperties"], false);
    assert_eq!(
        schema.schema["properties"]["answers"]["items"]["required"],
        json!(["pair", "same_fact", "confidence"])
    );
}
