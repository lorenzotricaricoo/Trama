//! The curator's assignment, extraction and filter against a mock provider on localhost.
//! Synthetic data only: the evaluation set of `evals/curator/` and made-up meetings and
//! notes. No real provider is called.

mod common;

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use common::http::{MockServer, Recorded, Reply};
use common::llm::{MODEL, chat_reply, config, context_window, message, mock_provider, step};
use common::{ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::curator::eval::{self, CaseKnown, CaseLinking, CaseProject, CaseSource, Cases};
use trama_core::curator::{
    self, Anchor, KnownProject, Owner, PROMPT_VERSION, SourceText, SourceType,
};
use trama_core::providers::{self, MemorySecrets, RetryPolicy, TaskModelClient};
use trama_core::storage::*;

const KEY: &str = "sk-test-curator-0123";

/// A library whose extraction task uses `MODEL` on the mock server, and its client.
fn configured(server: &MockServer, context: u32) -> (TempDir, Library, TaskModelClient) {
    let (dir, _clock, mut library) = library();
    let secrets = Arc::new(MemorySecrets::new());
    let provider = mock_provider(
        &mut library,
        &secrets,
        server,
        KEY,
        &[MODEL],
        context_window(context),
    );
    library
        .set_task_model(ModelTask::Extraction, provider.id, MODEL)
        .unwrap();
    let client =
        providers::task_client(&library, secrets.as_ref(), ModelTask::Extraction, config())
            .unwrap();
    (dir, library, client)
}

/// A chat completion with `content` as JSON. Not the shared `llm::chat`: this file's
/// replies name `MODEL` and report their own token counts (500 in, 100 out).
fn chat(content: &Value) -> Reply {
    chat_finished(content, "stop")
}

fn chat_finished(content: &Value, finish_reason: &str) -> Reply {
    chat_reply(MODEL, &content.to_string(), finish_reason, 500, 100)
}

/// The candidates a filter request lists.
fn candidates(request: &Recorded) -> Value {
    let user = message(request, 1);
    let (_, json) = user.split_once("\nCANDIDATES\n").expect("candidates");
    serde_json::from_str(json).unwrap()
}

fn keep_all(request: &Recorded) -> Value {
    let candidates = candidates(request);
    let verdicts = |kind: &str| -> Vec<Value> {
        candidates[kind]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| json!({"index": c["index"], "keep": true, "reason": "Impegno esplicito", "confidence": 0.9}))
            .collect()
    };
    json!({"actions": verdicts("actions"), "requirements": verdicts("requirements")})
}

fn no_assignment() -> Value {
    json!({"assignments": [], "decision_confidence": 0.8, "new_project": null})
}

// --- The evaluation set ---

fn eval_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/curator")
}

/// The test set as `evaluate.py cases` writes it, with its ground truth.
fn eval_cases() -> (Cases, Vec<Value>) {
    let root = eval_root().join("data");
    let projects: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("projects.json")).unwrap())
            .unwrap();
    let mut truths: Vec<Value> = std::fs::read_dir(root.join("truth"))
        .unwrap()
        .map(|entry| {
            serde_json::from_str(&std::fs::read_to_string(entry.unwrap().path()).unwrap()).unwrap()
        })
        .collect();
    truths.sort_by_key(|t| {
        (
            t["date"].as_str().unwrap().to_owned(),
            t["id"].as_str().unwrap().to_owned(),
        )
    });
    let sources = truths
        .iter()
        .map(|t| CaseSource {
            id: t["id"].as_str().unwrap().into(),
            source_type: t["type"].as_str().unwrap().into(),
            date: t["date"].as_str().unwrap().into(),
            text: std::fs::read_to_string(root.join(t["file"].as_str().unwrap())).unwrap(),
            language: t["language"].as_str().unwrap_or("it").into(),
        })
        .collect();
    let projects = projects["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| CaseProject {
            id: p["id"].as_str().unwrap().into(),
            name: p["name"].as_str().unwrap().into(),
            description: p["description"].as_str().unwrap().into(),
        })
        .collect();
    let linking = linking_known(&truths);
    (
        Cases {
            projects,
            sources,
            linking,
        },
        truths,
    )
}

/// The known items of each source, as `evaluate.py cases` writes them (its
/// `dataset.linking_case`): the decisions in force and the open actions of the earlier
/// sources that share a project with it, after the links of every earlier source; the
/// optional items are left out. `truths` are in processing order.
fn linking_known(truths: &[Value]) -> HashMap<String, CaseLinking> {
    let projects = |truth: &Value| -> Vec<Value> { truth["projects"].as_array().unwrap().clone() };
    let mut out = HashMap::new();
    for (at, target) in truths.iter().enumerate() {
        let mine = projects(target);
        let mut known: Vec<(String, CaseKnown)> = Vec::new();
        for earlier in &truths[..at] {
            let shared = projects(earlier).iter().any(|p| mine.contains(p));
            for kind in ["decisions", "actions"] {
                for item in earlier["entities"][kind].as_array().unwrap() {
                    for link in item["links"].as_array().into_iter().flatten() {
                        known.retain(|(id, _)| link["to"] != id.as_str());
                    }
                    if !shared
                        || item["optional"] == true
                        || (kind == "actions" && item["status"] != "open")
                    {
                        continue;
                    }
                    known.push((
                        item["id"].as_str().unwrap().to_owned(),
                        CaseKnown {
                            id: item["id"].as_str().unwrap().to_owned(),
                            kind: kind.to_owned(),
                            text: item["text"].as_str().unwrap().to_owned(),
                            owner: item["owner"].as_str().map(str::to_owned),
                            due_on: truth_due_on(item).as_str().map(str::to_owned),
                            date: earlier["date"].as_str().unwrap().to_owned(),
                        },
                    ));
                }
            }
        }
        if !mine.is_empty() && !known.is_empty() {
            out.insert(
                target["id"].as_str().unwrap().to_owned(),
                CaseLinking {
                    known: known.into_iter().map(|(_, k)| k).collect(),
                },
            );
        }
    }
    out
}

/// The deadline of a truth action: a date, null, or a list of accepted values (the first
/// is the expected one); null when the truth has none.
fn truth_due_on(action: &Value) -> Value {
    match &action["due_on"] {
        Value::Array(accepted) => accepted.first().cloned().unwrap_or(Value::Null),
        other => other.clone(),
    }
}

/// Truth items of a type that are not optional, in the extraction schema.
fn truth_items(truth: &Value, kind: &str) -> Vec<Value> {
    truth["entities"][kind]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["optional"] != true)
        .map(|e| {
            let mut item = match kind {
                "people" => json!({"name": e["name"], "role": e["role"]}),
                "decisions" => json!({"text": e["text"], "date": e["date"], "reason": e["reason"],
                                      "supersedes": e["supersedes"]}),
                "actions" => json!({"text": e["text"], "owner": e["owner"], "status": e["status"],
                                    "due_on": truth_due_on(e)}),
                _ => json!({"text": e["text"]}),
            };
            item["evidence"] = e["evidence"].clone();
            item["confidence"] = json!(0.9);
            if kind != "people" {
                item["project"] = e.get("project").cloned().unwrap_or(Value::Null);
            }
            item
        })
        .collect()
}

/// The copies a model records of the truth items a long meeting says again in its recap
/// (`recap` in the truth, #235): the recap's text and quote, the item's other fields, at a
/// lower confidence.
fn recap_copies(truth: &Value, kind: &str) -> Vec<Value> {
    let recaps: Vec<&Value> = truth["entities"][kind]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["optional"] != true)
        .map(|e| &e["recap"])
        .collect();
    truth_items(truth, kind)
        .into_iter()
        .zip(recaps)
        .filter(|(_, recap)| recap.is_object())
        .map(|(mut item, recap)| {
            item["text"] = recap["text"].clone();
            item["evidence"] = recap["evidence"].clone();
            item["confidence"] = json!(0.8);
            item
        })
        .collect()
}

/// A recap copy reworded with words of its own, which the fold leaves and the copies
/// step folds (#235): the recap of this S25 decision, with [`REWORDED`] after it.
const REWORDED_RECAP: &str = "Il ruolo di buddy entra nella valutazione di fine anno";
const REWORDED: &str = ", ribadito nel riepilogo";

/// What the fake model answers to the copies step (#235): the reworded recap with the
/// item it restates, which the step folds; and wrong groups its checks refuse: two
/// actions of two owners, an open question with a decision.
fn copies_reply(request: &Recorded) -> Value {
    let user = message(request, 1);
    let (_, json) = user
        .split_once("\nITEMS (in the order the source says them)\n")
        .expect("items");
    let items: Vec<Value> = serde_json::from_str(json).unwrap();
    let label = |item: &Value| item["label"].clone();
    let group = |labels: Vec<Value>, reason: &str| json!({"labels": labels, "confidence": 0.95, "reason": reason});
    let mut groups = Vec::new();
    for copy in items
        .iter()
        .filter(|i| i["text"].as_str().is_some_and(|t| t.ends_with(REWORDED)))
    {
        let restated = copy["text"].as_str().unwrap().trim_end_matches(REWORDED);
        let original = items
            .iter()
            .find(|i| {
                i["type"] == copy["type"]
                    && i["label"] != copy["label"]
                    && i["text"].as_str().is_some_and(|t| t.starts_with(restated))
            })
            .expect("the item the recap restates");
        groups.push(group(
            vec![label(original), label(copy)],
            "Lo stesso fatto ripetuto",
        ));
    }
    let actions: Vec<&Value> = items.iter().filter(|i| i["type"] == "action").collect();
    if let Some((a, b)) = actions.iter().enumerate().find_map(|(at, a)| {
        actions[at + 1..]
            .iter()
            .find(|b| a["owner"].is_string() && b["owner"].is_string() && a["owner"] != b["owner"])
            .map(|b| (*a, *b))
    }) {
        groups.push(group(vec![label(a), label(b)], "Sembrano la stessa cosa"));
    }
    // Of the items no group names yet: a label named twice counts once.
    let grouped: Vec<Value> = groups
        .iter()
        .flat_map(|g| g["labels"].as_array().unwrap().clone())
        .collect();
    let first = |kind: &str| {
        items
            .iter()
            .find(|i| i["type"] == kind && !grouped.contains(&i["label"]))
    };
    if let (Some(question), Some(decision)) = (first("open_question"), first("decision")) {
        groups.push(group(
            vec![label(question), label(decision)],
            "Stesso argomento",
        ));
    }
    json!({ "groups": groups })
}

/// What the fake model answers to the linking step (#177), from the truth: every new item
/// whose text is that of a truth item with a link goes to the known item whose text is the
/// one it links to, with the truth's relation.
fn linking_reply(request: &Recorded, truths: &[Value]) -> Value {
    let user = message(request, 1);
    let rows = |heading: &str, until: &str| -> Vec<Value> {
        let (_, rest) = user.split_once(heading).expect("a list of items");
        serde_json::from_str(rest.split_once(until).map_or(rest, |(json, _)| json)).unwrap()
    };
    let known = rows("same projects)\n", "\n\nNEW ITEMS");
    let new = rows("NEW ITEMS (from this source)\n", "\n\nNOTES");
    let items: Vec<&Value> = truths
        .iter()
        .flat_map(|t| ["decisions", "actions"].map(|kind| t["entities"][kind].as_array().unwrap()))
        .flatten()
        .collect();
    let text_of = |id: &Value| items.iter().find(|i| i["id"] == *id).unwrap()["text"].clone();
    // The source is the one of the header's date: texts repeat across sources.
    let said: Vec<&Value> = truths
        .iter()
        .filter(|t| user.contains(&format!("date: {})", t["date"].as_str().unwrap())))
        .flat_map(|t| ["decisions", "actions"].map(|kind| t["entities"][kind].as_array().unwrap()))
        .flatten()
        .collect();
    let mut links = Vec::new();
    for item in &new {
        let Some(truth) = said.iter().find(|i| i["text"] == item["text"]) else {
            continue;
        };
        for link in truth["links"].as_array().into_iter().flatten() {
            let target = known
                .iter()
                .find(|k| k["text"] == text_of(&link["to"]))
                .unwrap_or_else(|| panic!("{} is not among the known items", link["to"]));
            links.push(json!({"new_id": item["id"], "known_id": target["id"],
                              "relation": link["relation"], "confidence": 0.9,
                              "reason": "Lo stesso impegno"}));
        }
    }
    json!({ "links": links })
}

/// The links of the truth of a source as `(new text, known id, relation)`: those of items
/// that are not optional, whose links may be optional too.
fn truth_links(truth: &Value) -> BTreeSet<(String, String, String)> {
    ["decisions", "actions"]
        .iter()
        .flat_map(|kind| truth["entities"][kind].as_array().unwrap())
        .filter(|item| item["optional"] != true)
        .flat_map(|item| {
            item["links"].as_array().into_iter().flatten().map(|link| {
                (
                    item["text"].as_str().unwrap().to_owned(),
                    link["to"].as_str().unwrap().to_owned(),
                    link["relation"].as_str().unwrap().to_owned(),
                )
            })
        })
        .collect()
}

/// The texts of the truth actions of a source that the fake model reads with no owner
/// (#273, #373): S25's three actions of November said done, which close S20's.
fn ownerless_closings(truth: &Value) -> Vec<Value> {
    if truth["id"] != "S25" {
        return Vec::new();
    }
    truth["entities"]["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["status"] == "closed" && a["links"].is_array())
        .map(|a| a["text"].clone())
        .collect()
}

const INVENTED: &str = "Questa frase non compare da nessuna parte nella fonte originale";
const WISH: &str = "Prima o poi rifare tutto da capo";

/// The source text a request carries: the whole source, or a part of a long one.
fn request_text(user: &str) -> &str {
    let (_, rest) = user.split_once("\n<source_text>\n").expect("a source");
    rest.split_once("\n</source_text>")
        .map_or(rest, |(text, _)| text)
}

/// A fake model that answers from the ground truth, plus two wrong actions in every
/// extraction (one with an invented quote, one the filter rejects), and a degenerate
/// first reply to the extraction of S07. A part of a long source gets the items quoted
/// in it.
fn truth_responder(
    cases: &Cases,
    truths: &[Value],
) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    let sources: Vec<(String, Value)> = cases
        .sources
        .iter()
        .zip(truths)
        .map(|(case, truth)| (case.text.trim().to_owned(), truth.clone()))
        .collect();
    let all_truths = truths.to_vec();
    let degenerate_sent = AtomicU32::new(0);
    move |request| {
        if step(request) == "copies" {
            return chat(&copies_reply(request));
        }
        if step(request) == "linking" {
            return chat(&linking_reply(request, &all_truths));
        }
        let user = message(request, 1);
        let part = request_text(&user);
        let truth = &sources
            .iter()
            .find(|(text, _)| part.lines().all(|line| text.contains(line)))
            .expect("a known source")
            .1;
        // With the copies of the recap quoted in the part, which the curator folds.
        let quoted = |kind: &str| -> Vec<Value> {
            truth_items(truth, kind)
                .into_iter()
                .chain(recap_copies(truth, kind).into_iter().map(|mut copy| {
                    if copy["text"] == REWORDED_RECAP {
                        copy["text"] = json!(format!("{REWORDED_RECAP}{REWORDED}"));
                    }
                    copy
                }))
                .filter(|item| part.contains(item["evidence"].as_str().unwrap()))
                .collect()
        };
        match step(request).as_str() {
            "assignment" => {
                let assignments: Vec<Value> = truth["projects"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| json!({"project_id": p, "confidence": 0.9, "reason": "Il progetto è citato in modo esplicito"}))
                    .collect();
                chat(
                    &json!({"assignments": assignments, "decision_confidence": 0.85, "new_project": null}),
                )
            }
            "extraction" => {
                // As `claude-haiku-5-5` read them on 6 December (#273), S25's actions of
                // November said done have no owner, and lower confidence than the rest
                // (0.5): the filter drops them for having no owner.
                let ownerless = ownerless_closings(truth);
                let mut actions: Vec<Value> = quoted("actions")
                    .into_iter()
                    .map(|mut action| {
                        if ownerless.contains(&action["text"]) {
                            action["owner"] = Value::Null;
                            action["confidence"] = json!(0.5);
                        }
                        action
                    })
                    .collect();
                actions.push(
                    json!({"text": "Azione inventata", "owner": null, "status": "open", "due_on": null,
                                    "evidence": INVENTED, "confidence": 0.7, "project": null}),
                );
                // The wish quotes a real line of the source: only the filter can drop it.
                // The copies from the parts of a long source are merged.
                let anchor = ["people", "actions", "decisions", "requirements"]
                    .iter()
                    .find_map(|kind| quoted(kind).first().map(|i| i["evidence"].clone()));
                if let Some(anchor) = anchor {
                    actions.push(
                        json!({"text": WISH, "owner": null, "status": "open", "due_on": null,
                                        "evidence": anchor, "confidence": 0.6, "project": null}),
                    );
                }
                let mut reply = json!({
                    "people": quoted("people"),
                    "decisions": quoted("decisions"),
                    "actions": actions,
                    "requirements": quoted("requirements"),
                    "open_questions": quoted("open_questions"),
                });
                if truth["id"] == "S07" && degenerate_sent.fetch_add(1, Ordering::SeqCst) == 0 {
                    for item in reply["actions"].as_array_mut().unwrap() {
                        item["confidence"] = json!(0.0);
                    }
                }
                chat(&reply)
            }
            "filter" => {
                let mut verdicts = keep_all(request);
                let listed = candidates(request);
                for (verdict, candidate) in verdicts["actions"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .zip(listed["actions"].as_array().unwrap())
                {
                    if candidate["text"] == WISH {
                        verdict["keep"] = json!(false);
                        verdict["reason"] = json!("Un desiderio, senza impegno");
                    } else if candidate["owner"].is_null() {
                        // As the filter prompt says: an action needs an owner.
                        verdict["keep"] = json!(false);
                        verdict["reason"] = json!("Nessun responsabile");
                    }
                }
                chat(&verdicts)
            }
            other => panic!("unexpected step {other:?}"),
        }
    }
}

/// The Rust pipeline over the whole evaluation set, writing `calls.jsonl` as
/// `evaluate.py score` reads it. Set `TRAMA_CURATOR_EVAL_OUT` to keep the file and score
/// it: `python3 -I evals/curator/evaluate.py score "$TRAMA_CURATOR_EVAL_OUT"`.
#[test]
fn the_evaluation_set_runs_through_the_rust_pipeline() {
    let (cases, truths) = eval_cases();
    assert!(cases.sources.len() >= 22);
    let server = MockServer::start_with(truth_responder(&cases, &truths));
    let (_dir, _library, client) = configured(&server, 200_000);
    let scratch = TempDir::new().unwrap();
    let out = std::env::var_os("TRAMA_CURATOR_EVAL_OUT")
        .map_or_else(|| scratch.path().to_path_buf(), PathBuf::from);
    let _ = std::fs::remove_file(out.join("calls.jsonl"));
    let options = eval::Options {
        label: "rust-fake".into(),
        ..eval::Options::default()
    };

    let summary = eval::run(&cases, &client, &options, &out, None, &|line| {
        eprintln!("{line}")
    })
    .unwrap();
    assert_eq!(summary.sources_ok, cases.sources.len());
    assert_eq!(summary.sources_failed, 0);

    let calls: Vec<Value> = std::fs::read_to_string(out.join("calls.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let mut split_links = 0;
    for truth in &truths {
        let id = truth["id"].as_str().unwrap();
        let line = |task: &str| {
            calls
                .iter()
                .find(|c| c["source_id"] == id && c["task"] == task)
                .unwrap_or_else(|| panic!("{id} {task}"))
        };
        let assignment = line("assignment");
        assert_eq!(assignment["ok"], true);
        assert_eq!(assignment["model"], "rust-fake");
        assert_eq!(assignment["repeat"], 0);
        let projects: Vec<&Value> = assignment["parsed"]["assignments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| &a["project_id"])
            .collect();
        assert_eq!(
            projects.len(),
            truth["projects"].as_array().unwrap().len(),
            "{id}"
        );

        // Every truth quote is verbatim, so every truth item survives the evidence check;
        // the invented one does not.
        let extraction = &line("extraction")["parsed"];
        assert_eq!(line("extraction")["prompt_version"], PROMPT_VERSION);
        // The long meetings are read in parts small enough for the extraction reply
        // (#140); the others in one.
        let parts = match id {
            "S21" => 3,
            "S23" => 2,
            "S22" => 4,
            "S25" => 5,
            "S27" => 2,
            "S28" => 5,
            _ => 1,
        };
        assert_eq!(line("extraction")["parts"], parts, "{id}");
        // The extraction line holds the items before the copies step: S25's reworded
        // recap is still there.
        let reworded = usize::from(id == "S25");
        for kind in ["people", "decisions", "requirements", "open_questions"] {
            let expected =
                truth_items(truth, kind).len() + if kind == "decisions" { reworded } else { 0 };
            let got = extraction[kind].as_array().unwrap();
            // People with the same name are merged.
            assert!(
                got.len() <= expected && got.len() + 1 >= expected,
                "{id} {kind}"
            );
        }
        let actions = extraction["actions"].as_array().unwrap();
        assert_eq!(
            actions.len(),
            truth_items(truth, "actions").len() + 1,
            "{id}"
        );
        assert!(actions.iter().all(|a| a["evidence"] != INVENTED));
        // The recap's copies are folded into the items said first, and nothing else is:
        // the truth items of a source are never copies of one another (#235).
        let mut recaps = 0;
        for kind in ["decisions", "actions", "requirements", "open_questions"] {
            for copy in recap_copies(truth, kind) {
                recaps += 1;
                let texts: Vec<&Value> = extraction[kind]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|i| &i["text"])
                    .collect();
                assert!(!texts.contains(&&copy["text"]), "{id}: {copy}");
            }
        }
        let folded = &line("extraction")["folded"];
        assert_eq!(folded["same_kind"], recaps - reworded, "{id}");
        assert_eq!(folded["other_kind"], 0, "{id}");
        if id == "S25" {
            assert!(recaps >= 10);
        }
        // The copies step runs on the sources read in parts, and folds the reworded recap
        // into the decision it restates and nothing else: the wrong groups are refused.
        // A source read in one part has a line that says why no call was made.
        let copies = calls
            .iter()
            .find(|c| c["source_id"] == id && c["task"] == "copies")
            .unwrap_or_else(|| panic!("{id}: no copies line"));
        if parts <= 1 {
            assert_eq!(copies["skipped"], "one_part", "{id}");
            assert_eq!(copies["ok"], false, "{id}");
            assert_eq!(copies["labels"], json!({}), "{id}");
        } else {
            let copies = &copies;
            assert_eq!(copies["ok"], true, "{id}");
            let decisions = extraction["decisions"].as_array().unwrap();
            let at = |text: &str| decisions.iter().position(|d| d["text"] == text);
            let expected: Vec<Value> = if id == "S25" {
                let copy = at(&format!("{REWORDED_RECAP}{REWORDED}")).unwrap();
                let into = decisions
                    .iter()
                    .position(|d| {
                        d["text"].as_str().unwrap().starts_with(REWORDED_RECAP)
                            && d["text"] != format!("{REWORDED_RECAP}{REWORDED}")
                    })
                    .unwrap();
                vec![
                    json!({"copy": ["decisions", copy], "into": ["decisions", into], "confidence": 0.9,
                           "group_confidence": 0.95}),
                ]
            } else {
                Vec::new()
            };
            assert_eq!(copies["applied"], json!(expected), "{id}");
            let groups = copies["parsed"]["groups"].as_array().unwrap();
            let proposed = groups
                .iter()
                .map(|g| g["labels"].as_array().unwrap().len() - 1)
                .sum::<usize>();
            assert!(proposed > expected.len(), "{id}: wrong groups proposed");
            assert_eq!(copies["copies"]["proposed"], proposed, "{id}");
            assert_eq!(
                copies["copies"]["refused"],
                proposed - expected.len(),
                "{id}"
            );
            // Each refused copy names the check that refused it.
            let refused = copies["refused"].as_array().unwrap();
            assert_eq!(refused.len(), proposed - expected.len(), "{id}");
            for r in refused {
                assert!(
                    ["conflict", "kinds"].contains(&r["guard"].as_str().unwrap()),
                    "{id}: {r}"
                );
            }
        }
        // The linking step runs after the copies step on the items recorded, against the
        // known items of the case, in sources read in parts too (#177): it finds the links
        // of the truth and no other, and names each new item by its place in the
        // extraction line. A source with nothing known has no line.
        let linking = calls
            .iter()
            .find(|c| c["source_id"] == id && c["task"] == "linking");
        match cases.linking.get(id) {
            None => assert!(linking.is_none(), "{id}: linking without known items"),
            Some(known) => {
                let linking = linking.unwrap_or_else(|| panic!("{id}: no linking line"));
                assert_eq!(linking["ok"], true, "{id}");
                assert_eq!(linking["input"], "recorded", "{id}");
                assert_eq!(linking["parts"], parts, "{id}");
                assert_eq!(linking["known"], known.known.len(), "{id}");
                assert_eq!(linking["known_left_out"], 0, "{id}");
                assert_eq!(linking["prompt_version"], PROMPT_VERSION, "{id}");
                let found: BTreeSet<(String, String, String)> = linking["parsed"]["links"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|link| {
                        let new_id = link["new_id"].as_str().unwrap();
                        let (kind, at) = new_id.split_once(':').unwrap();
                        let text = &extraction[kind][at.parse::<usize>().unwrap()]["text"];
                        (
                            text.as_str().unwrap().to_owned(),
                            link["known_id"].as_str().unwrap().to_owned(),
                            link["relation"].as_str().unwrap().to_owned(),
                        )
                    })
                    .collect();
                assert_eq!(found, truth_links(truth), "{id}: links");
                if !truth_links(truth).is_empty() && parts > 1 {
                    split_links += 1;
                }
            }
        }
        // Every deadline of the truth comes out as it went in.
        for expected in truth_items(truth, "actions") {
            let got = actions
                .iter()
                .find(|a| a["text"] == expected["text"])
                .unwrap_or_else(|| panic!("{id}: {expected}"));
            assert_eq!(got["due_on"], expected["due_on"], "{id}: {expected}");
        }

        // The filter judged every candidate and dropped the wish and the actions with no
        // owner: S25's three closings among them, which the linking step still made
        // (#373), each on an item at 0.5 with a link at 0.9.
        let filter = &line("filter")["parsed"];
        let verdicts = filter["actions"].as_array().unwrap();
        assert_eq!(verdicts.len(), actions.len(), "{id}");
        for (verdict, action) in verdicts.iter().zip(actions) {
            assert_eq!(
                verdict["keep"],
                action["text"] != WISH && !action["owner"].is_null(),
                "{id}"
            );
        }
        let ownerless = ownerless_closings(truth);
        assert_eq!(ownerless.len(), if id == "S25" { 3 } else { 0 }, "{id}");
        for text in &ownerless {
            let at = actions.iter().position(|a| a["text"] == *text).unwrap();
            assert_eq!(verdicts[at]["keep"], false, "{id}: {text}");
            let link = calls
                .iter()
                .find(|c| c["source_id"] == id && c["task"] == "linking")
                .unwrap()["parsed"]["links"]
                .as_array()
                .unwrap()
                .iter()
                .find(|l| l["new_id"] == format!("actions:{at}"))
                .unwrap_or_else(|| panic!("{id}: {text} is not linked"))
                .clone();
            assert_eq!(link["relation"], "closes", "{id}: {text}");
            assert_eq!(link["confidence"], 0.9, "{id}: {text}");
            assert_eq!(link["item_confidence"], 0.5, "{id}: {text}");
        }
    }
    // Links were found on sources read in parts: S21, S22, S23 and S25.
    assert_eq!(split_links, 4);
    // S07's first, degenerate extraction was asked again.
    let s07 = server
        .requests()
        .iter()
        .filter(|r| {
            step(r) == "extraction" && message(r, 1).contains("magic link lo implementi tu")
        })
        .count();
    assert_eq!(s07, 2);

    // Every source is sent in its own language (#177): the English one with the prompts
    // saying "English", the others (Italian) with the prompts as they are.
    let english: Vec<&str> = cases
        .sources
        .iter()
        .filter(|s| s.language == "en")
        .map(|s| s.text.trim())
        .collect();
    assert_eq!(english.len(), 1, "S24 is the only English source");
    let mut seen = (0, 0);
    for request in server.requests() {
        let system = message(&request, 0);
        let user = message(&request, 1);
        if english.iter().any(|text| user.contains(text)) {
            seen.0 += 1;
            assert!(system.contains("English") && !system.contains("Italian"));
        } else if step(&request) != "linking" {
            seen.1 += 1;
            assert!(system.contains("Italian") && !system.contains("English"));
        }
    }
    assert!(seen.0 >= 3 && seen.1 > seen.0, "{seen:?}");

    // A second run in the same folder resumes: nothing left to do.
    let again = eval::run(&cases, &client, &options, &out, None, &|_| {}).unwrap();
    assert_eq!(again.skipped, cases.sources.len());
}

/// `linking: false` leaves the step out (#177): a run comparable with those made before
/// it existed, with no linking request and no linking line; with it, S23 (read in two
/// parts) is linked to the action of S19 it closes, and the request carries the items the
/// curator recorded and the known ones.
#[test]
fn the_linking_step_can_be_left_out() {
    let (cases, truths) = eval_cases();
    let server = MockServer::start_with(truth_responder(&cases, &truths));
    let (_dir, _library, client) = configured(&server, 200_000);
    let scratch = TempDir::new().unwrap();
    let run = |linking: bool| {
        let out = scratch.path().join(format!("linking-{linking}"));
        let options = eval::Options {
            label: "rust-fake".into(),
            only: vec!["S23".into()],
            linking,
            ..eval::Options::default()
        };
        let before = server.requests().len();
        eval::run(&cases, &client, &options, &out, None, &|_| {}).unwrap();
        let lines: Vec<Value> = std::fs::read_to_string(out.join("calls.jsonl"))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let linking: Vec<Recorded> = server.requests()[before..]
            .iter()
            .filter(|r| step(r) == "linking")
            .cloned()
            .collect();
        (lines, linking)
    };
    let (lines, requests) = run(false);
    assert!(requests.is_empty());
    assert!(lines.iter().all(|l| l["task"] != "linking"));
    assert!(lines.iter().any(|l| l["task"] == "copies"));

    let (lines, requests) = run(true);
    assert_eq!(requests.len(), 1);
    let user = message(&requests[0], 1);
    assert!(user.contains("\"id\": \"k1\""), "{user}");
    // What the curator recorded of S23, not its truth: the wish the filter dropped and the
    // action nobody said are not there.
    assert!(user.contains("Mandare a Marco i codici di esempio del corriere estero"));
    assert!(!user.contains(WISH) && !user.contains("Azione inventata"));
    let linking = lines.iter().find(|l| l["task"] == "linking").unwrap();
    assert_eq!(linking["parts"], 2);
    assert_eq!(linking["ok"], true);
    let links = linking["parsed"]["links"].as_array().unwrap();
    assert_eq!(links.len(), 1, "{links:?}");
    assert_eq!(links[0]["known_id"], "S19-a2");
    assert_eq!(links[0]["relation"], "closes");
}

/// A source that fails records a failed `linking` line too (#177), so that the links the
/// evaluation expects of it count as missed; with the step left out, it does not.
#[test]
fn a_failed_source_has_a_failed_linking_line() {
    let (cases, _) = eval_cases();
    // The reply is valid JSON and not what the step asks for, whatever the step.
    let server = MockServer::start_with(|_: &Recorded| chat(&json!({"nothing": true})));
    let (_dir, _library, client) = configured(&server, 200_000);
    let scratch = TempDir::new().unwrap();
    for linking in [true, false] {
        let out = scratch.path().join(format!("failed-{linking}"));
        let options = eval::Options {
            label: "rust-fake".into(),
            only: vec!["S23".into()],
            linking,
            ..eval::Options::default()
        };
        let summary = eval::run(&cases, &client, &options, &out, None, &|_| {}).unwrap();
        assert_eq!(summary.sources_failed, 1);
        let tasks: Vec<(String, Value)> = std::fs::read_to_string(out.join("calls.jsonl"))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .map(|l| (l["task"].as_str().unwrap().to_owned(), l))
            .collect();
        assert!(tasks.iter().all(|(_, l)| l["ok"] == false));
        let names: Vec<&str> = tasks.iter().map(|(t, _)| t.as_str()).collect();
        if linking {
            assert_eq!(names, ["assignment", "extraction", "linking"]);
            assert_eq!(tasks[2].1["input"], "recorded");
            assert!(tasks[2].1["error"].as_str().is_some());
        } else {
            assert_eq!(names, ["assignment", "extraction"]);
        }
    }
}

/// The evaluation keeps the start of each reply that failed its checks, with its source,
/// part and attempt (#342): its sources are invented.
#[test]
fn the_evaluation_keeps_the_start_of_the_replies_off_the_schema() {
    let (cases, truths) = eval_cases();
    let inner = truth_responder(&cases, &truths);
    let sent = AtomicU32::new(0);
    // The first extraction request answers only its actions.
    let server = MockServer::start_with(move |request: &Recorded| {
        if step(request) == "extraction" && sent.fetch_add(1, Ordering::SeqCst) == 0 {
            return chat(&json!({"actions": []}));
        }
        inner(request)
    });
    let (_dir, _library, mut client) = configured(&server, 200_000);
    let bad_replies = eval::BadReplies::default();
    client.client = client.client.with_bad_reply_hook(bad_replies.hook());
    let scratch = TempDir::new().unwrap();
    let options = eval::Options {
        label: "rust-fake".into(),
        only: vec!["S23".into()],
        linking: false,
        bad_replies: Some(bad_replies),
        ..eval::Options::default()
    };
    let summary = eval::run(&cases, &client, &options, scratch.path(), None, &|_| {}).unwrap();
    assert_eq!(summary.sources_ok, 1);
    let lines: Vec<Value> = std::fs::read_to_string(scratch.path().join("bad_replies.jsonl"))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let line = &lines[0];
    assert_eq!(line["source_id"], "S23");
    assert_eq!(line["repeat"], 0);
    assert_eq!(line["task"], "extraction");
    assert!(
        line["part"]
            .as_str()
            .unwrap()
            .starts_with("SOURCE (type: meeting"),
        "{line}"
    );
    assert_eq!(line["attempt"], 1);
    assert_eq!(line["format"], "json_schema");
    assert_eq!(line["finish_reason"], "stop");
    assert_eq!(line["tokens_out"], 100);
    assert_eq!(line["reply_start"], r#"{"actions":[]}"#);
    assert!(
        line["error"]
            .as_str()
            .unwrap()
            .starts_with("schema_mismatch: $.people: missing"),
        "{line}"
    );
}

/// A run is resumed whole for a source whose linking failed, or was left out by the run
/// before (#177): the linking needs the curation, which is not kept. The new lines come
/// after the old ones, which `evaluate.py score` skips (it takes the last line of each
/// step); a source whose linking is recorded is not run again.
#[test]
fn a_source_whose_linking_failed_or_was_left_out_is_run_again() {
    let (cases, truths) = eval_cases();
    let inner = truth_responder(&cases, &truths);
    let failing = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flag = Arc::clone(&failing);
    let server = MockServer::start_with(move |request: &Recorded| {
        if step(request) == "linking" && flag.load(Ordering::SeqCst) {
            return chat(&json!({"nothing": true}));
        }
        inner(request)
    });
    let (_dir, _library, client) = configured(&server, 200_000);
    let scratch = TempDir::new().unwrap();
    let run = |out: &Path, linking: bool| {
        let options = eval::Options {
            label: "rust-fake".into(),
            only: vec!["S23".into()],
            linking,
            ..eval::Options::default()
        };
        let summary = eval::run(&cases, &client, &options, out, None, &|_| {}).unwrap();
        let linking: Vec<bool> = std::fs::read_to_string(out.join("calls.jsonl"))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).unwrap())
            .filter(|l| l["task"] == "linking")
            .map(|l| l["ok"] == true)
            .collect();
        (summary, linking)
    };

    // Its linking fails: the source is curated, and is not done.
    let out = scratch.path().join("failed");
    let (summary, linking) = run(&out, true);
    assert_eq!(
        (summary.sources_ok, summary.linking_failed, summary.skipped),
        (1, 1, 0)
    );
    assert_eq!(linking, [false]);
    // Again, with the step working: run again, its line comes after the failed one.
    failing.store(false, Ordering::SeqCst);
    let (summary, linking) = run(&out, true);
    assert_eq!(
        (summary.sources_ok, summary.linking_failed, summary.skipped),
        (1, 0, 0)
    );
    assert_eq!(linking, [false, true]);
    // Now it is done.
    let (summary, linking) = run(&out, true);
    assert_eq!((summary.sources_ok, summary.skipped), (0, 1));
    assert_eq!(linking, [false, true]);

    // A folder made with the step left out has no linking line: with it on, the source is
    // run again, and then it is done.
    let out = scratch.path().join("left-out");
    let (summary, linking) = run(&out, false);
    assert_eq!((summary.sources_ok, summary.skipped), (1, 0));
    assert!(linking.is_empty());
    assert_eq!(run(&out, false).0.skipped, 1);
    let (summary, linking) = run(&out, true);
    assert_eq!((summary.sources_ok, summary.skipped), (1, 0));
    assert_eq!(linking, [true]);
    assert_eq!(run(&out, true).0.skipped, 1);
}

// --- Sources from the library ---

/// A synthetic meeting about a made-up product, with a note taken while recording.
fn library_meeting(library: &mut Library) -> (Id, Vec<Segment>, RecordingNote) {
    let meeting = library.create_meeting("it", ManualClock::START).unwrap();
    let lines = [
        (
            Role::Me,
            0,
            "Buongiorno, oggi decidiamo la data di lancio di Orsa.",
        ),
        (
            Role::Others,
            6_000,
            "Il collaudo finisce a fine aprile, quindi propongo maggio.",
        ),
        (Role::Me, 65_000, "D'accordo, lanciamo il 12 maggio."),
        (
            Role::Others,
            72_000,
            "Sono Paola Neri, preparo io il piano di comunicazione entro venerdì.",
        ),
    ];
    let segments: Vec<NewSegment> = lines
        .into_iter()
        .map(|(role, start_ms, text)| NewSegment {
            role,
            start_ms,
            end_ms: start_ms + 5_000,
            text: text.into(),
        })
        .collect();
    let version = library
        .add_transcription(meeting.id, "parakeet-test", &segments)
        .unwrap();
    let note = library
        .add_recording_note(meeting.id, 70_000, "ricordarsi del budget per la fiera")
        .unwrap();
    (meeting.id, library.segments(version.id).unwrap(), note)
}

#[test]
fn a_meeting_from_the_library_is_curated_with_anchored_evidence() {
    let server = MockServer::start_with(|request: &Recorded| match step(request).as_str() {
        "assignment" => chat(&json!({
            "assignments": [{"project_id": "p1", "confidence": 0.92, "reason": "Si parla del lancio di Orsa"},
                            {"project_id": "p1", "confidence": 0.5, "reason": "Ripetuto"}],
            "decision_confidence": 0.9,
            "new_project": {"name": "Fiera di primavera", "description": "Partecipazione alla fiera",
                            "evidence": "budget per la fiera", "confidence": 0.55}
        })),
        "extraction" => chat(&json!({
            "people": [{"name": "Paola Neri", "role": null, "evidence": "Sono Paola Neri", "confidence": 0.95}],
            "decisions": [{"text": "Il lancio di Orsa è il 12 maggio", "date": null, "reason": "il collaudo finisce ad aprile",
                           "supersedes": null, "evidence": "lanciamo il 12 maggio", "confidence": 0.9, "project": null}],
            "actions": [
                {"text": "Preparare il piano di comunicazione entro venerdì", "owner": "Paola Neri", "status": "open", "due_on": null,
                 "evidence": "preparo io il piano di comunicazione entro venerdì", "confidence": 0.85, "project": null},
                {"text": "Ricordare il budget per la fiera", "owner": "Io", "status": "open", "due_on": null,
                 "evidence": "ricordarsi del budget per la fiera", "confidence": 0.6, "project": null}
            ],
            "requirements": [],
            "open_questions": []
        })),
        "filter" => {
            let mut reply = keep_all(request);
            reply["actions"][1]["keep"] = json!(false);
            reply["actions"][1]["reason"] = json!("Un promemoria senza impegno");
            chat(&reply)
        }
        other => panic!("{other}"),
    });
    let (_dir, mut library, client) = configured(&server, 100_000);
    let (id, segments, note) = library_meeting(&mut library);
    let source = SourceText::from_library(&library, id, 60).unwrap();
    assert_eq!(source.source_type, SourceType::Meeting);
    assert_eq!(source.language, "it");
    let projects = [KnownProject {
        id: "p1".into(),
        name: "Orsa".into(),
        aliases: vec!["il lancio".into()],
        description: "Lancio del nuovo prodotto Orsa.".into(),
        notes: vec![],
    }];

    let progress = Mutex::new(Vec::new());
    let curation = curator::curate(
        &client,
        &source,
        &projects,
        &|share| progress.lock().unwrap().push(share),
        &|| false,
    )
    .unwrap();
    assert_eq!(curation.model, MODEL);
    assert_eq!(curation.prompt_version, "curator-v6");
    assert_eq!(curation.parts, 1);
    assert_eq!(progress.lock().unwrap().last(), Some(&1.0));

    // One assignment per project, with its best confidence.
    let assignment = &curation.assignment;
    assert_eq!(assignment.projects.len(), 1);
    assert_eq!(assignment.projects[0].confidence, 0.92);
    let new = assignment.new_project.as_ref().unwrap();
    assert_eq!(new.name, "Fiera di primavera");
    assert_eq!(new.evidence.anchor, Anchor::RecordingNote(note.id));

    assert_eq!(
        curation.people[0].evidence.anchor,
        Anchor::Segment(segments[3].id)
    );
    let items: Vec<_> = curation.items().collect();
    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(items[0].kind, ItemKind::Decision);
    assert_eq!(items[0].decided_on.as_deref(), Some(source.date.as_str()));
    assert_eq!(items[0].evidence.anchor, Anchor::Segment(segments[2].id));
    assert_eq!(items[1].kind, ItemKind::Action);
    assert_eq!(items[1].owner, Some(Owner::Named("Paola Neri".into())));
    assert_eq!(items[1].state, ItemState::Open);
    // The reminder was a candidate, owned by the user, and the filter dropped it.
    let dropped = &curation.candidates[2];
    assert_eq!(dropped.owner, Some(Owner::Me));
    assert!(!dropped.kept());
    let stored = items[1]
        .evidence
        .new_evidence(EvidenceRole::Opened, source.version_id.unwrap());
    assert_eq!(stored.segment_id, Some(segments[3].id));

    // What the model was sent: the meeting as in the evaluation, in time order.
    let requests = server.requests();
    let user = message(&requests[0], 1);
    assert!(user.starts_with("SOURCE (type: meeting, date: "), "{user}");
    assert!(user.contains(
        "[00:01:05] Io: D'accordo, lanciamo il 12 maggio.\n[00:01:10] Appunto di Io: ricordarsi"
    ));
    assert!(
        message(&requests[0], 0)
            .contains("- p1: Orsa (also called: il lancio) — Lancio del nuovo prodotto Orsa.")
    );
    assert_eq!(requests.len(), 3);
    assert_eq!(
        requests[1].json()["max_tokens"],
        curator::EXTRACTION_OUTPUT_TOKENS
    );
}

#[test]
fn note_quotes_map_to_characters_of_the_version() {
    let body =
        "# Fornitori\n\nServe un export dei fornitori in CSV entro marzo.\nLo chiedo a Bruno.";
    let server = MockServer::start_with(|request: &Recorded| match step(request).as_str() {
        "assignment" => chat(&no_assignment()),
        "extraction" => chat(&json!({
            "people": [], "decisions": [], "actions": [], "open_questions": [],
            "requirements": [{"text": "Export dei fornitori in CSV entro marzo",
                              "evidence": "un export dei fornitori in csv, entro marzo", "confidence": 0.8, "project": null}]
        })),
        "filter" => chat(&keep_all(request)),
        other => panic!("{other}"),
    });
    let (_dir, mut library, client) = configured(&server, 100_000);
    let note = library.create_note("Fornitori", body).unwrap();
    let source = SourceText::from_library(&library, note.id, 0).unwrap();
    assert_eq!(source.source_type, SourceType::Note);

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    let item = curation.items().next().unwrap();
    let Anchor::Text {
        char_start,
        char_end,
    } = item.evidence.anchor
    else {
        panic!("{item:?}");
    };
    let quoted: String = body
        .chars()
        .skip(char_start as usize)
        .take((char_end - char_start) as usize)
        .collect();
    assert_eq!(quoted, "un export dei fornitori in CSV entro marzo");
    // Without known projects the schema lists no ids, and the prompt says so.
    let requests = server.requests();
    assert!(message(&requests[0], 0).contains("PROJECTS\n(no projects yet)"));
}

// --- Long sources ---

/// A long synthetic meeting: `count` lines, each with a numbered task for "Marco".
fn long_meeting(count: usize) -> String {
    let mut text =
        String::from("Meeting · 2026-11-04 10:00 · 60 min\nTracce: Io (microfono) · Altri\n\n");
    for i in 0..count {
        text.push_str(&format!(
            "[{:02}:{:02}:{:02}] Altri: Marco si occupa del compito numero {i} del progetto Orsa e lo chiude entro la settimana prossima.\n",
            i / 3600,
            i / 60 % 60,
            i % 60
        ));
    }
    text
}

/// The extraction of a part of [`long_meeting`]: one action per line it holds.
fn per_line_extraction(request: &Recorded) -> Value {
    let user = message(request, 1);
    let actions: Vec<Value> = user
        .lines()
        .filter_map(|line| line.split_once("] Altri: ").map(|(_, text)| text))
        .map(|text| {
            let quote = text.split(" e lo chiude").next().unwrap();
            json!({"text": quote, "owner": "Marco", "status": "open", "due_on": null, "evidence": quote, "confidence": 0.8, "project": null})
        })
        .collect();
    json!({"people": [], "decisions": [], "actions": actions, "requirements": [], "open_questions": []})
}

/// Answers the extraction of a part with one action per line it holds.
fn per_line_responder(request: &Recorded) -> Reply {
    match step(request).as_str() {
        "assignment" => chat(&no_assignment()),
        "extraction" => chat(&per_line_extraction(request)),
        "filter" => chat(&keep_all(request)),
        other => panic!("{other}"),
    }
}

#[test]
fn long_sources_are_split_with_overlap_and_merged() {
    const LINES: usize = 120;
    let server = MockServer::start_with(per_line_responder);
    let (_dir, _library, client) = configured(&server, 8_000);
    let source = SourceText::from_text(
        SourceType::Meeting,
        "2026-11-04",
        "it",
        &long_meeting(LINES),
    );

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    assert!(curation.parts >= 3, "{} parts", curation.parts);
    // One action per line: the copies from the overlaps are merged.
    assert_eq!(curation.items().count(), LINES);
    let mut segments: Vec<i64> = curation
        .items()
        .map(|i| match i.evidence.anchor {
            Anchor::Segment(id) => id,
            other => panic!("{other:?}"),
        })
        .collect();
    segments.sort_unstable();
    assert_eq!(segments, (1..=LINES as i64).collect::<Vec<_>>());

    let requests = server.requests();
    let extractions: Vec<&Recorded> = requests
        .iter()
        .filter(|r| step(r) == "extraction")
        .collect();
    assert_eq!(extractions.len(), curation.parts);
    for (index, request) in extractions.iter().enumerate() {
        let user = message(request, 1);
        assert!(
            user.contains(&format!("part {} of {}", index + 1, curation.parts)),
            "{user}"
        );
        // Every part repeats the meeting's header.
        assert!(user.contains("Tracce: Io (microfono) · Altri"));
    }
    for request in &requests {
        let body = request.json();
        let prompt: usize = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["content"].as_str().unwrap().chars().count().div_ceil(3) + 8)
            .sum();
        assert!(prompt + body["max_tokens"].as_u64().unwrap() as usize <= 8_000);
    }
    // The filter runs once per part, on the candidates found in it.
    assert_eq!(
        requests.iter().filter(|r| step(r) == "filter").count(),
        curation.parts
    );
}

#[test]
fn a_part_whose_extraction_is_still_cut_with_a_larger_limit_is_halved() {
    let server = MockServer::start_with(|request: &Recorded| {
        let lines = message(request, 1).matches("] Altri: ").count();
        if step(request) == "extraction" && lines > 10 {
            return chat_finished(&json!({"people": []}), "length");
        }
        per_line_responder(request)
    });
    let (_dir, _library, client) = configured(&server, 100_000);
    let source = SourceText::from_text(SourceType::Meeting, "2026-11-04", "it", &long_meeting(30));

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    assert_eq!(curation.parts, 1);
    assert_eq!(curation.items().count(), 30);
    // 30 lines, halved into 15 + 15, then into 7 + 8 + 7 + 8. The cut request is asked
    // again with twice the limit first (the model's own limit is unknown, so up to
    // 16,384 tokens); its halves, and theirs, start at the limit it was cut at, with no
    // raise of their own: raises are counted per call, not per half (#174).
    let limits: Vec<u64> = server
        .requests()
        .iter()
        .filter(|r| step(r) == "extraction")
        .map(|r| r.json()["max_tokens"].as_u64().unwrap())
        .collect();
    let mut expected = vec![8_192];
    expected.extend([16_384; 7]);
    assert_eq!(limits, expected);
    assert_eq!(curation.halvings, 3);
}

#[test]
fn a_note_of_one_long_paragraph_is_halved_by_sentence() {
    const SENTENCES: usize = 24;
    const TASK: &str = "Marco prepara il compito numero ";
    let quote = |n: usize| format!("{TASK}{n} per Orsa");
    let body = format!(
        "Nota di lavoro, perché sì: {}",
        (1..=SENTENCES)
            .map(|n| format!("{}, è urgente.", quote(n)))
            .collect::<Vec<_>>()
            .join(" ")
    );
    // An extraction of more than eight sentences is cut at the output limit, however
    // large; the others find one action per sentence they read.
    let server = MockServer::start_with(move |request: &Recorded| match step(request).as_str() {
        "assignment" => chat(&no_assignment()),
        "filter" => chat(&keep_all(request)),
        "extraction" => {
            let user = message(request, 1);
            if user.matches(TASK).count() > 8 {
                return chat_finished(&json!({"people": []}), "length");
            }
            let actions: Vec<Value> = user
                .split(TASK)
                .skip(1)
                .map(|rest| {
                    let n: usize = rest.split(' ').next().unwrap().parse().unwrap();
                    let quote = quote(n);
                    json!({"text": quote, "owner": "Marco", "status": "open", "due_on": null,
                           "evidence": quote, "confidence": 0.8, "project": null})
                })
                .collect();
            chat(&json!({"people": [], "decisions": [], "actions": actions,
                         "requirements": [], "open_questions": []}))
        }
        other => panic!("{other}"),
    });
    let (_dir, mut library, client) = configured(&server, 100_000);
    let note = library.create_note("Compiti", &body).unwrap();
    let source = SourceText::from_library(&library, note.id, 0).unwrap();

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    assert_eq!(curation.parts, 1);
    // 24 sentences on one line, halved into 12 + 12, then into 6 + 6 + 6 + 6.
    assert_eq!(curation.halvings, 3);
    assert_eq!(curation.items().count(), SENTENCES);
    // The quotes still point at the characters of the note.
    for item in curation.items() {
        let Anchor::Text {
            char_start,
            char_end,
        } = item.evidence.anchor
        else {
            panic!("{item:?}");
        };
        let quoted: String = body
            .chars()
            .skip(char_start as usize)
            .take((char_end - char_start) as usize)
            .collect();
        assert_eq!(quoted, item.evidence.quote);
    }
    // Each half ends at the end of a sentence.
    for request in server.requests().iter().filter(|r| step(r) == "extraction") {
        let user = message(request, 1);
        assert_eq!(
            user.matches(TASK).count(),
            user.matches("è urgente.").count()
        );
    }
}

#[test]
fn many_candidates_are_judged_in_several_filter_requests() {
    let server = MockServer::start_with(per_line_responder);
    let (_dir, _library, client) = configured(&server, 100_000);
    let source = SourceText::from_text(SourceType::Meeting, "2026-11-04", "it", &long_meeting(60));

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    assert_eq!(curation.parts, 1);
    assert_eq!(curation.items().count(), 60);
    // A reply of 4,096 tokens judges 51 candidates at 80 tokens each: 51 + 9.
    let judged: Vec<usize> = server
        .requests()
        .iter()
        .filter(|r| step(r) == "filter")
        .map(|r| candidates(r)["actions"].as_array().unwrap().len())
        .collect();
    assert_eq!(judged, [51, 9]);
}

// --- Replies off the schema (#342) ---

/// The lines of the meeting a request reads.
fn lines_read(request: &Recorded) -> usize {
    message(request, 1).matches("] Altri: ").count()
}

/// Only the actions of a reply, the shape a cheaper model answers a long part with now
/// and then: every other list is missing.
fn only_actions(reply: &Value) -> Value {
    json!({"actions": reply["actions"]})
}

#[test]
fn a_list_written_as_a_json_string_is_read_as_the_list() {
    const LINES: usize = 120;
    let server = MockServer::start_with(|request: &Recorded| {
        if step(request) == "extraction" && message(request, 1).contains("part 2 of") {
            let mut reply = per_line_extraction(request);
            reply["actions"] = json!(reply["actions"].to_string());
            return chat(&reply);
        }
        per_line_responder(request)
    });
    let (_dir, _library, client) = configured(&server, 8_000);
    let source = SourceText::from_text(
        SourceType::Meeting,
        "2026-11-04",
        "it",
        &long_meeting(LINES),
    );

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    assert!(curation.parts >= 3, "{} parts", curation.parts);
    // Every action of part 2 is there, read from the string: nothing asked again.
    assert_eq!(curation.items().count(), LINES);
    let extractions = server
        .requests()
        .iter()
        .filter(|r| step(r) == "extraction")
        .count();
    assert_eq!(extractions, curation.parts);
    assert_eq!(curation.halvings, 0);
}

#[test]
fn a_part_answered_off_the_schema_is_read_again_in_halves() {
    const LINES: usize = 120;
    // The lines of part 2, as first asked: that request is answered with only its
    // actions, on every attempt; its halves are answered properly.
    let whole = Arc::new(AtomicU32::new(0));
    let seen = Arc::clone(&whole);
    let server = MockServer::start_with(move |request: &Recorded| {
        if step(request) == "extraction" && message(request, 1).contains("part 2 of") {
            let lines = u32::try_from(lines_read(request)).unwrap();
            let _ = seen.compare_exchange(0, lines, Ordering::SeqCst, Ordering::SeqCst);
            if seen.load(Ordering::SeqCst) == lines {
                return chat(&only_actions(&per_line_extraction(request)));
            }
        }
        per_line_responder(request)
    });
    let (_dir, _library, client) = configured(&server, 8_000);
    let source = SourceText::from_text(
        SourceType::Meeting,
        "2026-11-04",
        "it",
        &long_meeting(LINES),
    );

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    // Nothing lost: the halves found every action of the part.
    assert_eq!(curation.items().count(), LINES);
    assert_eq!(curation.halvings, 1);
    let whole = whole.load(Ordering::SeqCst) as usize;
    let part_two: Vec<(usize, String)> = server
        .requests()
        .iter()
        .filter(|r| step(r) == "extraction" && message(r, 1).contains("part 2 of"))
        .map(|r| (lines_read(r), common::llm::format(r)))
        .collect();
    // The whole part asked three times, the second and third time with the schema in
    // the prompt too; then its two halves, with the format the provider accepts.
    let half = whole / 2;
    assert_eq!(
        part_two,
        [
            (whole, "json_schema".to_owned()),
            (whole, "json_object".to_owned()),
            (whole, "json_object".to_owned()),
            (half, "json_schema".to_owned()),
            (whole - half, "json_schema".to_owned()),
        ]
    );
}

#[test]
fn a_part_still_off_the_schema_at_its_smallest_fails_saying_what_each_attempt_got() {
    let server = MockServer::start_with(|request: &Recorded| {
        if step(request) == "extraction" && message(request, 1).contains("part 2 of") {
            return chat(&only_actions(&per_line_extraction(request)));
        }
        per_line_responder(request)
    });
    let (_dir, _library, client) = configured(&server, 8_000);
    let source = SourceText::from_text(SourceType::Meeting, "2026-11-04", "it", &long_meeting(120));

    let err = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap_err();
    assert_eq!(err.code, "schema_mismatch");
    // The part, then the first half of each half, down to the third halving: three
    // attempts each.
    let part_two = server
        .requests()
        .iter()
        .filter(|r| step(r) == "extraction" && message(r, 1).contains("part 2 of"))
        .count();
    assert_eq!(
        part_two,
        4 * RetryPolicy::default().content_attempts as usize
    );
    let missing = "schema_mismatch: $.people: missing; $.decisions: missing; \
                   $.requirements: missing; $.open_questions: missing";
    for expected in [
        "the extraction reply is still not the JSON asked for after halving the request 3 times: ",
        &format!("attempt 1 (json_schema, finish_reason stop, 500 tokens in, 100 out): {missing}"),
        &format!("attempt 2 (json_object, finish_reason stop, 500 tokens in, 100 out): {missing}"),
        &format!("attempt 3 (json_object, finish_reason stop, 500 tokens in, 100 out): {missing}"),
    ] {
        assert!(
            err.detail.contains(expected),
            "{expected}\nin\n{}",
            err.detail
        );
    }
    // What the model wrote is not in it.
    assert!(!err.detail.contains("Marco"), "{}", err.detail);
}

#[test]
fn a_filter_answered_off_the_schema_judges_halves_of_the_list() {
    // A filter of more than twenty candidates answers only its actions (the
    // requirements are missing); one of fifteen answers properly.
    let server = MockServer::start_with(|request: &Recorded| {
        if step(request) == "filter"
            && candidates(request)["actions"].as_array().unwrap().len() > 20
        {
            return chat(&only_actions(&keep_all(request)));
        }
        per_line_responder(request)
    });
    let (_dir, _library, client) = configured(&server, 100_000);
    let source = SourceText::from_text(SourceType::Meeting, "2026-11-04", "it", &long_meeting(30));

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    assert_eq!(curation.parts, 1);
    assert_eq!(curation.items().count(), 30);
    assert!(curation.candidates.iter().all(|c| c.verdict.is_some()));
    assert_eq!(curation.halvings, 1);
    let judged: Vec<usize> = server
        .requests()
        .iter()
        .filter(|r| step(r) == "filter")
        .map(|r| candidates(r)["actions"].as_array().unwrap().len())
        .collect();
    assert_eq!(judged, [30, 30, 30, 15, 15]);
}

// --- Long meetings and the output limit (#140) ---

/// How the capping provider ends a reply longer than the `max_tokens` it was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    /// The reply stops mid-JSON with `finish_reason: "length"`, as the OpenAI API does.
    Length,
    /// The reply is closed after the last item that fit, so it is valid JSON without
    /// the later lists, and the finish reason says `stop`; only the usage shows that the
    /// whole output limit was spent. This is what the calibration got from Claude
    /// models on S21 and S22.
    Closed,
}

/// The quote the capping provider extracts from a transcript line: its first twelve
/// words, if the line has at least five.
fn line_quote(line: &str) -> Option<String> {
    let (_, text) = line.split_once("] Io: ").or(line.split_once("] Altri: "))?;
    let words: Vec<&str> = text.split_whitespace().take(12).collect();
    (words.len() >= 5).then(|| words.join(" "))
}

/// A fake model whose extraction finds one item per line of the part (a decision or an
/// action, by the length of the quote, so a line in two parts is the same item) and
/// whose reply, about three characters per token, is cut at
/// the request's `max_tokens` as `cut` says.
fn capping_responder(cut: Cut) -> impl Fn(&Recorded) -> Reply + Send + 'static {
    move |request| match step(request).as_str() {
        "assignment" => chat(&no_assignment()),
        "filter" => chat(&keep_all(request)),
        "extraction" => {
            let max_tokens = request.json()["max_tokens"].as_u64().unwrap() as usize;
            let user = message(request, 1);
            let mut decisions = Vec::new();
            let mut actions = Vec::new();
            for quote in user.lines().filter_map(line_quote) {
                if quote.len() % 2 == 0 {
                    decisions.push(json!({"text": quote, "date": null, "reason": null,
                        "supersedes": null, "evidence": quote, "confidence": 0.8, "project": null}));
                } else {
                    actions.push(json!({"text": quote, "owner": "Marco", "status": "open",
                        "due_on": null, "evidence": quote, "confidence": 0.8, "project": null}));
                }
            }
            let full = json!({"people": [], "decisions": decisions, "actions": actions,
                              "requirements": [], "open_questions": []});
            let text = full.to_string();
            let tokens = text.chars().count().div_ceil(3);
            if tokens <= max_tokens {
                return chat_used(&text, "stop", tokens);
            }
            match cut {
                Cut::Length => {
                    let cut: String = text.chars().take(max_tokens * 3).collect();
                    chat_used(&cut, "length", max_tokens)
                }
                Cut::Closed => {
                    let mut decisions = decisions;
                    loop {
                        let closed = json!({"people": [], "decisions": decisions}).to_string();
                        if closed.chars().count().div_ceil(3) <= max_tokens {
                            return chat_used(&closed, "stop", max_tokens);
                        }
                        decisions.pop();
                    }
                }
            }
        }
        other => panic!("{other}"),
    }
}

/// A reply with `content` as it is, and the output tokens it reports.
fn chat_used(content: &str, finish_reason: &str, completion_tokens: usize) -> Reply {
    chat_reply(MODEL, content, finish_reason, 500, completion_tokens as u64)
}

/// S22 of the evaluation set: a 48-minute meeting, about 6,250 words.
fn s22() -> SourceText {
    let text = std::fs::read_to_string(eval_root().join("data/sources/S22.md")).unwrap();
    SourceText::from_text(SourceType::Meeting, "2026-11-10", "it", &text)
}

/// The distinct quotes the capping provider finds in `source`.
fn distinct_quotes(source: &SourceText) -> usize {
    let mut quotes: Vec<String> = source.text().lines().filter_map(line_quote).collect();
    quotes.sort_unstable();
    quotes.dedup();
    quotes.len()
}

#[test]
fn a_long_meeting_cut_and_closed_by_the_provider_is_curated() {
    let server = MockServer::start_with(capping_responder(Cut::Closed));
    // The calibration ran with a context of 128,000 tokens and no output limit.
    let (_dir, _library, client) = configured(&server, 128_000);
    let source = s22();

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    assert_eq!(curation.items().count(), distinct_quotes(&source));
    assert!(
        (2..=6).contains(&curation.parts),
        "{} parts",
        curation.parts
    );
}

#[test]
fn a_meeting_of_an_hour_is_a_handful_of_parts() {
    // S22's lines, and its first ones again, up to an hour.
    let text = std::fs::read_to_string(eval_root().join("data/sources/S22.md")).unwrap();
    let (header, body) = text.split_at(text.find("\n[").unwrap() + 1);
    let lines: Vec<&str> = body.lines().collect();
    let mut hour = header.replace("48 min", "60 min");
    for (i, line) in lines
        .iter()
        .chain(&lines)
        .take(lines.len() * 60 / 48)
        .enumerate()
    {
        let (_, rest) = line.split_once("] ").unwrap();
        let second = i * 60 * 60 / (lines.len() * 60 / 48);
        hour.push_str(&format!(
            "[{:02}:{:02}:{:02}] {rest}\n",
            second / 3600,
            second / 60 % 60,
            second % 60
        ));
    }
    let source = SourceText::from_text(SourceType::Meeting, "2026-11-10", "it", &hour);
    let server = MockServer::start_with(capping_responder(Cut::Length));
    let (_dir, _library, client) = configured(&server, 128_000);

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    assert_eq!(curation.parts, 5);
    // One assignment for the whole meeting, then an extraction per part, none cut, and
    // a filter per part with candidates of its own.
    let steps: Vec<String> = server.requests().iter().map(step).collect();
    let count = |name: &str| steps.iter().filter(|s| *s == name).count();
    assert_eq!(count("assignment"), 1);
    assert_eq!(count("extraction"), curation.parts);
    assert!(count("filter") <= curation.parts, "{steps:?}");
}

#[test]
fn a_long_meeting_cut_at_the_length_limit_is_curated() {
    let server = MockServer::start_with(capping_responder(Cut::Length));
    let (_dir, _library, client) = configured(&server, 128_000);
    let source = s22();

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    assert_eq!(curation.items().count(), distinct_quotes(&source));
    // Parts sized for the reply: no extraction is cut, so one request per part.
    let extractions = server
        .requests()
        .iter()
        .filter(|r| step(r) == "extraction")
        .count();
    assert_eq!(extractions, curation.parts);
}

// --- Degenerate replies ---

#[test]
fn degenerate_replies_are_retried_then_fail_visibly() {
    let server = MockServer::start_with(|request: &Recorded| match step(request).as_str() {
        "assignment" => chat(&no_assignment()),
        _ => chat(&json!({
            "people": [{"name": "Anna", "role": null, "evidence": "Anna", "confidence": 0.0}],
            "decisions": [], "actions": [], "requirements": [], "open_questions": []
        })),
    });
    let (_dir, _library, client) = configured(&server, 100_000);
    let source = SourceText::from_text(SourceType::Note, "2026-10-01", "it", "Anna porta i dati.");

    let err = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap_err();
    assert_eq!(err.code, "degenerate_output");
    assert!(err.retryable);
    let extractions = server
        .requests()
        .iter()
        .filter(|r| step(r) == "extraction")
        .count();
    assert_eq!(
        extractions,
        RetryPolicy::default().content_attempts as usize
    );
}

#[test]
fn an_assignment_reply_still_cut_fails_for_good_naming_the_step() {
    let server = MockServer::start_with(|request: &Recorded| match step(request).as_str() {
        "assignment" => chat_finished(&json!({"assignments": []}), "length"),
        other => panic!("unexpected request {other}"),
    });
    let (_dir, _library, client) = configured(&server, 100_000);
    let source = SourceText::from_text(SourceType::Note, "2026-10-01", "it", "Anna porta i dati.");

    let err = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap_err();
    assert_eq!(err.code, "truncated");
    assert!(!err.retryable);
    assert!(
        err.detail
            .contains("the assignment reply is still cut after raising the output limit"),
        "{}",
        err.detail
    );
    // The limit it was last cut at.
    let last = server.requests().last().unwrap().json()["max_tokens"]
        .as_u64()
        .unwrap();
    assert!(
        err.detail.contains(&format!("{last} tokens")),
        "{}",
        err.detail
    );
}

#[test]
fn a_filter_that_skips_a_candidate_is_asked_again() {
    let calls = Arc::new(AtomicU32::new(0));
    let filter_calls = Arc::clone(&calls);
    let server = MockServer::start_with(move |request: &Recorded| match step(request).as_str() {
        "assignment" => chat(&no_assignment()),
        "extraction" => chat(&json!({
            "people": [], "decisions": [], "requirements": [], "open_questions": [],
            "actions": [
                {"text": "Portare i dati", "owner": "Anna", "status": "open", "due_on": null, "evidence": "Anna porta i dati", "confidence": 0.8, "project": null},
                {"text": "Rivedere i conti", "owner": "Io", "status": "closed", "due_on": null, "evidence": "ho rivisto i conti", "confidence": 0.8, "project": null}
            ]
        })),
        _ => {
            if filter_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                // Only one verdict for two candidates.
                chat(
                    &json!({"actions": [{"index": 0, "keep": true, "reason": "Impegno esplicito", "confidence": 0.9}],
                             "requirements": []}),
                )
            } else {
                chat(&keep_all(request))
            }
        }
    });
    let (_dir, _library, client) = configured(&server, 100_000);
    let source = SourceText::from_text(
        SourceType::Note,
        "2026-10-01",
        "it",
        "Anna porta i dati. Io ho rivisto i conti ieri.",
    );

    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let items: Vec<_> = curation.items().collect();
    assert_eq!(items.len(), 2);
    assert_eq!(items[1].state, ItemState::Done);
    assert_eq!(items[1].owner, Some(Owner::Me));
}

#[test]
fn a_stop_between_calls_ends_the_run() {
    let server = MockServer::start_with(|_: &Recorded| chat(&no_assignment()));
    let (_dir, _library, client) = configured(&server, 100_000);
    let source = SourceText::from_text(SourceType::Note, "2026-10-01", "it", "Anna porta i dati.");
    let err = curator::curate(&client, &source, &[], &|_| {}, &|| true).unwrap_err();
    assert_eq!(err.code, "stopped");
    assert!(server.requests().is_empty());
}

/// A short name that models also write as a placeholder ("Na", "Nil") is a name: the
/// client's check and the curator's own agree. A word that is never content ("string",
/// "null") is degenerate in both.
#[test]
fn a_person_or_project_named_like_a_placeholder_word_is_curated() {
    let responder = |project: &'static str, person: &'static str| {
        move |request: &Recorded| match step(request).as_str() {
            "assignment" => chat(&json!({
                "assignments": [], "decision_confidence": 0.8,
                "new_project": {"name": project, "description": "Il progetto di cui si parla",
                                "evidence": "porta i dati", "confidence": 0.6}
            })),
            _ => chat(&json!({
                "people": [{"name": person, "role": null, "evidence": "Na porta i dati", "confidence": 0.9}],
                "decisions": [], "actions": [], "requirements": [], "open_questions": []
            })),
        }
    };
    let source = SourceText::from_text(SourceType::Note, "2026-10-01", "it", "Na porta i dati.");

    let server = MockServer::start_with(responder("Na", "Na"));
    let (_dir, _library, client) = configured(&server, 100_000);
    let curation = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap();
    assert_eq!(curation.people[0].name, "Na");
    assert_eq!(curation.assignment.new_project.unwrap().name, "Na");

    for (project, person) in [("string", "Na"), ("Na", "string"), ("Na", "null")] {
        let server = MockServer::start_with(responder(project, person));
        let (_dir, _library, client) = configured(&server, 100_000);
        let err = curator::curate(&client, &source, &[], &|_| {}, &|| false).unwrap_err();
        assert_eq!(err.code, "degenerate_output", "{project} {person}");
    }
}
