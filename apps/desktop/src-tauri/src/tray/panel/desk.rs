//! Where the panel goes: the arithmetic of the screens, the icon and the pointer, with no
//! window in it, so that the tests run on one system hold the placement of the other.

/// Width of the panel, in logical pixels.
pub(super) const WIDTH: f64 = 320.0;

/// Height of the panel until its page has said how tall its content is.
pub(super) const DEFAULT_HEIGHT: f64 = 420.0;

/// The panel is never shorter than this, whatever the page says.
const MIN_HEIGHT: f64 = 120.0;

/// Room left between the panel and the edges of the work area, in logical pixels.
const MARGIN: f64 = 12.0;

/// A rectangle of the screen, in the units of the [`Desk`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Area {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) width: i32,
    pub(super) height: i32,
}

impl Area {
    pub(super) fn centre(self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }

    pub(super) fn contains(self, (x, y): (i32, i32)) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }

    /// The rectangle with every length divided by `scale`.
    fn divided(self, scale: f64) -> Area {
        // Well inside an i32: a screen is a few thousand pixels.
        let part = |length: i32| (f64::from(length) / scale).round() as i32;
        Area {
            x: part(self.x),
            y: part(self.y),
            width: part(self.width),
            height: part(self.height),
        }
    }
}

/// Where the icon is and how the screen is measured: what differs between the two systems
/// that have the panel. Everything that places the panel takes one, so the tests run on
/// one system hold the arithmetic of the other.
///
/// - **The taskbar of Windows.** The icon is in the notification area and the panel opens
///   above it. Windows are placed in physical pixels, which are the same on every screen,
///   and that is how Windows says where the icon and the pointer are.
/// - **The menu bar of macOS.** The icon is at the top of the screen and the panel opens
///   below it. Windows are placed in points, which are the same on every screen. What
///   Tauri calls the physical pixels of a screen are its points times its own scale; the
///   place of the icon is in points times the scale of the screen it is on, and the
///   pointer in points times the scale of the main screen. Each is divided back. (Read in
///   tao 0.38, tray-icon 0.27 and tauri-runtime-wry 2.13: check it again when they move.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Desk {
    Taskbar,
    MenuBar,
}

/// The one this build runs on.
pub(super) const DESK: Desk = if cfg!(target_os = "macos") {
    Desk::MenuBar
} else {
    Desk::Taskbar
};

/// A screen, in the units of the [`Desk`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Screen {
    /// All of it, with the taskbar or the menu bar.
    pub(super) frame: Area,
    /// What the taskbar, the menu bar and the Dock leave to the windows.
    pub(super) work: Area,
    /// Physical pixels per logical one.
    scale: f64,
}

impl Desk {
    /// A screen from what Tauri says of it, `frame` and `work` in what Tauri calls its
    /// physical pixels.
    pub(super) fn screen(self, frame: Area, work: Area, scale: f64) -> Screen {
        match self {
            Desk::Taskbar => Screen { frame, work, scale },
            Desk::MenuBar => Screen {
                frame: frame.divided(scale),
                work: work.divided(scale),
                scale,
            },
        }
    }

    /// How many units a logical pixel is on `screen`.
    fn unit(self, screen: &Screen) -> f64 {
        match self {
            Desk::Taskbar => screen.scale,
            Desk::MenuBar => 1.0,
        }
    }

    /// Where the icon is if it is on `screen`, from the rectangle the system gave for it.
    #[cfg(any(windows, target_os = "macos", test))]
    fn icon_on(self, given: Area, screen: &Screen) -> Area {
        match self {
            Desk::Taskbar => given,
            Desk::MenuBar => given.divided(screen.scale),
        }
    }

    /// Where the pointer is, from where Tauri says it is; `main` is the scale of the main
    /// screen.
    #[cfg(any(windows, target_os = "macos", test))]
    pub(super) fn pointer(self, given: (f64, f64), main: f64) -> (i32, i32) {
        let scale = match self {
            Desk::Taskbar => 1.0,
            Desk::MenuBar => main,
        };
        let part = |length: f64| (length / scale).round() as i32;
        (part(given.0), part(given.1))
    }

    /// Where the panel opens when nobody said where the icon is: the corner of the work
    /// area the icons are in.
    pub(super) fn corner(self, work: Area) -> Area {
        let y = match self {
            Desk::Taskbar => work.y + work.height,
            Desk::MenuBar => work.y,
        };
        Area {
            x: work.x + work.width,
            y,
            width: 0,
            height: 0,
        }
    }
}

/// Where the icon is, in the units of the desk, from the rectangle the system gave for it;
/// `None` when it is on none of the screens.
///
/// On macOS the same numbers can be an icon on two screens of different scales (a point of
/// a Retina screen, and the point twice as far on a plain one beside it). The click was
/// where the pointer is: its screen wins.
#[cfg(any(windows, target_os = "macos", test))]
pub(super) fn locate(
    desk: Desk,
    given: Area,
    pointer: Option<(i32, i32)>,
    screens: &[Screen],
) -> Option<Area> {
    let mut found = screens.iter().filter_map(|screen| {
        let icon = desk.icon_on(given, screen);
        screen
            .frame
            .contains(icon.centre())
            .then_some((screen, icon))
    });
    let first = found.next()?;
    let under_pointer = pointer.and_then(|at| {
        std::iter::once(first)
            .chain(found)
            .find(|(screen, _)| screen.frame.contains(at))
    });
    Some(under_pointer.unwrap_or(first).1)
}

/// Where the panel goes: its top left corner, in the units of the desk. Centred on the
/// icon, above it over a taskbar and below it under a menu bar, then moved as little as it
/// takes to be inside the work area with `margin` around it.
///
/// The taskbar is outside the work area, so this puts the panel next to it on whichever
/// edge it is: with the taskbar at the bottom the panel ends `margin` above it, at the top
/// it starts `margin` below it, and on a side it sits beside it, ending above the icon. An
/// icon inside the work area (the overflow of hidden icons, a taskbar that hides itself)
/// has the panel right above it. The menu bar is outside the work area too, and the panel
/// starts `margin` below it; a menu bar that hides itself leaves the icon inside the work
/// area, with the panel right below it. A panel larger than the work area keeps its top
/// left corner inside.
fn place(desk: Desk, icon: Area, work: Area, size: (i32, i32), margin: i32) -> (i32, i32) {
    let (width, height) = size;
    // The lowest value wins when the two cross (a panel that does not fit).
    let within = |value: i32, low: i32, high: i32| value.min(high).max(low);
    let x = within(
        icon.x + icon.width / 2 - width / 2,
        work.x + margin,
        work.x + work.width - width - margin,
    );
    let by_the_icon = match desk {
        Desk::Taskbar => icon.y - margin - height,
        Desk::MenuBar => icon.y + icon.height + margin,
    };
    let y = within(
        by_the_icon,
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

/// The panel on `screen`, by `icon`: where it goes and how large it is, in the units of
/// the desk, for a page whose content is `content` logical pixels tall.
pub(super) fn frame_on(desk: Desk, screen: &Screen, icon: Area, content: Option<f64>) -> Area {
    let unit = desk.unit(screen);
    let height = height_for(content, f64::from(screen.work.height) / unit);
    // Well inside an i32: a screen is a few thousand pixels. The height is rounded up: a
    // window a fraction of a pixel shorter than its content would scroll.
    let units = |logical: f64| (logical * unit).round() as i32;
    let (width, height) = (units(WIDTH), (height * unit).ceil() as i32);
    let (x, y) = place(desk, icon, screen.work, (width, height), units(MARGIN));
    Area {
        x,
        y,
        width,
        height,
    }
}

#[cfg(test)]
mod tests;
