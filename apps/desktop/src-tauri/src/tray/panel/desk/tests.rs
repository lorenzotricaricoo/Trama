//! Tests of where the panel goes, by the taskbar of Windows and under the menu bar of macOS.

use super::*;

/// A 1920×1080 screen with a 48 px taskbar on `edge`.
fn work(edge: &str) -> Area {
    match edge {
        "bottom" => area(0, 0, 1920, 1032),
        "top" => area(0, 48, 1920, 1032),
        "left" => area(48, 0, 1872, 1080),
        "right" => area(0, 0, 1872, 1080),
        _ => area(0, 0, 1920, 1080),
    }
}

fn area(x: i32, y: i32, width: i32, height: i32) -> Area {
    Area {
        x,
        y,
        width,
        height,
    }
}

const SIZE: (i32, i32) = (320, 400);
const GAP: i32 = 12;

/// Whether the panel at `at` is inside `work`, with the margin around it.
fn inside(at: (i32, i32), work: Area) -> bool {
    at.0 >= work.x + GAP
        && at.1 >= work.y + GAP
        && at.0 + SIZE.0 <= work.x + work.width - GAP
        && at.1 + SIZE.1 <= work.y + work.height - GAP
}

#[test]
fn the_panel_sits_above_the_icon_over_a_taskbar_at_the_bottom() {
    let icon = area(1700, 1044, 24, 24);
    let at = place(Desk::Taskbar, icon, work("bottom"), SIZE, GAP);
    // Centred on the icon, ending a margin above the taskbar.
    assert_eq!(at, (1712 - 160, 1032 - 12 - 400));
    assert!(inside(at, work("bottom")));
}

#[test]
fn the_panel_stays_on_screen_when_the_icon_is_near_the_corner() {
    // The last icon before the clock, at the right end of the taskbar.
    let icon = area(1880, 1044, 24, 24);
    let at = place(Desk::Taskbar, icon, work("bottom"), SIZE, GAP);
    assert_eq!(at, (1920 - 12 - 320, 1032 - 12 - 400));
    assert!(inside(at, work("bottom")));
}

#[test]
fn the_panel_is_next_to_the_taskbar_on_any_edge() {
    // At the top: below the taskbar, under the icon.
    let at = place(
        Desk::Taskbar,
        area(1700, 12, 24, 24),
        work("top"),
        SIZE,
        GAP,
    );
    assert_eq!(at, (1712 - 160, 48 + 12));
    assert!(inside(at, work("top")));
    // On the left: beside it, ending above the icon.
    let at = place(
        Desk::Taskbar,
        area(12, 900, 24, 24),
        work("left"),
        SIZE,
        GAP,
    );
    assert_eq!(at, (48 + 12, 900 - 12 - 400));
    assert!(inside(at, work("left")));
    // On the right, with the icon near the top: beside it, as high as it fits.
    let at = place(
        Desk::Taskbar,
        area(1884, 100, 24, 24),
        work("right"),
        SIZE,
        GAP,
    );
    assert_eq!(at, (1872 - 12 - 320, 12));
    assert!(inside(at, work("right")));
}

#[test]
fn the_panel_is_right_above_an_icon_inside_the_work_area() {
    // In the overflow of hidden icons, which opens above the taskbar.
    let icon = area(1600, 940, 24, 24);
    let at = place(Desk::Taskbar, icon, work("bottom"), SIZE, GAP);
    assert_eq!(at, (1612 - 160, 940 - 12 - 400));
    assert!(inside(at, work("bottom")));
}

#[test]
fn the_panel_follows_the_screen_the_icon_is_on() {
    // A second screen to the left of the main one, at 150%: its own work area, and a
    // panel of 320×400 logical pixels there.
    let work = area(-2880, 0, 2880, 1728);
    let size = (480, 600);
    let at = place(Desk::Taskbar, area(-1200, 1740, 36, 36), work, size, 18);
    assert_eq!(at, (-1182 - 240, 1728 - 18 - 600));
    // Near the edge the two screens share, it stays on the icon's.
    let at = place(Desk::Taskbar, area(-200, 1740, 36, 36), work, size, 18);
    assert_eq!(at, (-18 - 480, 1728 - 18 - 600));
}

#[test]
fn a_panel_too_large_for_the_screen_keeps_its_top_left_corner_inside() {
    let small = area(0, 0, 300, 200);
    let at = place(Desk::Taskbar, area(280, 210, 16, 16), small, SIZE, GAP);
    assert_eq!(at, (12, 12));
}

#[test]
fn the_height_is_the_content_within_what_the_screen_can_show() {
    // Until the page says it.
    assert_eq!(height_for(None, 1032.0), DEFAULT_HEIGHT);
    assert_eq!(height_for(Some(356.0), 1032.0), 356.0);
    // A long list on a small screen: the page scrolls.
    assert_eq!(height_for(Some(900.0), 720.0), 720.0 - 2.0 * MARGIN);
    // Never a sliver, whatever the page says.
    assert_eq!(height_for(Some(3.0), 1032.0), MIN_HEIGHT);
    assert_eq!(height_for(Some(900.0), 60.0), MIN_HEIGHT);
}

#[test]
fn on_windows_the_icon_and_the_pointer_are_taken_as_they_are_given() {
    let screens = [
        Desk::Taskbar.screen(area(0, 0, 1920, 1080), work("bottom"), 1.0),
        // A second screen to the left, at 150%.
        Desk::Taskbar.screen(area(-2880, 0, 2880, 1800), area(-2880, 0, 2880, 1728), 1.5),
    ];
    // Pixels stay pixels, whatever the scale.
    assert_eq!(screens[1].frame, area(-2880, 0, 2880, 1800));
    assert_eq!(Desk::Taskbar.unit(&screens[1]), 1.5);
    let given = area(-1200, 1740, 36, 36);
    let pointer = Desk::Taskbar.pointer((-1190.4, 1750.5), 1.5);
    assert_eq!(pointer, (-1190, 1751));
    assert_eq!(
        locate(Desk::Taskbar, given, Some(pointer), &screens),
        Some(given)
    );
    // 320×400 logical pixels there, above the icon.
    let at = frame_on(Desk::Taskbar, &screens[1], given, Some(400.0));
    assert_eq!(at, area(-1182 - 240, 1728 - 18 - 600, 480, 600));
}

/// The screen of a laptop as Tauri describes it on macOS: 1512×982 points at two pixels a
/// point, with a menu bar of 32 points and a Dock of 70.
fn retina() -> Screen {
    Desk::MenuBar.screen(area(0, 0, 3024, 1964), area(0, 64, 3024, 1760), 2.0)
}

/// A 1920×1080 display to its right, at one pixel a point, with a menu bar of 24 points
/// and no Dock.
fn plain_on_the_right() -> Screen {
    Desk::MenuBar.screen(area(1512, 0, 1920, 1080), area(1512, 24, 1920, 1056), 1.0)
}

#[test]
fn a_screen_of_macos_is_measured_in_points() {
    let screen = retina();
    assert_eq!(screen.frame, area(0, 0, 1512, 982));
    assert_eq!(screen.work, area(0, 32, 1512, 880));
    assert_eq!(Desk::MenuBar.unit(&screen), 1.0);
    // One pixel a point changes nothing.
    assert_eq!(plain_on_the_right().frame, area(1512, 0, 1920, 1080));
    assert_eq!(plain_on_the_right().work, area(1512, 24, 1920, 1056));
}

#[test]
fn the_panel_opens_under_the_icon_below_the_menu_bar() {
    let screen = retina();
    // 30×32 points at 1200 from the left, as macOS gives it: times the scale of its screen.
    let given = area(2400, 0, 60, 64);
    let icon = locate(Desk::MenuBar, given, None, &[screen]).unwrap();
    assert_eq!(icon, area(1200, 0, 30, 32));
    // 320 points wide whatever the scale, centred on the icon, a margin under the menu
    // bar.
    let at = frame_on(Desk::MenuBar, &screen, icon, Some(356.0));
    assert_eq!(at, area(1215 - 160, 32 + 12, 320, 356));
}

#[test]
fn the_panel_stays_on_screen_under_an_icon_near_the_right_edge() {
    let screen = retina();
    let icon = locate(Desk::MenuBar, area(2940, 0, 60, 64), None, &[screen]).unwrap();
    assert_eq!(icon, area(1470, 0, 30, 32));
    let at = frame_on(Desk::MenuBar, &screen, icon, Some(356.0));
    assert_eq!(at, area(1512 - 12 - 320, 32 + 12, 320, 356));
}

#[test]
fn on_screens_of_two_scales_the_pointer_says_which_has_the_icon() {
    let screens = [retina(), plain_on_the_right()];
    // 30×24 points at 2400 on the plain screen: the same numbers as 15×12 points at 1200
    // on the other, which doubles them.
    let given = area(2400, 0, 30, 24);
    // Tauri says where the pointer is in points times the scale of the main screen.
    let on_the_plain = Desk::MenuBar.pointer((4830.0, 20.0), 2.0);
    assert_eq!(on_the_plain, (2415, 10));
    let icon = locate(Desk::MenuBar, given, Some(on_the_plain), &screens).unwrap();
    assert_eq!(icon, area(2400, 0, 30, 24));
    // Under that screen's own menu bar.
    let at = frame_on(Desk::MenuBar, &screens[1], icon, Some(356.0));
    assert_eq!(at, area(2415 - 160, 24 + 12, 320, 356));

    let on_the_retina = Desk::MenuBar.pointer((2414.0, 12.0), 2.0);
    assert_eq!(
        locate(Desk::MenuBar, given, Some(on_the_retina), &screens),
        Some(area(1200, 0, 15, 12))
    );
    // A pointer that cannot be read, or on neither: the first screen that can have it.
    assert_eq!(
        locate(Desk::MenuBar, given, None, &screens),
        Some(area(1200, 0, 15, 12))
    );
    assert_eq!(
        locate(Desk::MenuBar, given, Some((9000, 9000)), &screens),
        Some(area(1200, 0, 15, 12))
    );
}

#[test]
fn a_screen_to_the_left_or_above_has_the_icon_at_places_below_zero() {
    // A plain display to the left of the main one.
    let left = Desk::MenuBar.screen(area(-1920, 0, 1920, 1080), area(-1920, 24, 1920, 1056), 1.0);
    let given = area(-300, 0, 30, 24);
    let icon = locate(Desk::MenuBar, given, None, &[retina(), left]).unwrap();
    assert_eq!(icon, area(-300, 0, 30, 24));
    let at = frame_on(Desk::MenuBar, &left, icon, Some(356.0));
    assert_eq!(at, area(-285 - 160, 24 + 12, 320, 356));

    // A second Retina display above the main one.
    let above = Desk::MenuBar.screen(area(0, -1964, 3024, 1964), area(0, -1900, 3024, 1900), 2.0);
    assert_eq!(above.work, area(0, -950, 1512, 950));
    let given = area(2400, -1964, 60, 64);
    let icon = locate(Desk::MenuBar, given, None, &[retina(), above]).unwrap();
    assert_eq!(icon, area(1200, -982, 30, 32));
    let at = frame_on(Desk::MenuBar, &above, icon, Some(356.0));
    assert_eq!(at, area(1215 - 160, -950 + 12, 320, 356));
}

#[test]
fn under_a_menu_bar_that_hides_itself_the_panel_is_right_below_the_icon() {
    // The menu bar takes nothing from the work area: it comes down over the windows, and
    // the icon with it.
    let screen = Desk::MenuBar.screen(area(0, 0, 3024, 1964), area(0, 0, 3024, 1824), 2.0);
    let icon = locate(Desk::MenuBar, area(2400, 0, 60, 64), None, &[screen]).unwrap();
    let at = frame_on(Desk::MenuBar, &screen, icon, Some(356.0));
    assert_eq!(at, area(1215 - 160, 32 + 12, 320, 356));
}

#[test]
fn a_long_list_fills_the_screen_under_the_menu_bar_and_no_more() {
    let screen = retina();
    let icon = area(1200, 0, 30, 32);
    let at = frame_on(Desk::MenuBar, &screen, icon, Some(2000.0));
    // A margin under the menu bar, a margin above the Dock: the page scrolls.
    assert_eq!(at, area(1215 - 160, 32 + 12, 320, 880 - 24));
    assert_eq!(at.y + at.height, 982 - 70 - 12);
}

#[test]
fn an_icon_on_no_screen_has_the_panel_in_the_corner_of_the_icons() {
    let screen = retina();
    let nowhere = area(9000, 0, 60, 64);
    assert_eq!(locate(Desk::MenuBar, nowhere, None, &[screen]), None);
    // The top right, under the menu bar, at the height of a page not measured yet.
    let corner = Desk::MenuBar.corner(screen.work);
    let at = frame_on(Desk::MenuBar, &screen, corner, None);
    assert_eq!(at, area(1512 - 12 - 320, 32 + 12, 320, 420));

    // On Windows the bottom right, above the taskbar, in the pixels of a screen at 150%.
    let screen = Desk::Taskbar.screen(area(0, 0, 1920, 1080), work("bottom"), 1.5);
    let nowhere = area(5000, 1044, 24, 24);
    let pointer = Some((5012, 1056));
    assert_eq!(locate(Desk::Taskbar, nowhere, pointer, &[screen]), None);
    let corner = Desk::Taskbar.corner(screen.work);
    let at = frame_on(Desk::Taskbar, &screen, corner, None);
    assert_eq!(at, area(1920 - 18 - 480, 1032 - 18 - 630, 480, 630));
}
