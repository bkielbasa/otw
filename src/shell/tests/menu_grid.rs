//! The Menu (#1797) as the user drives it: pinned tiles, every program,
//! the search, pinning, the user and power, its place over the button.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::dock::pins;
use crate::shell::menu_grid::state::{Hot, View};

#[test]
fn the_menu_opens_over_its_button_with_the_pinned_tiles() {
    let mut f = fixture("grid-open");
    let start = center(f.shell.start_rect());
    click(&mut f.shell, start);
    assert!(f.shell.grid_open() && f.shell.menu_open());
    assert_eq!(f.shell.grid_labels(), ["Explorer", "Settings", "Terminal", "Task Manager", "Run...", "Help"]);
    let panel = f.shell.grid.as_ref().unwrap();
    let button = f.shell.start_rect();
    assert!(panel.layout.rect.bottom < 700 - TASKBAR_HEIGHT);
    assert!((panel.layout.rect.left + panel.layout.rect.width() / 2 - (button.left + button.width() / 2)).abs() <= 1, "centred over its button");
    // Its button again closes it; so does a press outside it.
    click(&mut f.shell, center(button));
    assert!(!f.shell.grid_open());
    click(&mut f.shell, center(button));
    click(&mut f.shell, (5, 5));
    assert!(!f.shell.grid_open());
    // From the left: over its button there.
    f.shell.set_taskbar_centred(false);
    press(&mut f.shell, Key::Logo);
    assert_eq!(f.shell.grid.as_ref().unwrap().layout.rect.left, 12);
    press(&mut f.shell, Key::Logo);
    assert!(!f.shell.grid_open());
}

#[test]
fn every_program_is_reachable_through_all_programs() {
    let mut f = fixture("grid-all");
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "All programs");
    let labels = f.shell.grid_labels();
    for name in ["Explorer", "Help", "Notepad", "Paint", "Run...", "Settings", "Task Manager", "Terminal"] {
        assert!(labels.iter().any(|l| l == name), "{name} in {labels:?}");
    }
    let mut sorted = labels.clone();
    sorted.sort_by_key(|l| l.to_lowercase());
    assert_eq!(labels, sorted, "by name");
    click_item(&mut f.shell, "Notepad");
    assert!(!f.shell.grid_open());
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    // Back to the tiles.
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "All programs");
    click_item(&mut f.shell, "Back");
    assert_eq!(f.shell.grid.as_ref().unwrap().view, View::Pinned);
}

#[test]
fn programs_are_pinned_to_the_menu_and_the_taskbar_from_the_keyboard() {
    let mut f = fixture("grid-pin");
    press(&mut f.shell, Key::Logo);
    // Tab to "All programs", Enter; Down to the first program.
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.grid.as_ref().unwrap().view, View::All);
    for _ in 0..40 {
        if f.shell.grid_hot_label().as_deref() == Some("Notepad") {
            break;
        }
        press(&mut f.shell, Key::Down);
    }
    press(&mut f.shell, Key::Apps);
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.labels(), ["Open", "Run as administrator", "", "Pin to Menu", "Pin to taskbar"]);
    click_item(&mut f.shell, "Pin to Menu");
    assert!(f.shell.grid_open(), "the Menu stays");
    press(&mut f.shell, Key::Apps);
    click_item(&mut f.shell, "Pin to taskbar");
    press(&mut f.shell, Key::Escape);
    // Kept: the next time, a tile; and a button on the taskbar.
    press(&mut f.shell, Key::Logo);
    assert_eq!(f.shell.grid_labels().last().map(String::as_str), Some("Notepad"));
    assert!(f.shell.dock_buttons().iter().any(|(k, _)| k == "C:\\WINDOWS\\NOTEPAD.EXE"));
    // Its tile's menu unpins it.
    let tiles = f.shell.grid.as_ref().unwrap().tiles.len();
    f.shell.grid.as_mut().unwrap().hot = Hot::Tile(tiles - 1);
    press(&mut f.shell, Key::Apps);
    click_item(&mut f.shell, "Unpin from Menu");
    assert!(!f.shell.grid_labels().iter().any(|l| l == "Notepad"));
    let kept = pins::load(&f.shell.user_key(), pins::Place::Menu, false);
    assert!(!kept.iter().any(|p| p.name == "Notepad"));
    // A tile chosen with Enter.
    f.shell.grid.as_mut().unwrap().hot = Hot::Tile(4);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), Some("Run"));
}

#[test]
fn power_and_documents_are_in_the_band() {
    let mut f = fixture("grid-power");
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Power");
    let labels: Vec<String> = f.shell.menu.as_ref().unwrap().menu.labels().iter().map(|l| l.to_string()).collect();
    assert_eq!(labels, ["Restart...", "Shut Down..."]);
    click_item(&mut f.shell, "Shut Down...");
    assert!(!f.shell.grid_open());
    assert_eq!(f.shell.dialog_title(), Some("Shut Down"));
    press(&mut f.shell, Key::Escape);
    f.shell.can_sleep = true;
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Power");
    assert!(f.shell.menu_item_rect("Sleep").is_some());
    press(&mut f.shell, Key::Escape);
    click_item(&mut f.shell, "Documents");
    assert!(!f.shell.grid_open());
    assert_eq!(f.shell.explorer.as_ref().unwrap().path, f.shell.places.documents);
}

#[test]
fn the_menu_goes_when_something_else_takes_over() {
    let mut f = fixture("grid-settle");
    press(&mut f.shell, Key::Logo);
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    assert!(!f.shell.grid_open());
}

#[test]
fn the_menu_is_drawn_at_the_taskbars_scale() {
    use crate::win32::dpi;
    for (value, scale) in [(96, 100), (120, 125), (144, 150)] {
        let mut f = fixture("grid-scale");
        dpi::set_shell_dpi(value);
        press(&mut f.shell, Key::Logo);
        let panel = f.shell.grid.as_ref().unwrap();
        assert_eq!(panel.layout.scale, panel::Scale(scale));
        assert!(panel.layout.rect.top >= 0 && panel.layout.rect.bottom <= 700 - taskbar_height());
        // Painted: its face inside its rectangle, the desktop round it.
        let surface = paint_top(&f.shell);
        let r = panel.layout.rect;
        assert_eq!(surface.get(r.left + r.width() / 2, r.top + 1), Some(theme::surface()));
    }
    dpi::set_shell_dpi(96);
}

#[test]
fn the_bands_documents_and_power_light_under_the_pointer_and_say_what_they_are() {
    // (#1815: square buttons with their icons, a highlight and a tip.)
    let mut f = fixture("grid-band");
    let start = center(f.shell.start_rect());
    click(&mut f.shell, start);
    for label in ["Documents", "Power"] {
        let rect = f.shell.grid_item_rect(label).unwrap();
        f.shell.pointer_move(rect.left + 4, rect.top + rect.height() / 2);
        let surface = paint_top(&f.shell);
        let s = f.shell.bar_scale();
        // The highlight is the button, nothing round it.
        assert_eq!(surface.get(rect.left + 1, rect.top + rect.height() / 2), Some(theme::menu_hot()), "{label}");
        assert_ne!(surface.get(rect.left - 2, rect.top + rect.height() / 2), Some(theme::menu_hot()), "{label}");
        // Its icon in the middle: something not the highlight.
        let mid = (rect.left + rect.width() / 2, rect.top + rect.height() / 2);
        assert!((-6..=6).any(|d| surface.get(mid.0 + d, mid.1 + d) != Some(theme::menu_hot())), "{label}: an icon");
        // Its name in a tip over it.
        let (tip, ..) = crate::shell::dock::paint::tip_place(label, rect.left + rect.width() / 2, rect.top - s.px(4), f.shell.screen.0, s);
        assert!(tip.bottom <= rect.top && tip.left <= mid.0 && tip.right >= mid.0, "{label}: {tip:?}");
        assert_eq!(surface.get(tip.left + tip.width() / 2, tip.top + 1), Some(theme::raised()), "{label}: the tip");
    }
}

/// #1820: a shortcut a program puts in the Start Menu's Programs during
/// the session (everyone's, or the user's) is found by the Menu's search
/// the next time the Menu opens, and one removed is found no more, without
/// logging on again.
#[test]
fn the_search_finds_a_shortcut_added_to_the_start_menu_meanwhile() {
    let mut f = fixture("grid-new-link");
    let search = |f: &mut Fixture, text: &str| -> Vec<String> {
        press(&mut f.shell, Key::Logo);
        type_text(&mut f.shell, text);
        let labels = f.shell.grid_labels();
        press(&mut f.shell, Key::Escape);
        assert!(!f.shell.grid_open());
        labels
    };
    assert!(!search(&mut f, "orchid").iter().any(|l| l == "Orchid"), "not there yet");
    // (The Start Menu of a drive without accounts: C:\WINDOWS's.)
    let link = disk(&f, "WINDOWS/Start Menu/Programs/Orchid.lnk");
    let bytes = crate::win32::lnk::write(&crate::win32::lnk::ShellLink { target: "C:\\WINDOWS\\NOTEPAD.EXE".into(), ..Default::default() });
    std::fs::write(&link, bytes).unwrap();
    assert!(search(&mut f, "orchid").iter().any(|l| l == "Orchid"), "found the next time the Menu opens");
    std::fs::remove_file(&link).unwrap();
    assert!(!search(&mut f, "orchid").iter().any(|l| l == "Orchid"), "and gone once it is");
}
