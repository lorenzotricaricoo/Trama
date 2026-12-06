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

use std::collections::{BTreeMap, HashMap, HashSet};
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

fn questions() -> Vec<Question> {
    read(&data_root().join("questions.json"))["questions"]
        .as_array()
        .unwrap()
        .iter()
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
/// its replacement.
fn build() -> World {
    let (dir, _clock, mut library) = library();
    let truths = truths();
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
    /// per word, merged here (see [`any_word`]). The stand-in measured before the core
    /// had an any-word search (#287).
    AnyWord,
    /// The any-word search of the core (#312), with the options of the variant.
    Core(Variant),
}

/// The options of the core's any-word search that the measure compares, each adding one
/// thing to the one before (the word forms are tried with three cuts). Titles first,
/// variant (d), was measured in commit 4edd120 and removed: it made things worse.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
enum Variant {
    /// (a) Every word of the question, any of them, ranked by `bm25`.
    Bm25,
    /// (b) Without the stop words and the words of one character.
    StopWords,
    /// (c) And word forms: the final vowel dropped, then the word cut to at most so many
    /// characters (`None`: the final vowel only).
    Forms(Option<usize>),
}

impl Variant {
    fn options(self) -> AnyWord {
        let none = AnyWord {
            skip_stop_words: false,
            word_forms: None,
        };
        match self {
            Self::Bm25 => none,
            Self::StopWords => AnyWord {
                skip_stop_words: true,
                ..none
            },
            Self::Forms(cut) => AnyWord {
                skip_stop_words: true,
                word_forms: Some(cut.unwrap_or(usize::MAX)),
            },
        }
    }
}

const FORMS: [Form; 8] = [
    Form::Verbatim,
    Form::Keywords,
    Form::AnyWord,
    Form::Core(Variant::Bm25),
    Form::Core(Variant::StopWords),
    Form::Core(Variant::Forms(None)),
    Form::Core(Variant::Forms(Some(6))),
    Form::Core(Variant::Forms(Some(5))),
];

impl Form {
    fn name(self) -> String {
        match self {
            Self::Verbatim => "question as typed (every word)".into(),
            Self::Keywords => "content words, all of them".into(),
            Self::AnyWord => "content words, any of them (merged in the test, #287)".into(),
            Self::Core(Variant::Bm25) => "(a) core, any word, bm25".into(),
            Self::Core(Variant::StopWords) => "(b) core, any word, no stop words".into(),
            Self::Core(Variant::Forms(None)) => "(c) (b) + word forms, final vowel".into(),
            Self::Core(Variant::Forms(Some(cut))) => {
                format!("(c) (b) + word forms, final vowel, cut to {cut}")
            }
        }
    }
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

/// The any-word search of the core, with `options`, as an agent would call it.
fn core_any(world: &World, options: AnyWord, question: &str) -> Found {
    let library = &world.library;
    let knowledge = library
        .search_knowledge_any(question, options, LIMIT)
        .unwrap();
    let sources = library
        .search_sources_any(question, options, None, LIMIT)
        .unwrap();
    let words = options.words(question);
    let mut found = Found {
        items: knowledge.items.iter().map(|m| m.record.id).collect(),
        people: knowledge.people.iter().map(|m| m.record.id).collect(),
        projects: knowledge.projects.iter().map(|m| m.record.id).collect(),
        sources: sources.iter().map(|s| s.item.source.id).collect(),
        matched: HashMap::new(),
        words: words.len(),
    };
    // How many of the words searched each result has in one place.
    let one = |text: &str| coverage(&[words_of(text)], &words);
    let mut matched: Vec<(Id, usize)> = Vec::new();
    matched.extend(
        knowledge
            .items
            .iter()
            .map(|m| (m.record.id, one(&m.record.text))),
    );
    matched.extend(
        knowledge
            .people
            .iter()
            .map(|m| (m.record.id, one(&m.record.name))),
    );
    matched.extend(
        knowledge
            .projects
            .iter()
            .map(|m| (m.record.id, one(&m.record.name))),
    );
    matched.extend(
        found
            .sources
            .iter()
            .map(|id| (*id, coverage(&world.units[id], &words))),
    );
    found.matched = matched.into_iter().collect();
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
        Form::Core(variant) => core_any(world, variant.options(), question),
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
    /// Of what the question expects, the share in the first 5 and 10 results of its kind.
    recall_5: f64,
    recall_10: f64,
    /// Of the first 5 and 10 results of the kinds the question expects, the share not
    /// expected; `None` when there are none.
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
    for (want, got) in expected.channels.iter().zip(channels(found)) {
        if want.is_empty() {
            continue;
        }
        wanted += want.len();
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
        recall_5: share(in_5),
        recall_10: share(in_10),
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

// --- The queries of a model ---

/// The key-word queries a model wrote for each question, best first, without seeing the
/// sources (`evals/curator/data/queries/`).
struct Agent {
    model: String,
    queries: HashMap<String, Vec<String>>,
}

fn agents() -> Vec<Agent> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(data_root().join("queries"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|path| {
            let file = read(path);
            Agent {
                model: file["model"].as_str().unwrap().to_owned(),
                queries: file["queries"]
                    .as_object()
                    .unwrap()
                    .iter()
                    .map(|(id, list)| (id.clone(), strings(list)))
                    .collect(),
            }
        })
        .collect()
}

/// How an agent's queries are searched.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AgentForm {
    /// Its first query, to the search box: every word must be there.
    FirstInSearchBox,
    /// Its first query, to the any-word search with the default options.
    FirstQuery,
    /// Every query, each to the any-word search, the first 10 of each kind read.
    AllQueries,
}

const AGENT_FORMS: [AgentForm; 3] = [
    AgentForm::FirstInSearchBox,
    AgentForm::FirstQuery,
    AgentForm::AllQueries,
];

impl AgentForm {
    fn name(self) -> &'static str {
        match self {
            Self::FirstInSearchBox => "first query, every word (search box)",
            Self::FirstQuery => "first query, any word (b)",
            Self::AllQueries => "all queries, any word (b), union of the first 10 of each",
        }
    }
}

/// The results of every query, each cut to its first 10 of each kind, in the order they
/// come: those of the first query, then the new ones of the second, and so on.
fn union(found: &[Found]) -> Found {
    let mut all = Found::default();
    for one in found {
        let lists = [
            (&mut all.items, &one.items),
            (&mut all.people, &one.people),
            (&mut all.projects, &one.projects),
            (&mut all.sources, &one.sources),
        ];
        for (into, from) in lists {
            for id in from.iter().take(LIMIT as usize) {
                if !into.contains(id) {
                    into.push(*id);
                }
            }
        }
        for (id, words) in &one.matched {
            let known = all.matched.entry(*id).or_default();
            *known = (*known).max(*words);
        }
        all.words = all.words.max(one.words);
    }
    all
}

/// What an agent's queries find for one question.
fn ask_agent(world: &World, form: AgentForm, queries: &[String]) -> Found {
    let first = &queries[0];
    match form {
        AgentForm::FirstInSearchBox => {
            typed(&world.library, first, first.split_whitespace().count())
        }
        AgentForm::FirstQuery => core_any(world, AnyWord::default(), first),
        AgentForm::AllQueries => union(
            &queries
                .iter()
                .map(|query| core_any(world, AnyWord::default(), query))
                .collect::<Vec<_>>(),
        ),
    }
}

/// Every result read, not the first 10: for a union of several searches. Of what the
/// question expects, the share found; of the results of the kinds it expects, the share
/// not expected; and how many results of any kind there are to read.
fn judge_all(expected: &Expected, found: &Found) -> (f64, Option<f64>, usize) {
    let (mut wanted, mut got_wanted, mut returned, mut unexpected) = (0, 0, 0, 0);
    for (want, got) in expected.channels.iter().zip(channels(found)) {
        if want.is_empty() {
            continue;
        }
        wanted += want.len();
        got_wanted += got.iter().filter(|id| want.contains(id)).count();
        returned += got.len();
        unexpected += got.iter().filter(|id| !want.contains(id)).count();
    }
    let read = channels(found).iter().map(|list| list.len()).sum();
    (
        if wanted == 0 {
            0.0
        } else {
            got_wanted as f64 / wanted as f64
        },
        (returned > 0).then(|| unexpected as f64 / returned as f64),
        read,
    )
}

// --- The tests ---

#[test]
fn the_library_holds_what_the_questions_expect() {
    let world = build();
    for question in &questions() {
        expected(&world, question);
    }
    assert_eq!(world.sources, 26);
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
    let world = build();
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
    // The core's any-word search, with and without the stop words.
    for variant in [Variant::Bm25, Variant::StopWords] {
        let core = ask(
            &world,
            Form::Core(variant),
            "Dopo quante ore scade il magic link?",
        );
        assert_eq!(core.items.first(), Some(&magic), "{variant:?}");
        assert!(keywords.sources.iter().all(|id| core.sources.contains(id)));
    }
    let core = ask(
        &world,
        Form::Core(Variant::StopWords),
        "Dopo quante ore scade il magic link?",
    );
    assert_eq!(core.words, 5, "dopo, ore, scade, magic, link");
    let text = &world.items.iter().find(|i| i.id == magic).unwrap().text;
    assert_eq!(core.matched[&magic], 5, "{text}");
}

#[test]
fn the_links_add_what_an_item_is_tied_to() {
    let world = build();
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

#[test]
fn the_agent_queries_cover_every_question_and_hold_only_queries() {
    let ids: HashSet<String> = questions().into_iter().map(|q| q.id).collect();
    let agents = agents();
    assert_eq!(agents.len(), 2);
    for path in std::fs::read_dir(data_root().join("queries")).unwrap() {
        let file = read(&path.unwrap().path());
        let keys: HashSet<&str> = file
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["_comment", "model", "queries"].into());
    }
    for agent in &agents {
        let asked: HashSet<String> = agent.queries.keys().cloned().collect();
        assert_eq!(asked, ids, "{}", agent.model);
        for (id, queries) in &agent.queries {
            assert!((1..=3).contains(&queries.len()), "{} {id}", agent.model);
            assert!(queries.iter().all(|q| !q.trim().is_empty() && q.len() < 80));
        }
    }
}

#[test]
fn the_union_of_queries_reads_the_first_10_of_each_and_counts_them_all() {
    let id = |n: u128| Id::from_u128(n);
    let many: Vec<Id> = (100..115).map(id).collect();
    let first = Found {
        items: many.clone(),
        sources: vec![id(1)],
        matched: [(id(1), 1)].into(),
        words: 2,
        ..Found::default()
    };
    let second = Found {
        items: vec![id(100), id(2)],
        sources: vec![id(1), id(3)],
        matched: [(id(1), 2)].into(),
        words: 3,
        ..Found::default()
    };
    let all = union(&[first, second]);
    // The first 10 of the first query, then what the second adds; nothing twice.
    assert_eq!(all.items.len(), 11);
    assert_eq!(&all.items[..10], &many[..10]);
    assert_eq!(all.items[10], id(2));
    assert_eq!(all.sources, [id(1), id(3)]);
    assert_eq!((all.matched[&id(1)], all.words), (2, 3));

    // Every result counts, beyond the first 10.
    let expected = Expected {
        channels: vec![
            [id(2)].into(),
            HashSet::new(),
            HashSet::new(),
            [id(9)].into(),
        ],
    };
    let (recall, noise, read) = judge_all(&expected, &all);
    assert_eq!(recall, 0.5, "the item 11th, not the source");
    assert_eq!(noise, Some(12.0 / 13.0));
    assert_eq!(read, 13);
    assert_eq!(
        judge(&expected, &all).recall_10,
        0.0,
        "the first 10 miss it"
    );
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
    let world = build();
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
    ];

    println!(
        "{} questions on {} sources, {} items, {} people, {} projects\n",
        questions.len(),
        world.sources,
        world.items.len(),
        world.people,
        world.projects
    );

    for form in FORMS {
        let mut plain: Vec<Row> = Vec::new();
        let mut linked: Vec<Row> = Vec::new();
        let mut found_for: HashMap<String, Found> = HashMap::new();
        for question in &questions {
            let found = ask(&world, form, &question.text);
            let expected = expected(&world, question);
            plain.push(Row {
                question,
                outcome: judge(&expected, &found),
            });
            linked.push(Row {
                question,
                outcome: judge(&expected, &with_links(&world, &found)),
            });
            found_for.insert(question.id.clone(), found);
        }

        println!("## {}\n", form.name());
        println!(
            "| kind | questions | recall@5 | recall@10 | noise@5 | noise@10 | nothing back | links: recall@5 | links: recall@10 | links: noise@10 |"
        );
        println!("|---|---|---|---|---|---|---|---|---|---|");
        // A kind of question, or all those with an answer.
        let groups = kinds
            .iter()
            .map(|kind| (*kind, Some(*kind)))
            .chain([("all with an answer", None)]);
        for (name, only) in groups {
            let pick = |rows: &[Row]| -> Vec<Outcome> {
                rows.iter()
                    .filter(|r| match only {
                        Some(kind) => r.question.kind == kind,
                        None => r.question.kind != "unanswerable",
                    })
                    .map(|r| r.outcome.clone())
                    .collect()
            };
            let (a, b) = (pick(&plain), pick(&linked));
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
            .filter(|q| !judge(&expected(&world, q), &found_for[&q.id]).above_cut)
            .count();
        println!(
            "\nUnanswerable: nothing comes back for {} of {}; nothing with at least half of the words in one place for {under_cut} of {}.\n",
            plain
                .iter()
                .filter(|r| r.question.kind == "unanswerable" && !r.outcome.returned)
                .count(),
            unanswerable.len(),
            unanswerable.len(),
        );

        println!(
            "| of what the questions expect | expected | in the first 5 | in the first 10 | links: first 10 |"
        );
        println!("|---|---|---|---|---|");
        let answerable: Vec<&Question> = questions
            .iter()
            .filter(|q| q.kind != "unanswerable")
            .collect();
        for (name, channel) in [("items", 0), ("people", 1), ("sources", 3)] {
            let [wanted, in_5, in_10] = found_of(&world, &answerable, form, channel, false);
            let [_, _, linked_10] = found_of(&world, &answerable, form, channel, true);
            println!("| {name} | {wanted} | {in_5} | {in_10} | {linked_10} |");
        }

        println!("\nQuestions with less than all they expect in the first 10:\n");
        for row in &plain {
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
                "- {} ({}, recall@10 {}): {} - missing {}; expected items found at {}; first items: {}",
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

    let by_form: BTreeMap<Form, Vec<(Outcome, Outcome)>> = FORMS
        .iter()
        .map(|form| {
            let outcomes = questions
                .iter()
                .map(|q| {
                    let found = ask(&world, *form, &q.text);
                    let expected = expected(&world, q);
                    (
                        judge(&expected, &found),
                        judge(&expected, &with_links(&world, &found)),
                    )
                })
                .collect();
            (*form, outcomes)
        })
        .collect();

    // One row per form, over the questions with an answer.
    println!("## All forms, the 33 questions with an answer\n");
    println!(
        "| form | recall@5 | recall@10 | noise@5 | noise@10 | items in first 5 | items in first 10 | links: recall@10 | unanswerable: nothing back | unanswerable: nothing with half the words |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    let answerable: Vec<&Question> = questions
        .iter()
        .filter(|q| q.kind != "unanswerable")
        .collect();
    for form in FORMS {
        let rows: Vec<&(Outcome, Outcome)> = questions
            .iter()
            .zip(&by_form[&form])
            .filter(|(q, _)| q.kind != "unanswerable")
            .map(|(_, o)| o)
            .collect();
        let missed: Vec<&Outcome> = questions
            .iter()
            .zip(&by_form[&form])
            .filter(|(q, _)| q.kind == "unanswerable")
            .map(|(_, (plain, _))| plain)
            .collect();
        let [wanted, in_5, in_10] = found_of(&world, &answerable, form, 0, false);
        println!(
            "| {} | {} | {} | {} | {} | {in_5} of {wanted} | {in_10} of {wanted} | {} | {} of {} | {} of {} |",
            form.name(),
            percent(mean(rows.iter().map(|(o, _)| o.recall_5))),
            percent(mean(rows.iter().map(|(o, _)| o.recall_10))),
            percent(mean(rows.iter().filter_map(|(o, _)| o.noise_5))),
            percent(mean(rows.iter().filter_map(|(o, _)| o.noise))),
            percent(mean(rows.iter().map(|(_, l)| l.recall_10))),
            missed.iter().filter(|o| !o.returned).count(),
            missed.len(),
            missed.iter().filter(|o| !o.above_cut).count(),
            missed.len(),
        );
    }

    // Which questions a variant changes, against the one it adds to: a change carried by
    // one question is noise.
    println!("\n## What each variant changes, by question (recall@5 / recall@10)\n");
    let base = Form::Core(Variant::StopWords);
    let pairs = [
        (Form::AnyWord, base),
        (Form::Core(Variant::Bm25), base),
        (base, Form::Core(Variant::Forms(None))),
        (base, Form::Core(Variant::Forms(Some(6)))),
        (base, Form::Core(Variant::Forms(Some(5)))),
    ];
    for (from, to) in pairs {
        let mut better: Vec<String> = Vec::new();
        let mut worse: Vec<String> = Vec::new();
        for (at, question) in questions.iter().enumerate() {
            if question.kind == "unanswerable" {
                continue;
            }
            let (a, b) = (&by_form[&from][at].0, &by_form[&to][at].0);
            let tag = format!(
                "{} ({}→{} / {}→{})",
                question.id,
                percent(Some(a.recall_5)),
                percent(Some(b.recall_5)),
                percent(Some(a.recall_10)),
                percent(Some(b.recall_10))
            );
            let delta = (b.recall_5 - a.recall_5) + (b.recall_10 - a.recall_10);
            if delta > 1e-9 {
                better.push(tag);
            } else if delta < -1e-9 {
                worse.push(tag);
            }
        }
        println!(
            "- {} against {}: better {} [{}]; worse {} [{}]",
            to.name(),
            from.name(),
            better.len(),
            better.join(", "),
            worse.len(),
            worse.join(", ")
        );
    }

    // The detail of each answerable question, by form, to see where the forms differ.
    println!("\n## By question (recall@10, then with the links)\n");
    let names: Vec<String> = FORMS.iter().map(|f| f.name()).collect();
    println!("| question | kind | {} |", names.join(" | "));
    println!("|---|---|{}", "---|".repeat(FORMS.len()));
    for (at, question) in questions.iter().enumerate() {
        if question.kind == "unanswerable" {
            continue;
        }
        let cells: Vec<String> = FORMS
            .iter()
            .map(|form| {
                let (plain, linked) = &by_form[form][at];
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

    report_agents(&world, &questions);
}

/// A list cut to the first 10 of each kind: what a client reads of one search.
fn first_10(found: &Found) -> Found {
    let cut = |list: &[Id]| list.iter().take(LIMIT as usize).copied().collect();
    Found {
        items: cut(&found.items),
        people: cut(&found.people),
        projects: cut(&found.projects),
        sources: cut(&found.sources),
        matched: found.matched.clone(),
        words: found.words,
    }
}

/// The queries the models wrote, against the question itself, and what no form finds.
fn report_agents(world: &World, questions: &[Question]) {
    println!("\n## The queries of a model\n");
    println!(
        "| queries | form | recall@5 | recall@10 (union: all read) | noise@5 | noise@10 (union: all read) | items found of 43 | results to read per question | answerable with nothing back | unanswerable: nothing back |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    let answerable: Vec<&Question> = questions
        .iter()
        .filter(|q| q.kind != "unanswerable")
        .collect();
    let unanswerable: Vec<&Question> = questions
        .iter()
        .filter(|q| q.kind == "unanswerable")
        .collect();
    // What some form finds of what each question expects, in what it reads.
    let mut found_by_any: HashMap<String, HashSet<Id>> = HashMap::new();
    // What a client reads: the first 10 of a search, every result of a union (which is
    // already cut to the first 10 of each of its searches).
    let reads = |found: &Found, union: bool| {
        if union {
            found.clone()
        } else {
            first_10(found)
        }
    };
    let mut note = |question: &Question, read: &Found| {
        found_by_any
            .entry(question.id.clone())
            .or_default()
            .extend(channels(read).into_iter().flatten().copied());
    };
    let mut row = |name: String, form: &str, ask: &dyn Fn(&Question) -> Found, union: bool| {
        let (mut r5, mut r10, mut n5, mut n10, mut items, mut read, mut empty) =
            (vec![], vec![], vec![], vec![], 0, vec![], 0);
        for question in &answerable {
            let expected = expected(world, question);
            let found = ask(question);
            let seen = reads(&found, union);
            note(question, &seen);
            let outcome = judge(&expected, &found);
            let (all_recall, all_noise, all_read) = judge_all(&expected, &seen);
            if union {
                r10.push(all_recall);
                n10.extend(all_noise);
            } else {
                r5.push(outcome.recall_5);
                r10.push(outcome.recall_10);
                n5.extend(outcome.noise_5);
                n10.extend(outcome.noise);
            }
            read.push(all_read as f64);
            items += seen
                .items
                .iter()
                .filter(|id| expected.channels[0].contains(id))
                .count();
            empty += usize::from(!outcome.returned);
        }
        let nothing = unanswerable
            .iter()
            .filter(|q| !judge(&expected(world, q), &ask(q)).returned)
            .count();
        let dash = |v: &[f64], opt: bool| {
            if v.is_empty() && opt {
                "-".to_owned()
            } else {
                percent(mean(v.iter().copied()))
            }
        };
        println!(
            "| {name} | {form} | {} | {} | {} | {} | {items} | {:.1} | {empty} of {} | {nothing} of {} |",
            dash(&r5, true),
            dash(&r10, false),
            dash(&n5, true),
            dash(&n10, false),
            mean(read.iter().copied()).unwrap_or(0.0),
            answerable.len(),
            unanswerable.len(),
        );
    };
    row(
        "the question".into(),
        "every word (search box)",
        &|q| ask(world, Form::Verbatim, &q.text),
        false,
    );
    row(
        "the question".into(),
        "any word (b)",
        &|q| ask(world, Form::Core(Variant::StopWords), &q.text),
        false,
    );
    let agents = agents();
    for agent in &agents {
        for form in AGENT_FORMS {
            let queries = &agent.queries;
            row(
                agent.model.clone(),
                form.name(),
                &|q| ask_agent(world, form, &queries[&q.id]),
                form == AgentForm::AllQueries,
            );
        }
    }
    // The other forms of the question, for what no form finds.
    for form in FORMS {
        for question in &answerable {
            note(question, &first_10(&ask(world, form, &question.text)));
        }
    }

    println!(
        "\nExpected and found by no form, in what each form reads (the first 10 of a search, every result of a union; without the links):\n"
    );
    let mut missed: Vec<&Question> = Vec::new();
    for question in &answerable {
        let expected = expected(world, question);
        let seen = &found_by_any[&question.id];
        let missing: Vec<String> = expected
            .channels
            .iter()
            .flatten()
            .filter(|id| !seen.contains(id))
            .map(|id| world.names[id].clone())
            .collect();
        if !missing.is_empty() {
            missed.push(question);
            println!(
                "- {} ({}): {} - {}",
                question.id,
                question.kind,
                question.text,
                missing.join(", ")
            );
        }
    }
    println!("\nThe queries, for the questions above:\n");
    for question in missed {
        for agent in &agents {
            println!(
                "- {} {}: {}",
                question.id,
                agent.model,
                agent.queries[&question.id].join(" | ")
            );
        }
    }
}
