//! The menu bar item: record or stop a meeting, a new note, what is being processed and
//! the latest meetings, plus Open, Settings and Quit. It works with the main window closed.
//!
//! The icon is a template image (macOS tints it for the menu bar); it turns into the red
//! record dot only while recording, since red is reserved for recording. While a meeting
//! is transcribed its progress shows next to the icon. Windows has no template images: there
//! the icon is drawn white on a dark taskbar and black on a light one (#413). On both a
//! left click opens a panel drawn by Trama in the place of the menu (#416 and #418, see
//! [`panel`]); the menu stays on the right click. Linux has the menu alone.
//!
//! Updates go through one worker thread: job events can arrive while the job runner holds
//! the library, and menu changes wait for the main thread, so the event sink never waits.

use std::collections::BTreeSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, PoisonError};

use fluent_bundle::FluentArgs;
use tauri::image::Image;
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Emitter, Manager, Runtime};
use trama_core::i18n::Localizer;
use trama_core::jobs::lock;
use trama_core::storage::{Id, JobKind, SourceKind, Timestamp};

use crate::activity::{Activity, Processing, percent};
use crate::background;
use crate::menu::{MENU_COMMAND_EVENT, ShellCommand};

mod panel;

pub use panel::*;

/// Id of the menu bar item.
pub const TRAY_ID: &str = "trama";

/// Sent to the main window to open a meeting chosen in the menu bar item. The payload is
/// the meeting id.
pub const OPEN_MEETING_EVENT: &str = "open-meeting";

/// How many of the latest meetings the menu lists.
const LATEST_MEETINGS: u32 = 5;

/// The template icon, 18 pt at 2x.
const ICON: &[u8] = include_bytes!("../icons/tray/tray.png");

/// The icon while recording: the red record dot.
const RECORDING_ICON: &[u8] = include_bytes!("../icons/tray/tray-recording.png");

/// Pixels per point of both icons: 36 px drawn at 18 pt, sharp on Retina displays. Only
/// macOS draws an icon at a scale.
#[cfg(any(target_os = "macos", test))]
const ICON_SCALE: f64 = 2.0;

/// Prefix of the ids of the menu bar item's entries, apart from the app menu's.
const ID_PREFIX: &str = "tray:";

/// An entry of the menu that runs something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Record,
    NewNote,
    Open,
    Settings,
    Quit,
    Meeting(Id),
}

impl Command {
    fn id(self) -> String {
        let name = match self {
            Command::Record => "record".to_owned(),
            Command::NewNote => "new-note".to_owned(),
            Command::Open => "open".to_owned(),
            Command::Settings => "settings".to_owned(),
            Command::Quit => "quit".to_owned(),
            Command::Meeting(id) => format!("meeting:{id}"),
        };
        format!("{ID_PREFIX}{name}")
    }

    fn parse(id: &str) -> Option<Self> {
        match id.strip_prefix(ID_PREFIX)? {
            "record" => Some(Command::Record),
            "new-note" => Some(Command::NewNote),
            "open" => Some(Command::Open),
            "settings" => Some(Command::Settings),
            "quit" => Some(Command::Quit),
            other => Id::parse_str(other.strip_prefix("meeting:")?)
                .ok()
                .map(Command::Meeting),
        }
    }
}

/// A meeting being processed, as the menu lists it.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    job_id: Id,
    meeting_id: Id,
    /// Empty while the meeting has no title yet.
    title: String,
    /// When the meeting was recorded; `None` when it could not be read.
    occurred_at: Option<Timestamp>,
    job: Processing,
}

/// One of the latest meetings, as the menu lists it.
#[derive(Debug, Clone, PartialEq)]
struct Latest {
    id: Id,
    /// Empty while the meeting has no title yet.
    title: String,
    occurred_at: Timestamp,
}

/// Everything the menu shows; rebuilt only when it changes (apart from progress).
#[derive(Debug, Clone, PartialEq)]
struct Model {
    recording: bool,
    shortcut: Option<String>,
    processing: Vec<Row>,
    /// Latest meetings, newest first.
    meetings: Vec<Latest>,
    locale: String,
}

impl Model {
    /// The model without progress, to tell a rebuild from a progress update.
    fn structure(&self) -> Model {
        let mut model = self.clone();
        for row in &mut model.processing {
            row.job.progress = None;
        }
        model
    }
}

fn title_or_untitled(l10n: &Localizer, title: &str) -> String {
    if title.is_empty() {
        l10n.message("tray-meeting-untitled", None)
    } else {
        title.to_owned()
    }
}

/// What a meeting being processed is doing: the menu says it in words, the panel draws
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    /// Waiting to try again after a failure.
    Retrying,
    /// Waiting for its turn, or for the budget.
    Waiting,
    /// Being transcribed, with its whole percent once known.
    Transcribing(Option<u32>),
    Summarizing,
}

fn status(job: &Processing) -> Status {
    if job.retrying {
        return Status::Retrying;
    }
    if !job.running {
        return Status::Waiting;
    }
    match job.kind {
        JobKind::Transcribe => Status::Transcribing(job.progress.map(percent)),
        _ => Status::Summarizing,
    }
}

/// What a meeting being processed is doing, for example "Transcribing 62%".
fn status_text(l10n: &Localizer, job: &Processing) -> String {
    match status(job) {
        Status::Retrying => l10n.message("tray-retrying", None),
        Status::Waiting => l10n.message("tray-waiting", None),
        Status::Transcribing(Some(percent)) => {
            let mut args = FluentArgs::new();
            args.set("percent", percent);
            l10n.message("tray-transcribing-percent", Some(&args))
        }
        Status::Transcribing(None) => l10n.message("tray-transcribing", None),
        Status::Summarizing => l10n.message("tray-summarizing", None),
    }
}

/// The entry of a meeting being processed: "Weekly sync — Transcribing 62%".
fn row_text(l10n: &Localizer, row: &Row) -> String {
    let mut args = FluentArgs::new();
    args.set("title", title_or_untitled(l10n, &row.title));
    args.set("status", status_text(l10n, &row.job));
    l10n.message("tray-processing-row", Some(&args))
}

/// The text next to the icon: the transcription progress, never while recording.
fn icon_title(l10n: &Localizer, model: &Model) -> Option<String> {
    if model.recording {
        return None;
    }
    model
        .processing
        .iter()
        .find(|row| row.job.running && row.job.kind == JobKind::Transcribe)
        .and_then(|row| row.job.progress)
        .map(|progress| {
            let mut args = FluentArgs::new();
            args.set("percent", percent(progress));
            l10n.message("tray-icon-percent", Some(&args))
        })
}

/// The tooltip of the icon.
fn tooltip(l10n: &Localizer, model: &Model) -> String {
    if model.recording {
        l10n.message("tray-tooltip-recording", None)
    } else if let Some(row) = model.processing.first() {
        row_text(l10n, row)
    } else {
        l10n.message("tray-tooltip", None)
    }
}

/// The menu in use and its entries of meetings being processed, to update their progress.
struct Built<R: Runtime> {
    model: Model,
    rows: Vec<(Id, MenuItem<R>)>,
}

/// A request to the worker.
enum Update {
    /// Read everything again and rebuild the menu if it changed.
    Refresh,
    /// Only the progress of a meeting being processed moved.
    Progress,
}

/// The channel to the worker that keeps the menu bar item up to date.
pub struct Tray {
    updates: Mutex<Sender<Update>>,
}

impl Tray {
    fn send(&self, update: Update) {
        let sent = self
            .updates
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(update);
        if sent.is_err() {
            trama_core::diagnostic!("WARN", "the menu bar item stopped updating");
        }
    }
}

/// Asks for the menu to follow a change (recording, jobs, language, shortcut).
pub fn refresh<R: Runtime>(app: &AppHandle<R>) {
    if let Some(tray) = app.try_state::<Tray>() {
        tray.send(Update::Refresh);
    }
}

/// Asks for the progress of the meetings being processed to be shown again.
pub fn progress<R: Runtime>(app: &AppHandle<R>) {
    if let Some(tray) = app.try_state::<Tray>() {
        tray.send(Update::Progress);
    }
}

/// Adds the menu bar item and starts its worker. Called once the library, the settings
/// and the locale are ready.
pub fn install<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let icon = TrayIconBuilder::with_id(TRAY_ID)
        .icon_templated(Image::from_bytes(ICON)?)
        .show_menu_on_left_click(true);
    // On Windows and macOS a left click opens Trama's own panel once its page has drawn
    // (see `panel`); until then, and with the right button, it opens the menu.
    #[cfg(any(windows, target_os = "macos"))]
    let icon =
        icon.on_tray_icon_event(|icon, event| panel::on_icon_event(icon.app_handle(), &event));
    let icon = icon.build(app)?;
    // The builder takes the icon at one pixel per point; set it again at its real scale.
    set_icon(&icon, ICON, true)?;
    let (sender, receiver) = channel();
    app.manage(Tray {
        updates: Mutex::new(sender),
    });
    let handle = app.clone();
    std::thread::Builder::new()
        .name("trama-tray".into())
        .spawn(move || work(&handle, &icon, &receiver))?;
    refresh(app);
    #[cfg(any(windows, target_os = "macos"))]
    panel::start(app);
    Ok(())
}

/// The worker: applies the updates in order, taking every waiting one at once.
fn work<R: Runtime>(app: &AppHandle<R>, icon: &TrayIcon<R>, updates: &Receiver<Update>) {
    let mut built: Option<Built<R>> = None;
    #[cfg(windows)]
    let mut dark = taskbar_is_dark();
    while let Ok(first) = updates.recv() {
        let mut rebuild = matches!(first, Update::Refresh);
        while let Ok(next) = updates.try_recv() {
            rebuild |= matches!(next, Update::Refresh);
        }
        let Some(l10n) = crate::localizer(app) else {
            continue;
        };
        let result = if rebuild || built.is_none() {
            update_all(app, icon, &l10n, &mut built)
        } else {
            update_progress(app, icon, &l10n, &mut built)
        };
        if result.is_err() {
            trama_core::diagnostic!("WARN", "cannot update the menu bar item");
        }
        #[cfg(windows)]
        if follow_taskbar(icon, built.as_ref(), &mut dark).is_err() {
            trama_core::diagnostic!("WARN", "cannot redraw the icon for the taskbar");
        }
        // The panel shows what the menu shows, and follows the same changes.
        #[cfg(any(windows, target_os = "macos"))]
        if let Some(built) = &built {
            panel::publish(app, &built.model);
        }
    }
}

/// Windows only: draws the icon again when the taskbar changed colour since it was drawn.
/// The record dot has its own colour, and the icon that follows it is drawn for the taskbar
/// of that moment.
#[cfg(windows)]
fn follow_taskbar<R: Runtime>(
    icon: &TrayIcon<R>,
    built: Option<&Built<R>>,
    dark: &mut bool,
) -> tauri::Result<()> {
    let now = taskbar_is_dark();
    if now == *dark {
        return Ok(());
    }
    *dark = now;
    if built.is_some_and(|built| built.model.recording) {
        return Ok(());
    }
    set_icon(icon, ICON, true)
}

/// Whether the taskbar of Windows is dark, where a black icon cannot be seen. Windows keeps
/// the colour of the taskbar apart from the one of the apps (`SystemUsesLightTheme`). When
/// it cannot be read the taskbar counts as dark, as it is unless the user chose otherwise.
#[cfg(windows)]
fn taskbar_is_dark() -> bool {
    const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
    windows_registry::CURRENT_USER
        .open(PERSONALIZE)
        .and_then(|key| key.get_u32("SystemUsesLightTheme"))
        .map_or(true, |light| light == 0)
}

/// A template icon in white: every pixel keeps its opacity and loses its colour.
#[cfg(any(windows, test))]
fn lightened(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks_exact(4)
        .flat_map(|pixel| [u8::MAX, u8::MAX, u8::MAX, pixel[3]])
        .collect()
}

/// The title of a meeting being processed: empty while it has none, or once it is gone; a
/// read that failed is returned, to be logged.
fn row_title(
    read: trama_core::storage::Result<trama_core::storage::Source>,
) -> trama_core::storage::Result<String> {
    Ok(crate::command::found(read)?
        .map(|source| source.title)
        .unwrap_or_default())
}

/// The meetings whose title could not be read, so a failure that lasts is logged once and
/// not at every refresh; a meeting leaves the set when its title is read again.
static UNREADABLE_TITLES: Mutex<BTreeSet<Id>> = Mutex::new(BTreeSet::new());

/// Whether a failed title read of this meeting is new, and so worth logging; `failed`
/// false records that it was read again.
fn first_failure(seen: &Mutex<BTreeSet<Id>>, meeting_id: Id, failed: bool) -> bool {
    let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
    if failed {
        seen.insert(meeting_id)
    } else {
        seen.remove(&meeting_id);
        false
    }
}

/// Reads what the menu shows.
fn read_model<R: Runtime>(app: &AppHandle<R>) -> Model {
    let state = app.state::<Activity>().state().clone();
    let shortcut = app
        .try_state::<crate::shortcut::GlobalShortcut>()
        .and_then(|shortcut| shortcut.registered());
    let locale = app
        .try_state::<crate::AppState>()
        .map(|state| state.locale())
        .unwrap_or_default();
    let mut processing: Vec<Row> = state
        .jobs
        .iter()
        .map(|(job_id, job)| Row {
            job_id: *job_id,
            meeting_id: job.target_id,
            title: String::new(),
            occurred_at: None,
            job: *job,
        })
        .collect();
    let mut meetings = Vec::new();
    if let Some(core) = app.try_state::<crate::jobs::Core>() {
        let library = lock(&core.library);
        for row in &mut processing {
            let read = library.source(row.meeting_id);
            row.occurred_at = read.as_ref().ok().map(|source| source.occurred_at);
            let read = row_title(read);
            if first_failure(&UNREADABLE_TITLES, row.meeting_id, read.is_err())
                && let Err(err) = &read
            {
                trama_core::diagnostic!(
                    "WARN",
                    "cannot read the title of meeting {}: {}",
                    row.meeting_id,
                    err.code()
                );
            }
            row.title = read.unwrap_or_default();
        }
        match library.list_sources(Some(SourceKind::Meeting), None, LATEST_MEETINGS) {
            Ok(sources) => {
                meetings = sources
                    .into_iter()
                    .map(|source| Latest {
                        id: source.id,
                        title: source.title,
                        occurred_at: source.occurred_at,
                    })
                    .collect();
            }
            Err(err) => {
                trama_core::diagnostic!("WARN", "cannot list the latest meetings: {}", err.code());
            }
        }
    }
    Model {
        recording: state.recording,
        shortcut,
        processing,
        meetings,
        locale,
    }
}

/// Rebuilds the menu if anything but progress changed, then updates the icon.
fn update_all<R: Runtime>(
    app: &AppHandle<R>,
    icon: &TrayIcon<R>,
    l10n: &Localizer,
    built: &mut Option<Built<R>>,
) -> tauri::Result<()> {
    let model = read_model(app);
    let recording_before = built.as_ref().map(|built| built.model.recording);
    let same = built
        .as_ref()
        .is_some_and(|built| built.model.structure() == model.structure());
    if same {
        return update_progress(app, icon, l10n, built);
    }
    let (menu, rows) = build_menu(app, l10n, &model)?;
    icon.set_menu(Some(menu))?;
    if recording_before != Some(model.recording) {
        // The recording icon keeps its colour; the usual one is a template, drawn by the
        // system in the colour of the menu bar.
        if model.recording {
            set_icon(icon, RECORDING_ICON, false)?;
        } else {
            set_icon(icon, ICON, true)?;
        }
    }
    icon.set_title(icon_title(l10n, &model))?;
    icon.set_tooltip(Some(tooltip(l10n, &model)))?;
    *built = Some(Built { model, rows });
    Ok(())
}

/// Sets the menu bar icon from `png`, drawn as a template when `templated`.
///
/// On macOS this goes through `tray-icon`: Tauri's `Image` carries no scale, so Tauri hands
/// it over at one pixel per point and tray-icon 0.27 draws our 36 px icon at 22 pt (its
/// cap) instead of 18. `Icon::from_rgba_with_scale` keeps the 36 px and draws them at
/// 18 pt, as tray-icon 0.25 (Tauri 2.12) did.
#[cfg(target_os = "macos")]
fn set_icon<R: Runtime>(icon: &TrayIcon<R>, png: &[u8], templated: bool) -> tauri::Result<()> {
    let image = Image::from_bytes(png)?;
    let scaled = tray_icon::Icon::from_rgba_with_scale(
        image.rgba().to_vec(),
        image.width(),
        image.height(),
        ICON_SCALE,
    )?;
    icon.with_inner_tray_icon(move |inner| {
        if templated {
            inner.set_icon_templated(Some(scaled))
        } else {
            inner.set_icon(Some(scaled))
        }
    })??;
    Ok(())
}

/// Sets the menu bar icon from `png`. Only macOS has template images and a scale: on Windows
/// a template is drawn here in the colour that shows on the taskbar, white on a dark one.
#[cfg(not(target_os = "macos"))]
fn set_icon<R: Runtime>(icon: &TrayIcon<R>, png: &[u8], templated: bool) -> tauri::Result<()> {
    let image = Image::from_bytes(png)?;
    #[cfg(windows)]
    if templated && taskbar_is_dark() {
        let light = Image::new_owned(lightened(image.rgba()), image.width(), image.height());
        return icon.set_icon(Some(light));
    }
    #[cfg(not(windows))]
    let _ = templated;
    icon.set_icon(Some(image))
}

/// Updates the progress of the meetings being processed, in place.
fn update_progress<R: Runtime>(
    app: &AppHandle<R>,
    icon: &TrayIcon<R>,
    l10n: &Localizer,
    built: &mut Option<Built<R>>,
) -> tauri::Result<()> {
    let Some(built) = built.as_mut() else {
        return Ok(());
    };
    let state = app.state::<Activity>().state().clone();
    for row in &mut built.model.processing {
        let Some(job) = state.jobs.get(&row.job_id) else {
            continue;
        };
        let before = row_text(l10n, row);
        row.job = *job;
        let now = row_text(l10n, row);
        if before != now
            && let Some((_, item)) = built.rows.iter().find(|(id, _)| *id == row.job_id)
        {
            item.set_text(now)?;
        }
    }
    icon.set_title(icon_title(l10n, &built.model))?;
    icon.set_tooltip(Some(tooltip(l10n, &built.model)))
}

/// The labels of the menu, in order, as the user reads them: entries, `—` for separators
/// and `[…]` around entries that cannot be chosen. Used by the tests.
#[cfg(test)]
fn outline(l10n: &Localizer, model: &Model) -> Vec<String> {
    entries(l10n, model)
        .into_iter()
        .map(|entry| match entry {
            Entry::Separator => "—".to_owned(),
            Entry::Item {
                text,
                command: None,
                ..
            } => format!("[{text}]"),
            Entry::Item { text, .. } => text,
        })
        .collect()
}

/// An entry of the menu, before it becomes a native one.
enum Entry {
    Separator,
    Item {
        text: String,
        /// `None` for a heading or a placeholder that cannot be chosen.
        command: Option<Command>,
        accelerator: Option<String>,
        /// The job of a meeting being processed, to update its progress later.
        job: Option<Id>,
    },
}

fn item(text: String, command: Command) -> Entry {
    Entry::Item {
        text,
        command: Some(command),
        accelerator: None,
        job: None,
    }
}

fn heading(text: String) -> Entry {
    Entry::Item {
        text,
        command: None,
        accelerator: None,
        job: None,
    }
}

/// The entries of the menu for `model`.
fn entries(l10n: &Localizer, model: &Model) -> Vec<Entry> {
    let t = |id: &str| l10n.message(id, None);
    let record = if model.recording {
        "menu-stop-recording"
    } else {
        "menu-record-meeting"
    };
    let mut entries = vec![
        Entry::Item {
            text: t(record),
            command: Some(Command::Record),
            accelerator: model
                .shortcut
                .as_deref()
                .and_then(crate::shortcut::accelerator),
            job: None,
        },
        item(t("menu-new-note"), Command::NewNote),
        Entry::Separator,
    ];
    if !model.processing.is_empty() {
        entries.push(heading(t("tray-processing")));
        for row in &model.processing {
            entries.push(Entry::Item {
                text: row_text(l10n, row),
                command: Some(Command::Meeting(row.meeting_id)),
                accelerator: None,
                job: Some(row.job_id),
            });
        }
        entries.push(Entry::Separator);
    }
    entries.push(heading(t("tray-latest-meetings")));
    if model.meetings.is_empty() {
        entries.push(heading(t("tray-no-meetings")));
    }
    for meeting in &model.meetings {
        entries.push(item(
            title_or_untitled(l10n, &meeting.title),
            Command::Meeting(meeting.id),
        ));
    }
    entries.extend([
        Entry::Separator,
        item(t("tray-open"), Command::Open),
        item(t("menu-settings"), Command::Settings),
        Entry::Separator,
        item(t("menu-quit"), Command::Quit),
    ]);
    entries
}

type Rows<R> = Vec<(Id, MenuItem<R>)>;

/// The native menu for `model`, with the entries of the meetings being processed.
fn build_menu<R: Runtime>(
    app: &AppHandle<R>,
    l10n: &Localizer,
    model: &Model,
) -> tauri::Result<(Menu<R>, Rows<R>)> {
    let menu = Menu::new(app)?;
    let mut rows = Vec::new();
    for (index, entry) in entries(l10n, model).into_iter().enumerate() {
        match entry {
            Entry::Separator => menu.append(&PredefinedMenuItem::separator(app)?)?,
            Entry::Item {
                text,
                command,
                accelerator,
                job,
            } => {
                // Headings get an id of their own that runs nothing.
                let id = command.map_or_else(|| format!("{ID_PREFIX}heading-{index}"), Command::id);
                let entry =
                    MenuItem::with_id(app, id, text, command.is_some(), accelerator.as_deref())?;
                menu.append(&entry as &dyn IsMenuItem<R>)?;
                if let Some(job) = job {
                    rows.push((job, entry));
                }
            }
        }
    }
    Ok((menu, rows))
}

/// Runs an entry of the menu bar item. Returns `false` for an id that is not one.
pub fn handle_event<R: Runtime>(app: &AppHandle<R>, id: &str) -> bool {
    if !id.starts_with(ID_PREFIX) {
        return false;
    }
    if let Some(command) = Command::parse(id) {
        run(app, command);
    }
    true
}

/// Runs what an entry stands for: chosen in the menu, or in the panel.
fn run<R: Runtime>(app: &AppHandle<R>, command: Command) {
    let to_main = |event: &str, payload: String| {
        background::show_main(app);
        if app
            .emit_to(background::MAIN_WINDOW, event, payload)
            .is_err()
        {
            trama_core::diagnostic!("WARN", "cannot send {event} to the main window");
        }
    };
    match command {
        Command::Record => crate::recording::toggle(app),
        Command::NewNote => to_main(MENU_COMMAND_EVENT, ShellCommand::NewNote.id().to_owned()),
        Command::Settings => to_main(MENU_COMMAND_EVENT, ShellCommand::Settings.id().to_owned()),
        Command::Open => background::show_main(app),
        Command::Quit => crate::quit::request(app),
        Command::Meeting(meeting_id) => to_main(OPEN_MEETING_EVENT, meeting_id.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_library;

    fn l10n(locale: &str) -> Localizer {
        Localizer::new(&[locale], crate::CATALOGS).unwrap()
    }

    fn processing(kind: JobKind, running: bool, progress: Option<f32>) -> Processing {
        Processing {
            kind,
            target_id: Id::now_v7(),
            running,
            retrying: false,
            paused: false,
            progress,
        }
    }

    fn row(title: &str, job: Processing) -> Row {
        Row {
            job_id: Id::now_v7(),
            meeting_id: job.target_id,
            title: title.to_owned(),
            occurred_at: None,
            job,
        }
    }

    fn latest(title: &str) -> Latest {
        Latest {
            id: Id::now_v7(),
            title: title.to_owned(),
            occurred_at: 0,
        }
    }

    /// The usual icon is black on transparent, so Windows needs it in white on a dark
    /// taskbar; the white one has the same shape.
    #[test]
    fn the_template_icon_turns_white_and_keeps_its_shape() {
        let template = Image::from_bytes(ICON).unwrap();
        let visible = |rgba: &[u8]| {
            rgba.chunks_exact(4)
                .filter(|pixel| pixel[3] > 0)
                .map(|pixel| [pixel[0], pixel[1], pixel[2]])
                .collect::<Vec<_>>()
        };
        let black = visible(template.rgba());
        assert!(!black.is_empty());
        assert!(black.iter().all(|colour| *colour == [0, 0, 0]));

        let light = lightened(template.rgba());
        assert_eq!(light.len(), template.rgba().len());
        assert!(
            visible(&light)
                .iter()
                .all(|colour| *colour == [255, 255, 255])
        );
        let opacity = |rgba: &[u8]| {
            rgba.chunks_exact(4)
                .map(|pixel| pixel[3])
                .collect::<Vec<_>>()
        };
        assert_eq!(opacity(&light), opacity(template.rgba()));
    }

    /// A meeting that is gone has no title; a read that failed is not taken for that.
    #[test]
    fn a_failed_title_read_is_not_an_untitled_meeting() {
        use trama_core::storage::StorageError;
        let (_dir, mut library) = test_library();
        let meeting = library.create_meeting("it", 0).unwrap();
        library
            .set_title(meeting.id, "Weekly", trama_core::storage::TitleOrigin::User)
            .unwrap();
        assert_eq!(row_title(library.source(meeting.id)).unwrap(), "Weekly");
        assert_eq!(row_title(library.source(Id::now_v7())).unwrap(), "");
        assert!(row_title(Err(StorageError::Corrupt("x".into()))).is_err());
    }

    #[test]
    fn a_title_that_stays_unreadable_is_logged_once() {
        let seen = Mutex::new(BTreeSet::new());
        let (meeting, other) = (Id::now_v7(), Id::now_v7());
        assert!(first_failure(&seen, meeting, true));
        assert!(!first_failure(&seen, meeting, true));
        assert!(first_failure(&seen, other, true));
        // Read again, then failing again: a new failure, logged again.
        assert!(!first_failure(&seen, meeting, false));
        assert!(first_failure(&seen, meeting, true));
    }

    fn idle() -> Model {
        Model {
            recording: false,
            shortcut: Some("Alt+Super+KeyR".into()),
            processing: Vec::new(),
            meetings: Vec::new(),
            locale: "en".into(),
        }
    }

    #[test]
    fn ids_round_trip() {
        let meeting = Id::now_v7();
        for command in [
            Command::Record,
            Command::NewNote,
            Command::Open,
            Command::Settings,
            Command::Quit,
            Command::Meeting(meeting),
        ] {
            assert_eq!(Command::parse(&command.id()), Some(command));
        }
        assert_eq!(Command::parse("tray:heading-3"), None);
        assert_eq!(Command::parse("tray:meeting:nope"), None);
        // The app menu's ids are not the menu bar item's.
        assert_eq!(Command::parse("record"), None);
        assert_eq!(Command::parse(crate::quit::QUIT_MENU_ID), None);
    }

    #[test]
    fn an_idle_menu_records_and_lists_no_meetings() {
        let outline = outline(&l10n("en"), &idle());
        assert_eq!(
            outline,
            [
                "Record Meeting",
                "New Note",
                "—",
                "[Latest Meetings]",
                "[No meetings yet]",
                "—",
                "Open Trama",
                "Settings…",
                "—",
                "Quit Trama",
            ]
        );
    }

    #[test]
    fn the_menu_shows_the_processing_and_the_latest_meetings() {
        let mut model = idle();
        model.recording = true;
        model.processing = vec![
            row(
                "Weekly sync",
                processing(JobKind::Transcribe, true, Some(0.625)),
            ),
            row("", processing(JobKind::Summarize, false, None)),
        ];
        model.meetings = vec![latest("Weekly sync"), latest("")];
        let outline = outline(&l10n("it"), &model);
        assert_eq!(
            outline,
            [
                "Ferma la registrazione",
                "Nuova nota",
                "—",
                "[In elaborazione]",
                "Weekly sync — Trascrizione 62%",
                "Meeting senza titolo — In attesa",
                "—",
                "[Ultimi meeting]",
                "Weekly sync",
                "Meeting senza titolo",
                "—",
                "Apri Trama",
                "Impostazioni…",
                "—",
                "Esci da Trama",
            ]
        );
    }

    #[test]
    fn every_status_is_translated() {
        for locale in ["en", "it"] {
            let l10n = l10n(locale);
            let mut retrying = processing(JobKind::Summarize, false, None);
            retrying.retrying = true;
            for job in [
                processing(JobKind::Transcribe, true, Some(0.1)),
                processing(JobKind::Transcribe, true, None),
                processing(JobKind::Summarize, true, None),
                processing(JobKind::Transcribe, false, None),
                retrying,
            ] {
                let text = row_text(&l10n, &row("", job));
                assert!(!text.contains("tray-"), "{text} in {locale}");
            }
            for id in ["tray-tooltip", "tray-tooltip-recording", "tray-no-meetings"] {
                assert_ne!(l10n.message(id, None), id, "{id} is missing in {locale}");
            }
        }
    }

    #[test]
    fn a_summary_paused_by_the_budget_is_waiting() {
        // Paused at its first attempt (which `pause_job` does not count), and paused after
        // one that failed: both wait for the budget, neither is about to try again.
        for attempts in [0, 1] {
            let job = trama_core::storage::Job {
                id: Id::now_v7(),
                kind: JobKind::Summarize,
                target_id: Some(Id::now_v7()),
                state: trama_core::storage::JobState::Queued,
                attempts,
                max_attempts: 5,
                run_after: 100,
                error_code: Some(trama_core::storage::JOB_ERROR_BUDGET_EXCEEDED.into()),
                error_detail: None,
                created_at: 0,
                updated_at: 0,
                finished_at: None,
            };
            let mut state = crate::activity::State::default();
            state.apply_job(&job, None);
            let shown = state.jobs[&job.id];
            assert_eq!(status_text(&l10n("en"), &shown), "Waiting", "{attempts}");
            assert_eq!(state.busy(), None, "{attempts}");
        }
    }

    #[test]
    fn progress_shows_next_to_the_icon_only_while_transcribing() {
        let mut model = idle();
        let l10n = l10n("en");
        assert_eq!(icon_title(&l10n, &model), None);
        model.processing = vec![row("", processing(JobKind::Transcribe, true, Some(0.42)))];
        assert_eq!(icon_title(&l10n, &model).as_deref(), Some("42%"));
        model.recording = true;
        assert_eq!(icon_title(&l10n, &model), None);
    }

    #[test]
    fn progress_alone_does_not_rebuild_the_menu() {
        let mut model = idle();
        model.processing = vec![row("", processing(JobKind::Transcribe, true, Some(0.1)))];
        let mut moved = model.clone();
        moved.processing[0].job.progress = Some(0.5);
        assert_eq!(model.structure(), moved.structure());
        moved.processing[0].job.running = false;
        assert_ne!(model.structure(), moved.structure());
    }

    #[test]
    fn the_icons_are_square_18_pt_at_2x() {
        for png in [ICON, RECORDING_ICON] {
            let image = Image::from_bytes(png).unwrap();
            assert_eq!((image.width(), image.height()), (36, 36));
            // Drawn at pixels / scale points: 18 pt, as with Tauri 2.12.
            assert_eq!(f64::from(image.height()) / ICON_SCALE, 18.0);
        }
        // The template icon has no colour: only black with transparency.
        let image = Image::from_bytes(ICON).unwrap();
        assert!(
            image
                .rgba()
                .chunks(4)
                .all(|px| px[3] == 0 || (px[0] == 0 && px[1] == 0 && px[2] == 0))
        );
    }
}
