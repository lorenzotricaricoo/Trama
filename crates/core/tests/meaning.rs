//! The search by meaning in what a question is answered from (#432, slice D): the pieces
//! nearest a question merged with what its words find, in one ranking. The vectors come
//! from a stand-in embedding model that knows a few synonyms, so a question in other words
//! than the meeting's is near it; no provider is called. Synthetic data only.

mod common;

use common::http::MockServer;
use common::knowledge::{fields, meeting, named_project, said};
use common::library;
use common::llm::mock_provider;
use serde_json::json;
use trama_core::answer::{self, Question, Scope};
use trama_core::embed::pieces::{cut_owner, piece_texts};
use trama_core::providers::MemorySecrets;
use trama_core::storage::*;

/// Words that mean the same thing for the stand-in model, one group per dimension.
const CONCEPTS: &[&[&str]] = &[
    &["launch", "release", "ship", "shipping", "live"],
    &["may", "spring"],
    &["budget", "money", "cost", "spend", "thousand"],
    &["bakery", "bread", "cake"],
    &["plan", "schedule", "agenda"],
];

/// A vector of how much `text` speaks of each concept, and a little of nothing, so no
/// vector is all zero: texts with the same concepts are near, whatever their words.
fn stand_in(text: &str) -> Vec<f32> {
    let mut vector = vec![0.0_f32; CONCEPTS.len() + 1];
    vector[CONCEPTS.len()] = 0.05;
    for word in text
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
    {
        if let Some(concept) = CONCEPTS
            .iter()
            .position(|group| group.contains(&word.as_str()))
        {
            vector[concept] += 1.0;
        }
    }
    vector
}

struct World {
    _dir: tempfile::TempDir,
    _server: MockServer,
    library: Library,
    model: EmbeddingModel,
}

impl World {
    fn new() -> Self {
        let (dir, _clock, mut library) = library();
        let server = MockServer::start();
        let provider = mock_provider(
            &mut library,
            &MemorySecrets::new(),
            &server,
            "sk-test-meaning-0123",
            &["concepts"],
            ModelLimits::default(),
        );
        let model = EmbeddingModel {
            provider_id: provider.id,
            model_id: "concepts".into(),
            dimensions: CONCEPTS.len() as u32 + 1,
        };
        Self {
            _dir: dir,
            _server: server,
            library,
            model,
        }
    }

    /// What the `embed` pass does, with the stand-in model and no call: every text cut,
    /// every piece embedded.
    fn index(&mut self) {
        loop {
            let owners = self.library.stale_owners(50).unwrap();
            if owners.is_empty() {
                break;
            }
            for owner in owners {
                let pieces: Vec<NewPiece> = cut_owner(&self.library, owner)
                    .unwrap()
                    .into_iter()
                    .map(|cut| cut.piece)
                    .collect();
                self.library.replace_pieces(owner, &pieces).unwrap();
                self.library.forget_stale(owner).unwrap();
            }
        }
        let pieces = self
            .library
            .pieces_without_vector(&self.model, 1_000)
            .unwrap();
        let texts = piece_texts(&self.library, &pieces).unwrap();
        let vectors: Vec<(PieceId, Vec<f32>)> = pieces
            .iter()
            .zip(texts)
            .map(|(piece, text)| (piece.id, stand_in(&text.unwrap())))
            .collect();
        self.library.store_vectors(&self.model, &vectors).unwrap();
        assert!(
            self.library
                .vector_coverage(&self.model)
                .unwrap()
                .complete()
        );
    }

    fn near(&self, question: &str) -> Vec<NearPiece> {
        self.library
            .nearest_pieces(
                &self.model,
                &stand_in(question),
                answer::gather::MAX_NEAR as u32,
            )
            .unwrap()
    }

    fn gather(&self, question: &Question) -> answer::Gathered {
        let near = self.near(&question.text);
        answer::gather_with(&self.library, question, Some(&near)).unwrap()
    }
}

fn question(text: &str, scope: Scope) -> Question {
    Question {
        text: text.to_owned(),
        scope,
        earlier: Vec::new(),
    }
}

#[test]
fn a_question_in_other_words_finds_the_meeting_by_its_meaning() {
    let mut world = World::new();
    let (kickoff, _) = meeting(
        &mut world.library,
        &[
            "Good morning everyone.",
            "We agreed to move the release to spring.",
        ],
    );
    meeting(&mut world.library, &["The bakery opens on Monday."]);
    world.index();
    let asked = question("Ship date?", Scope::Everything);

    // Its words are in no source.
    let by_words = answer::gather(&world.library, &asked).unwrap();
    assert!(by_words.is_empty());
    assert!(!by_words.by_meaning);

    let gathered = world.gather(&asked);
    assert!(gathered.by_meaning);
    let first = &gathered.passages[0];
    assert_eq!(first.place.source_id, kickoff.to_string());
    assert!(first.text.contains("release to spring"), "{}", first.text);
    // Said at the first line of the stretch: the meeting opens there.
    assert_eq!(first.place.at_ms, Some(60_000));
    assert!(gathered.sources.contains_key(&kickoff.to_string()));
}

#[test]
fn a_passage_found_by_its_words_and_its_meaning_is_given_once_and_first() {
    let mut world = World::new();
    let (kickoff, _) = meeting(
        &mut world.library,
        &["We agreed to move the launch to May."],
    );
    let (other, _) = meeting(&mut world.library, &["The release goes live in spring."]);
    world.index();
    let gathered = world.gather(&question("launch", Scope::Everything));

    let places: Vec<&str> = gathered
        .passages
        .iter()
        .map(|passage| passage.place.source_id.as_str())
        .collect();
    // The kick-off by both, the other meeting by its meaning only, after it.
    assert_eq!(places, [kickoff.to_string(), other.to_string()]);
}

#[test]
fn the_search_by_meaning_keeps_to_the_scope_and_leaves_the_trash_out() {
    let mut world = World::new();
    let atlas = named_project(&mut world.library, "Atlas");
    let (kickoff, _) = meeting(&mut world.library, &["The release moves to spring."]);
    world
        .library
        .apply_change(NewChange::assign(Actor::User, kickoff, atlas, None))
        .unwrap();
    let (other, _) = meeting(&mut world.library, &["Our shipping is in spring too."]);
    let (trashed, _) = meeting(&mut world.library, &["Release in spring, said the draft."]);
    world.index();
    world.library.trash(trashed).unwrap();

    let everything = world.gather(&question("ship", Scope::Everything));
    let ids: Vec<String> = everything
        .passages
        .iter()
        .map(|passage| passage.place.source_id.clone())
        .collect();
    assert!(ids.contains(&kickoff.to_string()) && ids.contains(&other.to_string()));
    assert!(!ids.contains(&trashed.to_string()));

    let in_atlas = world.gather(&question("ship", Scope::Project(atlas)));
    assert!(
        in_atlas
            .passages
            .iter()
            .all(|passage| passage.place.source_id == kickoff.to_string())
    );
    assert!(!in_atlas.passages.is_empty());
}

#[test]
fn an_item_and_a_note_are_found_by_their_meaning() {
    let mut world = World::new();
    let (kickoff, version) = meeting(&mut world.library, &["The release moves to spring."]);
    let evidence = said(&world.library, &version, 0, EvidenceRole::Opened);
    let decision = world
        .library
        .apply_change(
            NewChange::create(
                Actor::User,
                TargetKind::Item,
                fields(json!({"kind": "decision", "text": "The release moves to spring"})),
            )
            .with_evidence(vec![evidence]),
        )
        .unwrap()
        .applied()
        .unwrap()
        .target_id;
    let body = format!(
        "{} Shipping waits for the cake supplier.",
        "Notes from the call about the bakery. ".repeat(30)
    );
    let note = world.library.create_note("Call", &body).unwrap().id;
    world.index();

    let gathered = world.gather(&question("When do we launch?", Scope::Everything));
    assert_eq!(gathered.items[0].id, decision.to_string());
    let place = gathered.items[0].place.as_ref().unwrap();
    assert_eq!(place.source_id, kickoff.to_string());

    // The stretch of the note, with where it is in its text.
    let from_note = gathered
        .passages
        .iter()
        .find(|passage| passage.place.source_id == note.to_string())
        .expect("the note");
    let (start, end) = (
        from_note.place.char_start.unwrap() as usize,
        from_note.place.char_end.unwrap() as usize,
    );
    let stretch: String = body.chars().skip(start).take(end - start).collect();
    assert_eq!(stretch.trim(), from_note.text);
    assert!(from_note.text.contains("Shipping waits"));
}
