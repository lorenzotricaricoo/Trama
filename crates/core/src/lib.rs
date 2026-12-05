//! Trama core library.
//!
//! Capture, transcription, the curator, the index and storage live here, with no
//! dependency on the user interface (principle A1). The desktop app, and later the CLI
//! and the MCP server, are clients of this library.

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
