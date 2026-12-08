//! The panel of the notification-area icon on Windows (#416): a small window drawn by
//! Trama, which a left click on the icon opens next to it in the place of the system's
//! menu. It shows what the menu shows (`entries` in `tray.rs`) with the look of the app:
//! the record button, a real progress bar under a meeting being transcribed, the latest
//! meetings, then Open, Settings and Quit.
//!
//! - **One window, made once.** It is made hidden when the icon is installed, on the same
//!   page as the other windows (`src/tray/TrayPanel.tsx`), so a click shows it at once. It
//!   is opaque with the system's shadow: on Windows a transparent window without
//!   decorations has none.
//! - **The shell shows it, the page says how tall it is.** The page measures its content
//!   and says so ([`fit_tray_panel`]); the window takes that height and sits above the
//!   icon, inside the work area of the icon's screen ([`place`]).
//! - **The menu is never lost.** Until the page has drawn once the left click still opens
//!   the system's menu, so a page that did not load leaves no dead click; the right click
//!   always opens the menu, with Quit.
//! - **It closes like a menu**: when it loses the focus, with Esc ([`close_tray_panel`]),
//!   after an entry that leaves it, and with a second click on the icon ([`Toggle`]).
//! - **It is as fresh as the menu.** The worker of the menu bar item hands it what the menu
//!   shows after every change it follows ([`publish`]), open or not.
//!
//! macOS keeps the system's menu on its menu bar item: there the window is never made, and
//! the commands below find nothing to act on.

use std::sync::{Mutex, MutexGuard, PoisonError};
#[cfg(any(windows, test))]
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, State, WebviewWindow};
use trama_core::storage::Timestamp;

use super::Command;
use crate::command::{CommandResult, parse_id};

/// Label of the panel's window; the frontend picks the panel view from it.
pub const PANEL_WINDOW: &str = "tray";

/// Sent to the panel when what it shows changed. The payload is a [`TrayPanelState`].
#[cfg(windows)]
const PANEL_STATE_EVENT: &str = "tray-panel-state";

/// Sent to the panel each time it is shown: it takes the focus and reads the appearance
/// again, which may have changed in Settings since.
#[cfg(windows)]
const PANEL_OPENED_EVENT: &str = "tray-panel-opened";

/// Width of the panel, in logical pixels.
const WIDTH: f64 = 320.0;

/// Height of the panel until its page has said how tall its content is.
const DEFAULT_HEIGHT: f64 = 420.0;

/// The panel is never shorter than this, whatever the page says.
const MIN_HEIGHT: f64 = 120.0;

/// Room left between the panel and the edges of the work area, in logical pixels.
const MARGIN: f64 = 12.0;

/// A press on the icon this soon after the panel lost the focus is the press that took it:
/// the click closes the panel. Longer than a press takes to arrive, shorter than a person
/// takes to click elsewhere and come back to the icon.
#[cfg(any(windows, test))]
const PRESS_AFTER_BLUR: Duration = Duration::from_millis(250);

/// What a meeting being processed is doing, as the page reads it.
#[cfg(any(windows, test))]
mod job_state {
    pub const TRANSCRIBING: &str = "transcribing";
    pub const SUMMARIZING: &str = "summarizing";
    pub const WAITING: &str = "waiting";
    pub const RETRYING: &str = "retrying";
}

/// A meeting being processed, as the panel shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TrayPanelJob {
    pub meeting_id: String,
    /// Empty while the meeting has no title yet.
    pub title: String,
    /// When the meeting was recorded, to name it while it has no title; `null` when it
    /// could not be read.
    pub occurred_at: Option<Timestamp>,
    #[cfg_attr(test, specta(type = crate::bindings::unions::TrayJobState))]
    pub state: &'static str,
    /// How far a transcription got, in whole percent, once known.
    pub percent: Option<u32>,
}

/// One of the latest meetings, as the panel lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TrayPanelMeeting {
    pub id: String,
    /// Empty while the meeting has no title yet.
    pub title: String,
    pub occurred_at: Timestamp,
}

/// What the panel of the notification-area icon shows: what the menu shows. The recording
/// and its clock come from the recording's own events, as in the other windows.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct TrayPanelState {
    /// The interface language: it can change while the panel stays loaded.
    pub locale: String,
    /// The global shortcut that records, as stored (`Alt+Super+KeyR`), when the system
    /// let Trama have it.
    pub shortcut: Option<String>,
    /// The meetings being processed, oldest first.
    pub processing: Vec<TrayPanelJob>,
    /// The latest meetings, newest first.
    pub meetings: Vec<TrayPanelMeeting>,
}

/// An entry of the panel that runs something.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(specta::Type))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TrayPanelEntry {
    /// Starts a recording, or stops the one running.
    Record,
    NewNote,
    /// Shows the main window.
    Open,
    Settings,
    Quit,
    /// Opens a meeting in the main window.
    Meeting {
        id: String,
    },
}

impl TrayPanelEntry {
    /// What the entry runs: the same as its entry of the menu.
    fn command(&self) -> CommandResult<Command> {
        Ok(match self {
            TrayPanelEntry::Record => Command::Record,
            TrayPanelEntry::NewNote => Command::NewNote,
            TrayPanelEntry::Open => Command::Open,
            TrayPanelEntry::Settings => Command::Settings,
            TrayPanelEntry::Quit => Command::Quit,
            TrayPanelEntry::Meeting { id } => Command::Meeting(parse_id(id)?),
        })
    }
}

/// What the panel shows for `model`.
#[cfg(any(windows, test))]
fn state_of(model: &super::Model) -> TrayPanelState {
    use super::Status;
    let processing = model
        .processing
        .iter()
        .map(|row| {
            let (state, percent) = match super::status(&row.job) {
                Status::Retrying => (job_state::RETRYING, None),
                Status::Waiting => (job_state::WAITING, None),
                Status::Transcribing(percent) => (job_state::TRANSCRIBING, percent),
                Status::Summarizing => (job_state::SUMMARIZING, None),
            };
            TrayPanelJob {
                meeting_id: row.meeting_id.to_string(),
                title: row.title.clone(),
                occurred_at: row.occurred_at,
                state,
                percent,
            }
        })
        .collect();
    let meetings = model
        .meetings
        .iter()
        .map(|meeting| TrayPanelMeeting {
            id: meeting.id.to_string(),
            title: meeting.title.clone(),
            occurred_at: meeting.occurred_at,
        })
        .collect();
    TrayPanelState {
        locale: model.locale.clone(),
        shortcut: model.shortcut.clone(),
        processing,
        meetings,
    }
}

/// A rectangle of the screen, in physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Area {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// Where the panel goes: its top left corner, in physical pixels. Above the icon and
/// centred on it, then moved as little as it takes to be inside the work area with
/// `margin` around it.
///
/// The taskbar is outside the work area, so this puts the panel next to it on whichever
/// edge it is: with the taskbar at the bottom the panel ends `margin` above it, at the top
/// it starts `margin` below it, and on a side it sits beside it, ending above the icon. An
/// icon inside the work area (the overflow of hidden icons, a taskbar that hides itself)
/// has the panel right above it. A panel larger than the work area keeps its top left
/// corner inside.
fn place(icon: Area, work: Area, size: (i32, i32), margin: i32) -> (i32, i32) {
    let (width, height) = size;
    // The lowest value wins when the two cross (a panel that does not fit).
    let within = |value: i32, low: i32, high: i32| value.min(high).max(low);
    let x = within(
        icon.x + icon.width / 2 - width / 2,
        work.x + margin,
        work.x + work.width - width - margin,
    );
    let y = within(
        icon.y - margin - height,
        work.y + margin,
        work.y + work.height - height - margin,
    );
    (x, y)
}

/// The height of the panel, in logical pixels, for a page whose content is `content` tall
/// (unknown until the page says so) on a screen whose work area is `work` tall: the
/// content's, never more than fits with the margins (the page scrolls then).
fn height_for(content: Option<f64>, work: f64) -> f64 {
    let most = (work - 2.0 * MARGIN).max(MIN_HEIGHT);
    content.unwrap_or(DEFAULT_HEIGHT).clamp(MIN_HEIGHT, most)
}

/// Tells the click that opens the panel from the one that closes it.
///
/// A click on the icon while the panel is open first takes the focus from it, which hides
/// it, and only then arrives: its release alone would find the panel closed and open it
/// again. So the press records whether it found the panel open, or hidden a moment before
/// by the loss of focus, and the release follows the press.
#[cfg(any(windows, test))]
#[derive(Debug, Default)]
struct Toggle {
    /// When the panel last hid because it lost the focus.
    blurred_at: Option<Instant>,
    /// The press of the click under way found the panel open.
    closing: bool,
}

#[cfg(any(windows, test))]
impl Toggle {
    /// The panel hid because it lost the focus.
    fn blurred(&mut self, now: Instant) {
        self.blurred_at = Some(now);
    }

    /// The button went down on the icon (a double click counts as its second press).
    fn pressed(&mut self, visible: bool, now: Instant) {
        let just_hidden = self
            .blurred_at
            .is_some_and(|at| now.saturating_duration_since(at) <= PRESS_AFTER_BLUR);
        self.closing = visible || just_hidden;
    }

    /// The button came up: whether the click opens the panel. Otherwise it closes it.
    fn released(&mut self, visible: bool) -> bool {
        let closing = std::mem::take(&mut self.closing);
        !closing && !visible
    }
}

/// The panel between two clicks: what it shows, how tall it is, where it was opened.
#[derive(Default)]
pub struct Panel {
    /// What the panel shows, as the worker last published it.
    shown: Mutex<TrayPanelState>,
    /// Height of the page's content, in logical pixels; `None` until the page said it,
    /// which is also when the left click starts opening the panel.
    height: Mutex<Option<f64>>,
    /// Where the icon was when the panel was last opened, to place it again when its
    /// height changes while open; `None` when Windows did not say.
    icon: Mutex<Option<Area>>,
    #[cfg(any(windows, test))]
    toggle: Mutex<Toggle>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Panel {
    /// Whether the page has drawn: it said how tall it is.
    #[cfg(windows)]
    fn ready(&self) -> bool {
        lock(&self.height).is_some()
    }
}

/// The panel's window while it is on screen.
fn visible_window<R: Runtime>(app: &AppHandle<R>) -> Option<WebviewWindow<R>> {
    app.get_webview_window(PANEL_WINDOW)
        .filter(|window| window.is_visible().unwrap_or(false))
}

/// Sizes the panel for its content and puts it by the icon, on the icon's screen (the
/// main one when Windows did not say where the icon is: then by its bottom right corner).
fn arrange<R: Runtime>(
    app: &AppHandle<R>,
    window: &WebviewWindow<R>,
    panel: &Panel,
) -> tauri::Result<()> {
    let icon = *lock(&panel.icon);
    let at_icon = match icon {
        Some(icon) => app.monitor_from_point(
            f64::from(icon.x + icon.width / 2),
            f64::from(icon.y + icon.height / 2),
        )?,
        None => None,
    };
    let Some(monitor) = at_icon.map_or_else(|| app.primary_monitor(), |found| Ok(Some(found)))?
    else {
        return Ok(());
    };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let pixels = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
    let work = Area {
        x: area.position.x,
        y: area.position.y,
        width: pixels(area.size.width),
        height: pixels(area.size.height),
    };
    let icon = icon.unwrap_or(Area {
        x: work.x + work.width,
        y: work.y + work.height,
        width: 0,
        height: 0,
    });
    let height = height_for(*lock(&panel.height), f64::from(work.height) / scale);
    // Well inside an i32: a screen is a few thousand pixels. The height is rounded up: a
    // window a fraction of a pixel shorter than its content would scroll.
    let physical = |logical: f64| (logical * scale).round() as i32;
    let size = (physical(WIDTH), (height * scale).ceil() as i32);
    let (x, y) = place(icon, work, size, physical(MARGIN));
    // A window is placed by the corner of its frame, which on Windows is outside what is
    // seen: a window without decorations keeps an invisible border. What goes to the place
    // is the corner of the page.
    let move_page = || -> tauri::Result<()> {
        let frame = window.outer_position()?;
        let page = window.inner_position()?;
        window.set_position(PhysicalPosition::new(
            x - (page.x - frame.x),
            y - (page.y - frame.y),
        ))
    };
    // The place, then the size: on a screen of another scale Windows resizes the window as
    // it arrives, and may move it; so the size is set once it is there, and the place again.
    move_page()?;
    window.set_size(PhysicalSize::new(size.0.max(1), size.1.max(1)))?;
    move_page()
}

/// Hides the panel. It stays loaded, to open at once the next time.
pub fn hide_panel<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(PANEL_WINDOW)
        && window.hide().is_err()
    {
        trama_core::diagnostic!("WARN", "cannot hide the panel of the notification area");
    }
}

/// The panel lost the focus: it closes, as a menu does. Hidden already (Esc, an entry), it
/// is not a click away from it, and the next click on the icon opens it.
pub fn panel_lost_focus<R: Runtime>(app: &AppHandle<R>) {
    if visible_window(app).is_none() {
        return;
    }
    #[cfg(any(windows, test))]
    if let Some(panel) = app.try_state::<Panel>() {
        lock(&panel.toggle).blurred(Instant::now());
    }
    hide_panel(app);
}

/// What the panel shows now: for the page when it loads, before the first change.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn tray_panel_state(panel: State<'_, Panel>) -> TrayPanelState {
    lock(&panel.shown).clone()
}

/// The page says how tall its content is, in CSS pixels: the window takes that height,
/// in place if it is open. The first time is also the sign that the page has drawn: from
/// then on a left click on the icon opens the panel, not the system's menu.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn fit_tray_panel<R: Runtime>(app: AppHandle<R>, panel: State<'_, Panel>, height: f64) {
    if !height.is_finite() || height <= 0.0 {
        return;
    }
    let first = lock(&panel.height).replace(height).is_none();
    #[cfg(windows)]
    if first
        && let Some(icon) = app.tray_by_id(super::TRAY_ID)
        && icon.set_show_menu_on_left_click(false).is_err()
    {
        trama_core::diagnostic!("WARN", "the icon still opens its menu with a left click");
    }
    #[cfg(not(windows))]
    let _ = first;
    if let Some(window) = visible_window(&app)
        && arrange(&app, &window, &panel).is_err()
    {
        trama_core::diagnostic!("WARN", "cannot resize the panel of the notification area");
    }
}

/// Closes the panel: Esc.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn close_tray_panel<R: Runtime>(app: AppHandle<R>) {
    hide_panel(&app);
}

/// Runs an entry of the panel, as its entry of the menu does, and closes the panel.
///
/// Recording keeps it: a start brings the recording window in front, which closes the
/// panel by taking the focus, and after a stop it shows the meeting being processed.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn run_tray_panel_entry<R: Runtime>(
    app: AppHandle<R>,
    entry: TrayPanelEntry,
) -> CommandResult<()> {
    let command = entry.command()?;
    if command != Command::Record {
        hide_panel(&app);
    }
    super::run(&app, command);
    Ok(())
}

/// Hands the panel what the menu shows now, if it changed. Called by the worker of the
/// menu bar item, which may wait for the library: never from the main thread.
#[cfg(windows)]
pub(super) fn publish<R: Runtime>(app: &AppHandle<R>, model: &super::Model) {
    use tauri::Emitter;
    let Some(panel) = app.try_state::<Panel>() else {
        return;
    };
    let state = state_of(model);
    {
        let mut shown = lock(&panel.shown);
        if *shown == state {
            return;
        }
        *shown = state.clone();
    }
    // A page still loading asks for it when it is ready (`tray_panel_state`).
    if app.get_webview_window(PANEL_WINDOW).is_some()
        && app.emit_to(PANEL_WINDOW, PANEL_STATE_EVENT, state).is_err()
    {
        trama_core::diagnostic!("WARN", "cannot update the panel of the notification area");
    }
}

/// Makes the panel's window, hidden. From a thread of its own: making a window waits for
/// the main thread, which is still starting the app. Without the window the icon keeps
/// opening its menu with either button, so a failure is logged and the app starts.
#[cfg(windows)]
pub(super) fn start<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let made = std::thread::Builder::new()
        .name("trama-tray-panel".into())
        .spawn(move || {
            if create(&handle).is_err() {
                trama_core::diagnostic!("WARN", "cannot make the panel of the notification area");
            }
        });
    if made.is_err() {
        trama_core::diagnostic!("WARN", "cannot start the thread that makes the panel");
    }
}

#[cfg(windows)]
fn create<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    use tauri::{WebviewUrl, WebviewWindowBuilder};
    // The page gives the window its title, in the interface language.
    WebviewWindowBuilder::new(app, PANEL_WINDOW, WebviewUrl::App("index.html".into()))
        .title(&app.package_info().name)
        .inner_size(WIDTH, DEFAULT_HEIGHT)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        // Opaque, with the shadow and the round corners Windows 11 gives a window.
        .shadow(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .focused(false)
        .build()?;
    Ok(())
}

/// Shows the panel by the icon and gives it the focus.
#[cfg(windows)]
fn show<R: Runtime>(app: &AppHandle<R>, panel: &Panel, icon: Option<Area>) {
    use tauri::Emitter;
    let Some(window) = app.get_webview_window(PANEL_WINDOW) else {
        return;
    };
    *lock(&panel.icon) = icon;
    let shown = arrange(app, &window, panel)
        .and_then(|()| window.show())
        .and_then(|()| window.set_focus());
    if shown.is_err() {
        trama_core::diagnostic!("WARN", "cannot show the panel of the notification area");
    }
    if app.emit_to(PANEL_WINDOW, PANEL_OPENED_EVENT, ()).is_err() {
        trama_core::diagnostic!("WARN", "cannot tell the panel it opened");
    }
}

/// A click on the icon: the left button opens the panel, or closes it if it is open. The
/// right button is left to the system's menu.
#[cfg(windows)]
pub(super) fn on_icon_event<R: Runtime>(app: &AppHandle<R>, event: &tauri::tray::TrayIconEvent) {
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
    // The pointer moving over the icon is an event too: only the left button matters. A
    // press has no place to open at; a release says where the icon is.
    let released_at = match event {
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Down,
            ..
        }
        | TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        } => None,
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            rect,
            ..
        } => Some(rect),
        _ => return,
    };
    let Some(panel) = app.try_state::<Panel>() else {
        return;
    };
    // Until the page has drawn, the left click opens the menu (see `fit_tray_panel`).
    if !panel.ready() {
        return;
    }
    let visible = visible_window(app).is_some();
    let Some(rect) = released_at else {
        lock(&panel.toggle).pressed(visible, Instant::now());
        return;
    };
    let opens = lock(&panel.toggle).released(visible);
    if !opens {
        hide_panel(app);
        return;
    }
    // Read again what it shows: the list of meetings is as fresh as the click.
    super::refresh(app);
    // Windows says where the icon is in physical pixels: no scale applies.
    let position = rect.position.to_physical::<i32>(1.0);
    let size = rect.size.to_physical::<i32>(1.0);
    let icon = Area {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    };
    show(app, &panel, Some(icon));
}

#[cfg(test)]
mod tests;
