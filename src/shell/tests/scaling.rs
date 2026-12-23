//! #1772: the rest of the shell at the screen's scale (the shell's DPI):
//! the desktop's icons and labels, the notification area's slots and
//! tips, the Menu and the context menus. Laid out larger, on the screen,
//! and hit where they are drawn.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::shell::panel::Scale;
use crate::win32::dpi;

const SCREEN: (i32, i32) = (1920, 1080);
const SCALES: [(u32, i32); 2] = [(120, 125), (144, 150)];

fn scaled(tag: &str, at: u32) -> Fixture {
    let mut f = fixture(tag);
    dpi::set_shell_dpi(at);
    f.shell.set_screen(SCREEN.0, SCREEN.1);
    f
}

fn inside(r: Rect, outer: Rect) -> bool {
    r.left >= outer.left && r.top >= outer.top && r.right <= outer.right && r.bottom <= outer.bottom
}

fn desktop() -> Rect {
    Rect::new(0, 0, SCREEN.0, SCREEN.1 - taskbar_height())
}

#[test]
fn the_desktops_icons_and_labels_grow_with_the_scale_and_are_clicked_where_drawn() {
    for (at, percent) in SCALES {
        let mut f = scaled(&format!("desktop-scale-{percent}"), at);
        let s = Scale::from_dpi(Some(at));
        assert_eq!(f.shell.bar_scale(), s);
        let cell = f.shell.icon_cell(0);
        assert_eq!((cell.width(), cell.height()), (dpi::scale(CELL_WIDTH, at), dpi::scale(CELL_HEIGHT, at)), "{percent} %");
        for index in 0..f.shell.icons.len() {
            let cell = f.shell.icon_cell(index);
            assert!(inside(cell, desktop()), "icon {index}'s cell {cell:?} on the desktop at {percent} %");
            let image = f.shell.icon_image_rect(index);
            assert_eq!(image.width(), dpi::scale(32, at));
            assert!(inside(image, f.shell.icon_hit(index)), "the image is in what is hit");
            for line in Shell::label_lines(&f.shell.icons[index].label, s) {
                assert!(glyphs::width_sized(&line, false, s.text(13)) <= cell.width(), "{line} in its cell");
            }
        }
        // The label's text in the programs' message font's size there.
        assert_eq!(s.text(13), dpi::scale(13, at));
        let (top, pitch) = f.shell.label_top(cell);
        assert!(top >= f.shell.icon_image_rect(0).bottom && pitch == s.px(13));
        // A click on the image's last pixel selects the icon.
        let last = f.shell.icons.len() - 1;
        let image = f.shell.icon_image_rect(last);
        click(&mut f.shell, (image.right - 1, image.bottom - 1));
        assert_eq!(f.shell.selected_indices(Place::Desktop), vec![last], "{percent} %, {} icons", f.shell.icons.len());
        // The context menu the keyboard opens there is at the scale too.
        f.shell.open_menu(MenuOwner::Context(Place::Desktop), None, false);
        let menu = &f.shell.menu.as_ref().unwrap().menu;
        assert_eq!(menu.scale(), s);
        assert!(inside(menu.rect(), Rect::new(0, 0, SCREEN.0, SCREEN.1)));
        dpi::set_shell_dpi(96);
    }
}

#[test]
fn the_notification_areas_slots_and_tips_grow_with_the_scale() {
    for (at, percent) in SCALES {
        let f = scaled(&format!("tray-scale-{percent}"), at);
        let s = Scale::from_dpi(Some(at));
        let tray = f.shell.tray_rect();
        assert!(inside(tray, Rect::new(0, SCREEN.1 - taskbar_height(), SCREEN.0, SCREEN.1)), "{tray:?}");
        let slot = f.shell.tray_slot_rect(0);
        assert_eq!((slot.width(), slot.height()), (dpi::scale(16, at), dpi::scale(16, at)), "an icon at {percent} %");
        assert!(slot.top >= tray.top && slot.bottom <= tray.bottom && slot.left >= tray.left);
        assert_eq!(f.shell.tray_slot_rect(1).left - slot.left, s.px(TRAY_SLOT));
        // Programs' icons: their slots as Shell_NotifyIconGetRect tells
        // them, the same stride.
        let slots = f.shell.program_icon_slots();
        assert_eq!(slots.stride, s.px(TRAY_SLOT));
        assert_eq!(slots.last.width(), slot.width());
        // What the pointer finds there is the slot painted.
        assert_eq!(f.shell.bar_rect(0), f.shell.tray_slot_rect(f.shell.chevron_slots() + f.shell.own_tray_icons()));
        if let Some(bell) = f.shell.bell_rect() {
            assert_eq!(bell.width(), s.px(notifications::BELL_W));
        }
        // A tip of two lines: its text's size, on the screen, above the
        // taskbar, even at the screen's right edge.
        let tip = super::super::painting::tip_rect("Speakers: 50 %\nMuted", SCREEN.0 - 1, tray.top, SCREEN, s);
        assert_eq!(tip.height(), s.px(23) + s.px(16));
        assert!(tip.width() >= glyphs::width_sized("Speakers: 50 %", false, s.text(13)) + s.px(16));
        assert!(inside(tip, desktop()), "{tip:?}");
        dpi::set_shell_dpi(96);
    }
    // 100 %: as it always was.
    let f = fixture("tray-scale-100");
    let tray = f.shell.tray_rect();
    assert_eq!(f.shell.tray_slot_rect(0), Rect::sized(tray.left + 6, tray.top + (tray.height() - 16) / 2, 16, 16));
    assert_eq!(super::super::painting::tip_rect("Tip", 500, 600, (1024, 700), Scale::NORMAL), Rect::sized(500 - (glyphs::width("Tip") + 16) / 2, 600 - 7 - 23, glyphs::width("Tip") + 16, 23));
}

#[test]
fn the_menu_opens_at_the_scale_above_the_taskbar_and_is_chosen_where_drawn() {
    // (#1797: the Menu is the panel of tiles, centred over its button.)
    for (at, percent) in SCALES {
        let mut f = scaled(&format!("menu-scale-{percent}"), at);
        let s = Scale::from_dpi(Some(at));
        let start = f.shell.start_rect();
        click(&mut f.shell, center(start));
        let panel = f.shell.grid.as_ref().expect("the Menu opens");
        assert_eq!(panel.layout.scale, s);
        let r = panel.layout.rect;
        assert_eq!(r.bottom, SCREEN.1 - taskbar_height() - s.px(12), "just above the taskbar at {percent} %");
        assert!((r.left + r.width() / 2 - (start.left + start.width() / 2)).abs() <= 1);
        assert_eq!(r.width(), s.px(crate::shell::menu_grid::layout::WIDTH));
        assert!(r.top >= 0 && inside(panel.layout.search, r));
        // Settings is chosen by a click on its tile's last pixel.
        let tile = f.shell.menu_item_rect("Settings").unwrap();
        assert_eq!(tile.height(), s.px(crate::shell::menu_grid::layout::TILE));
        assert!(inside(tile, r));
        click(&mut f.shell, (tile.right - 1, tile.bottom - 1));
        assert!(!f.shell.menu_open());
        assert!(f.shell.settings().is_some(), "Settings opened at {percent} %");
        dpi::set_shell_dpi(96);
    }
}
