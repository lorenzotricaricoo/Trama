//! Localization of user-facing strings.
//!
//! Messages are written in [Fluent](https://projectfluent.org/) and live in
//! `locales/<locale>/<catalog>.ftl` at the repository root, shared by the core, the
//! desktop shell and the frontend. Code never hard-codes user-facing text (principle A5):
//! it asks a [`Localizer`] for a message by id.

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource};
use fluent_langneg::{NegotiationStrategy, negotiate_languages};
use unic_langid::{LanguageIdentifier, langid};

/// Locales with a complete set of catalogs, in order of preference for fallback.
pub const SUPPORTED_LOCALES: &[LanguageIdentifier] = &[langid!("en"), langid!("it")];

/// Locale used when none of the requested locales is supported.
pub const DEFAULT_LOCALE: LanguageIdentifier = langid!("en");

/// One Fluent catalog, embedded at build time.
#[derive(Debug, Clone, Copy)]
pub struct Catalog {
    /// Locale the catalog is written in, for example `"it"`.
    pub locale: &'static str,
    /// Catalog name, for example `"menu"` for `locales/it/menu.ftl`.
    pub name: &'static str,
    /// Fluent source.
    pub source: &'static str,
}

/// Errors raised while building a [`Localizer`].
#[derive(Debug, PartialEq, Eq)]
pub enum I18nError {
    /// A catalog has Fluent syntax errors.
    Syntax { locale: String, name: String },
    /// Two catalogs of the same locale define the same message id.
    Duplicate { locale: String, name: String },
}

impl std::fmt::Display for I18nError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Syntax { locale, name } => {
                write!(f, "syntax error in catalog {locale}/{name}.ftl")
            }
            Self::Duplicate { locale, name } => {
                write!(f, "duplicate message id in catalog {locale}/{name}.ftl")
            }
        }
    }
}

impl std::error::Error for I18nError {}

/// Locales preferred by the operating system, most preferred first.
pub fn system_locales() -> Vec<String> {
    sys_locale::get_locales().collect()
}

/// Picks the supported locale that best matches the requested ones (BCP 47 tags,
/// most preferred first). Unknown or malformed tags are ignored.
pub fn negotiate<S: AsRef<str>>(requested: &[S]) -> LanguageIdentifier {
    let requested: Vec<LanguageIdentifier> = requested
        .iter()
        .filter_map(|tag| tag.as_ref().parse().ok())
        .collect();
    negotiate_languages(
        &requested,
        SUPPORTED_LOCALES,
        Some(&DEFAULT_LOCALE),
        NegotiationStrategy::Lookup,
    )
    .first()
    .map(|locale| (*locale).clone())
    .unwrap_or(DEFAULT_LOCALE)
}

/// The system this build runs on, as the catalogs name it in `$platform`: `macos`,
/// `windows` or `linux`. The frontend names the same three (`src/platform.ts`).
pub fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    }
}

/// Formats messages for one locale. Every message may select on `$platform` (see
/// [`current_platform`]) to say what is right on this system: the Mac's text is the default
/// branch of such a selector.
pub struct Localizer {
    locale: LanguageIdentifier,
    bundle: FluentBundle<FluentResource>,
    platform: &'static str,
}

impl std::fmt::Debug for Localizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Localizer")
            .field("locale", &self.locale)
            .field("platform", &self.platform)
            .finish_non_exhaustive()
    }
}

impl Localizer {
    /// Builds a localizer for the best match among `requested`, using the catalogs of
    /// that locale.
    pub fn new<S: AsRef<str>>(requested: &[S], catalogs: &[Catalog]) -> Result<Self, I18nError> {
        let locale = negotiate(requested);
        let mut bundle = FluentBundle::new_concurrent(vec![locale.clone()]);
        // Supported locales are all left-to-right; Unicode isolation marks around
        // placeables would only end up in native menus and notifications.
        bundle.set_use_isolating(false);

        let tag = locale.to_string();
        for catalog in catalogs.iter().filter(|c| c.locale == tag) {
            let resource = FluentResource::try_new(catalog.source.to_owned()).map_err(|_| {
                I18nError::Syntax {
                    locale: catalog.locale.to_owned(),
                    name: catalog.name.to_owned(),
                }
            })?;
            bundle
                .add_resource(resource)
                .map_err(|_| I18nError::Duplicate {
                    locale: catalog.locale.to_owned(),
                    name: catalog.name.to_owned(),
                })?;
        }
        Ok(Self {
            locale,
            bundle,
            platform: current_platform(),
        })
    }

    /// The same localizer, formatting for another system: how the catalogs read there. Tests
    /// use it to check the wording of every system on any machine.
    #[must_use]
    pub fn for_platform(mut self, platform: &'static str) -> Self {
        self.platform = platform;
        self
    }

    /// The negotiated locale.
    pub fn locale(&self) -> &LanguageIdentifier {
        &self.locale
    }

    /// Formats the message `id`, with `$platform` set. A missing message returns the id
    /// itself, so a gap in a catalog is visible instead of silently empty; the catalog tests
    /// catch it first.
    pub fn message(&self, id: &str, args: Option<&FluentArgs>) -> String {
        let Some(pattern) = self.bundle.get_message(id).and_then(|m| m.value()) else {
            return id.to_owned();
        };
        let mut all = FluentArgs::new();
        if let Some(args) = args {
            for (name, value) in args.iter() {
                all.set(name.to_owned(), value.clone());
            }
        }
        all.set("platform", self.platform);
        let mut errors = Vec::new();
        let text = self.bundle.format_pattern(pattern, Some(&all), &mut errors);
        if errors.is_empty() {
            text.into_owned()
        } else {
            id.to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    const EN: Catalog = Catalog {
        locale: "en",
        name: "test",
        source: "hello = Hello, { $name }!\nplain = Plain",
    };
    const IT: Catalog = Catalog {
        locale: "it",
        name: "test",
        source: "hello = Ciao, { $name }!\nplain = Semplice",
    };

    #[test]
    fn negotiates_supported_locales() {
        assert_eq!(negotiate(&["it-IT"]), langid!("it"));
        assert_eq!(negotiate(&["en-GB", "it"]), langid!("en"));
        assert_eq!(negotiate(&["de-DE", "it-CH"]), langid!("it"));
    }

    #[test]
    fn falls_back_to_default_locale() {
        assert_eq!(negotiate(&["de-DE"]), DEFAULT_LOCALE);
        assert_eq!(negotiate::<&str>(&[]), DEFAULT_LOCALE);
        assert_eq!(negotiate(&["not a tag"]), DEFAULT_LOCALE);
    }

    #[test]
    fn formats_messages_with_arguments() {
        let localizer = Localizer::new(&["it"], &[EN, IT]).unwrap();
        let mut args = FluentArgs::new();
        args.set("name", "Ada");
        assert_eq!(localizer.message("hello", Some(&args)), "Ciao, Ada!");
        assert_eq!(localizer.message("plain", None), "Semplice");
    }

    #[test]
    fn missing_message_returns_its_id() {
        let localizer = Localizer::new(&["en"], &[EN]).unwrap();
        assert_eq!(localizer.message("nope", None), "nope");
    }

    #[test]
    fn rejects_broken_catalogs() {
        let broken = Catalog {
            locale: "en",
            name: "broken",
            source: "= no id",
        };
        assert_eq!(
            Localizer::new(&["en"], &[broken]).unwrap_err(),
            I18nError::Syntax {
                locale: "en".into(),
                name: "broken".into()
            }
        );
    }

    fn locales_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales")
    }

    /// Message ids per catalog name, for one locale directory.
    fn message_ids(dir: &Path) -> BTreeMap<String, BTreeSet<String>> {
        let mut catalogs = BTreeMap::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|ext| ext != "ftl") {
                continue;
            }
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let source = std::fs::read_to_string(&path).unwrap();
            let resource = FluentResource::try_new(source)
                .unwrap_or_else(|_| panic!("syntax error in {}", path.display()));
            let ids = resource
                .entries()
                .filter_map(|entry| match entry {
                    fluent_syntax::ast::Entry::Message(m) => Some(m.id.name.to_owned()),
                    fluent_syntax::ast::Entry::Term(t) => Some(format!("-{}", t.id.name)),
                    _ => None,
                })
                .collect();
            catalogs.insert(name, ids);
        }
        catalogs
    }

    #[test]
    fn every_locale_has_the_same_catalogs_and_messages() {
        let reference = message_ids(&locales_dir().join(DEFAULT_LOCALE.to_string()));
        assert!(!reference.is_empty(), "no catalogs found");
        for locale in SUPPORTED_LOCALES {
            let ids = message_ids(&locales_dir().join(locale.to_string()));
            assert_eq!(
                ids, reference,
                "catalogs of {locale} differ from {DEFAULT_LOCALE}"
            );
        }
    }
}

/// The wording of each system: `$platform` selects what a message says (see the i18n notes
/// in `docs/development`). These tests read the real catalogs.
#[cfg(test)]
mod platform_wording {
    use super::*;
    use fluent_syntax::ast::{
        CallArguments, Entry, Expression, InlineExpression, Pattern, PatternElement, VariantKey,
    };
    use serde_json::{Map, Value, json};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    /// The catalogs each formatter loads together, so a message finds the terms it uses: the
    /// frontend's, the desktop shell's and the summary's (`providers` is in both the
    /// frontend's and the core's own).
    const BUNDLES: &[&[&str]] = &[
        &[
            "app",
            "settings",
            "providers",
            "onboarding",
            "knowledge",
            "trash",
        ],
        &["menu", "shell"],
        &["summary"],
    ];

    /// What a message says, with the values its variables had.
    type Case = (BTreeMap<String, Value>, String);
    /// Per variable, the values worth trying: the keys of the selectors that read it.
    type Variables = BTreeMap<String, Vec<Value>>;

    /// The messages that name the Mac or the Trash, as they read on the Mac before the other
    /// systems (see `locales/macos-baseline.json`).
    const MACOS_BASELINE: &str = include_str!("../../../locales/macos-baseline.json");

    fn locales_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locales")
    }

    fn leak(text: String) -> &'static str {
        Box::leak(text.into_boxed_str())
    }

    fn read_catalogs(root: &Path, locale: &'static str, names: &[&str]) -> Vec<Catalog> {
        names
            .iter()
            .map(|name| Catalog {
                locale,
                name: leak((*name).to_owned()),
                source: leak(
                    std::fs::read_to_string(root.join(locale).join(format!("{name}.ftl"))).unwrap(),
                ),
            })
            .collect()
    }

    fn pattern_variables(pattern: &Pattern<&str>, found: &mut Variables) {
        for element in &pattern.elements {
            if let PatternElement::Placeable { expression } = element {
                expression_variables(expression, found);
            }
        }
    }

    fn expression_variables(expression: &Expression<&str>, found: &mut Variables) {
        match expression {
            Expression::Inline(inline) => inline_variables(inline, found),
            Expression::Select { selector, variants } => {
                inline_variables(selector, found);
                for variant in variants {
                    if let InlineExpression::VariableReference { id } = selector {
                        let key = match &variant.key {
                            VariantKey::Identifier { name } => json!(name),
                            VariantKey::NumberLiteral { value } => value
                                .parse::<i64>()
                                .map_or_else(|_| json!(value), |number| json!(number)),
                        };
                        found.entry(id.name.to_owned()).or_default().push(key);
                    }
                    pattern_variables(&variant.value, found);
                }
            }
        }
    }

    fn call_variables(arguments: &CallArguments<&str>, found: &mut Variables) {
        for argument in &arguments.positional {
            inline_variables(argument, found);
        }
        for argument in &arguments.named {
            inline_variables(&argument.value, found);
        }
    }

    fn inline_variables(inline: &InlineExpression<&str>, found: &mut Variables) {
        match inline {
            InlineExpression::VariableReference { id } => {
                found.entry(id.name.to_owned()).or_default();
            }
            InlineExpression::FunctionReference { arguments, .. } => {
                call_variables(arguments, found);
            }
            InlineExpression::TermReference { arguments, .. } => {
                if let Some(arguments) = arguments {
                    call_variables(arguments, found);
                }
            }
            InlineExpression::Placeable { expression } => expression_variables(expression, found),
            InlineExpression::MessageReference { .. }
            | InlineExpression::StringLiteral { .. }
            | InlineExpression::NumberLiteral { .. } => {}
        }
    }

    /// The messages of a catalog source and the variables each reads.
    fn messages(source: &str) -> Vec<(String, Variables)> {
        let resource = FluentResource::try_new(source.to_owned()).unwrap();
        resource
            .entries()
            .filter_map(|entry| match entry {
                Entry::Message(message) => {
                    let mut found = Variables::new();
                    if let Some(pattern) = &message.value {
                        pattern_variables(pattern, &mut found);
                    }
                    Some((message.id.name.to_owned(), found))
                }
                _ => None,
            })
            .collect()
    }

    /// The values to format a message with: every combination of what its variables may be
    /// (a text, a count, the key of a selector), or each variable alone when that is too many.
    /// `platform` is the localizer's, not a value to try.
    fn argument_sets(variables: &Variables) -> Vec<BTreeMap<String, Value>> {
        let candidates: Vec<(&String, Vec<Value>)> = variables
            .iter()
            .filter(|(name, _)| *name != "platform")
            .map(|(name, keys)| {
                let mut values = vec![json!(format!("⟦{name}⟧")), json!(0), json!(1), json!(2)];
                for key in keys {
                    if !values.contains(key) {
                        values.push(key.clone());
                    }
                }
                (name, values)
            })
            .collect();
        let total: usize = candidates.iter().map(|(_, values)| values.len()).product();
        let mut sets = vec![BTreeMap::new()];
        if total <= 300 {
            for (name, values) in &candidates {
                sets = sets
                    .into_iter()
                    .flat_map(|set| {
                        values.iter().map(move |value| {
                            let mut next = set.clone();
                            next.insert((*name).clone(), value.clone());
                            next
                        })
                    })
                    .collect();
            }
        } else {
            let base: BTreeMap<String, Value> = candidates
                .iter()
                .map(|(name, values)| ((*name).clone(), values[0].clone()))
                .collect();
            sets = vec![base.clone()];
            for (name, values) in &candidates {
                for value in values {
                    let mut set = base.clone();
                    set.insert((*name).clone(), value.clone());
                    sets.push(set);
                }
            }
            sets.dedup();
        }
        sets
    }

    fn render(localizer: &Localizer, id: &str, args: &BTreeMap<String, Value>) -> String {
        let mut fluent = FluentArgs::new();
        for (name, value) in args {
            match value {
                Value::String(text) => fluent.set(name.clone(), text.clone()),
                Value::Number(number) => fluent.set(name.clone(), number.as_i64().unwrap()),
                other => panic!("no such value {other}"),
            }
        }
        localizer.message(id, Some(&fluent))
    }

    /// The formatters of the catalogs in a folder, each with the messages it knows and the
    /// variables they read.
    struct Formatters(Vec<(Localizer, Vec<(String, Variables)>)>);

    impl Formatters {
        fn new(root: &Path, locale: &'static str, platform: &'static str) -> Self {
            Self(
                BUNDLES
                    .iter()
                    .map(|names| {
                        let catalogs = read_catalogs(root, locale, names);
                        let ids = catalogs
                            .iter()
                            .flat_map(|catalog| messages(catalog.source))
                            .collect();
                        let localizer = Localizer::new(&[locale], &catalogs)
                            .unwrap()
                            .for_platform(platform);
                        (localizer, ids)
                    })
                    .collect(),
            )
        }

        /// Every message `keep` chooses, with what it says for each set of values.
        fn record(&self, keep: impl Fn(&str, &Variables) -> bool) -> BTreeMap<String, Vec<Case>> {
            let mut recorded = BTreeMap::new();
            for (localizer, ids) in &self.0 {
                for (id, variables) in ids {
                    if recorded.contains_key(id) || !keep(id, variables) {
                        continue;
                    }
                    let cases = argument_sets(variables)
                        .into_iter()
                        .map(|args| {
                            let text = render(localizer, id, &args);
                            (args, text)
                        })
                        .collect();
                    recorded.insert(id.clone(), cases);
                }
            }
            recorded
        }

        /// What `recorded` no longer says: the messages whose text differs, with both.
        fn differences(&self, recorded: &BTreeMap<String, Vec<Case>>) -> Vec<String> {
            let mut differences = Vec::new();
            for (id, cases) in recorded {
                let Some((localizer, _)) = self
                    .0
                    .iter()
                    .find(|(_, ids)| ids.iter().any(|(known, _)| known == id))
                else {
                    differences.push(format!("{id}: the message is gone"));
                    continue;
                };
                for (args, before) in cases {
                    let now = render(localizer, id, args);
                    if &now != before {
                        differences.push(format!("{id} {args:?}:\n  was {before}\n  now {now}"));
                    }
                }
            }
            differences
        }
    }

    fn to_json(recorded: &BTreeMap<String, BTreeMap<String, Vec<Case>>>) -> Value {
        let mut locales = Map::new();
        for (locale, messages) in recorded {
            let mut ids = Map::new();
            for (id, cases) in messages {
                let list = cases
                    .iter()
                    .map(|(args, text)| json!({ "args": args, "text": text }))
                    .collect::<Vec<_>>();
                ids.insert(id.clone(), Value::Array(list));
            }
            locales.insert(locale.clone(), Value::Object(ids));
        }
        Value::Object(locales)
    }

    fn from_json(locale: &str) -> BTreeMap<String, Vec<Case>> {
        let all: Value = serde_json::from_str(MACOS_BASELINE).unwrap();
        all[locale]
            .as_object()
            .unwrap()
            .iter()
            .map(|(id, cases)| {
                let cases = cases
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|case| {
                        let args = case["args"]
                            .as_object()
                            .unwrap()
                            .iter()
                            .map(|(name, value)| (name.clone(), value.clone()))
                            .collect();
                        (args, case["text"].as_str().unwrap().to_owned())
                    })
                    .collect();
                (id.clone(), cases)
            })
            .collect()
    }

    fn baseline_root() -> PathBuf {
        PathBuf::from(
            std::env::var("TRAMA_BASELINE_DIR")
                .expect("TRAMA_BASELINE_DIR is the folder with the locales from before"),
        )
    }

    #[test]
    fn the_platform_is_one_of_the_three_the_catalogs_know() {
        assert!(["macos", "windows", "linux"].contains(&current_platform()));
    }

    #[test]
    fn a_message_reads_the_platform_of_its_localizer() {
        let catalog = Catalog {
            locale: "en",
            name: "platform",
            source: "where = { $platform ->\n    [windows] here\n   *[other] there\n}\nwith = { $name } is on { $platform }",
        };
        let mut args = FluentArgs::new();
        args.set("name", "Ada");
        for (platform, text) in [("windows", "here"), ("macos", "there"), ("linux", "there")] {
            let l10n = Localizer::new(&["en"], &[catalog])
                .unwrap()
                .for_platform(platform);
            assert_eq!(l10n.message("where", None), text);
            assert_eq!(
                l10n.message("with", Some(&args)),
                format!("Ada is on {platform}")
            );
        }
        // Without saying, it is the system the build runs on.
        let l10n = Localizer::new(&["en"], &[catalog]).unwrap();
        let expected = if current_platform() == "windows" {
            "here"
        } else {
            "there"
        };
        assert_eq!(l10n.message("where", None), expected);
    }

    #[test]
    fn macos_says_what_it_said_before_the_other_systems() {
        for locale in ["en", "it"] {
            let pinned = from_json(locale);
            assert!(
                pinned.len() > 40,
                "{locale}: the baseline lost its messages"
            );
            let formatters = Formatters::new(&locales_root(), locale, "macos");
            let differences = formatters.differences(&pinned);
            assert!(
                differences.is_empty(),
                "{locale}: the Mac's wording changed:\n{}",
                differences.join("\n")
            );
        }
    }

    /// The whole check, for every message of both languages (about 2,400): needs the locales
    /// from before the change in `TRAMA_BASELINE_DIR`; with none, there is nothing to compare.
    #[test]
    fn every_message_of_the_mac_is_unchanged_since_the_baseline() {
        let Ok(root) = std::env::var("TRAMA_BASELINE_DIR") else {
            return;
        };
        for locale in ["en", "it"] {
            let before = Formatters::new(Path::new(&root), locale, "macos").record(|_, _| true);
            assert!(before.len() > 500, "{locale}: no catalogs in {root}");
            for platform in ["macos", "linux"] {
                let now = Formatters::new(&locales_root(), locale, platform);
                let differences = now.differences(&before);
                assert!(
                    differences.is_empty(),
                    "{locale} on {platform}:\n{}",
                    differences.join("\n")
                );
            }
        }
    }

    #[test]
    #[ignore = "writes locales/macos-baseline.json from TRAMA_BASELINE_DIR, the locales before"]
    fn write_the_macos_baseline() {
        let mut recorded = BTreeMap::new();
        for locale in ["en", "it"] {
            let aware: BTreeSet<String> = Formatters::new(&locales_root(), locale, "macos")
                .0
                .iter()
                .flat_map(|(_, ids)| ids.iter())
                .filter(|(_, variables)| variables.contains_key("platform"))
                .map(|(id, _)| id.clone())
                .collect();
            let before = Formatters::new(&baseline_root(), locale, "macos")
                .record(|id, _| aware.contains(id));
            assert_eq!(before.len(), aware.len(), "{locale}: a message is new");
            recorded.insert(locale.to_owned(), before);
        }
        let text = serde_json::to_string_pretty(&to_json(&recorded)).unwrap();
        std::fs::write(locales_root().join("macos-baseline.json"), text + "\n").unwrap();
    }

    /// Words of the Mac that no message may use on Windows. "Trash" is not one: it is also
    /// the name of Trama's own trash.
    const MAC_WORDS: &[&str] = &[
        "Mac",
        "macOS",
        "Finder",
        "Keychain",
        "Portachiavi",
        "System Settings",
        "Impostazioni di Sistema",
        "Impostazioni di sistema",
        "menu bar",
        "barra dei menu",
        "⌘",
        "⌥",
    ];

    #[test]
    fn windows_names_nothing_of_the_mac() {
        for locale in ["en", "it"] {
            let formatters = Formatters::new(&locales_root(), locale, "windows");
            for (id, cases) in formatters.record(|_, _| true) {
                for (_, text) in cases {
                    for word in MAC_WORDS {
                        assert!(
                            !text.contains(word),
                            "{locale}/{id} names “{word}” on Windows: {text}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn windows_says_what_windows_has() {
        let said = |locale: &'static str, id: &str| {
            let formatters = Formatters::new(&locales_root(), locale, "windows");
            let recorded = formatters.record(|known, _| known == id);
            recorded[id][0].1.clone()
        };
        assert_eq!(
            said("en", "provider-error-keychain"),
            "Trama couldn't access the API key in the Windows Credential Manager."
        );
        assert!(said("it", "provider-error-keychain").contains("Gestione credenziali"));
        assert_eq!(
            said("en", "settings-library-reveal"),
            "Show in File Explorer"
        );
        assert_eq!(
            said("it", "settings-library-reveal"),
            "Mostra in Esplora file"
        );
        assert_eq!(said("en", "settings-delete-confirm"), "Move to Recycle Bin");
        assert_eq!(said("it", "settings-delete-confirm"), "Sposta nel Cestino");
        assert_eq!(
            said("en", "record-notice-frames-dropped"),
            "The computer is under load: a few moments of audio may be missing."
        );
        assert!(
            said("en", "record-error-microphone-denied")
                .contains("Settings › Privacy & security › Microphone")
        );
        assert!(said("it", "onboarding-everyday-title").contains("area di notifica"));
        assert!(!said("en", "onboarding-permissions-desc").contains("asks once"));
    }
}
