//! Candidate pairs for the copies step, found by code (#270, groundwork; ADR 0009).
//!
//! The copies step ([`super::copies`]) sends the model the whole list of items and asks
//! for the groups that state one fact. On the long meetings of the evaluation it never
//! proposes about two thirds of the copies it leaves. The way #270 tries first turns the
//! question around: code finds the pairs worth asking about, and the model only answers
//! "same fact, yes or no" for each. This module is the first half, and only that: it is a
//! pure function, with no model and no storage, and **nothing in the app calls it**. The
//! evaluation runs it over kept runs (`curator_refold --pairs`) to measure what it would
//! find and how many questions it would ask.
//!
//! A pair is two items the filter kept, of the same kind, whose text or quote share words:
//! the [Dice coefficient](https://en.wikipedia.org/wiki/S%C3%B8rensen%E2%80%93Dice_coefficient)
//! of their words (twice the words both say, over the words each says), compared as the
//! fold compares them ([`super::fold::word`]: lower case, no accents, no common Italian or
//! English word, numbers as digits, the ending of a long word left out). The pair's
//! similarity is the larger of the text's and the quote's. Code proposes; it never folds:
//! whether two similar items are one fact is the model's answer, and the checks of
//! [`super::copies::guards`] would still run on a "yes".

use std::collections::BTreeSet;

use super::ProposedItem;
use super::fold::{tokens, word};

/// Two candidates worth asking about, by index in the candidates, `a` before `b`.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    pub a: usize,
    pub b: usize,
    /// The Dice coefficient of the words of their texts, 0 to 1.
    pub text: f64,
    /// The same, of the words of their quotes.
    pub quote: f64,
}

impl Pair {
    /// The larger of [`Self::text`] and [`Self::quote`]: what [`candidate_pairs`] compares
    /// with its cut.
    pub fn similarity(&self) -> f64 {
        self.text.max(self.quote)
    }
}

/// The pairs of `candidates` that could be one fact: both kept by the filter, of the same
/// kind, with a [`Pair::similarity`] of at least `min_similarity`. In the order of `a`,
/// then `b`. The same input gives the same pairs, and the order of the items changes only
/// their indices.
///
/// [`word`] drops a negation with the other common words, so "Usare Postgres" and "Non
/// usare Postgres" pair at 1.0. That is fine for a proposer, and it is why the model must
/// answer each pair rather than code folding it.
pub fn candidate_pairs(candidates: &[ProposedItem], min_similarity: f64) -> Vec<Pair> {
    let words: Vec<(BTreeSet<String>, BTreeSet<String>)> = candidates
        .iter()
        .map(|c| (words_of(&c.text), words_of(&c.evidence.quote)))
        .collect();
    let mut pairs = Vec::new();
    for a in 0..candidates.len() {
        if !candidates[a].kept() {
            continue;
        }
        for b in a + 1..candidates.len() {
            if !candidates[b].kept() || candidates[b].kind != candidates[a].kind {
                continue;
            }
            let pair = Pair {
                a,
                b,
                text: dice(&words[a].0, &words[b].0),
                quote: dice(&words[a].1, &words[b].1),
            };
            if pair.similarity() >= min_similarity {
                pairs.push(pair);
            }
        }
    }
    pairs
}

/// The words of a text that carry meaning, each once, as the fold reads them.
fn words_of(text: &str) -> BTreeSet<String> {
    tokens(text).iter().filter_map(|t| word(t)).collect()
}

/// Twice the words both sets hold, over the words each holds; 0 when either is empty.
fn dice(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let shared = a.intersection(b).count();
    #[allow(clippy::cast_precision_loss)]
    let value = 2.0 * shared as f64 / (a.len() + b.len()) as f64;
    value
}

#[cfg(test)]
mod tests {
    use super::super::Verdict;
    use super::super::evidence::{Anchor, Evidence};
    use super::*;
    use crate::storage::ItemKind;

    fn item(kind: ItemKind, text: &str, quote: &str, at: usize) -> ProposedItem {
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
                quote: quote.into(),
                anchor: Anchor::Segment(i64::try_from(at).unwrap()),
                span: at..at + quote.len(),
            },
            confidence: 0.9,
            verdict: None,
            also_said: Vec::new(),
            folded: Vec::new(),
            part: 0,
        }
    }

    fn found(pairs: &[Pair]) -> Vec<(usize, usize)> {
        pairs.iter().map(|p| (p.a, p.b)).collect()
    }

    #[test]
    fn a_recap_in_other_words_is_a_pair_and_another_fact_is_not() {
        let items = vec![
            item(
                ItemKind::Decision,
                "Il buddy entra nella valutazione di fine prova",
                "il buddy entra nella valutazione",
                10,
            ),
            item(
                ItemKind::Decision,
                "Il fornitore delle stampanti resta Acme",
                "resta Acme per le stampanti",
                200,
            ),
            item(
                ItemKind::Decision,
                "Chi fa il buddy viene valutato anche su questo, a fine prova",
                "ricapitolando, chi fa il buddy viene valutato",
                900,
            ),
        ];
        let pairs = candidate_pairs(&items, 0.3);
        assert_eq!(found(&pairs), vec![(0, 2)]);
        assert!(pairs[0].text >= 0.3, "{pairs:?}");
    }

    #[test]
    fn only_items_of_one_kind_are_paired() {
        let items = vec![
            item(
                ItemKind::Decision,
                "Migrare il magazzino a marzo",
                "migriamo a marzo",
                0,
            ),
            item(
                ItemKind::Action,
                "Migrare il magazzino a marzo",
                "migriamo a marzo",
                0,
            ),
        ];
        assert!(candidate_pairs(&items, 0.0).is_empty());
    }

    #[test]
    fn items_the_filter_rejected_are_left_out() {
        let kept = item(
            ItemKind::Action,
            "Mandare il preventivo",
            "manda il preventivo",
            0,
        );
        let mut rejected = item(
            ItemKind::Action,
            "Mandare il preventivo",
            "manda il preventivo",
            500,
        );
        rejected.verdict = Some(Verdict {
            keep: false,
            reason: "a wish".into(),
            confidence: 0.9,
        });
        assert!(candidate_pairs(&[kept.clone(), rejected.clone()], 0.0).is_empty());
        assert!(candidate_pairs(&[rejected, kept], 0.0).is_empty());
    }

    #[test]
    fn a_shared_quote_makes_a_pair_whose_texts_differ() {
        let quote = "allora la demo la sposto a giovedì, la fa Sara";
        let items = vec![
            item(ItemKind::Action, "Sara prepara la demo", quote, 40),
            item(
                ItemKind::Action,
                "Presentazione al cliente giovedì",
                quote,
                40,
            ),
        ];
        let pairs = candidate_pairs(&items, 0.5);
        assert_eq!(found(&pairs), vec![(0, 1)]);
        assert!((pairs[0].quote - 1.0).abs() < 1e-9);
        assert!(pairs[0].text < 0.5);
        assert!((pairs[0].similarity() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn english_words_are_read_too() {
        let items = vec![
            item(
                ItemKind::Requirement,
                "Invoices must be approved by finance before payment",
                "finance approves every invoice",
                0,
            ),
            item(
                ItemKind::Requirement,
                "Finance approves the invoices before they are paid",
                "so again, finance approves them",
                700,
            ),
            item(
                ItemKind::Requirement,
                "The office stays open on Saturdays",
                "open on Saturdays",
                300,
            ),
        ];
        assert_eq!(found(&candidate_pairs(&items, 0.4)), vec![(0, 1)]);
    }

    #[test]
    fn the_cut_is_inclusive_and_no_word_in_common_is_zero() {
        let items = vec![
            item(ItemKind::OpenQuestion, "budget marketing", "q1", 0),
            item(ItemKind::OpenQuestion, "budget vendite", "q2", 10),
            item(ItemKind::OpenQuestion, "ferie agosto", "q3", 20),
        ];
        // One word of two each: 2 * 1 / 4.
        let pairs = candidate_pairs(&items, 0.5);
        assert_eq!(found(&pairs), vec![(0, 1)]);
        assert!((pairs[0].text - 0.5).abs() < 1e-9);
        assert_eq!(candidate_pairs(&items, 0.0).len(), 3);
        assert!(
            candidate_pairs(&items, 0.0)
                .iter()
                .filter(|p| p.b == 2)
                .all(|p| p.similarity() == 0.0)
        );
    }

    #[test]
    fn the_same_input_gives_the_same_pairs_in_order() {
        let items: Vec<ProposedItem> = [
            "Rinnovare il contratto con Acme",
            "Contratto Acme da rinnovare entro marzo",
            "Rinnovo del contratto Acme",
        ]
        .iter()
        .enumerate()
        .map(|(i, t)| item(ItemKind::Action, t, t, i * 100))
        .collect();
        let first = candidate_pairs(&items, 0.2);
        assert_eq!(found(&first), vec![(0, 1), (0, 2), (1, 2)]);
        assert_eq!(first, candidate_pairs(&items, 0.2));
    }

    #[test]
    fn the_order_of_the_items_changes_only_their_indices() {
        let texts = [
            "Rinnovare il contratto con Acme",
            "Preparare la stima per il pilota",
            "Contratto Acme da rinnovare entro marzo",
            "La stima per il pilota",
            "Rinnovo del contratto Acme",
        ];
        let by_text = |order: &[usize]| {
            let items: Vec<ProposedItem> = order
                .iter()
                .map(|&i| item(ItemKind::Action, texts[i], texts[i], i * 100))
                .collect();
            candidate_pairs(&items, 0.2)
                .iter()
                .map(|p| {
                    let (a, b) = (order[p.a], order[p.b]);
                    ((a.min(b), a.max(b)), p.text.to_bits(), p.quote.to_bits())
                })
                .collect::<BTreeSet<_>>()
        };
        let forward = by_text(&[0, 1, 2, 3, 4]);
        assert!(!forward.is_empty());
        assert_eq!(forward, by_text(&[4, 3, 2, 1, 0]));
        assert_eq!(forward, by_text(&[2, 0, 4, 1, 3]));
    }

    #[test]
    fn an_empty_text_or_quote_pairs_with_nothing_through_it() {
        let items = vec![
            item(ItemKind::Action, "", "", 0),
            item(ItemKind::Action, "", "", 100),
            item(ItemKind::Action, "Preparare la stima", "", 200),
            item(ItemKind::Action, "Preparare la stima", "il", 300),
        ];
        let pairs = candidate_pairs(&items, 0.0);
        // Two empty items: no word on either side, similarity 0, a pair only at a cut of 0.
        assert!(pairs.iter().all(|p| p.quote == 0.0));
        assert_eq!(
            pairs
                .iter()
                .find(|p| (p.a, p.b) == (0, 1))
                .unwrap()
                .similarity(),
            0.0
        );
        // The texts alone make the pair; a quote of common words only counts as empty.
        assert_eq!(
            pairs.iter().find(|p| (p.a, p.b) == (2, 3)).unwrap().text,
            1.0
        );
        assert!(found(&candidate_pairs(&items, 0.1)) == vec![(2, 3)]);
    }

    #[test]
    fn a_negation_is_dropped_and_left_to_the_model() {
        let items = vec![
            item(ItemKind::Decision, "Usare Postgres", "usiamo Postgres", 0),
            item(
                ItemKind::Decision,
                "Non usare Postgres",
                "non usiamo Postgres",
                100,
            ),
        ];
        let pairs = candidate_pairs(&items, 0.9);
        assert_eq!(found(&pairs), vec![(0, 1)]);
        assert_eq!(pairs[0].similarity(), 1.0);
    }
}
