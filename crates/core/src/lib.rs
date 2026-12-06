//! Trama core library.
//!
//! Capture, transcription, the curator, the index and storage live here, with no
//! dependency on the user interface (principle A1). The desktop app, and later the CLI
//! and the MCP server, are clients of this library.

/// The values a text field takes, as a union for the TypeScript bindings of the desktop
/// app (#247, `docs/development/bindings.md`): a type that only exists for them, named on
/// the field with `#[specta(type = …)]`. The field itself stays a `&'static str` (or a
/// `String`): what crosses the wire does not change.
///
/// ```ignore
/// #[cfg(feature = "specta")]
/// trama_core::ts_union! {
///     /// `opened`, `updated`, `closed` or `mentioned`.
///     pub CitationRole { Opened = "opened", Updated = "updated" }
/// }
/// ```
///
/// The caller gates it (`feature = "specta"` in the core, `test` in the desktop crate) and
/// has `serde` and `specta` as dependencies.
#[macro_export]
macro_rules! ts_union {
    ($(#[$meta:meta])* $vis:vis $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(::serde::Serialize, ::specta::Type)]
        #[allow(dead_code)]
        $vis enum $name {
            $(#[serde(rename = $text)] $variant),+
        }

        #[allow(dead_code)]
        impl $name {
            /// Every value, for the tests that check the union against the code.
            pub const VALUES: &'static [&'static str] = &[$($text),+];
        }
    };
}

pub mod api;
pub mod capture;
pub mod config;
pub mod curator;
pub mod diagnostics;
pub mod i18n;
pub mod import;
pub mod jobs;
pub mod knowledge;
pub mod models;
pub mod providers;
pub mod storage;
pub mod summary;
pub mod transcription;
pub mod util;

/// Version of the core library.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
