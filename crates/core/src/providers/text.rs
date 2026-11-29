//! Helpers for the text sent to models, shared by the summary, the curator and the pages:
//! how many tokens it takes, the name of its language, and whether the provider found a
//! request too long.

use crate::jobs::JobError;

/// Characters per token of the dense text around the words: times, speakers, headers.
pub(crate) const MARKUP_CHARS_PER_TOKEN: usize = 2;

/// How text is counted against a token budget: more pessimistic than the provider
/// client's estimate (three characters per token). Prose of languages written with
/// ideographs or syllabaries counts one character per token, and the dense parts of each
/// line (a `[HH:MM:SS] Speaker: ` prefix, the headers of notes) two.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sizer {
    /// Characters per token of the words, never more than the client's three.
    pub chars_per_token: usize,
}

impl Sizer {
    /// The sizer for prose in `language` (BCP 47): one character per token for Chinese,
    /// Japanese and Korean, where tokenizers often spend a token or more per character;
    /// three otherwise.
    pub fn for_language(language: &str) -> Self {
        let primary = language
            .split(['-', '_'])
            .next()
            .unwrap_or(language)
            .to_lowercase();
        let chars_per_token = match primary.as_str() {
            "ja" | "zh" | "ko" | "yue" => 1,
            _ => 3,
        };
        Self { chars_per_token }
    }

    /// Tokens of words.
    pub fn words(self, text: &str) -> usize {
        text.chars()
            .count()
            .div_ceil(self.chars_per_token.clamp(1, 3))
    }

    /// Tokens of markup (times, speakers, headers).
    pub fn markup(self, text: &str) -> usize {
        text.chars().count().div_ceil(MARKUP_CHARS_PER_TOKEN)
    }
}

/// English name of a language, for the prompts; the tag itself when unknown.
pub fn language_name(tag: &str) -> String {
    let primary = tag.split(['-', '_']).next().unwrap_or(tag).to_lowercase();
    let name = match primary.as_str() {
        "en" => "English",
        "it" => "Italian",
        "fr" => "French",
        "de" => "German",
        "es" => "Spanish",
        "pt" => "Portuguese",
        "nl" => "Dutch",
        "ca" => "Catalan",
        "pl" => "Polish",
        "sv" => "Swedish",
        "da" => "Danish",
        "nb" | "no" => "Norwegian",
        "fi" => "Finnish",
        "ro" => "Romanian",
        "cs" => "Czech",
        "el" => "Greek",
        "ja" => "Japanese",
        "zh" => "Chinese",
        _ => return tag.to_owned(),
    };
    name.to_owned()
}

/// Whether the provider refused a request because it was too long for the model (HTTP
/// 413, or a 400 or 422 that says so): worth one more try with smaller parts.
pub fn is_too_long(err: &JobError) -> bool {
    if err.code != super::error_code::BAD_REQUEST {
        return false;
    }
    let detail = err.detail.to_lowercase();
    detail.starts_with("http 413")
        || [
            "context",
            "too long",
            "too large",
            "too many tokens",
            "token limit",
            "maximum",
        ]
        .iter()
        .any(|hint| detail.contains(hint))
}
