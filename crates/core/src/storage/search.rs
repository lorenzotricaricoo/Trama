//! Full-text search over transcripts, notes, notes typed while recording, summaries and
//! titles, and over the knowledge: project and person names (and their other names) and
//! item text.
//!
//! Each search comes in two forms. The `search_*` functions need every word typed, as the
//! start of a word, so results show up while typing. The `find_*` functions, which the
//! command bar, the Sources screen and the local API call, run that search first and,
//! when it finds nothing and more than one word was typed, search again with any of the
//! words: a question typed in plain words has words no record has ("quante", "what"), and
//! needing all of them finds almost nothing (`docs/development/search-eval.md`).

use std::collections::{HashMap, HashSet};

use rusqlite::params;

use super::{
    HIGHLIGHT_END, HIGHLIGHT_START, HitTarget, Id, Item, Library, MAX_MERGE_DEPTH, Matched, Person,
    Project, Result, SearchHit, SourceKind, SourceResult, SourceResults, StorageError, parse_id,
};

/// Words of context around a match in an excerpt.
const EXCERPT_TOKENS: u32 = 16;

/// Hits kept for each source by [`Library::search_sources`], besides the title.
pub const HITS_PER_SOURCE: usize = 3;

/// Hits read before grouping them by source in [`Library::search_sources`].
const GROUPED_HITS: u32 = 400;

/// Hits read by the any-word search before grouping them by source: more than
/// [`GROUPED_HITS`], since any of several words matches much more than all of them.
const ANY_WORD_HITS: u32 = 1000;

/// Index entries read by [`Library::search_knowledge`] before grouping them by record.
const KNOWLEDGE_HITS: u32 = 400;

/// Shortest word the any-word search looks for, in characters. Shorter words are mostly
/// articles, prepositions and what is left of an elision ("il", "of", the "l" of
/// "l'app"), which match nearly everything; a list of stop words would be one per
/// language. The same cut as the local API's `task_brief`.
pub const MIN_ANY_WORD_CHARS: usize = 3;

/// Which text of a record matched a search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchedField {
    /// The name of a project or a person.
    Name,
    /// One of their other names.
    Alias,
    /// The text of an item.
    Text,
}

/// A project, a person or an item found by [`Library::search_knowledge`].
#[derive(Debug, Clone, PartialEq)]
pub struct KnowledgeMatch<T> {
    /// The record, with merges followed: a search for a merged person finds the person
    /// they were merged into.
    pub record: T,
    pub field: MatchedField,
    /// The text that matched, with matches between [`HIGHLIGHT_START`] and
    /// [`HIGHLIGHT_END`]; for a long item text, an excerpt around them.
    pub excerpt: String,
}

/// What [`Library::search_knowledge`] or [`Library::find_knowledge`] found, best first in
/// each kind.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KnowledgeResults {
    pub projects: Vec<KnowledgeMatch<Project>>,
    pub people: Vec<KnowledgeMatch<Person>>,
    pub items: Vec<KnowledgeMatch<Item>>,
    /// Whether they have every word typed, or some of them.
    pub matched: Matched,
}

impl KnowledgeResults {
    /// Nothing of any kind.
    pub fn is_empty(&self) -> bool {
        self.projects.is_empty() && self.people.is_empty() && self.items.is_empty()
    }
}

/// One entry of the knowledge index that matched.
struct KnowledgeEntry {
    kind: String,
    reference: String,
    field: MatchedField,
    excerpt: String,
}

/// A hit of the text index, with the whole text it was found in.
struct TextHit {
    hit: SearchHit,
    text: String,
}

/// The words of a search, as [`fts_query`] reads them.
fn terms(input: &str) -> Vec<String> {
    input
        .split_whitespace()
        .map(|word| word.replace('"', ""))
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .collect()
}

/// Lower case without accents, one character for one, so positions in the folded text are
/// positions in the original (the FTS index ignores case and accents the same way).
fn fold(c: char) -> char {
    let lower = c.to_lowercase().next().unwrap_or(c);
    match lower {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        'ý' | 'ÿ' => 'y',
        other => other,
    }
}

/// The ASCII letters that [`fold`] also gives for a character that is not ASCII (`à`,
/// `Ç`, `ñ`, `İ`, the Kelvin sign `K`, …).
const FOLDED_FROM_OTHERS: &str = "aceiknouy";

/// A `LIKE` pattern that every title [`title_excerpt`] matches on `word` (a folded word)
/// also matches. SQLite's `LIKE` ignores the case of ASCII letters only and never ignores
/// accents, so a character of `word` stays literal only when nothing but itself and its
/// ASCII capital folds to it; any other becomes `_`, one character of the title, as
/// [`fold`] maps one character to one. It only narrows: [`title_excerpt`] decides.
fn title_pattern(word: &[char]) -> String {
    let mut pattern = String::with_capacity(word.len() + 2);
    pattern.push('%');
    for &c in word {
        if c.is_ascii_alphanumeric() && !FOLDED_FROM_OTHERS.contains(c) {
            pattern.push(c);
        } else {
            pattern.push('_');
        }
    }
    pattern.push('%');
    pattern
}

/// The title with every word that starts with one of `terms` marked like an FTS excerpt,
/// or `None` unless every term starts some word of the title.
pub(super) fn title_excerpt(title: &str, terms: &[String]) -> Option<String> {
    let folded_terms: Vec<Vec<char>> = terms
        .iter()
        .map(|t| t.chars().map(fold).collect())
        .collect();
    if folded_terms.is_empty() {
        return None;
    }
    // Words as runs of letters and digits, with their char positions.
    let chars: Vec<char> = title.chars().collect();
    let mut words: Vec<(usize, usize)> = Vec::new();
    let mut start = None;
    for (i, c) in chars.iter().enumerate() {
        match (c.is_alphanumeric(), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                words.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        words.push((s, chars.len()));
    }
    let starts_with = |(from, to): (usize, usize), term: &[char]| {
        to - from >= term.len()
            && chars[from..from + term.len()]
                .iter()
                .map(|c| fold(*c))
                .eq(term.iter().copied())
    };
    // A term with punctuation inside (`e-mail`) is matched on its first word only.
    let first_words: Vec<Vec<char>> = folded_terms
        .iter()
        .map(|term| {
            term.iter()
                .copied()
                .take_while(|c| c.is_alphanumeric())
                .collect()
        })
        .collect();
    if first_words
        .iter()
        .any(|term| term.is_empty() || !words.iter().any(|w| starts_with(*w, term)))
    {
        return None;
    }
    let mut marked = String::with_capacity(title.len() + 8);
    let mut cursor = 0;
    for word in &words {
        let longest = first_words
            .iter()
            .filter(|term| starts_with(*word, term))
            .map(Vec::len)
            .max();
        if let Some(len) = longest {
            marked.extend(&chars[cursor..word.0]);
            marked.push(HIGHLIGHT_START);
            marked.extend(&chars[word.0..word.0 + len]);
            marked.push(HIGHLIGHT_END);
            cursor = word.0 + len;
        }
    }
    marked.extend(&chars[cursor..]);
    Some(marked)
}

/// Turns what the user typed into an FTS5 query: every word must appear, as a prefix,
/// so results show up while typing. FTS5 operators typed by the user are treated as
/// plain text. Returns `None` when there is nothing to search for.
pub(super) fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = terms(input)
        .into_iter()
        .map(|word| format!("\"{word}\"*"))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

/// The words of `input` the any-word search looks for, or `None` when it does not run:
/// a single word typed (a name, a prefix) is searched as typed and nothing else, and so
/// is input with no word of [`MIN_ANY_WORD_CHARS`] characters or more. Split at anything
/// that is not a letter or a digit, as the index splits text, so "dell'app" gives "dell"
/// and "app"; lower case, each once (accents aside).
pub(super) fn any_words(input: &str) -> Option<Vec<String>> {
    if terms(input).len() < 2 {
        return None;
    }
    let mut words: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for word in input.split(|c: char| !c.is_alphanumeric()) {
        let word = word.to_lowercase();
        let key: String = word.chars().map(fold).collect();
        if word.chars().count() >= MIN_ANY_WORD_CHARS && !seen.contains(&key) {
            seen.push(key);
            words.push(word);
        }
    }
    (!words.is_empty()).then_some(words)
}

/// The FTS5 query for any of `words` (from [`any_words`]), each as the start of a word.
/// The words hold only letters and digits, so nothing in them is query syntax.
pub(super) fn any_query(words: &[String]) -> String {
    words
        .iter()
        .map(|word| format!("\"{word}\"*"))
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// `words` lower case without accents, as [`words_in`] compares them.
fn folded(words: &[String]) -> Vec<Vec<char>> {
    words
        .iter()
        .map(|w| w.chars().map(fold).collect())
        .collect()
}

/// How many of `words` (from [`folded`]) start some word of `text`, ignoring case and
/// accents as the index does. At least 1: the index found the text by one of them, even
/// where [`fold`] reads a character differently from the tokenizer.
fn words_in(text: &str, words: &[Vec<char>]) -> usize {
    let tokens: Vec<Vec<char>> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(|token| token.chars().map(fold).collect())
        .collect();
    words
        .iter()
        .filter(|word| tokens.iter().any(|token| token.starts_with(word)))
        .count()
        .max(1)
}

/// `title` with those of `words` that start one of its words marked, and how many they
/// are; `None` when none does.
fn title_with_some(title: &str, words: &[String]) -> Option<(String, usize)> {
    let matched: Vec<String> = words
        .iter()
        .filter(|word| title_excerpt(title, std::slice::from_ref(word)).is_some())
        .cloned()
        .collect();
    let excerpt = title_excerpt(title, &matched)?;
    Some((excerpt, matched.len()))
}

impl Library {
    /// Searches the current version of every source not in the trash, and its current
    /// summary, for every word of `input`. Case and accents are ignored. Results are
    /// ordered by relevance.
    pub fn search(&self, input: &str, limit: u32) -> Result<Vec<SearchHit>> {
        let Some(query) = fts_query(input) else {
            return Ok(Vec::new());
        };
        Ok(self
            .text_hits(&query, limit)?
            .into_iter()
            .map(|found| found.hit)
            .collect())
    }

    /// The hits of an FTS5 query over transcripts, notes, recording notes and summaries,
    /// best first (FTS5 `bm25`), with the whole text of each.
    fn text_hits(&self, query: &str, limit: u32) -> Result<Vec<TextHit>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT source_id, kind, ref, version_id, excerpt, rank, at_ms, text FROM (
                 SELECT v.source_id AS source_id, 'segment' AS kind, CAST(seg.id AS TEXT) AS ref,
                        seg.version_id AS version_id,
                        snippet(segment_search, 0, char(2), char(3), '…', {EXCERPT_TOKENS}) AS excerpt,
                        bm25(segment_search) AS rank, seg.start_ms AS at_ms, seg.text AS text
                 FROM segment_search
                 JOIN transcript_segment seg ON seg.id = segment_search.rowid
                 JOIN source_version v ON v.id = seg.version_id
                 JOIN source s ON s.id = v.source_id
                 WHERE segment_search MATCH ?1
                   AND s.deleted_at IS NULL
                   AND v.number = (SELECT MAX(number) FROM source_version WHERE source_id = v.source_id)
                 UNION ALL
                 SELECT text_search.source_id, text_search.kind, text_search.ref,
                        CASE text_search.kind WHEN 'note' THEN text_search.ref END,
                        snippet(text_search, 0, char(2), char(3), '…', {EXCERPT_TOKENS}),
                        bm25(text_search),
                        CASE text_search.kind WHEN 'recording_note'
                            THEN (SELECT at_ms FROM recording_note WHERE id = text_search.ref) END,
                        text_search.text
                 FROM text_search
                 JOIN source s ON s.id = text_search.source_id
                 WHERE text_search MATCH ?1
                   AND s.deleted_at IS NULL
                   AND (text_search.kind = 'recording_note'
                        OR text_search.ref = (SELECT id FROM source_version
                                              WHERE source_id = text_search.source_id
                                              ORDER BY number DESC LIMIT 1))
                 UNION ALL
                 -- The newest summary of the current version, as `latest_summary` reads
                 -- it. Its title is left out while it is the source's title, which the
                 -- title search already reads.
                 SELECT summary_search.source_id, 'summary', summary_search.summary_id, NULL,
                        snippet(summary_search, 0, char(2), char(3), '…', {EXCERPT_TOKENS}),
                        bm25(summary_search),
                        summary_search.at_ms,
                        summary_search.text
                 FROM summary_search
                 JOIN source s ON s.id = summary_search.source_id
                 WHERE summary_search MATCH ?1
                   AND s.deleted_at IS NULL
                   AND summary_search.summary_id = (
                       SELECT sm.id FROM summary sm
                       WHERE sm.version_id = (SELECT id FROM source_version
                                              WHERE source_id = summary_search.source_id
                                              ORDER BY number DESC LIMIT 1)
                       ORDER BY sm.created_at DESC, sm.id DESC LIMIT 1)
                   AND NOT (summary_search.part = 'title' AND summary_search.text = s.title)
             )
             ORDER BY rank, source_id, ref
             LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![query, limit], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, f64>(5)?,
                row.get::<_, Option<i64>>(6)?,
                row.get::<_, String>(7)?,
            ))
        })?;
        let mut hits = Vec::new();
        for row in rows {
            let (source_id, kind, reference, version_id, excerpt, rank, at_ms, text) = row?;
            let version_id = version_id.as_deref().map(parse_id).transpose()?;
            let target = match (kind.as_str(), version_id) {
                ("segment", Some(version_id)) => HitTarget::Segment {
                    version_id,
                    segment_id: reference.parse().map_err(|_| {
                        StorageError::Corrupt(format!("invalid segment id {reference:?}"))
                    })?,
                },
                ("note", Some(version_id)) => HitTarget::Note { version_id },
                ("recording_note", None) => HitTarget::RecordingNote {
                    note_id: parse_id(&reference)?,
                },
                ("summary", None) => HitTarget::Summary {
                    summary_id: parse_id(&reference)?,
                },
                _ => {
                    return Err(StorageError::Corrupt(format!(
                        "invalid search entry {kind:?}"
                    )));
                }
            };
            hits.push(TextHit {
                hit: SearchHit {
                    source_id: parse_id(&source_id)?,
                    target,
                    excerpt,
                    at_ms,
                    rank,
                },
                text,
            });
        }
        Ok(hits)
    }

    /// Sources whose title, text, transcript, recording notes or summary contain every
    /// word typed, best first, at most `limit`, optionally of one `kind`. A source whose
    /// title matches comes before the others; each keeps its [`HITS_PER_SOURCE`] best
    /// hits, plus a [`HitTarget::Title`] hit when the title matches.
    pub fn search_sources(
        &self,
        input: &str,
        kind: Option<SourceKind>,
        limit: u32,
    ) -> Result<Vec<SourceResult>> {
        let terms = terms(input);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut hits: Vec<SearchHit> = self
            .titles(&terms, kind, false)?
            .into_iter()
            .filter_map(|(id, title)| {
                let excerpt = title_excerpt(&title, &terms)?;
                Some(title_hit(id, excerpt))
            })
            .collect();
        hits.extend(self.search(input, GROUPED_HITS)?);
        self.group_sources(hits, kind, limit)
    }

    /// What the search box finds: the sources that have every word typed
    /// ([`search_sources`](Self::search_sources)), or, when there are none and more than
    /// one word was typed, those that have any of its words of [`MIN_ANY_WORD_CHARS`]
    /// characters or more ([`Matched::SomeWords`]). Those come with the most words first,
    /// then the rarer words (FTS5 `bm25`), counting the words in one place of a source (a
    /// title, a line of a transcript, a note, a part of the summary), not over all of it.
    pub fn find_sources(
        &self,
        input: &str,
        kind: Option<SourceKind>,
        limit: u32,
    ) -> Result<SourceResults> {
        let results = self.search_sources(input, kind, limit)?;
        let words = match any_words(input) {
            Some(words) if results.is_empty() => words,
            _ => {
                return Ok(SourceResults {
                    results,
                    matched: Matched::AllWords,
                });
            }
        };
        let folded = folded(&words);
        let mut found: Vec<(usize, SearchHit)> = self
            .titles(&words, kind, true)?
            .into_iter()
            .filter_map(|(id, title)| {
                let (excerpt, count) = title_with_some(&title, &words)?;
                Some((count, title_hit(id, excerpt)))
            })
            .collect();
        found.extend(
            self.text_hits(&any_query(&words), ANY_WORD_HITS)?
                .into_iter()
                .map(|found| (words_in(&found.text, &folded), found.hit)),
        );
        // Most words first; then titles, then by rank. The sort is stable, so titles
        // keep their order (newest first) and hits theirs.
        found.sort_by(|(a, x), (b, y)| b.cmp(a).then(x.rank.total_cmp(&y.rank)));
        Ok(SourceResults {
            results: self.group_sources(
                found.into_iter().map(|(_, hit)| hit).collect(),
                kind,
                limit,
            )?,
            matched: Matched::SomeWords,
        })
    }

    /// The sources not in the trash, optionally of one `kind`, whose title could have
    /// every one of `words` (or any, with `any`), newest first, with their title.
    ///
    /// The match is pushed down to the database: only the sources whose title could
    /// match are read, instead of loading and examining every title on each search. The
    /// FTS5 tables index text, not titles, so it stays a `LIKE` over the folded words,
    /// loose enough for case and accents (`title_pattern`); the caller decides with
    /// `title_excerpt` on the few that remain, which keeps the exact word-prefix match.
    fn titles(
        &self,
        words: &[String],
        kind: Option<SourceKind>,
        any: bool,
    ) -> Result<Vec<(Id, String)>> {
        let folded_words: Vec<Vec<char>> = words
            .iter()
            .map(|term| {
                term.chars()
                    .map(fold)
                    .take_while(|c| c.is_alphanumeric())
                    .collect()
            })
            .collect();
        let likes: Vec<String> = (0..folded_words.len())
            .map(|i| format!("title LIKE ?{}", 2 + i))
            .collect();
        let filter = if any {
            format!(" AND ({})", likes.join(" OR "))
        } else {
            likes.iter().map(|like| format!(" AND {like}")).collect()
        };
        let sql = format!(
            "SELECT id, title FROM source
             WHERE deleted_at IS NULL AND title != '' AND (?1 IS NULL OR kind = ?1){filter}
             ORDER BY occurred_at DESC, id DESC"
        );
        let mut args: Vec<rusqlite::types::Value> = Vec::with_capacity(1 + folded_words.len());
        args.push(match kind.map(SourceKind::as_str) {
            Some(s) => rusqlite::types::Value::Text(s.into()),
            None => rusqlite::types::Value::Null,
        });
        args.extend(
            folded_words
                .iter()
                .map(|word| rusqlite::types::Value::Text(title_pattern(word))),
        );
        let mut stmt = self.conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut titles = Vec::new();
        for row in rows {
            let (id, title) = row?;
            titles.push((parse_id(&id)?, title));
        }
        Ok(titles)
    }

    /// The sources of `hits`, best first, in the order of their first hit, each with its
    /// title hit (first) and its [`HITS_PER_SOURCE`] best other hits, at most `limit`,
    /// optionally of one `kind`.
    fn group_sources(
        &self,
        hits: Vec<SearchHit>,
        kind: Option<SourceKind>,
        limit: u32,
    ) -> Result<Vec<SourceResult>> {
        let mut order: Vec<Id> = Vec::new();
        let mut kept_hits: HashMap<Id, Vec<SearchHit>> = HashMap::new();
        for hit in hits {
            let kept = kept_hits.entry(hit.source_id).or_default();
            if kept.is_empty() {
                order.push(hit.source_id);
            }
            if hit.target == HitTarget::Title {
                kept.insert(0, hit);
                continue;
            }
            let text_hits = kept.iter().filter(|h| h.target != HitTarget::Title).count();
            if text_hits < HITS_PER_SOURCE {
                kept.push(hit);
            }
        }

        let mut results = Vec::new();
        // Read in pages, since the kind filter may drop some.
        for chunk in order.chunks(64) {
            for item in self.source_items(chunk)? {
                if kind.is_some_and(|kind| item.source.kind != kind) {
                    continue;
                }
                let hits = kept_hits.remove(&item.source.id).unwrap_or_default();
                results.push(SourceResult { item, hits });
                if results.len() >= limit as usize {
                    return Ok(results);
                }
            }
        }
        Ok(results)
    }

    /// Projects, people and items whose name, other name or text contains every word
    /// typed (as word prefixes, ignoring case and accents), best first, at most `limit` of
    /// each kind. Removed records are left out and merged ones are read as the record
    /// they were merged into. A project or a person found by its name shows the name,
    /// otherwise the other name that matched.
    pub fn search_knowledge(&self, input: &str, limit: u32) -> Result<KnowledgeResults> {
        let Some(query) = fts_query(input) else {
            return Ok(KnowledgeResults::default());
        };
        let typed = terms(input);
        self.knowledge(&query, None, |name| title_excerpt(name, &typed), limit)
    }

    /// What the command bar finds in the knowledge: the records that have every word typed
    /// ([`search_knowledge`](Self::search_knowledge)), or, when there are none and more
    /// than one word was typed, those that have any of its words of [`MIN_ANY_WORD_CHARS`]
    /// characters or more ([`Matched::SomeWords`]), with the most words first, then the
    /// rarer words (FTS5 `bm25`).
    pub fn find_knowledge(&self, input: &str, limit: u32) -> Result<KnowledgeResults> {
        let results = self.search_knowledge(input, limit)?;
        let words = match any_words(input) {
            Some(words) if results.is_empty() => words,
            _ => return Ok(results),
        };
        let mut results = self.knowledge(
            &any_query(&words),
            Some(&words),
            |name| title_with_some(name, &words).map(|(excerpt, _)| excerpt),
            limit,
        )?;
        results.matched = Matched::SomeWords;
        Ok(results)
    }

    /// The records of the knowledge an FTS5 query finds, best first, at most `limit` of
    /// each kind. With `any` (the words of an any-word query) the entries that have more
    /// of the words come first. `mark` marks the words that matched in a name, or gives
    /// `None` to keep the marks of the index.
    fn knowledge(
        &self,
        query: &str,
        any: Option<&[String]>,
        mark: impl Fn(&str) -> Option<String>,
        limit: u32,
    ) -> Result<KnowledgeResults> {
        let mut results = KnowledgeResults::default();
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT kind, ref, field,
                    CASE field
                        WHEN 'text' THEN snippet(knowledge_search, 0, char(2), char(3), '…', {EXCERPT_TOKENS})
                        ELSE highlight(knowledge_search, 0, char(2), char(3))
                    END,
                    text
             FROM knowledge_search
             WHERE knowledge_search MATCH ?1
             ORDER BY rank, CASE field WHEN 'alias' THEN 1 ELSE 0 END, kind, ref
             LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![query, KNOWLEDGE_HITS], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        let words = any.map(folded);
        let mut entries: Vec<(usize, KnowledgeEntry)> = Vec::new();
        for row in rows {
            let (kind, reference, field, highlighted, text) = row?;
            // A name is marked like a title: only the start of each word typed.
            let excerpt = match field.as_str() {
                "text" => highlighted,
                _ => mark(&text).unwrap_or(highlighted),
            };
            let field = match field.as_str() {
                "name" => MatchedField::Name,
                "alias" => MatchedField::Alias,
                "text" => MatchedField::Text,
                other => {
                    return Err(StorageError::Corrupt(format!(
                        "invalid knowledge search field {other:?}"
                    )));
                }
            };
            let count = words.as_ref().map_or(0, |words| words_in(&text, words));
            entries.push((
                count,
                KnowledgeEntry {
                    kind,
                    reference,
                    field,
                    excerpt,
                },
            ));
        }
        // Most words first, then in the order of the index (stable).
        entries.sort_by(|(a, _), (b, _)| b.cmp(a));
        let entries: Vec<KnowledgeEntry> = entries.into_iter().map(|(_, entry)| entry).collect();

        // The records actually referenced by the matches, read in bulk (#230): only the
        // projects, people and items the FTS query found, plus (for projects and people)
        // the records they were merged into, so `live` can follow merges as before.
        let mut project_ids: Vec<Id> = Vec::new();
        let mut person_ids: Vec<Id> = Vec::new();
        let mut missing: Vec<Id> = Vec::new();
        for entry in &entries {
            let id = parse_id(&entry.reference)?;
            match entry.kind.as_str() {
                "project" => project_ids.push(id),
                "person" => person_ids.push(id),
                "item" => missing.push(id),
                _ => {}
            }
        }
        project_ids.sort_unstable();
        project_ids.dedup();
        person_ids.sort_unstable();
        person_ids.dedup();
        missing.sort_unstable();
        missing.dedup();

        let projects: HashMap<Id, Project> = self
            .projects_by_ids(&project_ids)?
            .into_iter()
            .map(|project| (project.id, project))
            .collect();
        let people: HashMap<Id, Person> = self
            .people_by_ids(&person_ids)?
            .into_iter()
            .map(|person| (person.id, person))
            .collect();
        let mut items: HashMap<Id, Item> = HashMap::new();
        for _ in 0..=MAX_MERGE_DEPTH {
            if missing.is_empty() {
                break;
            }
            let read = self.items_by_ids(&missing)?;
            missing = read
                .iter()
                .filter_map(|item| item.merged_into_id)
                .filter(|into| !items.contains_key(into))
                .collect();
            items.extend(read.into_iter().map(|item| (item.id, item)));
        }

        let limit = limit as usize;
        let mut seen_projects: HashSet<Id> = HashSet::new();
        let mut seen_people: HashSet<Id> = HashSet::new();
        let mut seen_items: HashSet<Id> = HashSet::new();
        for entry in entries {
            let id = parse_id(&entry.reference)?;
            match entry.kind.as_str() {
                "project" => {
                    if let Some(project) = live(&projects, id, |p: &Project| {
                        (p.removed_at.is_some(), p.merged_into_id)
                    }) {
                        keep(
                            &mut results.projects,
                            &mut seen_projects,
                            project.clone(),
                            &entry,
                            limit,
                            |p| p.id,
                        );
                    }
                }
                "person" => {
                    if let Some(person) = live(&people, id, |p: &Person| {
                        (p.removed_at.is_some(), p.merged_into_id)
                    }) {
                        keep(
                            &mut results.people,
                            &mut seen_people,
                            person.clone(),
                            &entry,
                            limit,
                            |p| p.id,
                        );
                    }
                }
                "item" => {
                    if let Some(item) = live(&items, id, |i: &Item| {
                        (i.removed_at.is_some(), i.merged_into_id)
                    }) {
                        keep(
                            &mut results.items,
                            &mut seen_items,
                            item.clone(),
                            &entry,
                            limit,
                            |i| i.id,
                        );
                    }
                }
                other => {
                    return Err(StorageError::Corrupt(format!(
                        "invalid knowledge search kind {other:?}"
                    )));
                }
            }
        }
        Ok(results)
    }
}

/// The hit of a title that matched, before every other hit of the search.
fn title_hit(source_id: Id, excerpt: String) -> SearchHit {
    SearchHit {
        source_id,
        target: HitTarget::Title,
        excerpt,
        at_ms: None,
        rank: f64::NEG_INFINITY,
    }
}

/// The record `id` now is, following merges, or `None` if it was removed (or is
/// missing). `state` gives whether a record is removed, and what it was merged into.
fn live<T>(
    records: &HashMap<Id, T>,
    id: Id,
    state: impl Fn(&T) -> (bool, Option<Id>),
) -> Option<&T> {
    let mut record = records.get(&id)?;
    for _ in 0..MAX_MERGE_DEPTH {
        match state(record) {
            (true, _) => return None,
            (false, None) => return Some(record),
            (false, Some(into)) => record = records.get(&into)?,
        }
    }
    None
}

/// Adds a record found by the knowledge search, once: a record already found keeps its
/// best entry, except that its name replaces another name found first. `seen` holds the
/// ids already kept, so finding them again is O(1).
fn keep<T>(
    found: &mut Vec<KnowledgeMatch<T>>,
    seen: &mut HashSet<Id>,
    record: T,
    entry: &KnowledgeEntry,
    limit: usize,
    id: impl Fn(&T) -> Id,
) {
    let key = id(&record);
    if !seen.insert(key) {
        // Already found: a later name can replace an earlier other name.
        if let Some(known) = found
            .iter_mut()
            .find(|known| id(&known.record) == key)
            .filter(|known| known.field == MatchedField::Alias && entry.field == MatchedField::Name)
        {
            known.field = MatchedField::Name;
            known.excerpt = entry.excerpt.clone();
        }
        return;
    }
    if found.len() < limit {
        found.push(KnowledgeMatch {
            record,
            field: entry.field,
            excerpt: entry.excerpt.clone(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        any_query, any_words, fold, folded, fts_query, title_excerpt, title_pattern,
        title_with_some, words_in,
    };

    fn marked(title: &str, input: &str) -> Option<String> {
        let terms: Vec<String> = input.split_whitespace().map(str::to_owned).collect();
        title_excerpt(title, &terms).map(|t| t.replace('\u{2}', "[").replace('\u{3}', "]"))
    }

    #[test]
    fn titles_match_word_prefixes_ignoring_case_and_accents() {
        assert_eq!(
            marked("Perché la Città?", "citta PERCH").as_deref(),
            Some("[Perch]é la [Città]?")
        );
        assert_eq!(
            marked("Revisione budget Q3", "bud").as_deref(),
            Some("Revisione [bud]get Q3")
        );
        assert_eq!(marked("Revisione budget", "budget mensile"), None);
        assert_eq!(marked("Rebudget", "budget"), None, "only word starts match");
        assert_eq!(marked("Sync", ""), None);
    }

    /// The title prefilter never drops a title that `title_excerpt` matches: every
    /// character matches the pattern of what it folds to. `title_pattern` maps a word one
    /// character to one, so this covers every word.
    #[test]
    fn title_patterns_keep_every_title_that_matches() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let mut like = conn.prepare("SELECT ?1 LIKE ?2").unwrap();
        let mut checked = 0;
        for c in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
            let word = [fold(c)];
            if title_excerpt(&c.to_string(), &[word[0].to_string()]).is_none() {
                continue;
            }
            let pattern = title_pattern(&word);
            let kept: bool = like
                .query_row(rusqlite::params![c.to_string(), pattern], |row| row.get(0))
                .unwrap();
            assert!(
                kept,
                "{c:?} (U+{:04X}) dropped by {pattern:?}",
                u32::from(c)
            );
            checked += 1;
        }
        assert!(checked > 100_000, "only {checked} characters checked");
        assert_eq!(title_pattern(&['c', 'i', 't', 't', 'a']), "%__tt_%");
        assert_eq!(title_pattern(&['b', 'u', 'd', 'g', '3']), "%b_dg3%");
        assert_eq!(title_pattern(&['σ', 'ß']), "%__%");
    }

    #[test]
    fn builds_prefix_queries() {
        assert_eq!(
            fts_query("budget Q3").as_deref(),
            Some("\"budget\"* \"Q3\"*")
        );
        assert_eq!(fts_query("  perché  ").as_deref(), Some("\"perché\"*"));
    }

    #[test]
    fn neutralizes_fts_syntax() {
        assert_eq!(
            fts_query("a\" OR b NEAR(").as_deref(),
            Some("\"a\"* \"OR\"* \"b\"* \"NEAR(\"*")
        );
        assert_eq!(fts_query("\" - *"), None);
        assert_eq!(fts_query(""), None);
    }

    fn any(input: &str) -> Option<String> {
        any_words(input).map(|words| any_query(&words))
    }

    #[test]
    fn any_word_queries_join_the_longer_words_with_or() {
        assert_eq!(
            any("Dopo quante ore scade il magic link?").as_deref(),
            Some("\"dopo\"* OR \"quante\"* OR \"ore\"* OR \"scade\"* OR \"magic\"* OR \"link\"*")
        );
        // Split as the index splits text, at an apostrophe too; each word once, whatever
        // its case and accents.
        assert_eq!(
            any_words("L'APP dell'app, Città citta perché").unwrap(),
            ["app", "dell", "città", "perché"]
        );
        // Words of one and two characters are left out; nothing left, no search.
        assert_eq!(any("di il a"), None);
        assert_eq!(any("  ?! ;"), None);
    }

    /// A single word, a name or a prefix is searched as typed: there is no other word to
    /// fall back on.
    #[test]
    fn one_word_typed_has_no_any_word_search() {
        assert_eq!(any_words("budget"), None);
        assert_eq!(any_words("  Ricci  "), None);
        assert_eq!(any_words("bud"), None);
        // One word with punctuation inside is still one word typed.
        assert_eq!(any_words("dell'app"), None);
        assert_eq!(any_words(""), None);
    }

    /// Nothing typed reaches FTS5 as syntax: operators, quotes, parentheses, `*`, `^`, `:`
    /// and `-` are split away, and the operators typed are plain words in quotes.
    #[test]
    fn any_word_queries_neutralize_fts_syntax() {
        assert_eq!(
            any("a\" OR b NEAR(c, 2) AND -dd NOT eee* ^fff col:ggg \"hhh iii\"").as_deref(),
            Some(
                "\"near\"* OR \"and\"* OR \"not\"* OR \"eee\"* OR \"fff\"* OR \"col\"* \
                 OR \"ggg\"* OR \"hhh\"* OR \"iii\"*"
            )
        );
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE VIRTUAL TABLE t USING fts5 (text, tokenize = 'unicode61 remove_diacritics 2');
             INSERT INTO t VALUES ('and near not'), ('città');",
        )
        .unwrap();
        for (input, rows) in [
            ("x AND", 1),
            ("NOT yyy", 1),
            ("NEAR( zzz", 1),
            ("\"near zzz", 1),
            ("col:zzz -www", 0),
            ("^vvv uuu*", 0),
            ("CITTA perché", 1),
        ] {
            let query = any(input).unwrap();
            let found: std::result::Result<i64, _> =
                conn.query_row("SELECT count(*) FROM t WHERE t MATCH ?1", [&query], |row| {
                    row.get(0)
                });
            assert_eq!(found.ok(), Some(rows), "{input:?} gave {query:?}");
        }
    }

    #[test]
    fn counts_the_words_a_text_has_as_word_starts() {
        let words = folded(&["notifiche".into(), "push".into(), "ghianda".into()]);
        assert_eq!(
            words_in("Le NOTIFICHE push si inviano con consenso", &words),
            2
        );
        assert_eq!(words_in("Push-notifiche dell'app Ghiandaia", &words), 3);
        // Only word starts count; a text the index found has at least one.
        assert_eq!(words_in("spushed", &words), 1);
        let accents = folded(&["città".into(), "perche".into()]);
        assert_eq!(words_in("La citta, perché", &accents), 2);
    }

    #[test]
    fn a_title_with_some_of_the_words_marks_those() {
        let words: Vec<String> = vec!["piano".into(), "budget".into(), "marea".into()];
        let (excerpt, count) = title_with_some("Budget di Marea", &words).unwrap();
        assert_eq!(
            excerpt.replace('\u{2}', "[").replace('\u{3}', "]"),
            "[Budget] di [Marea]"
        );
        assert_eq!(count, 2);
        assert_eq!(title_with_some("Riunione", &words), None);
    }
}
