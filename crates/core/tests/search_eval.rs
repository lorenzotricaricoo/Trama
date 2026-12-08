//! What full-text search finds on a set of questions (#287), with no model and no network.
//!
//! The synthetic sources of `evals/curator/data/` go into a temporary library, with the
//! knowledge the ground truth says a right curator keeps: projects, people, decisions,
//! actions, requirements and open questions, with the links the curator makes (an action
//! closed, a decision replaced, an action updated). The questions of
//! `evals/curator/data/questions.json` then go through the search functions of the core,
//! and what comes back is compared with what each question expects.
//!
//! The numbers are printed by the ignored test `report`:
//!
//! ```sh
//! cargo test -p trama-core --test search_eval -- --ignored --nocapture
//! ```
//!
//! The other tests check the library and the measure. See `docs/development/search-eval.md`.

mod common;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use common::knowledge::{fields, user_creates};
use common::{DAY, ManualClock, library};
use serde_json::{Value, json};
use tempfile::TempDir;
use trama_core::storage::*;

// --- The test set ---

fn data_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../evals/curator/data")
}

fn read(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The truth of every source, in the order the curator reads them, each with its text.
fn truths() -> Vec<Value> {
    let root = data_root();
    let mut truths: Vec<Value> = std::fs::read_dir(root.join("truth"))
        .unwrap()
        .map(|entry| read(&entry.unwrap().path()))
        .collect();
    truths.sort_by_key(|t| {
        (
            t["date"].as_str().unwrap().to_owned(),
            t["id"].as_str().unwrap().to_owned(),
        )
    });
    for truth in &mut truths {
        let text = std::fs::read_to_string(root.join(truth["file"].as_str().unwrap())).unwrap();
        truth["text"] = Value::from(text);
    }
    truths
}

/// A question with what it expects, in the ids of the truth.
struct Question {
    id: String,
    text: String,
    kind: String,
    items: Vec<String>,
    people: Vec<String>,
    projects: Vec<String>,
    /// The sources of the expected items, and the ones the question names.
    sources: Vec<String>,
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The questions of `questions.json`, then those about summaries (`summaries.json`, of
/// the kind `summary`, #369).
fn questions() -> Vec<Question> {
    let asked = read(&data_root().join("questions.json"));
    let about_summaries = read(&data_root().join("summaries.json"));
    asked["questions"]
        .as_array()
        .unwrap()
        .iter()
        .chain(about_summaries["questions"].as_array().unwrap())
        .map(|q| {
            let expect = &q["expect"];
            let items = strings(&expect["items"]);
            let mut sources: Vec<String> = items
                .iter()
                .map(|id| id.split('-').next().unwrap().to_owned())
                .chain(strings(&expect["sources"]))
                .collect();
            sources.sort();
            sources.dedup();
            Question {
                id: q["id"].as_str().unwrap().into(),
                text: q["question"].as_str().unwrap().into(),
                kind: q["kind"].as_str().unwrap().into(),
                items,
                people: strings(&expect["people"]),
                projects: strings(&expect["projects"]),
                sources,
            }
        })
        .collect()
}

// --- The library ---

/// The library the questions are asked of, and the ids of the truth for what is in it.
struct World {
    _dir: TempDir,
    library: Library,
    items: Vec<Item>,
    item_ids: HashMap<String, Id>,
    person_ids: HashMap<String, Id>,
    project_ids: HashMap<String, Id>,
    source_ids: HashMap<String, Id>,
    /// The other way round.
    names: HashMap<Id, String>,
    /// The source each version belongs to.
    version_sources: HashMap<Id, Id>,
    /// What one search matches in a source, as the words of each: a line of a transcript,
    /// the whole text of a note.
    units: HashMap<Id, Vec<Vec<String>>>,
    people: usize,
    projects: usize,
    sources: usize,
    /// Whether the meetings of `summaries.json` have their summary.
    summarized: bool,
}

/// The title the app would give a source: the heading of a note, the quoted name of a
/// document. A meeting has none until its summary writes one, so it has none here.
fn title_of(truth: &Value) -> String {
    let text = truth["text"].as_str().unwrap();
    if truth["type"] == "document" {
        let first = text.lines().next().unwrap_or_default();
        return first
            .split('"')
            .nth(1)
            .map(str::to_owned)
            .unwrap_or_default();
    }
    text.lines()
        .find_map(|line| line.strip_prefix("# "))
        .unwrap_or_default()
        .to_owned()
}

/// The lines of a transcript file as segments: `[00:01:12] Altri: text`.
fn segments_of(text: &str) -> Vec<NewSegment> {
    text.lines()
        .filter_map(|line| {
            let (clock, rest) = line.strip_prefix('[')?.split_once("] ")?;
            let mut parts = clock.split(':').map(|n| n.parse::<i64>().unwrap());
            let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
            let (who, said) = rest.split_once(": ")?;
            let role = match who {
                "Io" => Role::Me,
                "Altri" => Role::Others,
                _ => return None,
            };
            let start_ms = ((h * 60 + m) * 60 + s) * 1000;
            Some(NewSegment {
                role,
                start_ms,
                end_ms: start_ms + 900,
                text: said.to_owned(),
            })
        })
        .collect()
}

fn squash(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A quote of a source, anchored where it is said: its characters in a note, its
/// segment in a transcript.
fn anchored(library: &Library, version: &Version, role: EvidenceRole, quote: &str) -> NewEvidence {
    let mut evidence = NewEvidence {
        role,
        version_id: version.id,
        segment_id: None,
        recording_note_id: None,
        char_start: None,
        char_end: None,
        quote: quote.to_owned(),
    };
    if let Some(body) = &version.body {
        let at = body
            .find(quote)
            .unwrap_or_else(|| panic!("{quote:?} is not in the note"));
        let start = body[..at].chars().count() as u32;
        evidence.char_start = Some(start);
        evidence.char_end = Some(start + quote.chars().count() as u32);
    } else {
        let wanted = squash(quote);
        let segments = library.segments(version.id).unwrap();
        let segment = segments
            .iter()
            .find(|s| squash(&s.text).contains(&wanted))
            .unwrap_or_else(|| panic!("{quote:?} is in no segment"));
        evidence.segment_id = Some(segment.id);
    }
    evidence
}

fn apply(library: &mut Library, change: NewChange) -> Id {
    library
        .apply_change(change)
        .unwrap()
        .applied()
        .expect("the change is applied")
        .target_id
}

/// The key of a truth item: the id of a decision or an action, and the position in the
/// list (from 1, optional items included) for a requirement or an open question.
fn item_key(source: &str, letter: &str, position: usize, entry: &Value) -> String {
    entry["id"]
        .as_str()
        .map_or_else(|| format!("{source}-{letter}{position}"), str::to_owned)
}

const KINDS: [(&str, &str, &str); 4] = [
    ("d", "decisions", "decision"),
    ("a", "actions", "action"),
    ("r", "requirements", "requirement"),
    ("q", "open_questions", "open_question"),
];

/// The library a perfect curator would have written from the sources: the items the
/// truth keeps (the optional ones are left out), an action closed or updated in a later
/// source changed where it was first said, a decision replaced marked so and pointing at
/// its replacement. With `summarized`, the meetings of `summaries.json` have their
/// summary, which gives them their title as in the app.
fn build(summarized: bool) -> World {
    let (dir, _clock, mut library) = library();
    let truths = truths();
    let summaries = read(&data_root().join("summaries.json"));
    let mut world_names: HashMap<Id, String> = HashMap::new();

    let mut project_ids = HashMap::new();
    let projects = read(&data_root().join("projects.json"));
    for project in projects["projects"].as_array().unwrap() {
        let id = user_creates(
            &mut library,
            TargetKind::Project,
            json!({"name": project["name"], "description": project["description"]}),
        );
        let key = project["id"].as_str().unwrap().to_owned();
        world_names.insert(id, key.clone());
        project_ids.insert(key, id);
    }

    // A person named by a first name alone, when another is named in full with it, is a
    // doubt the app asks about, not a person.
    let people: Vec<(String, String)> = {
        let mut seen: Vec<(String, String)> = Vec::new();
        for truth in &truths {
            for person in truth["entities"]["people"].as_array().unwrap() {
                let name = person["name"].as_str().unwrap().to_owned();
                let role = person["role"].as_str().unwrap_or_default().to_owned();
                match seen.iter_mut().find(|(n, _)| *n == name) {
                    Some((_, known)) if known.is_empty() => *known = role,
                    Some(_) => {}
                    None => seen.push((name, role)),
                }
            }
        }
        let names: Vec<String> = seen.iter().map(|(n, _)| n.clone()).collect();
        seen.into_iter()
            .filter(|(name, _)| {
                name.contains(' ')
                    || !names
                        .iter()
                        .any(|other| other.starts_with(&format!("{name} ")))
            })
            .collect()
    };
    let mut person_ids = HashMap::new();
    for (name, role) in &people {
        let id = user_creates(
            &mut library,
            TargetKind::Person,
            json!({"name": name, "role": role}),
        );
        world_names.insert(id, name.clone());
        person_ids.insert(name.clone(), id);
    }

    let mut source_ids = HashMap::new();
    let mut item_ids: HashMap<String, Id> = HashMap::new();
    let mut version_sources = HashMap::new();
    let mut units: HashMap<Id, Vec<Vec<String>>> = HashMap::new();
    for (n, truth) in truths.iter().enumerate() {
        let sid = truth["id"].as_str().unwrap().to_owned();
        let text = truth["text"].as_str().unwrap();
        let (source, version) = if truth["type"] == "meeting" {
            let language = truth["language"].as_str().unwrap_or("it");
            let source = library
                .create_meeting(language, ManualClock::START + n as i64 * DAY)
                .unwrap();
            let version = library
                .add_transcription(source.id, "synthetic", &segments_of(text))
                .unwrap();
            (source, version)
        } else {
            let source = library.create_note(&title_of(truth), text).unwrap();
            let version = library.current_version(source.id).unwrap().unwrap();
            (source, version)
        };
        let lines: Vec<String> = if version.body.is_some() {
            vec![text.to_owned()]
        } else {
            library
                .segments(version.id)
                .unwrap()
                .into_iter()
                .map(|s| s.text)
                .collect()
        };
        let mut lines = lines;
        if let Some(summary) = summaries["summaries"].get(&sid).filter(|_| summarized) {
            let key_points: Vec<KeyPoint> = summary["key_points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|point| {
                    KeyPoint::at(
                        point["text"].as_str().unwrap(),
                        point["at_ms"].as_i64().unwrap(),
                    )
                })
                .collect();
            let summary = NewSummary {
                title: summary["title"].as_str().unwrap().into(),
                body: summary["body"].as_str().unwrap().into(),
                key_points,
                language: truth["language"].as_str().unwrap_or("it").into(),
                model: "hand-written".into(),
                prompt_version: "eval".into(),
            };
            library.add_summary(version.id, &summary).unwrap();
            // What one search matches of a summary: its title, its text, a key point.
            lines.extend([summary.title.clone(), summary.body.clone()]);
            lines.extend(summary.key_points.iter().map(|point| point.text.clone()));
        }
        units.insert(source.id, lines.iter().map(|l| words_of(l)).collect());
        world_names.insert(source.id, sid.clone());
        source_ids.insert(sid.clone(), source.id);
        version_sources.insert(version.id, source.id);

        let truth_projects = strings(&truth["projects"]);
        for (letter, list, kind) in KINDS {
            for (at, entry) in truth["entities"][list]
                .as_array()
                .unwrap()
                .iter()
                .enumerate()
            {
                if entry["optional"] == true {
                    continue;
                }
                let key = item_key(&sid, letter, at + 1, entry);
                let said = |library: &Library, role| {
                    anchored(library, &version, role, entry["evidence"].as_str().unwrap())
                };
                let links: Vec<(&str, &str)> = entry["links"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|l| (l["to"].as_str().unwrap(), l["relation"].as_str().unwrap()))
                    .collect();
                let linked_to = links
                    .first()
                    .map(|(to, _)| *item_ids.get(*to).expect("an earlier item"));
                let owner = entry["owner"]
                    .as_str()
                    .filter(|name| *name != "Io")
                    .map(|name| *person_ids.get(name).expect("a person of the sources"));
                let due_on = match &entry["due_on"] {
                    Value::Array(accepted) => accepted.first().cloned().unwrap_or(Value::Null),
                    other => other.clone(),
                };

                if let Some((_, "closes")) = links.first().copied() {
                    let change =
                        NewChange::close(Actor::Curator, linked_to.unwrap(), ItemState::Done)
                            .with_evidence(vec![said(&library, EvidenceRole::Closed)]);
                    apply(&mut library, change);
                    continue;
                }
                if let Some((_, "updates")) = links.first().copied() {
                    let mut after = fields(json!({"text": entry["text"]}));
                    if let Some(owner) = owner {
                        after.insert("owner_id".into(), owner.to_string().into());
                    }
                    if due_on.is_string() {
                        after.insert("due_on".into(), due_on.clone());
                    }
                    let change = NewChange::update(
                        Actor::Curator,
                        TargetKind::Item,
                        linked_to.unwrap(),
                        after,
                    )
                    .with_evidence(vec![said(&library, EvidenceRole::Updated)]);
                    apply(&mut library, change);
                    continue;
                }

                let project = match entry.get("project") {
                    Some(Value::String(p)) => Some(p.as_str()),
                    Some(_) => None,
                    None if truth_projects.len() == 1 => Some(truth_projects[0].as_str()),
                    None => None,
                };
                let state = match kind {
                    "action" if entry["status"] == "closed" => "done",
                    "action" | "open_question" => "open",
                    _ => "active",
                };
                let mut after = fields(json!({
                    "kind": kind,
                    "text": entry["text"],
                    "state": state,
                }));
                if let Some(project) = project {
                    after.insert("project_id".into(), project_ids[project].to_string().into());
                }
                if let Some(owner) = owner {
                    after.insert("owner_id".into(), owner.to_string().into());
                }
                if due_on.is_string() {
                    after.insert("due_on".into(), due_on.clone());
                }
                if let Some(date) = entry["date"].as_str() {
                    after.insert("decided_on".into(), date.into());
                }
                let change = NewChange::create(Actor::Curator, TargetKind::Item, after)
                    .with_evidence(vec![said(&library, EvidenceRole::Opened)]);
                let replacing_quote = said(&library, EvidenceRole::Closed);
                let id = apply(&mut library, change);
                item_ids.insert(key.clone(), id);
                world_names.insert(id, key);

                if let Some((_, "replaces")) = links.first().copied() {
                    let after = fields(json!({
                        "state": "replaced",
                        "replaced_by_id": id.to_string(),
                    }));
                    let change = NewChange::update(
                        Actor::Curator,
                        TargetKind::Item,
                        linked_to.unwrap(),
                        after,
                    )
                    .with_evidence(vec![replacing_quote]);
                    apply(&mut library, change);
                }
            }
        }
    }

    let items: Vec<Item> = library
        .items(&ItemFilter::default())
        .unwrap()
        .into_iter()
        .map(|found| found.item)
        .collect();
    assert_eq!(items.len(), item_ids.len(), "every item is in the library");
    World {
        _dir: dir,
        items,
        item_ids,
        people: person_ids.len(),
        projects: project_ids.len(),
        sources: source_ids.len(),
        person_ids,
        project_ids,
        source_ids,
        names: world_names,
        version_sources,
        units,
        summarized,
        library,
    }
}

// --- The queries ---

/// Lower case, without accents, split at anything that is not a letter or a digit: the
/// words the index holds.
fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ä' => 'a',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ò' | 'ó' | 'ô' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            other => other,
        })
        .collect::<String>()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// How many of `words` start a word of the unit that has most of them.
fn coverage(units: &[Vec<String>], words: &[String]) -> usize {
    let folded: Vec<String> = words.iter().map(|w| words_of(w).concat()).collect();
    units
        .iter()
        .map(|unit| {
            folded
                .iter()
                .filter(|w| unit.iter().any(|token| token.starts_with(w.as_str())))
                .count()
        })
        .max()
        .unwrap_or(0)
}

/// How the words of a question become a search.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
enum Form {
    /// The question as typed, to the search of the app: every word must be there, as the
    /// start of a word.
    Verbatim,
    /// Its content words only, to the same search: every one must be there.
    Keywords,
    /// Its content words, any of them, best first. Not a function of the core: one search
    /// per word, merged here (see [`any_word`]).
    AnyWord,
    /// The question as typed, to the search of the app since #369 (`find_knowledge`,
    /// `find_sources`): every word, and any word of three letters or more when every word
    /// finds nothing, most words first.
    App,
}

/// Words that say nothing about the subject of a question, in Italian and English.
const STOP_WORDS: &[&str] = &[
    "a", "ad", "al", "alla", "alle", "agli", "ai", "anche", "che", "chi", "ci", "come", "con",
    "cosa", "da", "dal", "dalla", "del", "della", "delle", "dei", "degli", "dello", "dell", "di",
    "dove", "e", "è", "ed", "fa", "fra", "gli", "ha", "hanno", "i", "il", "in", "io", "it", "la",
    "le", "lo", "ma", "ne", "nei", "nel", "nella", "nelle", "non", "o", "ogni", "per", "perché",
    "perche", "può", "poi", "qual", "quale", "quali", "quando", "quanti", "quanto", "quanta",
    "quante", "sarà", "se", "si", "sono", "su", "sul", "sulla", "tra", "un", "una", "uno", "è",
    "the", "of", "to", "and", "or", "for", "on", "at", "by", "with", "from", "is", "are", "be",
    "was", "were", "will", "do", "did", "does", "we", "you", "our", "what", "when", "why", "who",
    "how", "where", "which", "does", "has", "have", "an", "as", "that", "this",
];

/// The words of a question that name what it is about: lower case, split at anything that
/// is not a letter or a digit (an apostrophe too), without the words of
/// [`STOP_WORDS`] and the single letters left of an elision.
fn content_words(question: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in question
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 2 && !STOP_WORDS.contains(word))
    {
        if !words.iter().any(|known| known == word) {
            words.push(word.to_owned());
        }
    }
    words
}

/// What a search returns, best first in each kind of result.
#[derive(Default, Clone)]
struct Found {
    items: Vec<Id>,
    people: Vec<Id>,
    projects: Vec<Id>,
    sources: Vec<Id>,
    /// How many of the words searched each result has (`Form::AnyWord`).
    matched: HashMap<Id, usize>,
    words: usize,
    /// The search fell back on any word (`Form::App`).
    some_words: bool,
}

const LIMIT: u32 = 10;

/// The search of the app, as the command bar calls it: the knowledge (names and items)
/// and the sources (titles, transcripts, notes).
fn typed(library: &Library, input: &str, words: usize) -> Found {
    let knowledge = library.search_knowledge(input, LIMIT).unwrap();
    let sources = library.search_sources(input, None, LIMIT).unwrap();
    let mut found = Found {
        items: knowledge.items.iter().map(|m| m.record.id).collect(),
        people: knowledge.people.iter().map(|m| m.record.id).collect(),
        projects: knowledge.projects.iter().map(|m| m.record.id).collect(),
        sources: sources.iter().map(|s| s.item.source.id).collect(),
        matched: HashMap::new(),
        words,
        some_words: false,
    };
    // Every result of an AND search has every word.
    let all: Vec<Id> = [&found.items, &found.people, &found.projects, &found.sources]
        .into_iter()
        .flatten()
        .copied()
        .collect();
    found.matched = all.into_iter().map(|id| (id, words)).collect();
    found
}

/// Any word, best first: one search per word (as the app would take it typed alone),
/// merged. A result scores the rarity of the words it has (`ln((N + 1) / (df + 0.5))`,
/// `df` the results of the word of its kind, `N` all the records of the kind), the way
/// an OR query ranks, without the length of the text.
fn any_word(world: &World, words: &[String]) -> Found {
    #[derive(Default)]
    struct Score {
        total: f64,
        words: usize,
        first: usize,
    }
    let totals = [
        world.items.len(),
        world.people,
        world.projects,
        world.sources,
    ];
    let mut scores: [HashMap<Id, Score>; 4] = Default::default();
    for word in words {
        let knowledge = world.library.search_knowledge(word, 400).unwrap();
        let sources = world.library.search_sources(word, None, 400).unwrap();
        let lists: [Vec<Id>; 4] = [
            knowledge.items.iter().map(|m| m.record.id).collect(),
            knowledge.people.iter().map(|m| m.record.id).collect(),
            knowledge.projects.iter().map(|m| m.record.id).collect(),
            sources.iter().map(|s| s.item.source.id).collect(),
        ];
        for (channel, list) in lists.iter().enumerate() {
            let rarity = ((totals[channel] as f64 + 1.0) / (list.len() as f64 + 0.5)).ln();
            for (at, id) in list.iter().enumerate() {
                let score = scores[channel].entry(*id).or_insert_with(|| Score {
                    first: usize::MAX,
                    ..Score::default()
                });
                score.total += rarity;
                score.words += 1;
                score.first = score.first.min(at);
            }
        }
    }
    let mut found = Found {
        words: words.len(),
        ..Found::default()
    };
    let mut ranked: Vec<Vec<Id>> = Vec::new();
    for channel in scores {
        let mut list: Vec<(Id, Score)> = channel.into_iter().collect();
        list.sort_by(|(a, x), (b, y)| {
            y.total
                .total_cmp(&x.total)
                .then(x.first.cmp(&y.first))
                .then(a.cmp(b))
        });
        for (id, score) in &list {
            found.matched.insert(*id, score.words);
        }
        ranked.push(list.into_iter().map(|(id, _)| id).collect());
    }
    let mut ranked = ranked.into_iter();
    found.items = ranked.next().unwrap();
    found.people = ranked.next().unwrap();
    found.projects = ranked.next().unwrap();
    found.sources = ranked.next().unwrap();
    // A search matches the words in one line of a transcript or in one note, not spread
    // over a whole meeting: count them there.
    for id in &found.sources {
        found.matched.insert(*id, coverage(&world.units[id], words));
    }
    found
}

/// The words of three letters or more of `question`, once each, as the any-word search of
/// the core takes them (folded here, as [`words_of`] folds the text they are counted in).
fn long_words(question: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in words_of(question) {
        if word.chars().count() >= 3 && !words.contains(&word) {
            words.push(word);
        }
    }
    words
}

/// The search of the app since #369, as the command bar calls it.
fn app(world: &World, question: &str) -> Found {
    let knowledge = world.library.find_knowledge(question, LIMIT).unwrap();
    let sources = world.library.find_sources(question, None, LIMIT).unwrap();
    if knowledge.matched == Matched::AllWords && sources.matched == Matched::AllWords {
        return typed(
            &world.library,
            question,
            question.split_whitespace().count(),
        );
    }
    let words = long_words(question);
    let mut found = Found {
        items: knowledge.items.iter().map(|m| m.record.id).collect(),
        people: knowledge.people.iter().map(|m| m.record.id).collect(),
        projects: knowledge.projects.iter().map(|m| m.record.id).collect(),
        sources: sources.results.iter().map(|s| s.item.source.id).collect(),
        matched: HashMap::new(),
        words: words.len(),
        some_words: true,
    };
    // How many of the words each result has in one place: an item's text, a line of a
    // transcript, a note, a part of a summary. A name has one of them at least.
    for m in &knowledge.items {
        let text = words_of(&m.record.text);
        found
            .matched
            .insert(m.record.id, coverage(std::slice::from_ref(&text), &words));
    }
    for id in found.people.iter().chain(&found.projects) {
        found.matched.insert(*id, 1);
    }
    for id in &found.sources {
        found
            .matched
            .insert(*id, coverage(&world.units[id], &words));
    }
    found
}

fn ask(world: &World, form: Form, question: &str) -> Found {
    let words = content_words(question);
    match form {
        Form::Verbatim => typed(
            &world.library,
            question,
            question.split_whitespace().count(),
        ),
        Form::Keywords => typed(&world.library, &words.join(" "), words.len()),
        Form::AnyWord => any_word(world, &words),
        Form::App => app(world, question),
    }
}

/// Results kept ahead of the links: the first of each kind.
const DIRECT: usize = 5;
/// Results of each kind the links start from.
const SEEDS: usize = 5;
/// Items followed from a person.
const OWNED: usize = 5;

/// What the first results link to, one hop: for an item, the decision that replaced it
/// or that it replaced, its sources (where it was said, closed or updated), its project
/// and its owner; for a person, the actions they own. The first [`DIRECT`] results of
/// each kind stay first, the linked ones follow, then the rest of the direct results.
fn with_links(world: &World, found: &Found) -> Found {
    let mut linked = Found::default();
    let push = |list: &mut Vec<Id>, id: Id| {
        if !list.contains(&id) {
            list.push(id);
        }
    };
    for id in found.items.iter().take(SEEDS) {
        let item = world.items.iter().find(|item| item.id == *id).unwrap();
        if let Some(replacement) = item.replaced_by_id {
            push(&mut linked.items, replacement);
        }
        for other in &world.items {
            if other.replaced_by_id == Some(*id) {
                push(&mut linked.items, other.id);
            }
        }
        for quote in &world.library.item(*id).unwrap().evidence {
            push(
                &mut linked.sources,
                world.version_sources[&quote.version_id],
            );
        }
        if let Some(project) = item.project_id {
            push(&mut linked.projects, project);
        }
        if let Some(owner) = item.owner_id {
            push(&mut linked.people, owner);
        }
    }
    for id in found.people.iter().take(SEEDS) {
        for item in world
            .items
            .iter()
            .filter(|i| i.owner_id == Some(*id))
            .take(OWNED)
        {
            push(&mut linked.items, item.id);
        }
    }
    let merge = |direct: &[Id], linked: &[Id]| -> Vec<Id> {
        let mut list: Vec<Id> = direct.iter().take(DIRECT).copied().collect();
        for id in linked.iter().chain(direct.iter().skip(DIRECT)) {
            push(&mut list, *id);
        }
        list
    };
    Found {
        items: merge(&found.items, &linked.items),
        people: merge(&found.people, &linked.people),
        projects: merge(&found.projects, &linked.projects),
        sources: merge(&found.sources, &linked.sources),
        matched: found.matched.clone(),
        words: found.words,
        some_words: found.some_words,
    }
}

// --- The measure ---

/// What a question expects, as library ids, by kind of result.
struct Expected {
    channels: Vec<HashSet<Id>>,
}

fn expected(world: &World, question: &Question) -> Expected {
    let ids = |names: &[String], map: &HashMap<String, Id>| -> HashSet<Id> {
        names
            .iter()
            .map(|name| {
                *map.get(name)
                    .unwrap_or_else(|| panic!("{} expects {name}", question.id))
            })
            .collect()
    };
    Expected {
        channels: vec![
            ids(&question.items, &world.item_ids),
            ids(&question.people, &world.person_ids),
            ids(&question.projects, &world.project_ids),
            ids(&question.sources, &world.source_ids),
        ],
    }
}

fn channels(found: &Found) -> [&Vec<Id>; 4] {
    [&found.items, &found.people, &found.projects, &found.sources]
}

/// What one search of one question amounts to.
#[derive(Debug, Clone, PartialEq)]
struct Outcome {
    /// Of what the question expects, the share in the first 3, 5 and 10 results of its
    /// kind.
    recall_3: f64,
    recall_5: f64,
    recall_10: f64,
    /// Of the first 3, 5 and 10 results of the kinds the question expects, the share not
    /// expected; `None` when there are none.
    noise_3: Option<f64>,
    noise_5: Option<f64>,
    noise: Option<f64>,
    /// Anything came back, of any kind.
    returned: bool,
    /// Something came back that has at least half of the words searched.
    above_cut: bool,
}

fn judge(expected: &Expected, found: &Found) -> Outcome {
    let (mut wanted, mut in_5, mut in_10, mut returned, mut unexpected) = (0, 0, 0, 0, 0);
    let (mut returned_5, mut unexpected_5) = (0, 0);
    let (mut in_3, mut returned_3, mut unexpected_3) = (0, 0, 0);
    for (want, got) in expected.channels.iter().zip(channels(found)) {
        if want.is_empty() {
            continue;
        }
        wanted += want.len();
        in_3 += got.iter().take(3).filter(|id| want.contains(id)).count();
        returned_3 += got.iter().take(3).count();
        unexpected_3 += got.iter().take(3).filter(|id| !want.contains(id)).count();
        in_5 += got.iter().take(5).filter(|id| want.contains(id)).count();
        in_10 += got.iter().take(10).filter(|id| want.contains(id)).count();
        returned_5 += got.iter().take(5).count();
        unexpected_5 += got.iter().take(5).filter(|id| !want.contains(id)).count();
        returned += got.iter().take(10).count();
        unexpected += got.iter().take(10).filter(|id| !want.contains(id)).count();
    }
    let share = |n: usize| {
        if wanted == 0 {
            0.0
        } else {
            n as f64 / wanted as f64
        }
    };
    let need = found.words.div_ceil(2).max(1);
    Outcome {
        recall_3: share(in_3),
        recall_5: share(in_5),
        recall_10: share(in_10),
        noise_3: (returned_3 > 0).then(|| unexpected_3 as f64 / returned_3 as f64),
        noise_5: (returned_5 > 0).then(|| unexpected_5 as f64 / returned_5 as f64),
        noise: (returned > 0).then(|| unexpected as f64 / returned as f64),
        returned: channels(found).iter().any(|list| !list.is_empty()),
        above_cut: channels(found)
            .iter()
            .flat_map(|list| list.iter())
            .any(|id| found.matched.get(id).copied().unwrap_or(0) >= need),
    }
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let values: Vec<f64> = values.collect();
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

fn percent(value: Option<f64>) -> String {
    value.map_or("-".into(), |v| format!("{:.0}%", v * 100.0))
}

// --- The tests ---

#[test]
fn the_library_holds_what_the_questions_expect() {
    let world = build(false);
    for question in &questions() {
        expected(&world, question);
    }
    assert_eq!(world.sources, 28);
    assert_eq!(world.projects, 4);
    // The first names alone (Marco, Giulia) are not people; the single names said in
    // full nowhere (Federico, Nadia) are.
    assert!(world.person_ids.contains_key("Federico"));
    assert!(!world.person_ids.contains_key("Marco"));

    let item = |key: &str| {
        world
            .items
            .iter()
            .find(|i| i.id == world.item_ids[key])
            .unwrap()
    };
    // A decision replaced points at its replacement.
    let sso = item("S01-d1");
    assert_eq!(sso.state, ItemState::Replaced);
    assert_eq!(sso.replaced_by_id, Some(world.item_ids["S07-d1"]));
    // An action closed later is done; one updated has its new text and deadline.
    assert_eq!(item("S03-a2").state, ItemState::Done);
    let plan = item("S08-a3");
    assert!(plan.text.contains("clienti in più"), "{}", plan.text);
    assert_eq!(plan.due_on.as_deref(), Some("2026-10-30"));
    // What a closing action says is no item of its own.
    assert!(!world.item_ids.contains_key("S07-a1"));
    // A requirement and an open question are named by their position.
    assert!(item("S03-r1").text.contains("sette"));
    assert!(item("S03-q1").text.contains("owner dei dati"));
    // Every item has the quote it was said in.
    for found in world.library.items(&ItemFilter::default()).unwrap() {
        assert!(!found.evidence.is_empty(), "{}", found.item.text);
    }
}

#[test]
fn content_words_leave_out_the_words_of_a_question() {
    assert_eq!(
        content_words("Dopo quante ore scade il magic link?"),
        ["dopo", "ore", "scade", "magic", "link"]
    );
    assert_eq!(
        content_words("Chi manda l'invito al portale?"),
        ["manda", "invito", "portale"]
    );
    assert_eq!(
        content_words("Why did we move push notifications to a new provider?"),
        ["move", "push", "notifications", "new", "provider"]
    );
}

#[test]
fn the_forms_ask_the_search_of_the_core() {
    let world = build(false);
    let magic = world.item_ids["S19-d2"];
    // The question as typed has a word no item has; its content words find the item.
    let verbatim = ask(
        &world,
        Form::Verbatim,
        "Dopo quante ore scade il magic link?",
    );
    assert!(verbatim.items.is_empty());
    let keywords = ask(
        &world,
        Form::Keywords,
        "Dopo quante ore scade il magic link?",
    );
    assert_eq!(keywords.items.first(), Some(&magic));
    // Any word finds at least what all the words find.
    let any = ask(
        &world,
        Form::AnyWord,
        "Dopo quante ore scade il magic link?",
    );
    assert!(keywords.items.iter().all(|id| any.items.contains(id)));
    assert!(keywords.sources.iter().all(|id| any.sources.contains(id)));
    assert_eq!(any.items.first(), Some(&magic));
    // The app's search falls back on any word, and puts the item with most words first.
    let app = ask(&world, Form::App, "Dopo quante ore scade il magic link?");
    assert!(app.some_words);
    assert_eq!(app.items.first(), Some(&magic));
    // A question whose words are all in one item is searched as typed.
    let typed = ask(&world, Form::App, "magic link");
    assert!(!typed.some_words);
    assert_eq!(typed.items, ask(&world, Form::Verbatim, "magic link").items);
}

/// The summaries of `summaries.json` (#369) go into the library: they title their
/// meetings, and a question in their words finds the meeting.
#[test]
fn the_summaries_are_searched() {
    let world = build(true);
    let s07 = world.source_ids["S07"];
    assert_eq!(
        world.library.source(s07).unwrap().title,
        "Pilota del portale: accesso senza SSO"
    );
    let found = ask(
        &world,
        Form::App,
        "Quale compromesso abbiamo accettato per non far slittare il pilota?",
    );
    assert!(found.some_words);
    assert_eq!(found.sources.first(), Some(&s07));
    // A word only the summary has finds the meeting as typed.
    let typed = ask(&world, Form::Verbatim, "compromesso pilota");
    assert_eq!(typed.sources, [s07]);
    assert!(world.summarized);
}

#[test]
fn the_links_add_what_an_item_is_tied_to() {
    let world = build(false);
    let new = world.item_ids["S07-d1"];
    let old = world.item_ids["S01-d1"];
    let direct = Found {
        items: vec![new],
        words: 1,
        ..Found::default()
    };
    let linked = with_links(&world, &direct);
    assert_eq!(linked.items, [new, old], "the decision it replaced");
    // One hop: the sources of the item itself, not those of the item it replaced.
    assert_eq!(linked.sources, [world.source_ids["S07"]]);
    // The replaced decision has the quote that replaced it, and its own.
    let from_old = with_links(
        &world,
        &Found {
            items: vec![old],
            ..Found::default()
        },
    );
    assert_eq!(from_old.items, [old, new]);
    assert!(from_old.sources.contains(&world.source_ids["S01"]));
    assert!(from_old.sources.contains(&world.source_ids["S07"]));
    assert_eq!(linked.projects, [world.project_ids["faro"]]);
    // The first five stay first.
    let many = Found {
        items: world.items.iter().take(8).map(|i| i.id).collect(),
        ..Found::default()
    };
    assert_eq!(&with_links(&world, &many).items[..5], &many.items[..5]);
}

#[test]
fn the_measure_counts_what_is_found_and_what_is_not_expected() {
    let (a, b, c, d) = (
        Id::from_u128(1),
        Id::from_u128(2),
        Id::from_u128(3),
        Id::from_u128(4),
    );
    let expected = Expected {
        channels: vec![[a, b].into(), HashSet::new(), HashSet::new(), [d].into()],
    };
    let found = Found {
        items: vec![c, a],
        sources: vec![d],
        people: vec![c],
        matched: [(c, 1), (a, 2), (d, 2)].into(),
        words: 3,
        ..Found::default()
    };
    let outcome = judge(&expected, &found);
    // a and d of the three expected; the person is not looked at (nothing expected of
    // people), c is the one result of three that is not expected.
    assert_eq!(outcome.recall_5, 2.0 / 3.0);
    assert_eq!(outcome.recall_10, 2.0 / 3.0);
    assert_eq!(outcome.noise, Some(1.0 / 3.0));
    assert!(outcome.returned);
    assert!(outcome.above_cut, "a has 2 of 3 words");
    // Nothing returned: no noise, no result, nothing above the cut.
    let none = judge(
        &expected,
        &Found {
            words: 3,
            ..Found::default()
        },
    );
    assert_eq!(
        (none.recall_10, none.noise, none.returned, none.above_cut),
        (0.0, None, false, false)
    );
    // A result with one word of three is under the cut.
    let weak = Found {
        items: vec![c],
        matched: [(c, 1)].into(),
        words: 3,
        ..Found::default()
    };
    assert!(judge(&expected, &weak).returned);
    assert!(!judge(&expected, &weak).above_cut);
}

/// One way of asking, on one library: what the report measures.
struct Run<'w> {
    name: &'static str,
    /// Its column in the table by question.
    short: &'static str,
    world: &'w World,
    form: Form,
}

/// One question's outcome for a form and a baseline.
struct Row<'q> {
    question: &'q Question,
    outcome: Outcome,
}

/// Of what the questions expect of one kind of result (`channel`: 0 items, 1 people,
/// 3 sources), how much is in the first 5 and 10 results.
fn found_of(
    world: &World,
    questions: &[&Question],
    form: Form,
    channel: usize,
    linked: bool,
) -> [usize; 3] {
    let mut counts = [0; 3];
    for question in questions {
        let expected = expected(world, question);
        let want = &expected.channels[channel];
        let mut found = ask(world, form, &question.text);
        if linked {
            found = with_links(world, &found);
        }
        let got = channels(&found)[channel];
        counts[0] += want.len();
        counts[1] += got.iter().take(5).filter(|id| want.contains(id)).count();
        counts[2] += got.iter().take(10).filter(|id| want.contains(id)).count();
    }
    counts
}

#[test]
#[ignore = "prints the numbers of docs/development/search-eval.md: run it with --nocapture"]
fn report() {
    let plain = build(false);
    let summarized = build(true);
    let questions = questions();
    let kinds = [
        "fact",
        "decision",
        "change_over_time",
        "owner",
        "open_question",
        "person",
        "paraphrase",
        "unanswerable",
        "summary",
    ];
    // The questions measured since #287: the summary questions are new (#369) and are
    // counted apart, so the rows stay comparable with the numbers before them.
    let original = |q: &Question| q.kind != "unanswerable" && q.kind != "summary";
    let runs = [
        Run {
            name: "question as typed (every word), no summaries: the search before #369",
            short: "as typed",
            world: &plain,
            form: Form::Verbatim,
        },
        Run {
            name: "content words, all of them",
            short: "all words",
            world: &plain,
            form: Form::Keywords,
        },
        Run {
            name: "content words, any of them",
            short: "any word",
            world: &plain,
            form: Form::AnyWord,
        },
        Run {
            name: "question as typed, any word when every word finds nothing, no summaries",
            short: "fallback",
            world: &plain,
            form: Form::App,
        },
        Run {
            name: "question as typed (every word), summaries searched",
            short: "as typed + summaries",
            world: &summarized,
            form: Form::Verbatim,
        },
        Run {
            name: "question as typed, any word when every word finds nothing, summaries searched: the search since #369",
            short: "now",
            world: &summarized,
            form: Form::App,
        },
    ];

    println!(
        "{} questions ({} about summaries) on {} sources ({} with a summary in the runs that search them), {} items, {} people, {} projects\n",
        questions.len(),
        questions.iter().filter(|q| q.kind == "summary").count(),
        plain.sources,
        read(&data_root().join("summaries.json"))["summaries"]
            .as_object()
            .unwrap()
            .len(),
        plain.items.len(),
        plain.people,
        plain.projects
    );

    let mut by_run: Vec<Vec<(Outcome, Outcome)>> = Vec::new();
    for run in &runs {
        let world = run.world;
        let mut plain_rows: Vec<Row> = Vec::new();
        let mut linked: Vec<Row> = Vec::new();
        let mut found_for: HashMap<String, Found> = HashMap::new();
        for question in &questions {
            let found = ask(world, run.form, &question.text);
            let expected = expected(world, question);
            plain_rows.push(Row {
                question,
                outcome: judge(&expected, &found),
            });
            linked.push(Row {
                question,
                outcome: judge(&expected, &with_links(world, &found)),
            });
            found_for.insert(question.id.clone(), found);
        }
        by_run.push(
            plain_rows
                .iter()
                .zip(&linked)
                .map(|(a, b)| (a.outcome.clone(), b.outcome.clone()))
                .collect(),
        );

        println!("## {}\n", run.name);
        println!(
            "| kind | questions | recall@5 | recall@10 | noise@5 | noise@10 | nothing back | links: recall@5 | links: recall@10 | links: noise@10 |"
        );
        println!("|---|---|---|---|---|---|---|---|---|---|");
        // A kind of question, or all those with an answer measured before #369.
        let groups = kinds
            .iter()
            .map(|kind| (*kind, Some(*kind)))
            .chain([("all with an answer", None)]);
        for (name, only) in groups {
            let pick = |rows: &[Row]| -> Vec<Outcome> {
                rows.iter()
                    .filter(|r| match only {
                        Some(kind) => r.question.kind == kind,
                        None => original(r.question),
                    })
                    .map(|r| r.outcome.clone())
                    .collect()
            };
            let (a, b) = (pick(&plain_rows), pick(&linked));
            let nothing = a.iter().filter(|o| !o.returned).count();
            // An unanswerable question expects nothing: there is nothing to find.
            let answerable = name != "unanswerable";
            let recall = |outcomes: &[Outcome], f: fn(&Outcome) -> f64| {
                if answerable {
                    percent(mean(outcomes.iter().map(f)))
                } else {
                    "-".into()
                }
            };
            let noise = |outcomes: &[Outcome], f: fn(&Outcome) -> Option<f64>| {
                if answerable {
                    percent(mean(outcomes.iter().filter_map(f)))
                } else {
                    "-".into()
                }
            };
            println!(
                "| {name} | {} | {} | {} | {} | {} | {nothing} | {} | {} | {} |",
                a.len(),
                recall(&a, |o| o.recall_5),
                recall(&a, |o| o.recall_10),
                noise(&a, |o| o.noise_5),
                noise(&a, |o| o.noise),
                recall(&b, |o| o.recall_5),
                recall(&b, |o| o.recall_10),
                noise(&b, |o| o.noise),
            );
        }

        let unanswerable: Vec<&Question> = questions
            .iter()
            .filter(|q| q.kind == "unanswerable")
            .collect();
        let under_cut = unanswerable
            .iter()
            .filter(|q| !judge(&expected(world, q), &found_for[&q.id]).above_cut)
            .count();
        println!(
            "\nUnanswerable: nothing comes back for {} of {}; nothing with at least half of the words in one place for {under_cut} of {}.\n",
            plain_rows
                .iter()
                .filter(|r| r.question.kind == "unanswerable" && !r.outcome.returned)
                .count(),
            unanswerable.len(),
            unanswerable.len(),
        );

        if run.form == Form::App {
            // What the ranking puts first: the first 3, 5 and 10 of the kinds expected.
            let fell_back = |kind: Option<&str>| {
                questions
                    .iter()
                    .filter(|q| match kind {
                        Some(kind) => q.kind == kind,
                        None => original(q),
                    })
                    .filter(|q| found_for[&q.id].some_words)
                    .count()
            };
            println!(
                "Any word was searched for {} of the 33, {} of the summary questions and {} of the unanswerable ones.\n",
                fell_back(None),
                fell_back(Some("summary")),
                fell_back(Some("unanswerable")),
            );
            println!(
                "| questions | recall@3 | noise@3 | recall@5 | noise@5 | recall@10 | noise@10 |"
            );
            println!("|---|---|---|---|---|---|---|");
            for (name, only) in [("all with an answer", None), ("summary", Some("summary"))] {
                let a: Vec<Outcome> = plain_rows
                    .iter()
                    .filter(|r| match only {
                        Some(kind) => r.question.kind == kind,
                        None => original(r.question),
                    })
                    .map(|r| r.outcome.clone())
                    .collect();
                println!(
                    "| {name} | {} | {} | {} | {} | {} | {} |",
                    percent(mean(a.iter().map(|o| o.recall_3))),
                    percent(mean(a.iter().filter_map(|o| o.noise_3))),
                    percent(mean(a.iter().map(|o| o.recall_5))),
                    percent(mean(a.iter().filter_map(|o| o.noise_5))),
                    percent(mean(a.iter().map(|o| o.recall_10))),
                    percent(mean(a.iter().filter_map(|o| o.noise))),
                );
            }
            println!();
        }

        println!(
            "| of what the questions expect | expected | in the first 5 | in the first 10 | links: first 10 |"
        );
        println!("|---|---|---|---|---|");
        let answerable: Vec<&Question> = questions.iter().filter(|q| original(q)).collect();
        for (name, channel) in [("items", 0), ("people", 1), ("sources", 3)] {
            let [wanted, in_5, in_10] = found_of(world, &answerable, run.form, channel, false);
            let [_, _, linked_10] = found_of(world, &answerable, run.form, channel, true);
            println!("| {name} | {wanted} | {in_5} | {in_10} | {linked_10} |");
        }

        println!("\nQuestions with less than all they expect in the first 10:\n");
        for row in &plain_rows {
            if row.question.kind == "unanswerable" || row.outcome.recall_10 >= 1.0 {
                continue;
            }
            let found = &found_for[&row.question.id];
            let missing = |want: &[String], map: &HashMap<String, Id>, got: &[Id]| -> Vec<String> {
                want.iter()
                    .filter(|name| !got.iter().take(10).any(|id| *id == map[*name]))
                    .cloned()
                    .collect()
            };
            let mut lost = missing(&row.question.items, &world.item_ids, &found.items);
            lost.extend(missing(
                &row.question.people,
                &world.person_ids,
                &found.people,
            ));
            lost.extend(missing(
                &row.question.sources,
                &world.source_ids,
                &found.sources,
            ));
            let ranks: Vec<String> = row
                .question
                .items
                .iter()
                .filter_map(|key| {
                    let at = found
                        .items
                        .iter()
                        .position(|id| *id == world.item_ids[key])?;
                    Some(format!("{key}@{}", at + 1))
                })
                .chain(row.question.sources.iter().filter_map(|key| {
                    let at = found
                        .sources
                        .iter()
                        .position(|id| *id == world.source_ids[key])?;
                    Some(format!("{key}@{}", at + 1))
                }))
                .collect();
            let first: Vec<String> = found
                .items
                .iter()
                .take(2)
                .map(|id| {
                    let item = world.items.iter().find(|i| i.id == *id).unwrap();
                    let text: String = item.text.chars().take(60).collect();
                    format!("{} {text}", world.names[id])
                })
                .collect();
            println!(
                "- {} ({}, recall@10 {}): {} - missing {}; expected found at {}; first items: {}",
                row.question.id,
                row.question.kind,
                percent(Some(row.outcome.recall_10)),
                row.question.text,
                lost.join(", "),
                ranks.join(" "),
                first.join(" | ")
            );
        }

        println!("\nWhat the unanswerable questions bring back:\n");
        for question in &unanswerable {
            let found = &found_for[&question.id];
            let name = |ids: &[Id]| -> String {
                ids.iter()
                    .take(3)
                    .map(|id| world.names[id].clone())
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let best = found.matched.values().copied().max().unwrap_or(0);
            println!(
                "- {}: {} - items [{}], people [{}], sources [{}]; at most {best} of {} words in one place",
                question.id,
                question.text,
                name(&found.items),
                name(&found.people),
                name(&found.sources),
                found.words,
            );
        }
        println!();
    }

    // The detail of each answerable question, by run, to see where they differ.
    println!("## By question (recall@10, then with the links)\n");
    let header: Vec<&str> = runs.iter().map(|run| run.short).collect();
    println!("| question | kind | {} |", header.join(" | "));
    println!("|---|---|{}", "---|".repeat(runs.len()));
    for (at, question) in questions.iter().enumerate() {
        if question.kind == "unanswerable" {
            continue;
        }
        let cells: Vec<String> = by_run
            .iter()
            .map(|outcomes| {
                let (plain, linked) = &outcomes[at];
                format!(
                    "{} -> {}",
                    percent(Some(plain.recall_10)),
                    percent(Some(linked.recall_10))
                )
            })
            .collect();
        println!(
            "| {} | {} | {} |",
            question.id,
            question.kind,
            cells.join(" | ")
        );
    }
}

// --- What a question to Trama is answered from (#432) ---

/// What [`trama_core::answer::fit`] gives the model for `question`, with the room of a
/// large model (the cap decides): the expected items given, and the expected sources a
/// passage or a given item points to.
struct Context {
    items: f64,
    sources: f64,
    /// The answer is there: an expected item, or a passage of an expected source.
    reachable: bool,
    tokens: u32,
}

fn context(world: &World, question: &Question) -> Context {
    use trama_core::answer::{self, Scope};
    let asked = answer::Question {
        text: question.text.clone(),
        scope: Scope::Everything,
        earlier: Vec::new(),
    };
    let gathered = answer::gather(&world.library, &asked).unwrap();
    let fitted = answer::fit(&asked, &gathered, u32::MAX);
    let items: Vec<&answer::GivenItem> = gathered
        .items
        .iter()
        .filter(|item| item.place.is_some())
        .take(fitted.items as usize)
        .collect();
    let passages = &gathered.passages[..fitted.passages as usize];
    let given_items: HashSet<String> = items.iter().map(|item| item.id.clone()).collect();
    let given_sources: HashSet<String> = passages
        .iter()
        .map(|passage| passage.place.source_id.clone())
        .chain(
            items
                .iter()
                .filter_map(|item| item.place.as_ref().map(|place| place.source_id.clone())),
        )
        .collect();
    let share = |found: usize, wanted: usize| {
        if wanted == 0 {
            1.0
        } else {
            found as f64 / wanted as f64
        }
    };
    let items_found = question
        .items
        .iter()
        .filter(|name| given_items.contains(&world.item_ids[*name].to_string()))
        .count();
    let sources_found = question
        .sources
        .iter()
        .filter(|name| given_sources.contains(&world.source_ids[*name].to_string()))
        .count();
    Context {
        items: share(items_found, question.items.len()),
        sources: share(sources_found, question.sources.len()),
        reachable: items_found > 0 || sources_found > 0,
        tokens: trama_core::providers::estimate_tokens(&fitted.message),
    }
}

#[test]
fn every_context_of_a_question_fits_its_cap() {
    let world = build(true);
    for question in questions() {
        let context = context(&world, &question);
        assert!(
            context.tokens <= trama_core::answer::MAX_CONTEXT_TOKENS,
            "{}: {} tokens",
            question.id,
            context.tokens
        );
    }
}

#[test]
#[ignore = "prints what a question to Trama is answered from: run it with --nocapture"]
fn report_answer_context() {
    let world = build(true);
    let questions = questions();
    let mut kinds: Vec<&str> = questions.iter().map(|q| q.kind.as_str()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    println!(
        "| kind | questions | items given | sources given | answer reachable | tokens (mean) |"
    );
    println!("|---|---|---|---|---|---|");
    let row = |label: &str, selected: Vec<&Question>| {
        let contexts: Vec<Context> = selected.iter().map(|q| context(&world, q)).collect();
        let reachable = contexts.iter().filter(|c| c.reachable).count();
        println!(
            "| {label} | {} | {} | {} | {reachable} of {} | {:.0} |",
            contexts.len(),
            percent(mean(contexts.iter().map(|c| c.items))),
            percent(mean(contexts.iter().map(|c| c.sources))),
            contexts.len(),
            mean(contexts.iter().map(|c| f64::from(c.tokens))).unwrap_or(0.0),
        );
    };
    for kind in &kinds {
        row(kind, questions.iter().filter(|q| q.kind == *kind).collect());
    }
    row(
        "all with an answer",
        questions
            .iter()
            .filter(|q| q.kind != "unanswerable")
            .collect(),
    );
}

/// The requests the answer would send for every question, with what each label stands for
/// in the ids of the truth: the input of `evaluate.py answers`, which asks a real model and
/// scores the replies. Written to the file `TRAMA_ANSWER_CASES` names.
#[test]
#[ignore = "writes the cases of `evaluate.py answers`: run it with TRAMA_ANSWER_CASES set"]
fn write_answer_cases() {
    use trama_core::answer::{self, Scope};
    let Some(path) = std::env::var_os("TRAMA_ANSWER_CASES") else {
        panic!("TRAMA_ANSWER_CASES must name the file to write");
    };
    let world = build(true);
    let item_names: HashMap<String, &String> = world
        .item_ids
        .iter()
        .map(|(name, id)| (id.to_string(), name))
        .collect();
    let source_names: HashMap<String, &String> = world
        .source_ids
        .iter()
        .map(|(name, id)| (id.to_string(), name))
        .collect();
    let cases: Vec<Value> = questions()
        .iter()
        .map(|question| {
            let asked = answer::Question {
                text: question.text.clone(),
                scope: Scope::Everything,
                earlier: Vec::new(),
            };
            let gathered = answer::gather(&world.library, &asked).unwrap();
            let fitted = answer::fit(&asked, &gathered, u32::MAX);
            let labels: serde_json::Map<String, Value> = fitted
                .given()
                .map(|(label, place, item)| {
                    (
                        label.to_owned(),
                        json!({
                            "source": source_names.get(&place.source_id),
                            "item": item.and_then(|id| item_names.get(id)),
                        }),
                    )
                })
                .collect();
            json!({
                "id": question.id,
                "kind": question.kind,
                "question": question.text,
                "messages": [
                    {"role": "system", "content": answer::system_prompt()},
                    {"role": "user", "content": fitted.message},
                ],
                "labels": labels,
                "expect": {"items": question.items, "sources": question.sources},
            })
        })
        .collect();
    let file = json!({
        "prompt_version": answer::ANSWER_PROMPT_VERSION,
        "max_tokens": answer::ANSWER_OUTPUT_TOKENS,
        "schema": answer::schema().schema,
        "cases": cases,
    });
    std::fs::write(&path, serde_json::to_string_pretty(&file).unwrap()).unwrap();
    println!("{} cases written", file["cases"].as_array().unwrap().len());
}
