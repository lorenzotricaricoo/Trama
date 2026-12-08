//! The panel of the icon in the notification area of Windows (#416) and in the menu bar of
//! macOS (#418): a small window drawn by Trama, which a left click on the icon opens next
//! to it in the place of the system's menu. It shows what the menu shows (`entries` in
//! `tray.rs`) with the look of the app: the record button, a real progress bar under a
//! meeting being transcribed, the latest meetings, then Open, Settings and Quit.
//!
//! - **One window, made once.** It is made hidden when the icon is installed, on the same
//!   page as the other windows (`src/tray/TrayPanel.tsx`), so a click shows it at once. It
//!   is opaque, with the shadow and the round corners of the system (see [`create`]).
//! - **The shell shows it, the page says how tall it is.** The page measures its content
//!   and says so ([`fit_tray_panel`]); the window takes that height and sits by the icon,
//!   above it on Windows and below it on macOS, inside the work area of the icon's screen
//!   (`desk.rs`).
//! - **The menu is never lost.** Until the page has drawn once the left click still opens
//!   the system's menu, so a page that did not load leaves no dead click; the right click
//!   always opens the menu, with Quit (on macOS a click with Control held too).
//! - **It closes like a menu**: when it loses the focus, with Esc ([`close_tray_panel`]),
//!   after an entry that leaves it, and with a second click on the icon ([`Toggle`]).
//! - **It is as fresh as the menu.** The worker of the menu bar item hands it what the menu
//!   shows after every change it follows ([`publish`]), open or not.
//!
//! The two systems share all of it but where the icon is and how the screen is measured
//! ([`Desk`]), the frame of the window ([`create`]) and, on macOS, who has the keyboard
//! once the panel is closed (`macos.rs`, the only code here that Windows does not build).
//! Linux keeps the system's menu: there the window is never made, and the commands below
//! find nothing to act on.

use std::sync::{Mutex, MutexGuard, PoisonError};
#[cfg(any(windows, target_os = "macos", test))]
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, Monitor, PhysicalPosition, PhysicalSize,
    Runtime, State, WebviewWindow,
};
use trama_core::storage::Timestamp;

use super::Command;
use crate::command::{CommandResult, parse_id};

mod desk;
#[cfg(target_os = "macos")]
mod macos;

use desk::{Area, DESK, Desk, Screen, frame_on};
#[cfg(any(windows, target_os = "macos"))]
use desk::{DEFAULT_HEIGHT, WIDTH, locate};

/// Label of the panel's window; the frontend picks the panel view from it.
pub const PANEL_WINDOW: &str = "tray";

/// Sent to the panel when what it shows changed. The payload is a [`TrayPanelState`].
#[cfg(any(windows, target_os = "macos"))]
const PANEL_STATE_EVENT: &str = "tray-panel-state";

/// Sent to the panel each time it is shown: it takes the focus and reads the appearance
/// again, which may have changed in Settings since.
#[cfg(any(windows, target_os = "macos"))]
const PANEL_OPENED_EVENT: &str = "tray-panel-opened";

/// A press on the icon this soon after the panel lost the focus is the press that took it:
/// the click closes the panel. Longer than a press takes to arrive, shorter than a person
/// takes to click elsewhere and come back to the icon.
#[cfg(any(windows, target_os = "macos", test))]
const PRESS_AFTER_BLUR: Duration = Duration::from_millis(250);

/// What a meeting being processed is doing, as the page reads it.
#[cfg(any(windows, target_os = "macos", test))]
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

/// What the panel of the icon shows: what the menu shows. The recording and its clock come
/// from the recording's own events, as in the other windows.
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
#[cfg(any(windows, target_os = "macos", test))]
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

/// Tells the click that opens the panel from the one that closes it.
///
/// On Windows a click on the icon while the panel is open first takes the focus from it,
/// which hides it, and only then arrives: its release alone would find the panel closed
/// and open it again. So the press records whether it found the panel open, or hidden a
/// moment before by the loss of focus, and the release follows the press. On macOS the
/// click leaves the focus where it is: the press finds the panel open, and closes it.
///
/// Windows says a double click with an event of its own for the second press (#424). The
/// first click opened the panel, so the second must not close it: its release leaves the
/// panel open, shown again if that press took the focus from it. macOS says two clicks.
#[cfg(any(windows, target_os = "macos", test))]
#[derive(Debug, Default)]
struct Toggle {
    /// When the panel last hid because it lost the focus.
    blurred_at: Option<Instant>,
    /// The press of the click under way found the panel open.
    closing: bool,
    /// The press of the click under way is the second of a double click.
    again: bool,
}

/// What a click on the icon does to the panel, known when the button comes up.
#[cfg(any(windows, target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Click {
    Opens,
    Closes,
    /// The panel stays as it is: open.
    Keeps,
}

#[cfg(any(windows, target_os = "macos", test))]
impl Toggle {
    /// The panel hid because it lost the focus.
    fn blurred(&mut self, now: Instant) {
        self.blurred_at = Some(now);
    }

    /// The button went down on the icon.
    fn pressed(&mut self, visible: bool, now: Instant) {
        let just_hidden = self
            .blurred_at
            .is_some_and(|at| now.saturating_duration_since(at) <= PRESS_AFTER_BLUR);
        self.closing = visible || just_hidden;
        self.again = false;
    }

    /// The button went down for the second time of a double click.
    fn pressed_again(&mut self) {
        self.closing = false;
        self.again = true;
    }

    /// The button came up: what the click does to the panel.
    fn released(&mut self, visible: bool) -> Click {
        let closing = std::mem::take(&mut self.closing);
        let again = std::mem::take(&mut self.again);
        match (again, closing, visible) {
            (true, _, true) => Click::Keeps,
            (true, _, false) | (false, false, false) => Click::Opens,
            (false, ..) => Click::Closes,
        }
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
    /// Where the icon was when the panel was last opened, in the units of the desk, to
    /// place it again when its height changes while open; `None` when it was on none of
    /// the screens.
    icon: Mutex<Option<Area>>,
    #[cfg(any(windows, target_os = "macos", test))]
    toggle: Mutex<Toggle>,
    /// The app that had the keyboard when the panel opened: it gets it back when the
    /// panel closes with nothing chosen (see `macos.rs`).
    #[cfg(target_os = "macos")]
    front: Mutex<Option<macos::App>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Panel {
    /// Whether the page has drawn: it said how tall it is.
    #[cfg(any(windows, target_os = "macos"))]
    fn ready(&self) -> bool {
        lock(&self.height).is_some()
    }
}

/// The panel's window while it is on screen.
fn visible_window<R: Runtime>(app: &AppHandle<R>) -> Option<WebviewWindow<R>> {
    app.get_webview_window(PANEL_WINDOW)
        .filter(|window| window.is_visible().unwrap_or(false))
}

/// A screen of this build's desk, from what Tauri says of it.
fn screen_of(monitor: &Monitor) -> Screen {
    let pixels = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
    let (position, size, work) = (monitor.position(), monitor.size(), monitor.work_area());
    DESK.screen(
        Area {
            x: position.x,
            y: position.y,
            width: pixels(size.width),
            height: pixels(size.height),
        },
        Area {
            x: work.position.x,
            y: work.position.y,
            width: pixels(work.size.width),
            height: pixels(work.size.height),
        },
        monitor.scale_factor(),
    )
}

/// Sizes the panel for its content and puts it by the icon, on the icon's screen. When
/// the icon was on none of the screens it goes on the main one, in the corner the icons
/// are in.
fn arrange<R: Runtime>(
    app: &AppHandle<R>,
    window: &WebviewWindow<R>,
    panel: &Panel,
) -> tauri::Result<()> {
    let icon = *lock(&panel.icon);
    let by_the_icon = match icon {
        Some(icon) => app
            .available_monitors()?
            .iter()
            .map(screen_of)
            .find(|screen| screen.frame.contains(icon.centre()))
            .map(|screen| (screen, icon)),
        None => None,
    };
    let (screen, icon) = match by_the_icon {
        Some(found) => found,
        None => {
            let Some(main) = app.primary_monitor()? else {
                return Ok(());
            };
            let screen = screen_of(&main);
            (screen, DESK.corner(screen.work))
        }
    };
    let at = frame_on(DESK, &screen, icon, *lock(&panel.height));
    match DESK {
        // Points go to the window as logical pixels, which pass through no scale: said
        // as physical ones they would be divided by the scale of the screen the window
        // is on now, which may not be the icon's. The page fills the window, frame
        // included (see `create`), so the corner of the window is the corner of the page.
        Desk::MenuBar => {
            let corner = LogicalPosition::new(f64::from(at.x), f64::from(at.y));
            window.set_position(corner)?;
            window.set_size(LogicalSize::new(f64::from(at.width), f64::from(at.height)))?;
            window.set_position(corner)
        }
        Desk::Taskbar => {
            // A window is placed by the corner of its frame, which on Windows is outside
            // what is seen: a window without decorations keeps an invisible border. What
            // goes to the place is the corner of the page.
            let move_page = || -> tauri::Result<()> {
                let frame = window.outer_position()?;
                let page = window.inner_position()?;
                window.set_position(PhysicalPosition::new(
                    at.x - (page.x - frame.x),
                    at.y - (page.y - frame.y),
                ))
            };
            // The place, then the size: on a screen of another scale Windows resizes the
            // window as it arrives, and may move it; so the size is set once it is there,
            // and the place again.
            move_page()?;
            window.set_size(PhysicalSize::new(at.width.max(1), at.height.max(1)))?;
            move_page()
        }
    }
}

/// Hides the panel. It stays loaded, to open at once the next time.
pub fn hide_panel<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(PANEL_WINDOW)
        && window.hide().is_err()
    {
        trama_core::diagnostic!("WARN", "cannot hide the panel of the icon");
    }
}

/// Closes the panel with nothing chosen: Esc, a second click on the icon. On macOS the app
/// that had the keyboard before the panel gets it back: Trama took it to open the panel,
/// and may have no window to show for it.
fn dismiss<R: Runtime>(app: &AppHandle<R>) {
    hide_panel(app);
    #[cfg(target_os = "macos")]
    if let Some(panel) = app.try_state::<Panel>() {
        let front = lock(&panel.front).take();
        if let Some(front) = front {
            macos::give_back(&front);
        }
    }
}

/// The panel lost the focus: it closes, as a menu does. Hidden already (Esc, an entry), it
/// is not a click away from it, and the next click on the icon opens it.
pub fn panel_lost_focus<R: Runtime>(app: &AppHandle<R>) {
    if visible_window(app).is_none() {
        return;
    }
    #[cfg(any(windows, target_os = "macos", test))]
    if let Some(panel) = app.try_state::<Panel>() {
        lock(&panel.toggle).blurred(Instant::now());
        // Something else has the keyboard now: there is nobody to give it back to.
        #[cfg(target_os = "macos")]
        {
            *lock(&panel.front) = None;
        }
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
    #[cfg(any(windows, target_os = "macos"))]
    if first
        && let Some(icon) = app.tray_by_id(super::TRAY_ID)
        && icon.set_show_menu_on_left_click(false).is_err()
    {
        trama_core::diagnostic!("WARN", "the icon still opens its menu with a left click");
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = first;
    if let Some(window) = visible_window(&app)
        && arrange(&app, &window, &panel).is_err()
    {
        trama_core::diagnostic!("WARN", "cannot resize the panel of the icon");
    }
}

/// Closes the panel: Esc.
#[tauri::command]
#[cfg_attr(test, specta::specta)]
pub fn close_tray_panel<R: Runtime>(app: AppHandle<R>) {
    dismiss(&app);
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
#[cfg(any(windows, target_os = "macos"))]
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
        trama_core::diagnostic!("WARN", "cannot update the panel of the icon");
    }
}

/// Makes the panel's window, hidden. From a thread of its own: making a window waits for
/// the main thread, which is still starting the app. Without the window the icon keeps
/// opening its menu with either button, so a failure is logged and the app starts.
#[cfg(any(windows, target_os = "macos"))]
pub(super) fn start<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let made = std::thread::Builder::new()
        .name("trama-tray-panel".into())
        .spawn(move || {
            if create(&handle).is_err() {
                trama_core::diagnostic!("WARN", "cannot make the panel of the icon");
            }
        });
    if made.is_err() {
        trama_core::diagnostic!("WARN", "cannot start the thread that makes the panel");
    }
}

/// The window of the panel: opaque, with the shadow and the round corners of the system,
/// above the other windows and on every desktop.
///
/// On Windows 11 a window without its frame keeps both. On macOS it would be square, so
/// there the window keeps the frame and nothing is drawn in it: no title, a transparent
/// title bar that the page fills, and none of the three buttons, which macOS draws only
/// for a window that can be closed, minimized or resized.
#[cfg(any(windows, target_os = "macos"))]
fn create<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    use tauri::{WebviewUrl, WebviewWindowBuilder};
    let framed = cfg!(target_os = "macos");
    // The page gives the window its title, in the interface language.
    let window = WebviewWindowBuilder::new(app, PANEL_WINDOW, WebviewUrl::App("index.html".into()))
        .title(&app.package_info().name)
        .inner_size(WIDTH, DEFAULT_HEIGHT)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .closable(!framed)
        .decorations(framed)
        .shadow(true)
        .always_on_top(true)
        // On every desktop of macOS, so it opens on the one in front.
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .visible(false)
        .focused(false);
    #[cfg(target_os = "macos")]
    let window = window
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    window.build()?;
    Ok(())
}

/// Where the icon is, in the units of the desk, from the rectangle the system gave for it
/// at the click.
#[cfg(any(windows, target_os = "macos"))]
fn find_icon<R: Runtime>(app: &AppHandle<R>, given: Area) -> Option<Area> {
    let screens: Vec<Screen> = app
        .available_monitors()
        .ok()?
        .iter()
        .map(screen_of)
        .collect();
    let main = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|main| main.scale_factor());
    let pointer = app
        .cursor_position()
        .ok()
        .zip(main)
        .map(|(at, main)| DESK.pointer((at.x, at.y), main));
    locate(DESK, given, pointer, &screens)
}

/// Gives the keys to the page of a window that has the focus.
///
/// On macOS a window made hidden and unfocused does not hand them to its page by itself:
/// Esc and the arrows would go nowhere. On Windows the page follows its window, and asking
/// again takes the focus from the page for a moment, which closes the panel: nothing is
/// asked there.
#[cfg(any(windows, target_os = "macos"))]
fn focus_page<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    if !cfg!(target_os = "macos") {
        return Ok(());
    }
    let page: &tauri::Webview<R> = window.as_ref();
    page.set_focus()
}

/// Shows the panel by the icon, which the system says is at `given`, and gives it the
/// focus.
#[cfg(any(windows, target_os = "macos"))]
fn show<R: Runtime>(app: &AppHandle<R>, panel: &Panel, given: Area) {
    use tauri::Emitter;
    let Some(window) = app.get_webview_window(PANEL_WINDOW) else {
        return;
    };
    *lock(&panel.icon) = find_icon(app, given);
    // Before Trama takes the keyboard: who has it now (see `dismiss`).
    #[cfg(target_os = "macos")]
    {
        *lock(&panel.front) = macos::front_app();
    }
    let shown = arrange(app, &window, panel)
        .and_then(|()| window.show())
        .and_then(|()| window.set_focus())
        .and_then(|()| focus_page(&window));
    if shown.is_err() {
        trama_core::diagnostic!("WARN", "cannot show the panel of the icon");
    }
    if app.emit_to(PANEL_WINDOW, PANEL_OPENED_EVENT, ()).is_err() {
        trama_core::diagnostic!("WARN", "cannot tell the panel it opened");
    }
}

/// A click on the icon: the left button opens the panel, or closes it if it is open. The
/// right button is left to the system's menu, and the panel makes room for it.
#[cfg(any(windows, target_os = "macos"))]
pub(super) fn on_icon_event<R: Runtime>(app: &AppHandle<R>, event: &tauri::tray::TrayIconEvent) {
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
    /// What the pointer did on the icon.
    enum Did<'a> {
        Pressed,
        /// The second press of a double click, as Windows says it.
        PressedAgain,
        /// A release says where the icon is.
        Released(&'a tauri::Rect),
        /// The right button went down: the system's menu opens.
        AskedForTheMenu,
    }
    // The pointer moving over the icon is an event too: only the buttons matter.
    let did = match event {
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Down,
            ..
        } => Did::Pressed,
        TrayIconEvent::DoubleClick {
            button: MouseButton::Left,
            ..
        } => Did::PressedAgain,
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            rect,
            ..
        } => Did::Released(rect),
        TrayIconEvent::Click {
            button: MouseButton::Right,
            button_state: MouseButtonState::Down,
            ..
        } => Did::AskedForTheMenu,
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
    let rect = match did {
        Did::AskedForTheMenu => {
            if visible {
                hide_panel(app);
            }
            return;
        }
        Did::Pressed => {
            lock(&panel.toggle).pressed(visible, Instant::now());
            // On Windows the press took the focus from the panel, which closed it. On
            // macOS it did not, and a press with Control held opens the system's menu:
            // the panel closes here, and the release gives the keyboard back.
            if visible {
                hide_panel(app);
            }
            return;
        }
        Did::PressedAgain => {
            lock(&panel.toggle).pressed_again();
            return;
        }
        Did::Released(rect) => rect,
    };
    let click = lock(&panel.toggle).released(visible);
    match click {
        Click::Opens => {}
        Click::Closes => {
            dismiss(app);
            return;
        }
        Click::Keeps => return,
    }
    // Read again what it shows: the list of meetings is as fresh as the click.
    super::refresh(app);
    // As the system says it: its scale, if it has one, is taken out by `locate`.
    let position = rect.position.to_physical::<i32>(1.0);
    let size = rect.size.to_physical::<i32>(1.0);
    let given = Area {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    };
    show(app, &panel, given);
}

#[cfg(test)]
mod tests;
