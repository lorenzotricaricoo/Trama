//! The page cases of the evaluation, run through the writer.

use super::*;

// --- The evaluation's page cases ---

fn page_cases_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/curator/data/pages")
}

/// A fake writer that answers from the ground truth: one sentence per fact the truth
/// says the section must cite, plus an uncited sentence and a citation from another
/// section, which the writer must drop.
fn truth_reply(request: &Recorded, cases: &[Value]) -> Value {
    let input = request_input(request);
    let name = input["page"]["name"].as_str().unwrap();
    let case = cases
        .iter()
        .find(|c| c["input"]["page"]["name"] == name)
        .expect("a case for the page");
    // The request carries labels: map them back through the order of the facts.
    let sections: Vec<Value> = input["sections"]
        .as_array()
        .unwrap()
        .iter()
        .zip(case["input"]["sections"].as_array().unwrap())
        .map(|(asked, truth)| {
            let mut sentences = Vec::new();
            for (labelled, fact) in asked["facts"]
                .as_array()
                .unwrap()
                .iter()
                .zip(truth["facts"].as_array().unwrap())
            {
                let id = fact["id"].as_str().unwrap();
                if case["truth"]["must_cite"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|m| m == id)
                {
                    sentences.push(json!({"text": fact["text"], "citations": [labelled["id"]]}));
                }
            }
            sentences
                .push(json!({"text": "Una frase senza alcuna fonte citata.", "citations": []}));
            json!({"key": asked["key"], "sentences": sentences})
        })
        .collect();
    json!({"sections": sections})
}

#[test]
fn the_page_cases_of_the_evaluation_run_through_the_writer() {
    let dir = page_cases_dir();
    let cases = pages::eval::load_cases(&dir).unwrap();
    assert!(cases.len() >= 6, "{} cases", cases.len());
    let raw: Vec<Value> = cases
        .iter()
        .map(|c| {
            let text = std::fs::read_to_string(dir.join(format!("{}.json", c.id))).unwrap();
            serde_json::from_str(&text).unwrap()
        })
        .collect();
    let server = MockServer::start_with(move |request| chat(&truth_reply(request, &raw)));
    let setup = Setup::new(&server, true);
    let client = providers::task_client(
        &setup.lib(),
        setup.secrets.as_ref(),
        ModelTask::PageWriting,
        config(),
    )
    .unwrap();
    let out = match std::env::var_os("TRAMA_PAGE_EVAL_OUT") {
        Some(dir) => PathBuf::from(dir),
        None => TempDir::new().unwrap().keep(),
    };
    let _ = std::fs::remove_file(out.join("calls.jsonl"));
    let failed = pages::eval::run(&cases, &client, "rust-fake", 1, &out).unwrap();
    assert_eq!(failed, 0);
    let text = std::fs::read_to_string(out.join("calls.jsonl")).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), cases.len());
    for line in &lines {
        assert_eq!(line["ok"], true, "{line}");
        assert!(line["dropped"].as_u64().unwrap() >= 1, "{line}");
        for section in line["parsed"]["sections"].as_array().unwrap() {
            for sentence in section["sentences"].as_array().unwrap() {
                assert!(!sentence["citations"].as_array().unwrap().is_empty());
            }
        }
    }
}
