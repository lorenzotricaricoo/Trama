//! Full-text search over transcripts, notes, notes typed while recording and titles, and
//! over the knowledge: project and person names (and their other names) and item text.

use std::collections::{HashMap, HashSet};

use rusqlite::params;

use super::{
    HIGHLIGHT_END, HIGHLIGHT_START, HitTarget, Id, Item, Library, MAX_MERGE_DEPTH, Person, Project,
    Result, SearchHit, SourceKind, SourceResult, StorageError, parse_id,
};

/// Words of context around a match in an excerpt.
const EXCERPT_TOKENS: u32 = 16;

/// Hits kept for each source by [`Library::search_sources`], besides the title.
pub const HITS_PER_SOURCE: usize = 3;

/// Hits read before grouping them by source in [`Library::search_sources`].
const GROUPED_HITS: u32 = 400;

/// Index entries read by [`Library::search_knowledge`] before grouping them by record.
const KNOWLEDGE_HITS: u32 = 400;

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

/// What [`Library::search_knowledge`] found, best first in each kind.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct KnowledgeResults {
    pub projects: Vec<KnowledgeMatch<Project>>,
    pub people: Vec<KnowledgeMatch<Person>>,
    pub items: Vec<KnowledgeMatch<Item>>,
}

/// One entry of the knowledge index that matched.
struct KnowledgeEntry {
    kind: String,
    reference: String,
    field: MatchedField,
    excerpt: String,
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

/// Words that say nothing about what a question is about, in Italian and English, folded
/// (lower case, no accents): articles, prepositions, pronouns, question words and the
/// commonest forms of the auxiliary verbs.
const STOP_WORDS: &[&str] = &[
    // Italian.
    "a", "ad", "agli", "ai", "al", "alla", "alle", "allo", "anche", "che", "chi", "ci", "coi",
    "col", "come", "con", "cosa", "cui", "da", "dagli", "dai", "dal", "dalla", "dalle", "dallo",
    "degli", "dei", "del", "dell", "della", "delle", "dello", "di", "dove", "e", "ed", "era",
    "erano", "essere", "fa", "fra", "gli", "ha", "hanno", "ho", "i", "il", "in", "io", "la", "le",
    "lei", "li", "lo", "loro", "lui", "ma", "mi", "ne", "negli", "nei", "nel", "nell", "nella",
    "nelle", "nello", "noi", "non", "o", "per", "perche", "piu", "puo", "qual", "quale", "quali",
    "quando", "quanta", "quante", "quanti", "quanto", "quel", "quella", "quelle", "quelli",
    "quello", "questa", "queste", "questi", "questo", "sara", "se", "si", "sia", "siamo", "sono",
    "stata", "state", "stati", "stato", "su", "sua", "sue", "sugli", "sui", "sul", "sull", "sulla",
    "sulle", "suo", "suoi", "tra", "tu", "un", "una", "uno", "vi", "voi", // English.
    "about", "an", "and", "are", "as", "at", "be", "been", "by", "can", "did", "do", "does", "for",
    "from", "had", "has", "have", "how", "if", "is", "it", "its", "of", "on", "or", "our", "that",
    "the", "their", "there", "they", "this", "to", "was", "we", "were", "what", "when", "where",
    "which", "who", "whom", "why", "will", "with", "would", "you",
];

/// How [`Library::search_knowledge_any`] and [`Library::search_sources_any`] read a
/// question in plain words. The default is the one measured best on the question set of
/// `docs/development/search-eval.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnyWord {
    /// Leave out the words of one character and the words that say nothing about the
    /// subject (articles, prepositions, question words, auxiliary verbs; Italian and
    /// English).
    pub skip_stop_words: bool,
    /// Match other forms of a word: a word of 4 characters or more loses its final vowel
    /// (`punti` → `punt`), then is cut to at most this many characters (`stimava` →
    /// `stima` with 5). `None` keeps each word whole, as the search box does. Either way
    /// a word matches as the start of a word.
    pub word_forms: Option<usize>,
    /// A source whose title has words of the question comes before the others, the one
    /// with more of them first, as the search box puts the titles that match first.
    pub titles_first: bool,
}

impl Default for AnyWord {
    fn default() -> Self {
        Self {
            skip_stop_words: true,
            word_forms: None,
            titles_first: false,
        }
    }
}

impl AnyWord {
    /// The words searched for `question`, lower case, once each: split at anything that
    /// is not a letter or a digit, as the index splits text.
    pub fn words(&self, question: &str) -> Vec<String> {
        let mut words: Vec<String> = Vec::new();
        for word in question
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
        {
            let lower = word.to_lowercase();
            let folded: String = lower.chars().map(fold).collect();
            if self.skip_stop_words
                && (folded.chars().count() < 2 || STOP_WORDS.contains(&folded.as_str()))
            {
                continue;
            }
            let word = match self.word_forms {
                Some(cut) => word_stem(&lower, cut),
                None => lower,
            };
            if !words.contains(&word) {
                words.push(word);
            }
        }
        words
    }

    /// The FTS5 query for `question`: any of its [`words`](Self::words), each as the
    /// start of a word. Every word is quoted, so nothing typed is read as query syntax.
    /// `None` when there is nothing to search for.
    fn query(&self, question: &str) -> Option<String> {
        let terms: Vec<String> = self
            .words(question)
            .iter()
            .map(|word| format!("\"{}\"*", word.replace('"', "")))
            .collect();
        (!terms.is_empty()).then(|| terms.join(" OR "))
    }
}

/// `word` (lower case) without its final vowel when it has 4 characters or more, then cut
/// to at most `cut` characters (never fewer than 3).
fn word_stem(word: &str, cut: usize) -> String {
    let mut chars: Vec<char> = word.chars().collect();
    if chars.len() >= 4
        && chars
            .last()
            .is_some_and(|c| matches!(fold(*c), 'a' | 'e' | 'i' | 'o' | 'u'))
    {
        chars.pop();
    }
    chars.truncate(cut.max(3));
    chars.into_iter().collect()
}

impl Library {
    /// Searches the current version of every source not in the trash. Case and accents
    /// are ignored. Results are ordered by relevance.
    pub fn search(&self, input: &str, limit: u32) -> Result<Vec<SearchHit>> {
        match fts_query(input) {
            Some(query) => self.hits(&query, limit),
            None => Ok(Vec::new()),
        }
    }

    /// The hits of an FTS5 query over transcripts, notes and recording notes, best first.
    fn hits(&self, query: &str, limit: u32) -> Result<Vec<SearchHit>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT source_id, kind, ref, version_id, excerpt, rank, at_ms FROM (
                 SELECT v.source_id AS source_id, 'segment' AS kind, CAST(seg.id AS TEXT) AS ref,
                        seg.version_id AS version_id,
                        snippet(segment_search, 0, char(2), char(3), '…', {EXCERPT_TOKENS}) AS excerpt,
                        bm25(segment_search) AS rank, seg.start_ms AS at_ms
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
                            THEN (SELECT at_ms FROM recording_note WHERE id = text_search.ref) END
                 FROM text_search
                 JOIN source s ON s.id = text_search.source_id
                 WHERE text_search MATCH ?1
                   AND s.deleted_at IS NULL
                   AND (text_search.kind = 'recording_note'
                        OR text_search.ref = (SELECT id FROM source_version
                                              WHERE source_id = text_search.source_id
                                              ORDER BY number DESC LIMIT 1))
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
            ))
        })?;
        let mut hits = Vec::new();
        for row in rows {
            let (source_id, kind, reference, version_id, excerpt, rank, at_ms) = row?;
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
                _ => {
                    return Err(StorageError::Corrupt(format!(
                        "invalid search entry {kind:?}"
                    )));
                }
            };
            hits.push(SearchHit {
                source_id: parse_id(&source_id)?,
                target,
                excerpt,
                at_ms,
                rank,
            });
        }
        Ok(hits)
    }

    /// Sources whose title, text, transcript or recording notes contain every word typed,
    /// best first, at most `limit`, optionally of one `kind`. A source whose title matches
    /// comes before the others; each keeps its [`HITS_PER_SOURCE`] best hits, plus a
    /// [`HitTarget::Title`] hit when the title matches.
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
        let mut order: Vec<Id> = Vec::new();
        let mut hits: HashMap<Id, Vec<SearchHit>> = HashMap::new();

        // Push the title match down to the database: only the sources whose title could
        // match are read, instead of loading and examining every title on each search.
        // The FTS5 table indexes transcript and note text, not titles, so title matching
        // stays a `LIKE` over the folded terms, loose enough for case and accents
        // (`title_pattern`); `title_excerpt` still runs on the few remaining candidates
        // to keep the exact word-prefix match and the excerpt.
        let folded_words: Vec<Vec<char>> = terms
            .iter()
            .map(|term| {
                term.chars()
                    .map(fold)
                    .take_while(|c| c.is_alphanumeric())
                    .collect()
            })
            .collect();
        let filter: String = (0..folded_words.len())
            .map(|i| format!(" AND title LIKE ?{}", 2 + i))
            .collect();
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
        let titles = stmt.query_map(rusqlite::params_from_iter(args), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in titles {
            let (id, title) = row?;
            if let Some(excerpt) = title_excerpt(&title, &terms) {
                let id = parse_id(&id)?;
                order.push(id);
                hits.entry(id).or_default().push(SearchHit {
                    source_id: id,
                    target: HitTarget::Title,
                    excerpt,
                    at_ms: None,
                    rank: f64::NEG_INFINITY,
                });
            }
        }

        let text_hits = self.search(input, GROUPED_HITS)?;
        self.group_sources(order, hits, text_hits, kind, limit)
    }

    /// Sources that contain any word of `question` (see [`AnyWord`]) in their text,
    /// transcript or recording notes, best first by relevance (FTS5 `bm25`: the rarer
    /// words a hit has, the better), at most `limit`, optionally of one `kind`. Each keeps
    /// its [`HITS_PER_SOURCE`] best hits; with [`AnyWord::titles_first`], a source whose
    /// title has words of the question also has a [`HitTarget::Title`] hit and comes
    /// first. Meant for a question in plain words; the search box keeps
    /// [`search_sources`](Self::search_sources).
    pub fn search_sources_any(
        &self,
        question: &str,
        options: AnyWord,
        kind: Option<SourceKind>,
        limit: u32,
    ) -> Result<Vec<SourceResult>> {
        let Some(query) = options.query(question) else {
            return Ok(Vec::new());
        };
        let mut order: Vec<Id> = Vec::new();
        let mut hits: HashMap<Id, Vec<SearchHit>> = HashMap::new();
        if options.titles_first {
            let words = options.words(question);
            let folded_words: Vec<Vec<char>> = words
                .iter()
                .map(|word| word.chars().map(fold).collect())
                .collect();
            let filter: String = (0..folded_words.len())
                .map(|i| format!("title LIKE ?{}", 2 + i))
                .collect::<Vec<_>>()
                .join(" OR ");
            let sql = format!(
                "SELECT id, title FROM source
                 WHERE deleted_at IS NULL AND title != '' AND (?1 IS NULL OR kind = ?1)
                   AND ({filter})
                 ORDER BY occurred_at DESC, id DESC"
            );
            let mut args: Vec<rusqlite::types::Value> = vec![match kind.map(SourceKind::as_str) {
                Some(s) => rusqlite::types::Value::Text(s.into()),
                None => rusqlite::types::Value::Null,
            }];
            args.extend(
                folded_words
                    .iter()
                    .map(|word| rusqlite::types::Value::Text(title_pattern(word))),
            );
            let mut stmt = self.conn.prepare_cached(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(args), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut titled: Vec<(usize, Id, String)> = Vec::new();
            for row in rows {
                let (id, title) = row?;
                let matched: Vec<String> = words
                    .iter()
                    .filter(|word| title_excerpt(&title, std::slice::from_ref(word)).is_some())
                    .cloned()
                    .collect();
                if let Some(excerpt) = title_excerpt(&title, &matched) {
                    titled.push((matched.len(), parse_id(&id)?, excerpt));
                }
            }
            // More words first; the most recent first among the same number (stable sort).
            titled.sort_by_key(|(matched, _, _)| std::cmp::Reverse(*matched));
            for (_, id, excerpt) in titled {
                order.push(id);
                hits.entry(id).or_default().push(SearchHit {
                    source_id: id,
                    target: HitTarget::Title,
                    excerpt,
                    at_ms: None,
                    rank: f64::NEG_INFINITY,
                });
            }
        }
        let text_hits = self.hits(&query, GROUPED_HITS)?;
        self.group_sources(order, hits, text_hits, kind, limit)
    }

    /// The sources of `order` (those whose title matched, with their title hit in `hits`)
    /// then those of `text_hits` in their order, each with its [`HITS_PER_SOURCE`] best
    /// text hits, at most `limit`, optionally of one `kind`.
    fn group_sources(
        &self,
        mut order: Vec<Id>,
        mut hits: HashMap<Id, Vec<SearchHit>>,
        text_hits: Vec<SearchHit>,
        kind: Option<SourceKind>,
        limit: u32,
    ) -> Result<Vec<SourceResult>> {
        for hit in text_hits {
            let kept = hits.entry(hit.source_id).or_default();
            if kept.is_empty() {
                order.push(hit.source_id);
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
                let hits = hits.remove(&item.source.id).unwrap_or_default();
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
        self.knowledge(&query, |name| title_excerpt(name, &typed), limit)
    }

    /// Projects, people and items whose name, other name or text contains any word of
    /// `question` (see [`AnyWord`]), best first by relevance (FTS5 `bm25`: the rarer words
    /// a record has, the better), at most `limit` of each kind, read as
    /// [`search_knowledge`](Self::search_knowledge) reads them. Meant for a question in
    /// plain words; the search box keeps [`search_knowledge`](Self::search_knowledge).
    pub fn search_knowledge_any(
        &self,
        question: &str,
        options: AnyWord,
        limit: u32,
    ) -> Result<KnowledgeResults> {
        let Some(query) = options.query(question) else {
            return Ok(KnowledgeResults::default());
        };
        let words = options.words(question);
        let mark = |name: &str| {
            let matched: Vec<String> = words
                .iter()
                .filter(|word| title_excerpt(name, std::slice::from_ref(word)).is_some())
                .cloned()
                .collect();
            title_excerpt(name, &matched)
        };
        self.knowledge(&query, mark, limit)
    }

    /// The records of the knowledge an FTS5 query finds, best first, at most `limit` of
    /// each kind. `mark` marks the words that matched in a name, or gives `None` to keep
    /// the marks of the index.
    fn knowledge(
        &self,
        query: &str,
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
        let mut entries = Vec::new();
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
            entries.push(KnowledgeEntry {
                kind,
                reference,
                field,
                excerpt,
            });
        }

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
    use super::{AnyWord, fold, fts_query, title_excerpt, title_pattern, word_stem};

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

    const ALL: AnyWord = AnyWord {
        skip_stop_words: false,
        word_forms: None,
        titles_first: false,
    };

    #[test]
    fn any_word_queries_join_the_words_with_or() {
        assert_eq!(
            ALL.query("Dopo quante ore?").as_deref(),
            Some("\"dopo\"* OR \"quante\"* OR \"ore\"*")
        );
        // Split as the index splits text: at an apostrophe too; each word once.
        assert_eq!(ALL.words("L'app, l'APP e l'app"), ["l", "app", "e"]);
        assert_eq!(ALL.query("  ?! "), None);
    }

    /// Nothing typed reaches FTS5 as syntax: operators, quotes, parentheses, `*`, `^`, `:`
    /// and `-` are either split away or end up inside a quoted string.
    #[test]
    fn any_word_queries_neutralize_fts_syntax() {
        assert_eq!(
            ALL.query("a\" OR b NEAR(c, 2) AND -d NOT e* ^f col:g \"h i\"")
                .as_deref(),
            Some(
                "\"a\"* OR \"or\"* OR \"b\"* OR \"near\"* OR \"c\"* OR \"2\"* OR \"and\"* \
                 OR \"d\"* OR \"not\"* OR \"e\"* OR \"f\"* OR \"col\"* OR \"g\"* OR \"h\"* \
                 OR \"i\"*"
            )
        );
        assert_eq!(ALL.query("\" - * ( ) : ^"), None);
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE VIRTUAL TABLE t USING fts5 (text); INSERT INTO t VALUES ('or near');",
        )
        .unwrap();
        for (input, rows) in [
            ("OR", 1),
            ("a OR", 1),
            ("NEAR(", 1),
            ("\"near", 1),
            ("x AND", 0),
            ("NOT y", 0),
            ("col:z", 0),
            ("-w", 0),
            ("^v", 0),
        ] {
            let query = ALL.query(input).unwrap();
            let found: std::result::Result<i64, _> =
                conn.query_row("SELECT count(*) FROM t WHERE t MATCH ?1", [&query], |row| {
                    row.get(0)
                });
            assert_eq!(found.ok(), Some(rows), "{input:?} gave {query:?}");
        }
    }

    #[test]
    fn any_word_leaves_out_stop_words_and_single_characters() {
        let skip = AnyWord {
            skip_stop_words: true,
            ..ALL
        };
        assert_eq!(
            skip.words("Perché l'app è ferma? Why is the app down?"),
            ["app", "ferma", "down"]
        );
        assert_eq!(skip.query("Chi è il?"), None);
        // The default leaves them out.
        assert_eq!(
            AnyWord::default().words("Chi manda l'invito?"),
            ["manda", "invito"]
        );
    }

    #[test]
    fn word_forms_drop_a_final_vowel_and_cut_the_word() {
        let forms = |cut| AnyWord {
            word_forms: Some(cut),
            ..ALL
        };
        assert_eq!(
            forms(usize::MAX).words("punti stimava città link ore"),
            ["punt", "stimav", "citt", "link", "ore"]
        );
        assert_eq!(
            forms(5).words("punti stimava notifiche portale"),
            ["punt", "stima", "notif", "porta"]
        );
        // Never shorter than 3 characters.
        assert_eq!(forms(1).words("budget"), ["bud"]);
        assert_eq!(word_stem("Città", usize::MAX), "Citt");
    }
}
