//! The TypeScript bindings of the commands: `apps/desktop/src/bindings.ts`, generated from
//! the commands' signatures and the types they take and return (#247). A test, not a
//! build step: the test fails when the file is not the one the code generates, so a
//! field or an argument renamed in Rust fails `cargo test` here and `npm run typecheck`
//! in the frontend. To write the file again:
//!
//! ```sh
//! TRAMA_WRITE_BINDINGS=1 cargo test -p trama-desktop --lib bindings
//! ```
//!
//! See `docs/development/bindings.md`. Only tests link `specta` and `tauri-specta`: the
//! app registers the same list of commands with `tauri::generate_handler!` (see
//! [`crate::commands`]).

use std::path::PathBuf;

use specta_typescript::Typescript;
use tauri::Wry;
use tauri_specta::Builder;

use crate::{
    agent_server, app_locale, ask, background, backlog, backup, command::CommandError, documents,
    doubts, export, history, home, jobs, knowledge, meetings, menu, model_check, models, notes,
    onboarding, pages, profile, providers, quit, recording, search, settings, source_knowledge,
    start_over, summary, trash, tray,
};

/// The values of the shell's text fields, as unions for the bindings (the core's are in
/// `trama_core::knowledge::views::unions`). Each lists what the field it names sends; the
/// field itself stays text, so the JSON does not change.
pub(crate) mod unions {
    use trama_core::ts_union;

    ts_union! {
        /// A theme of Settings › General (`trama_core::config::THEMES`).
        pub Theme { System = "system", Light = "light", Dark = "dark" }
    }
    ts_union! {
        /// An accent of the visual direction (`trama_core::config::ACCENTS`).
        pub Accent {
            Lime = "lime",
            Blue = "blue",
            Purple = "purple",
            Pink = "pink",
            Red = "red",
            Orange = "orange",
            Yellow = "yellow",
            Green = "green",
            Graphite = "graphite",
        }
    }
    ts_union! {
        /// How long the audio of a meeting is kept (`AudioRetention`).
        pub Retention { Never = "never", Days7 = "7_days", Days30 = "30_days", Always = "always" }
    }
    ts_union! {
        /// Where the month's spend stands against the budget (`BudgetState`).
        pub BudgetState { NoBudget = "no_budget", Ok = "ok", Warning = "warning", Exceeded = "exceeded" }
    }
    ts_union! {
        /// A problem found at start (`trama_core::config::config_notice`).
        pub StartupNoticeCode {
            SettingsReset = "settings_reset",
            SettingsUnreadable = "settings_unreadable",
            LibraryUnavailable = "library_unavailable",
            LibraryFailed = "library_failed",
            LibraryNewer = "library_newer",
            LibraryLocked = "library_locked",
            LibraryBackupFailed = "library_backup_failed",
            LibraryDamaged = "library_damaged",
        }
    }
    ts_union! {
        /// Where the transcription model is (`trama_core::models::ModelState`).
        pub ModelState {
            Missing = "missing",
            Downloading = "downloading",
            Verifying = "verifying",
            Ready = "ready",
            Corrupt = "corrupt",
        }
    }
    ts_union! {
        /// A task that needs a language model (`ModelTask`).
        pub Task {
            Summary = "summary",
            Extraction = "extraction",
            PageWriting = "page_writing",
            Answers = "answers",
            Embeddings = "embeddings",
        }
    }
    ts_union! {
        /// A step of "Check this model" (`trama_core::curator::probe::ProbeStep`).
        pub ModelCheckStep {
            Assignment = "assignment",
            Extraction = "extraction",
            Filter = "filter",
            Linking = "linking",
            Summary = "summary",
            Page = "page",
        }
    }
    ts_union! {
        /// How a structured reply was asked for.
        pub RequestFormat { JsonSchema = "json_schema", JsonObject = "json_object", Prompted = "prompted" }
    }
    ts_union! {
        /// What a check says of a model (`trama_core::curator::probe::Verdict`).
        pub ModelCheckVerdict { Good = "good", Warning = "warning", NotUsable = "not_usable" }
    }
    ts_union! {
        /// Why a check says what it says (`trama_core::curator::probe::Reason`).
        pub ModelCheckReasonCode {
            NoStructure = "no_structure",
            QuotesNotFound = "quotes_not_found",
            CitationsNotGiven = "citations_not_given",
            NothingFound = "nothing_found",
            FallbackFormat = "fallback_format",
            Retried = "retried",
            SomeQuotesNotFound = "some_quotes_not_found",
            SomeCitationsNotGiven = "some_citations_not_given",
            FactsMissed = "facts_missed",
            NothingConfident = "nothing_confident",
        }
    }
    ts_union! {
        /// What a job does (`JobKind`).
        pub JobKind {
            Transcribe = "transcribe",
            Summarize = "summarize",
            DeleteAudio = "delete_audio",
            Curate = "curate",
            Maintain = "maintain",
            WritePage = "write_page",
            Embed = "embed",
        }
    }
    ts_union! {
        /// Where a job is (`JobState`).
        pub JobState { Queued = "queued", Running = "running", Done = "done", Failed = "failed", Cancelled = "cancelled" }
    }
    ts_union! {
        /// Why the curator's backlog waits: the monthly budget, or no model.
        pub BacklogPause { Budget = "budget", Model = "model" }
    }
    ts_union! {
        /// Whose page a page job writes.
        pub PageSubject { Project = "project", Person = "person" }
    }
    ts_union! {
        /// Who a track or a stretch of a transcript records (`Role`).
        pub TrackRole { Me = "me", Others = "others" }
    }
    ts_union! {
        /// Where a search found the words in a source.
        pub SearchHitKind { Title = "title", Transcript = "transcript", Note = "note", RecordingNote = "recordingNote", Summary = "summary" }
    }
    ts_union! {
        /// Which side of the meeting a track records (`trama_core::capture::Source`).
        pub TrackSource { Microphone = "microphone", System = "system" }
    }
    ts_union! {
        /// A warning or a device change during a recording.
        pub NoticeKind { Started = "started", DeviceChanged = "device_changed", Interrupted = "interrupted", Problem = "problem" }
    }
    ts_union! {
        /// What a meeting being processed is doing, in the panel of the notification-area
        /// icon (`tray::panel::job_state`).
        pub TrayJobState {
            Transcribing = "transcribing",
            Summarizing = "summarizing",
            Waiting = "waiting",
            Retrying = "retrying",
        }
    }
    ts_union! {
        /// Why a file was not imported (`trama_core::import::SkipReason`).
        pub SkipReason {
            Unsupported = "unsupported",
            NotText = "not_text",
            TooLarge = "too_large",
            DocumentTooLarge = "document_too_large",
            TooLong = "too_long",
            Encrypted = "encrypted",
            NoText = "no_text",
            Damaged = "damaged",
            PdfDamaged = "pdf_damaged",
            PdfNoText = "pdf_no_text",
            PdfNoOcr = "pdf_no_ocr",
            PdfReaderFailed = "pdf_reader_failed",
            PdfTimedOut = "pdf_timed_out",
            Unreadable = "unreadable",
            Duplicate = "duplicate",
            TooMany = "too_many",
        }
    }
    ts_union! {
        /// Who gave a source its title (`TitleOrigin`).
        pub TitleOrigin { Auto = "auto", User = "user" }
    }
    ts_union! {
        /// Why a backup was taken (`trama_core::storage::BackupReason`).
        pub BackupReason {
            Daily = "daily",
            BeforeMigration = "before_migration",
            Manual = "manual",
            BeforeRestore = "before_restore",
        }
    }
    ts_union! {
        /// Why the library can't start over now (`start_over`).
        pub StartOverBusy { LibraryRecording = "library_recording", LibraryTranscribing = "library_transcribing" }
    }
    ts_union! {
        /// A permission as macOS reports it; `unknown` when it can't be read (`onboarding`).
        pub Permission {
            Granted = "granted",
            Denied = "denied",
            Restricted = "restricted",
            NotDetermined = "not_determined",
            Unknown = "unknown",
        }
    }
    ts_union! {
        /// Every code a command rejects with ([`crate::command::CommandError`]): the
        /// shell's own, and the core's that reach it. The test below checks it against
        /// the constants.
        pub ErrorCode {
            // The shell (`command.rs` and the command modules).
            Storage = "storage",
            NotFound = "not_found",
            InvalidId = "invalid_id",
            InvalidOperation = "invalid_operation",
            Internal = "internal",
            AudioMissing = "audio_missing",
            SourceRecording = "source_recording",
            SourceTranscribing = "source_transcribing",
            InvalidSetting = "invalid_setting",
            AudioDeletionUnconfirmed = "audio_deletion_unconfirmed",
            LocalApiFailed = "local_api_failed",
            LoginItemFailed = "login_item_failed",
            InvalidTarget = "invalid_target",
            InvalidKind = "invalid_kind",
            InvalidProjectFilter = "invalid_project_filter",
            UnsupportedLink = "unsupported_link",
            LinkNotOpened = "link_not_opened",
            OriginalNotOpened = "original_not_opened",
            ShortcutReserved = "shortcut_reserved",
            ShortcutTaken = "shortcut_taken",
            AlreadyRecording = "already_recording",
            NotRecording = "not_recording",
            StorageFailed = "storage_failed",
            RecordingUnsupported = "recording_unsupported",
            EmptyNote = "empty_note",
            StoppedAtStart = "stopped_at_start",
            LibraryRecording = "library_recording",
            LibraryTranscribing = "library_transcribing",
            LibraryOtherFiles = "library_other_files",
            LibraryIsLink = "library_is_link",
            TrashFailed = "trash_failed",
            TrashFailedClosed = "trash_failed_closed",
            LibraryPutBack = "library_put_back",
            LibraryPutBackClosed = "library_put_back_closed",
            LibraryNotRecreated = "library_not_recreated",
            BackupRunning = "backup_running",
            BackupDamaged = "backup_damaged",
            BackupFailed = "backup_failed",
            RestoreNotFound = "restore_not_found",
            RestoreDamaged = "restore_damaged",
            RestoreOtherLibrary = "restore_other_library",
            RestoreNewer = "restore_newer",
            RestoreJobRunning = "restore_job_running",
            RestoreUnknownLibrary = "restore_unknown_library",
            RestoreFailed = "restore_failed",
            RestoreFailedClosed = "restore_failed_closed",
            ModelCheckRunning = "model_check_running",
            AskRunning = "ask_running",
            ExportRunning = "export_running",
            ExportFailed = "export_failed",
            ExportInsideLibrary = "export_inside_library",
            ExportDestination = "export_destination",
            // The knowledge views, edits and doubts.
            ProjectNotFound = "project_not_found",
            PersonNotFound = "person_not_found",
            SourceNotFound = "source_not_found",
            PageVersionNotFound = "page_version_not_found",
            ActionNotFound = "action_not_found",
            NoteNotFound = "note_not_found",
            TargetNotFound = "target_not_found",
            CannotMergeMe = "cannot_merge_me",
            DoubtChanged = "doubt_changed",
            EmptyName = "empty_name",
            InvalidColor = "invalid_color",
            InvalidIcon = "invalid_icon",
            NameTaken = "name_taken",
            NothingToChange = "nothing_to_change",
            NothingToMerge = "nothing_to_merge",
            SamePerson = "same_person",
            SameProject = "same_project",
            ItemNotFound = "item_not_found",
            EmptyText = "empty_text",
            FieldNotForKind = "field_not_for_kind",
            InvalidDate = "invalid_date",
            ProjectArchived = "project_archived",
            // The configuration (`config_error`).
            UnsupportedLanguage = "unsupported_language",
            UnknownAppearance = "unknown_appearance",
            InvalidShortcut = "invalid_shortcut",
            LibraryNotAbsolute = "library_not_absolute",
            LibraryNotAFolder = "library_not_a_folder",
            LibraryFolderNotEmpty = "library_folder_not_empty",
            LibrarySynced = "library_synced",
            LibraryNotWritable = "library_not_writable",
            ConfigWrite = "config_write",
            InvalidOnboardingStep = "invalid_onboarding_step",
            // The transcription model (`ModelError::code`).
            NotEnoughSpace = "not_enough_space",
            Network = "network",
            HttpStatus = "http_status",
            SizeMismatch = "size_mismatch",
            ChecksumMismatch = "checksum_mismatch",
            Cancelled = "cancelled",
            Io = "io",
            Panicked = "panicked",
            // The providers (`providers::error_code`, `provider_input_error`).
            Timeout = "timeout",
            RateLimited = "rate_limited",
            AuthFailed = "auth_failed",
            BadRequest = "bad_request",
            ReasoningRejected = "reasoning_rejected",
            ServerError = "server_error",
            InvalidResponse = "invalid_response",
            Truncated = "truncated",
            ContentFiltered = "content_filtered",
            EmptyReply = "empty_reply",
            InvalidJson = "invalid_json",
            SchemaMismatch = "schema_mismatch",
            DegenerateOutput = "degenerate_output",
            ContextExceeded = "context_exceeded",
            LimitsUnknown = "limits_unknown",
            NoModelForTask = "no_model_for_task",
            MissingKey = "missing_key",
            Keychain = "keychain",
            BudgetExceeded = "budget_exceeded",
            KeyRequiredForNewUrl = "key_required_for_new_url",
            PriceMissing = "price_missing",
            NoEmbeddings = "no_embeddings",
            NotEmbeddingModel = "not_embedding_model",
            NameRequired = "name_required",
            UrlScheme = "url_scheme",
            UrlInvalid = "url_invalid",
            UrlInsecure = "url_insecure",
            // The capture (`trama_core::capture::error_code`).
            MicrophoneDenied = "microphone_denied",
            MicrophoneRestricted = "microphone_restricted",
            MicrophoneSilent = "microphone_silent",
            SystemAudioSilent = "system_audio_silent",
            SystemAudioDenied = "system_audio_denied",
            SystemAudioUnavailable = "system_audio_unavailable",
            NoInputDevice = "no_input_device",
            NoOutputDevice = "no_output_device",
            DeviceWatchFailed = "device_watch_failed",
            DeviceUnavailable = "device_unavailable",
            DeviceOpenFailed = "device_open_failed",
            StreamFailed = "stream_failed",
            StreamStalled = "stream_stalled",
            FormatChanged = "format_changed",
            StreamRateMismatch = "stream_rate_mismatch",
            FramesDropped = "frames_dropped",
            WriteFailed = "write_failed",
            TrackSizeLimit = "track_size_limit",
            AlreadyRecorded = "already_recorded",
            NothingToRecord = "nothing_to_record",
            InvalidWav = "invalid_wav",
            CaptureFailed = "capture_failed",
        }
    }
}

/// `tauri_specta::collect_commands!` over the list of [`crate::commands`].
macro_rules! collect_commands {
    ($($($path:ident)::+ $(<$runtime:ident>)?),* $(,)?) => {
        tauri_specta::collect_commands![$($($path)::+ $(::<tauri::$runtime>)?),*]
    };
}

/// What the generated file starts with.
const HEADER: &str =
    "// Generated from the Rust commands by `src-tauri/src/bindings.rs`: do not edit.
// To write it again: TRAMA_WRITE_BINDINGS=1 cargo test -p trama-desktop --lib bindings
// (see docs/development/bindings.md).";

/// The commands, and the types that cross to the frontend outside a command's reply: the
/// payloads of the events.
fn builder() -> Builder<Wry> {
    Builder::<Wry>::new()
        .commands(crate::commands!(collect_commands))
        // What a rejected command carries, and the payloads of the events (their names are
        // the constants of each module): a command reply does not name them.
        .typ::<crate::command::CommandError>()
        .typ::<jobs::KnowledgeEvent>()
        .typ::<model_check::ModelCheckProgress>()
        .typ::<recording::RecordingStatePayload>()
        .typ::<recording::LevelPayload>()
        .typ::<recording::NoticePayload>()
        .typ::<export::ExportProgressPayload>()
        // Timestamps and durations are `i64` milliseconds, well inside a JS number.
        .dangerously_cast_bigints_to_number()
        // The types only go one way (a reply, an event) or are plain arguments: one
        // TypeScript type per Rust type, not one per serde direction.
        .disable_serde_phases()
}

/// Where the frontend reads the bindings.
fn bindings_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../src/bindings.ts")
}

/// The bindings the code generates now.
fn generated() -> String {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bindings.ts");
    builder()
        .export(Typescript::default().header(HEADER), &path)
        .expect("the bindings could not be generated");
    std::fs::read_to_string(path).unwrap()
}

/// The codes of every variant of the core's error enums, through the mapping the
/// commands use. Each list is checked by a `match` with no `_` arm: a new variant does not
/// compile until it is added here, so its code can't miss the union.
fn core_error_codes() -> Vec<String> {
    use trama_core::knowledge::doubts::DoubtError;
    use trama_core::knowledge::edits::EditError;
    use trama_core::knowledge::views::ViewError;
    use trama_core::models::ModelError;
    use trama_core::storage::StorageError;

    let corrupt = || StorageError::Corrupt("x".into());

    let views = [
        ViewError::ProjectNotFound,
        ViewError::PersonNotFound,
        ViewError::SourceNotFound,
        ViewError::PageVersionNotFound,
        ViewError::Page(corrupt()),
        ViewError::Storage(corrupt()),
    ];
    for err in &views {
        match err {
            ViewError::ProjectNotFound
            | ViewError::PersonNotFound
            | ViewError::SourceNotFound
            | ViewError::PageVersionNotFound
            | ViewError::Page(_)
            | ViewError::Storage(_) => {}
        }
    }

    let edits = [
        EditError::ProjectNotFound,
        EditError::PersonNotFound,
        EditError::ActionNotFound,
        EditError::TargetNotFound,
        EditError::NoteNotFound,
        EditError::SourceNotFound,
        EditError::EmptyName,
        EditError::InvalidIcon,
        EditError::InvalidColor,
        EditError::EmptyNote,
        EditError::SameProject,
        EditError::SamePerson,
        EditError::CannotMergeMe,
        EditError::NothingToMerge,
        EditError::NothingToChange,
        EditError::ItemNotFound,
        EditError::EmptyText,
        EditError::FieldNotForKind,
        EditError::InvalidDate,
        EditError::ProjectArchived,
        EditError::Storage(corrupt()),
    ];
    for err in &edits {
        match err {
            EditError::ProjectNotFound
            | EditError::PersonNotFound
            | EditError::ActionNotFound
            | EditError::TargetNotFound
            | EditError::NoteNotFound
            | EditError::SourceNotFound
            | EditError::EmptyName
            | EditError::InvalidIcon
            | EditError::InvalidColor
            | EditError::EmptyNote
            | EditError::SameProject
            | EditError::SamePerson
            | EditError::CannotMergeMe
            | EditError::NothingToMerge
            | EditError::NothingToChange
            | EditError::ItemNotFound
            | EditError::EmptyText
            | EditError::FieldNotForKind
            | EditError::InvalidDate
            | EditError::ProjectArchived
            | EditError::Storage(_) => {}
        }
    }

    let doubts = [
        DoubtError::EmptyName,
        DoubtError::InvalidIcon,
        DoubtError::InvalidColor,
        DoubtError::InvalidId,
        DoubtError::Changed,
        DoubtError::NameTaken,
        DoubtError::Storage(corrupt()),
    ];
    for err in &doubts {
        match err {
            DoubtError::EmptyName
            | DoubtError::InvalidIcon
            | DoubtError::InvalidColor
            | DoubtError::InvalidId
            | DoubtError::Changed
            | DoubtError::NameTaken
            | DoubtError::Storage(_) => {}
        }
    }

    let file = || "model.bin".to_owned();
    let models = [
        ModelError::NotEnoughSpace {
            needed: 2,
            available: 1,
        },
        ModelError::Network {
            file: file(),
            detail: String::new(),
        },
        ModelError::HttpStatus {
            file: file(),
            status: 404,
        },
        ModelError::SizeMismatch {
            file: file(),
            expected: 2,
            actual: 1,
        },
        ModelError::ChecksumMismatch { file: file() },
        ModelError::Cancelled,
        ModelError::Io {
            path: PathBuf::from("model.bin"),
            source: std::io::Error::other("x"),
        },
    ];
    for err in &models {
        match err {
            ModelError::NotEnoughSpace { .. }
            | ModelError::Network { .. }
            | ModelError::HttpStatus { .. }
            | ModelError::SizeMismatch { .. }
            | ModelError::ChecksumMismatch { .. }
            | ModelError::Cancelled
            | ModelError::Io { .. } => {}
        }
    }

    let mut codes: Vec<String> = Vec::new();
    codes.extend(
        views
            .into_iter()
            .map(|err| CommandError::from(err).code().to_owned()),
    );
    codes.extend(
        edits
            .into_iter()
            .map(|err| CommandError::from(err).code().to_owned()),
    );
    codes.extend(
        doubts
            .into_iter()
            .map(|err| CommandError::from(err).code().to_owned()),
    );
    // The model commands send `ModelError::code` (`models.rs`).
    codes.extend(models.iter().map(|err| err.code().to_owned()));
    codes
}

#[test]
fn every_error_code_is_in_the_union() {
    use trama_core::capture::error_code as capture;
    use trama_core::config::config_error;
    use trama_core::storage::provider_input_error;

    let mut codes: Vec<String> = [
        crate::command::STORAGE,
        crate::command::NOT_FOUND,
        crate::command::INVALID_ID,
        crate::command::INVALID_OPERATION,
        crate::command::INTERNAL,
        crate::command::AUDIO_MISSING,
        crate::command::SOURCE_RECORDING,
        crate::command::SOURCE_TRANSCRIBING,
        history::INVALID_TARGET,
        notes::INVALID_KIND,
        notes::INVALID_PROJECT_FILTER,
        notes::UNSUPPORTED_LINK,
        notes::LINK_NOT_OPENED,
        documents::ORIGINAL_NOT_OPENED,
        settings::INVALID_SETTING,
        settings::AUDIO_DELETION_UNCONFIRMED,
        settings::LOCAL_API_FAILED,
        background::LOGIN_ITEM_FAILED,
        crate::shortcut::error_code::RESERVED,
        crate::shortcut::error_code::TAKEN,
        recording::error_code::ALREADY_RECORDING,
        recording::error_code::NOT_RECORDING,
        recording::error_code::STORAGE_FAILED,
        recording::error_code::EMPTY_NOTE,
        recording::error_code::STOPPED_AT_START,
        start_over::LIBRARY_RECORDING,
        start_over::LIBRARY_TRANSCRIBING,
        start_over::LIBRARY_OTHER_FILES,
        start_over::LIBRARY_IS_LINK,
        start_over::TRASH_FAILED,
        start_over::TRASH_FAILED_CLOSED,
        start_over::LIBRARY_PUT_BACK,
        start_over::LIBRARY_PUT_BACK_CLOSED,
        start_over::LIBRARY_NOT_RECREATED,
        backup::BACKUP_RUNNING,
        backup::BACKUP_DAMAGED,
        backup::BACKUP_FAILED,
        backup::RESTORE_NOT_FOUND,
        backup::RESTORE_DAMAGED,
        backup::RESTORE_OTHER_LIBRARY,
        backup::RESTORE_NEWER,
        backup::RESTORE_JOB_RUNNING,
        backup::RESTORE_UNKNOWN_LIBRARY,
        backup::RESTORE_FAILED,
        backup::RESTORE_FAILED_CLOSED,
        model_check::MODEL_CHECK_RUNNING,
        model_check::MODEL_CHECK_CANCELLED,
        ask::ASK_RUNNING,
        ask::EMPTY_QUESTION,
        export::EXPORT_RUNNING,
        export::EXPORT_FAILED,
        export::EXPORT_INSIDE_LIBRARY,
        export::EXPORT_DESTINATION,
        export::EXPORT_CANCELLED,
        trama_core::models::PANICKED,
        capture::MICROPHONE_DENIED,
        capture::MICROPHONE_RESTRICTED,
        capture::MICROPHONE_SILENT,
        capture::SYSTEM_AUDIO_SILENT,
        capture::SYSTEM_AUDIO_DENIED,
        capture::SYSTEM_AUDIO_UNAVAILABLE,
        capture::NO_INPUT_DEVICE,
        capture::NO_OUTPUT_DEVICE,
        capture::DEVICE_WATCH_FAILED,
        capture::DEVICE_UNAVAILABLE,
        capture::DEVICE_OPEN_FAILED,
        capture::STREAM_FAILED,
        capture::STREAM_STALLED,
        capture::FORMAT_CHANGED,
        capture::STREAM_RATE_MISMATCH,
        capture::FRAMES_DROPPED,
        capture::WRITE_FAILED,
        capture::TRACK_SIZE_LIMIT,
        capture::ALREADY_RECORDED,
        capture::NOTHING_TO_RECORD,
        capture::INVALID_WAV,
        capture::INTERNAL,
        capture::CAPTURE_FAILED,
    ]
    .iter()
    .chain(config_error::ALL)
    .chain(trama_core::providers::error_code::ALL)
    .chain(provider_input_error::ALL)
    .map(|code| (*code).to_owned())
    .collect();
    codes.extend(core_error_codes());
    // Only where recording is not available; the union has it everywhere.
    #[cfg(not(any(target_os = "macos", windows)))]
    codes.push(recording::error_code::UNSUPPORTED.to_owned());
    #[cfg(target_os = "macos")]
    codes.push("recording_unsupported".to_owned());
    #[cfg(windows)]
    codes.push("recording_unsupported".to_owned());
    let missing: Vec<&String> = codes
        .iter()
        .filter(|code| !unions::ErrorCode::VALUES.contains(&code.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "codes missing from the union: {missing:?}"
    );
}

/// Every problem found at start can reach the frontend, which has a message for each.
#[test]
fn every_startup_notice_is_in_the_union() {
    assert_eq!(
        unions::StartupNoticeCode::VALUES,
        trama_core::config::config_notice::ALL
    );
}

/// The shell gives an error code through a named constant, which the test above lists,
/// never through a string written in place, which could miss the union unseen. The tests
/// of each module may still compare with a literal.
#[test]
fn no_command_error_is_made_from_a_literal() {
    let mut found = Vec::new();
    let mut paths = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(path) = paths.pop() {
        if path.is_dir() {
            paths.extend(
                std::fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
            continue;
        }
        if path.extension().is_none_or(|ext| ext != "rs") || path.ends_with("bindings.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        // The code before the module's tests.
        let code = text
            .split("#[cfg(test)]\nmod tests")
            .next()
            .unwrap_or_default();
        for (number, line) in code.lines().enumerate() {
            let literal = ["new", "from", "code_of"]
                .iter()
                .any(|made| line.contains(&format!("CommandError::{made}(\"")));
            if literal {
                found.push(format!("{}:{}", path.display(), number + 1));
            }
        }
    }
    assert!(
        found.is_empty(),
        "error codes written in place; make each a `pub const` listed in \
         `every_error_code_is_in_the_union`: {found:?}"
    );
}

#[test]
fn the_bindings_are_the_ones_the_code_generates() {
    let generated = generated();
    let path = bindings_path();
    if std::env::var("TRAMA_WRITE_BINDINGS").as_deref() == Ok("1") {
        std::fs::write(&path, &generated).unwrap();
        return;
    }
    // A Windows clone may check the file out with CRLF (`.gitattributes` asks for LF).
    let committed = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace('\r', "");
    assert!(
        committed == generated,
        "apps/desktop/src/bindings.ts is not the one the commands generate: write it again \
         with `TRAMA_WRITE_BINDINGS=1 cargo test -p trama-desktop --lib bindings`"
    );
}
