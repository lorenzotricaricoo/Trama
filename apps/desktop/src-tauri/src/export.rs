//! Taking the knowledge out as files (#388): *Save as Markdown…* on the meeting, note,
//! project and person pages, and *Export the library…* in Settings › Data and privacy.
//! The core reads and writes the files (`trama_core::export`); the shell only asks where
//! they go, in the system's own save or folder panel: the frontend never names a path.
//!
//! The export of the library runs on a blocking thread and reads the library in short
//! steps (see `trama_core::export::bundle`), telling its progress as `export-progress`
//! events; *Cancel* stops it and it leaves nothing behind.

#[cfg(any(windows, test))]
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use trama_core::export::names::FileNames;
use trama_core::export::{
    self, ExportError, ExportProgress, Format, Labels, person_doc, person_stem, project_doc,
    project_stem, render_person, render_project, render_source, source_doc, source_stem,
};
use trama_core::jobs::lock;
use trama_core::storage::{Id, Library};

use crate::AppState;
use crate::command::{CommandError, CommandResult, INTERNAL, blocking, core, parse_id};

/// The event that tells how far the export of the library is.
pub const EXPORT_EVENT: &str = "export-progress";

/// Another export of the library is running.
pub const EXPORT_RUNNING: &str = "export_running";
/// A file could not be written: a full disk, a folder without permission.
pub const EXPORT_FAILED: &str = "export_failed";
/// The folder chosen is inside the library.
pub const EXPORT_INSIDE_LIBRARY: &str = "export_inside_library";
/// The folder chosen is not one the export can write into.
pub const EXPORT_DESTINATION: &str = "export_destination";
/// The user cancelled the export.
pub const EXPORT_CANCELLED: &str = "cancelled";

/// What a transcript calls who spoke, as the meeting page does, translated by the
/// frontend. A page with no transcript (a project, a person) needs none.
#[derive(Debug, Clone, Default, Deserialize)]
#[cfg_attr(test, derive(specta::Type))]
pub struct SpeakerLabels {
    pub me: String,
    pub others: String,
    pub note: String,
}

/// How far the export of the library is: `done` steps of `total`.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[cfg_attr(test, derive(specta::Type))]
pub struct ExportProgressPayload {
    pub done: u32,
    pub total: u32,
}

/// How many records a bundle holds.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[cfg_attr(test, derive(specta::Type))]
pub struct ExportCountsPayload {
    pub meetings: u32,
    pub notes: u32,
    pub documents: u32,
    pub projects: u32,
    pub people: u32,
    pub items: u32,
    pub changes: u32,
}

/// A finished export of the library.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct ExportPayload {
    /// The bundle's folder, to show where it is.
    pub path: String,
    /// The folder's name, `Trama export 2027-01-15`.
    pub folder_name: String,
    pub counts: ExportCountsPayload,
}

/// The export of the library: whether one runs, its cancel, and the last bundle written,
/// which *Show in folder* reveals.
#[derive(Debug, Default)]
pub struct Exporting {
    running: AtomicBool,
    cancel: AtomicBool,
    last: Mutex<Option<PathBuf>>,
}

/// The format of the files: the interface language, these labels, this computer's time
/// zone.
fn format<R: Runtime>(app: &AppHandle<R>, labels: SpeakerLabels) -> CommandResult<Format> {
    let locale = app
        .try_state::<AppState>()
        .map(|state| state.locale())
        .unwrap_or_default();
    Format::new(
        &locale,
        Labels {
            me: labels.me,
            others: labels.others,
            note: labels.note,
        },
    )
    .map_err(|_| CommandError::new(INTERNAL))
}

/// The name a file is offered under: its stem, with the id's suffix for a name Windows
/// reserves (`con-1234ef.md`).
fn offered(stem: &str, id: Id) -> String {
    FileNames::new().claim(stem, id, "md")
}

/// A meeting or a note as Markdown, with the name its file is offered under.
fn source_markdown(library: &Library, id: Id, format: &Format) -> CommandResult<(String, String)> {
    let doc = source_doc(library, id)?;
    let text = render_source(&doc, format, &export::Links::default());
    Ok((offered(&source_stem(format, &doc.row), id), text))
}

/// A project page as Markdown, with the name its file is offered under.
fn project_markdown(library: &Library, id: Id, format: &Format) -> CommandResult<(String, String)> {
    let doc = project_doc(library, id)?;
    let text = render_project(&doc, format, &export::Links::default());
    Ok((offered(&project_stem(&doc.project), id), text))
}

/// A person page as Markdown, with the name its file is offered under.
fn person_markdown(library: &Library, id: Id, format: &Format) -> CommandResult<(String, String)> {
    let doc = person_doc(library, id)?;
    let text = render_person(&doc, format, &export::Links::default());
    Ok((offered(&person_stem(format, &doc.person), id), text))
}

/// Writes `text` where the user chooses in the system's save panel, `name` offered;
/// `None` when they cancel, else the name of the file written.
fn save_with_panel<R: Runtime>(
    app: &AppHandle<R>,
    title: String,
    filter: String,
    (name, text): (String, String),
) -> CommandResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let picked = app
        .dialog()
        .file()
        .set_title(title)
        .set_file_name(name)
        .add_filter(filter, &["md"])
        .blocking_save_file();
    let Some(path) = picked.and_then(|path| path.into_path().ok()) else {
        return Ok(None);
    };
    write_file(&path, &text).map(Some)
}

/// Writes a saved file; the name it was written under, or `export_failed`.
fn write_file(path: &Path, text: &str) -> CommandResult<String> {
    std::fs::write(path, text).map_err(|err| {
        trama_core::diagnostic!("WARN", "cannot save a Markdown file: io:{:?}", err.kind());
        CommandError::new(EXPORT_FAILED)
    })?;
    Ok(path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default())
}

/// Reads a page as Markdown with the library locked for that read alone, then asks where
/// to save it.
async fn save_page<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    labels: SpeakerLabels,
    title: String,
    filter: String,
    markdown: fn(&Library, Id, &Format) -> CommandResult<(String, String)>,
) -> CommandResult<Option<String>> {
    let id = parse_id(&id)?;
    blocking(app, move |app| {
        let format = format(app, labels)?;
        let file = {
            let core = core(app)?;
            markdown(&lock(&core.library), id, &format)?
        };
        save_with_panel(app, title, filter, file)
    })
    .await
}

/// Saves a meeting as Markdown where the user chooses: its summary and key points, what
/// the curator took from it, its transcript. `None` when the panel is cancelled, else
/// the file's name. `title` and `filter` are the panel's, translated by the frontend.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn save_meeting_markdown(
    app: AppHandle,
    id: String,
    labels: SpeakerLabels,
    title: String,
    filter: String,
) -> CommandResult<Option<String>> {
    save_page(app, id, labels, title, filter, source_markdown).await
}

/// Saves a note as Markdown where the user chooses: its text and what the curator took
/// from it. As [`save_meeting_markdown`].
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn save_note_markdown(
    app: AppHandle,
    id: String,
    labels: SpeakerLabels,
    title: String,
    filter: String,
) -> CommandResult<Option<String>> {
    save_page(app, id, labels, title, filter, source_markdown).await
}

/// Saves a project page as Markdown where the user chooses. As [`save_meeting_markdown`].
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn save_project_markdown(
    app: AppHandle,
    id: String,
    title: String,
    filter: String,
) -> CommandResult<Option<String>> {
    let labels = SpeakerLabels::default();
    save_page(app, id, labels, title, filter, project_markdown).await
}

/// Saves a person page as Markdown where the user chooses. As [`save_meeting_markdown`].
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn save_person_markdown(
    app: AppHandle,
    id: String,
    title: String,
    filter: String,
) -> CommandResult<Option<String>> {
    let labels = SpeakerLabels::default();
    save_page(app, id, labels, title, filter, person_markdown).await
}

/// An export error as the code the interface translates; its kind goes to the log.
fn export_error(err: &ExportError) -> CommandError {
    trama_core::diagnostic!("WARN", "cannot export the library: {}", err.code());
    match err {
        ExportError::Destination => CommandError::new(EXPORT_DESTINATION),
        ExportError::InsideLibrary => CommandError::new(EXPORT_INSIDE_LIBRARY),
        ExportError::Cancelled => CommandError::new(EXPORT_CANCELLED),
        ExportError::Io(_) => CommandError::new(EXPORT_FAILED),
        ExportError::Storage(_) | ExportError::View(_) => {
            CommandError::new(crate::command::STORAGE)
        }
    }
}

/// Whether an export of the library is running. A restore of a backup asks: the export
/// reads the library in steps, and would write part of each library into one bundle.
pub fn is_exporting<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<Exporting>()
        .is_some_and(|exporting| exporting.running.load(Ordering::SeqCst))
}

/// Marks an export as running until it is dropped; `export_running` if one already is.
#[derive(Debug)]
struct Running<'a>(&'a Exporting);

impl<'a> Running<'a> {
    fn enter(exporting: &'a Exporting) -> CommandResult<Self> {
        if exporting.running.swap(true, Ordering::SeqCst) {
            return Err(CommandError::new(EXPORT_RUNNING));
        }
        exporting.cancel.store(false, Ordering::SeqCst);
        Ok(Self(exporting))
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.running.store(false, Ordering::SeqCst);
    }
}

/// Asks for a folder, then exports the library into a new folder inside it, telling its
/// progress as [`EXPORT_EVENT`] events. `None` when the panel is cancelled. Refused with
/// `export_running` while another export runs, `export_inside_library` for a folder
/// inside the library; `cancelled` once the user cancels, `export_failed` when a file
/// can't be written. `title` is the panel's, translated by the frontend.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub async fn export_library(
    app: AppHandle,
    title: String,
    labels: SpeakerLabels,
) -> CommandResult<Option<ExportPayload>> {
    blocking(app, move |app| {
        use tauri_plugin_dialog::DialogExt;
        let exporting = app.state::<Exporting>();
        let _running = Running::enter(&exporting)?;
        let format = format(app, labels)?;
        let picked = app.dialog().file().set_title(title).blocking_pick_folder();
        let Some(parent) = picked.and_then(|path| path.into_path().ok()) else {
            return Ok(None);
        };
        let library = core(app)?.library.clone();
        let mut progress = |step: ExportProgress| {
            let payload = ExportProgressPayload {
                done: step.done,
                total: step.total,
            };
            if app.emit(EXPORT_EVENT, payload).is_err() {
                trama_core::diagnostic!("WARN", "cannot send the export's progress");
            }
        };
        let report =
            export::export_library(&library, &parent, &format, &mut progress, &exporting.cancel)
                .map_err(|err| export_error(&err))?;
        *exporting
            .last
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(report.path.clone());
        Ok(Some(payload(&report)))
    })
    .await
}

fn payload(report: &export::ExportReport) -> ExportPayload {
    let counts = report.counts;
    ExportPayload {
        path: report.path.to_string_lossy().into_owned(),
        folder_name: report
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        counts: ExportCountsPayload {
            meetings: counts.meetings,
            notes: counts.notes,
            documents: counts.documents,
            projects: counts.projects,
            people: counts.people,
            items: counts.items,
            changes: counts.changes,
        },
    }
}

/// Stops the export of the library at its next step; it removes what it wrote.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn cancel_export(exporting: State<'_, Exporting>) {
    exporting.cancel.store(true, Ordering::SeqCst);
}

/// Shows the last bundle written in the Finder or the Explorer, selected.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn reveal_export(exporting: State<'_, Exporting>) -> CommandResult<()> {
    let last = exporting
        .last
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let path = last.ok_or_else(|| CommandError::new(crate::command::NOT_FOUND))?;
    reveal(&path)
}

/// The argument that makes the Explorer open the folder of `path` with it selected:
/// `/select,"C:\…\Trama export 2027-01-15"`, given raw, since the Explorer reads its
/// command line itself and the usual quoting of the whole argument confuses it. A
/// Windows path can't hold a `"`.
#[cfg(any(windows, test))]
pub fn explorer_select_arg(path: &Path) -> OsString {
    let mut arg = OsString::from("/select,\"");
    arg.push(path.as_os_str());
    arg.push("\"");
    arg
}

/// Shows `path` selected in its folder, in the Finder or the Explorer.
fn reveal(path: &Path) -> CommandResult<()> {
    let spawned = {
        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("/usr/bin/open")
                .arg("-R")
                .arg("--")
                .arg(path)
                .spawn()
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            std::process::Command::new("explorer.exe")
                .raw_arg(explorer_select_arg(path))
                .spawn()
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            let _ = path;
            Err::<std::process::Child, _>(std::io::Error::from(std::io::ErrorKind::Unsupported))
        }
    };
    spawned.map(drop).map_err(|err| {
        trama_core::diagnostic!("WARN", "cannot show the export: io:{:?}", err.kind());
        CommandError::new(INTERNAL)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_library;
    use std::sync::Arc;
    use trama_core::storage::{Actor, NewChange, TargetKind};

    fn english() -> Format {
        Format::with_offset(
            "en",
            Labels {
                me: "Me".into(),
                others: "Others".into(),
                note: "Note".into(),
            },
            |_| 0,
        )
        .unwrap()
    }

    #[test]
    fn a_page_is_offered_under_a_safe_name() {
        let (_dir, mut library) = test_library();
        let note = library.create_note("Café: Q1/Q2 plan", "Body").unwrap();
        let (name, text) = source_markdown(&library, note.id, &english()).unwrap();
        assert!(name.ends_with("-cafe-q1-q2-plan.md"), "{name}");
        assert!(text.starts_with("# Café: Q1/Q2 plan\n"), "{text}");
        assert!(text.contains("## Text\n\nBody\n"), "{text}");

        let mut fields = serde_json::Map::new();
        fields.insert("name".into(), "CON".into());
        let project = library
            .apply_change(NewChange::create(Actor::User, TargetKind::Project, fields))
            .unwrap()
            .applied()
            .unwrap()
            .target_id;
        let (name, _) = project_markdown(&library, project, &english()).unwrap();
        assert!(
            name.starts_with("con-") && name.len() == "con-123456.md".len(),
            "{name}"
        );
        let me = library.me().unwrap().id;
        let (name, text) = person_markdown(&library, me, &english()).unwrap();
        assert_eq!(name, "you.md");
        assert!(text.starts_with("# You\n"), "{text}");
    }

    #[test]
    fn a_page_in_the_trash_or_unknown_is_not_saved() {
        let (_dir, mut library) = test_library();
        let note = library.create_note("Gone", "Body").unwrap();
        library.trash(note.id).unwrap();
        let err = source_markdown(&library, note.id, &english()).unwrap_err();
        assert_eq!(err, "source_not_found");
        let err = project_markdown(&library, Id::now_v7(), &english()).unwrap_err();
        assert_eq!(err, "not_found");
    }

    #[test]
    fn a_saved_file_is_written_and_named() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("plan.md");
        assert_eq!(write_file(&path, "# Plan\n").unwrap(), "plan.md");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Plan\n");
        let err = write_file(&dir.path().join("missing/plan.md"), "x").unwrap_err();
        assert_eq!(err, EXPORT_FAILED);
    }

    #[test]
    fn the_explorer_is_asked_to_select_the_folder() {
        let path = Path::new(r"C:\Exports\Trama export 2027-01-15");
        assert_eq!(
            explorer_select_arg(path),
            OsString::from(r#"/select,"C:\Exports\Trama export 2027-01-15""#)
        );
    }

    #[test]
    fn one_export_runs_at_a_time_and_a_new_one_is_not_cancelled() {
        let exporting = Exporting::default();
        exporting.cancel.store(true, Ordering::SeqCst);
        let running = Running::enter(&exporting).unwrap();
        assert!(!exporting.cancel.load(Ordering::SeqCst));
        assert_eq!(Running::enter(&exporting).unwrap_err(), EXPORT_RUNNING);
        drop(running);
        assert!(Running::enter(&exporting).is_ok());
    }

    #[test]
    fn export_errors_become_the_codes_the_frontend_translates() {
        assert_eq!(export_error(&ExportError::Cancelled), EXPORT_CANCELLED);
        assert_eq!(
            export_error(&ExportError::InsideLibrary),
            EXPORT_INSIDE_LIBRARY
        );
        assert_eq!(export_error(&ExportError::Destination), EXPORT_DESTINATION);
        assert_eq!(
            export_error(&ExportError::Io(std::io::Error::other("disk"))),
            EXPORT_FAILED
        );
    }

    #[test]
    fn the_library_is_exported_and_its_counts_reported() {
        let (dir, mut library) = test_library();
        library.create_note("Plan", "Body").unwrap();
        let shared = Arc::new(std::sync::Mutex::new(library));
        let parent = tempfile::TempDir::new().unwrap();
        let report = export::export_library(
            &shared,
            parent.path(),
            &english(),
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap();
        let payload = payload(&report);
        assert!(payload.folder_name.starts_with("Trama export "));
        assert_eq!(payload.counts.notes, 1);
        assert!(Path::new(&payload.path).join("manifest.json").is_file());
        drop(dir);
    }
}
