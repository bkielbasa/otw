//! The taskbar's buttons alone: their layout at each scale, the grouping,
//! the pins as kept, the marks and the smooth icons (#1797).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::group::{self, Mark, Source, Window};
use super::layout::{self, Bar};
use super::pins::{self, Pin};
use crate::shell::panel::Scale;
use crate::win32::gfx::Rect;

const SCALES: [Scale; 3] = [Scale(100), Scale(125), Scale(150)];

fn bar(scale: Scale, centred: bool) -> Bar {
    let height = scale.px(crate::win32::user::TASKBAR_HEIGHT);
    Bar { screen_width: 1024, top: 700 - height, height, tray_left: 1024 - scale.px(120), scale, centred }
}

#[test]
fn buttons_are_squares_in_the_taskbar_at_every_scale() {
    for s in SCALES {
        let b = bar(s, true);
        let l = layout::layout(b, 4);
        for rect in std::iter::once(l.menu).chain(l.buttons.iter().copied()) {
            assert_eq!(rect.width(), rect.height(), "{s:?}");
            assert_eq!(rect.width(), s.px(layout::SIDE));
            assert!(rect.top >= b.top && rect.bottom <= b.top + b.height, "{s:?} {rect:?}");
            assert!(rect.right <= b.tray_left);
        }
        // One gap apart, the Menu button first.
        let all: Vec<Rect> = std::iter::once(l.menu).chain(l.buttons.iter().copied()).collect();
        for pair in all.windows(2) {
            assert_eq!(pair[1].left - pair[0].right, s.px(layout::GAP));
        }
        assert_eq!(l.chevron, None);
    }
}

#[test]
fn centred_buttons_sit_on_the_screens_middle_and_left_ones_at_its_edge() {
    for s in SCALES {
        for count in [0, 1, 3, 7] {
            let centred = layout::layout(bar(s, true), count);
            let first = centred.menu.left;
            let last = centred.buttons.last().map_or(centred.menu.right, |r| r.right);
            assert!(((first + last) / 2 - 512).abs() <= 1, "{s:?} {count}: {first}..{last}");
            let left = layout::layout(bar(s, false), count);
            assert_eq!(left.menu.left, s.px(layout::EDGE));
            assert_eq!(left.buttons.len(), count);
            // The same buttons, moved.
            for (a, b) in centred.buttons.iter().zip(&left.buttons) {
                assert_eq!((a.width(), a.top), (b.width(), b.top));
            }
        }
    }
}

#[test]
fn too_many_buttons_end_in_a_chevron_and_never_shrink() {
    for s in SCALES {
        let b = bar(s, true);
        let l = layout::layout(b, 200);
        let chevron = l.chevron.expect("a chevron");
        assert!(chevron.right <= b.tray_left - s.px(layout::EDGE));
        assert_eq!(chevron.width(), s.px(layout::SIDE));
        assert!(l.buttons.iter().all(|r| r.width() == s.px(layout::SIDE)));
        assert_eq!(l.hidden(200), 200 - l.buttons.len());
        // The most that fit without one: no chevron; one more: a chevron
        // in the last place.
        let places = l.buttons.len() + 2;
        assert!(layout::layout(b, places - 1).chevron.is_none());
        let more = layout::layout(b, places);
        assert_eq!((more.buttons.len(), more.chevron.is_some()), (places - 2, true));
    }
}

#[test]
fn hit_tests_find_the_rectangles_painted() {
    let l = layout::layout(bar(Scale(125), true), 3);
    for (index, rect) in l.buttons.iter().enumerate() {
        assert_eq!(l.button_at(rect.left, rect.top), Some(index));
        assert_eq!(l.button_at(rect.right - 1, rect.bottom - 1), Some(index));
    }
    // Between two buttons: none.
    assert_eq!(l.button_at(l.buttons[0].right, l.buttons[0].top + 2), None);
}

fn window(key: &str, title: &str, active: bool, index: usize) -> Window {
    Window { key: key.into(), name: group::name_of(key), title: title.into(), active, flashing: false, minimized: false, source: Source::Task(index) }
}

#[test]
fn windows_of_one_program_share_a_button_pinned_first_then_as_they_came() {
    let pins = vec![Pin::builtin(pins::EXPLORER).unwrap(), Pin::program("C:\\APPS\\EDIT.EXE", "C:\\APPS\\EDIT.EXE", "Edit")];
    let mut seen = Vec::new();
    let windows = vec![window("C:\\APPS\\FOX.EXE", "Tab 1", false, 0), window("C:\\APPS\\EDIT.EXE", "notes.txt", true, 1), window("C:\\APPS\\FOX.EXE", "Tab 2", false, 2)];
    let groups = group::groups(&pins, &windows, &mut seen);
    let keys: Vec<&str> = groups.iter().map(|g| g.key.as_str()).collect();
    assert_eq!(keys, [pins::EXPLORER, "C:\\APPS\\EDIT.EXE", "C:\\APPS\\FOX.EXE"]);
    assert_eq!(groups[2].windows.len(), 2);
    assert_eq!((groups[0].mark(), groups[1].mark(), groups[2].mark()), (Mark::None, Mark::Active, Mark::Running));
    // A new program comes last; one that ended leaves, the others stay
    // where they were.
    let windows = vec![window("C:\\APPS\\NEW.EXE", "New", false, 0), window("C:\\APPS\\FOX.EXE", "Tab 1", false, 1)];
    let keys: Vec<String> = group::groups(&pins, &windows, &mut seen).into_iter().map(|g| g.key).collect();
    assert_eq!(keys, [pins::EXPLORER, "C:\\APPS\\EDIT.EXE", "C:\\APPS\\FOX.EXE", "C:\\APPS\\NEW.EXE"]);
    assert_eq!(seen, ["C:\\APPS\\FOX.EXE", "C:\\APPS\\NEW.EXE"]);
}

#[test]
fn a_program_is_known_by_its_path_in_any_case_else_by_its_file_name() {
    assert_eq!(group::key_of("C:\\Program Files\\Fox\\fox.exe", "fox.exe"), "C:\\PROGRAM FILES\\FOX\\FOX.EXE");
    assert_eq!(group::key_of("", "notepad.exe"), "NOTEPAD.EXE");
    assert_eq!(group::name_of("C:\\Program Files\\Fox\\firefox.exe"), "Firefox");
    assert_eq!(group::name_of("NOTEPAD.EXE"), "NOTEPAD");
    assert_eq!(group::name_of("readme"), "Readme");
}

#[test]
fn marks_say_running_in_use_and_wants_attention() {
    let mut g = group::Group { key: "A".into(), name: "A".into(), pin: None, windows: vec![window("A", "one", false, 0)] };
    assert_eq!(g.mark(), Mark::Running);
    g.windows[0].flashing = true;
    assert_eq!(g.mark(), Mark::Attention);
    g.windows.push(window("A", "two", true, 1));
    assert_eq!(g.mark(), Mark::Active, "in use wins over a flash");
    g.windows.clear();
    assert_eq!(g.mark(), Mark::None);
    // The marks' bars: short and grey, long in the accent, long in the
    // flash's colour; under the icon, inside the button.
    let s = Scale(125);
    let rect = Rect::sized(100, 670, s.px(layout::SIDE), s.px(layout::SIDE));
    let icon = super::paint::icon_rect(rect, s);
    let (running, _) = super::paint::mark_rect(rect, Mark::Running, s).unwrap();
    let (active, colour) = super::paint::mark_rect(rect, Mark::Active, s).unwrap();
    assert!(running.width() < active.width());
    assert_eq!(colour, crate::win32::theme::accent());
    assert_eq!(super::paint::mark_rect(rect, Mark::Attention, s).unwrap().1, crate::win32::theme::taskbar_flash_line());
    assert!(super::paint::mark_rect(rect, Mark::None, s).is_none());
    assert!(active.top >= icon.bottom && active.bottom <= rect.bottom);
    assert_eq!(running.left + running.width() / 2, rect.left + rect.width() / 2);
}

#[test]
fn a_tip_names_the_one_window_or_the_program() {
    let mut g = group::Group { key: "K".into(), name: "Fox".into(), pin: None, windows: vec![window("K", "Home page", false, 0)] };
    assert_eq!(g.tip(), "Fox - Home page");
    g.windows.push(window("K", "Other", false, 1));
    assert_eq!(g.tip(), "Fox");
    g.windows.truncate(1);
    g.windows[0].title = "Fox".into();
    assert_eq!(g.tip(), "Fox");
}

#[test]
fn pins_are_kept_as_lines_and_read_back() {
    let list = vec![Pin::builtin(pins::SETTINGS).unwrap(), Pin::program("c:\\apps\\fox.exe", "C:\\Users\\a\\Fox.lnk", "Fox")];
    let text = pins::format(&list);
    assert_eq!(text, "shell:settings\t\tSettings\nC:\\APPS\\FOX.EXE\tC:\\Users\\a\\Fox.lnk\tFox");
    assert_eq!(pins::parse(&text), list);
    // Nonsense and repeats are left out.
    assert_eq!(pins::parse("\nshell:nothing\t\tX\nshell:settings\t\t\nshell:settings"), vec![Pin::builtin(pins::SETTINGS).unwrap()]);
    // Pinning again moves nothing; unpinning takes it out.
    let again = pins::with(list.clone(), &list[0], true);
    assert_eq!(again[1], list[0]);
    assert_eq!(pins::with(list.clone(), &list[1], false), vec![list[0].clone()]);
}

#[test]
fn the_defaults_are_explorer_the_app_center_and_settings() {
    let keys = |list: Vec<Pin>| list.into_iter().map(|p| p.key).collect::<Vec<_>>();
    let center = pins::APP_CENTER.to_uppercase();
    assert_eq!(keys(pins::defaults(pins::Place::Taskbar, true)), [pins::EXPLORER, center.as_str(), pins::SETTINGS]);
    assert_eq!(keys(pins::defaults(pins::Place::Taskbar, false)), [pins::EXPLORER, pins::SETTINGS]);
    assert_eq!(keys(pins::defaults(pins::Place::Menu, false)), [pins::EXPLORER, pins::SETTINGS, pins::TERMINAL, pins::TASK_MANAGER, pins::RUN, pins::HELP]);
}

#[test]
fn icons_made_smaller_are_averaged_and_larger_ones_stay_sharp() {
    use crate::shell::icons::Bitmap;
    // A 32-pixel icon: its left half red, a one-pixel black line down
    // its middle, its right half transparent.
    let pixels = (0..32 * 32).map(|i| match i % 32 { 15 | 16 => Some(0), x if x < 15 => Some(0xFF0000), _ => None }).collect();
    let icon = Bitmap { width: 32, height: 32, pixels };
    let small = super::paint::smooth(&icon, 16);
    let at = |x: i32| small.iter().find(|(y, dx, _)| *y == 0 && *dx == x).map(|(.., c)| *c);
    assert_eq!(at(0), Some(0xFF0000));
    // The column holding the line and red: half of each, averaged.
    assert_eq!(at(7), Some(0x800000));
    // (Half covered: shown; less: not.)
    assert_eq!(at(8), Some(0));
    assert_eq!(at(9), None);
    assert_eq!(small.iter().filter(|(y, ..)| *y == 0).count(), 9);
}

/// #2111: a window's icon with planes is drawn at the place and size a
/// bitmap is (a 16-pixel one in a 24-pixel place stays 16, centred; a
/// 32-pixel one at 24 averaged), each pixel what its planes draw over the
/// button: where the AND mask is 1 the button's colour XOR the icon's
/// (as DrawIconEx draws it, icon2081.c).
#[test]
fn window_icons_with_planes_draw_their_xor_pixels_over_the_button() {
    use crate::shell::icons::{Bitmap, Shown};
    use crate::win32::user::icon_planes::IconPlanes;
    const LIT: u32 = 0x12_3456;
    const BUTTON: u32 = 0x00_FF00;
    let icon = |side: i32| {
        let points = || (0..side * side).map(move |at| at % side);
        let image = Bitmap { width: side, height: side, pixels: points().map(|x| (x < side / 2).then_some(LIT)).collect() };
        let planes = IconPlanes { width: side, height: side, and: points().map(|x| x >= side / 2).collect(), image: vec![LIT; (side * side) as usize], alpha: false, premultiplied: false, mono: false, hot: None };
        Shown::with_planes(image, Some(std::sync::Arc::new(planes)))
    };
    let drawn = |shown: &Shown| {
        let mut surface = crate::win32::gfx::Surface::new(40, 40, 32);
        surface.pixels.iter_mut().for_each(|p| *p = BUTTON);
        let mut p = crate::win32::user::Painter { clip: crate::win32::gfx::Region::from_rect(surface.bounds()), surface: &mut surface, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
        super::paint::draw_shown(&mut p, shown, 8, 8, 24);
        move |x: i32, y: i32| surface.get(x, y).map(|p| p & 0xFF_FFFF)
    };
    // 16 in 24: at (12, 12), its own pixels.
    let at = drawn(&icon(16));
    assert_eq!([at(11, 12), at(12, 12), at(20, 12), at(27, 12), at(28, 12)], [Some(BUTTON), Some(LIT), Some(LIT ^ BUTTON), Some(LIT ^ BUTTON), Some(BUTTON)]);
    // 32 at 24: averaged, the XOR half too.
    let at = drawn(&icon(32));
    assert_eq!([at(8, 8), at(31, 8), at(32, 8)], [Some(LIT), Some(LIT ^ BUTTON), Some(BUTTON)]);
}

#[test]
fn the_bar_is_48_high_with_40_pixel_buttons_4_apart_and_24_pixel_icons_at_every_scale() {
    // (#1816: Windows 11's taskbar height at 96 DPI.)
    assert_eq!(crate::win32::user::TASKBAR_HEIGHT, 48);
    for (s, height, side, gap, icon) in [(Scale(100), 48, 40, 4, 24), (Scale(125), 60, 50, 5, 30), (Scale(150), 72, 60, 6, 36)] {
        let b = bar(s, true);
        assert_eq!(b.height, height);
        let l = layout::layout(b, 3);
        let all: Vec<Rect> = std::iter::once(l.menu).chain(l.buttons.iter().copied()).collect();
        for rect in &all {
            assert_eq!((rect.width(), rect.height()), (side, side), "{s:?}");
            // Centred in the bar's height.
            assert_eq!(rect.top - b.top, b.top + b.height - rect.bottom, "{s:?}");
            let at = super::paint::icon_rect(*rect, s);
            assert_eq!(at.width(), icon);
            assert!(at.left >= rect.left && at.right <= rect.right && at.top >= rect.top, "{s:?}");
            assert_eq!(at.left - rect.left, rect.right - at.right, "centred across");
        }
        for pair in all.windows(2) {
            assert_eq!(pair[1].left - pair[0].right, gap);
        }
        // The marks in proportion: 6 and 16 wide at 100 %, 3 high, 2 above
        // the button's bottom.
        let (running, _) = super::paint::mark_rect(all[1], Mark::Running, s).unwrap();
        let (active, _) = super::paint::mark_rect(all[1], Mark::Active, s).unwrap();
        assert_eq!((running.width(), active.width(), active.height(), all[1].bottom - active.bottom), (s.px(6), s.px(16), s.px(3), s.px(2)));
    }
}
