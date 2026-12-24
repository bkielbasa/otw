//! The Menu alone: its layout at each scale, the keys through the grid and
//! the lists, what the pointer hits (#1797).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::layout::{Layout, COLUMNS};
use super::state::{rows, Entry, Hot, Panel, Row, View};
use crate::shell::dock::Pin;
use crate::shell::panel::Scale;
use crate::shell::popup::{Command, Item};
use crate::shell::Key;

const SCALES: [Scale; 3] = [Scale(100), Scale(125), Scale(150)];

fn entry(name: &str) -> Entry {
    Entry { name: name.into(), pin: Pin::program(&format!("C:\\{name}.EXE"), &format!("C:\\{name}.EXE"), name), command: Command::Open(vec![format!("{name}.EXE")]), file: None, builtin: None, program: true }
}

fn panel(tiles: usize, programs: &[&str]) -> Panel {
    let layout = Layout::new(512, 660, 1024, Scale::NORMAL);
    Panel::new(layout, (0..tiles).map(|i| entry(&format!("T{i}"))).collect(), rows(programs.iter().map(|n| entry(n)).collect()))
}

#[test]
fn the_menu_fits_over_the_taskbar_centred_on_its_button_at_every_scale() {
    for s in SCALES {
        let bar = s.px(crate::win32::user::TASKBAR_HEIGHT);
        let bottom = 700 - bar - s.px(12);
        let l = Layout::new(512, bottom, 1024, s);
        assert_eq!(l.rect.bottom, bottom);
        assert!(l.rect.top >= 0, "{s:?}: {:?}", l.rect);
        assert_eq!(l.rect.left + l.rect.width() / 2, 512);
        assert!(l.rows >= 1);
        // Search, title, body and band one under the other, inside.
        assert!(l.search.bottom <= l.header.top && l.header.bottom <= l.body.top && l.body.bottom <= l.footer.top);
        for r in [l.search, l.header, l.body, l.footer, l.user, l.documents, l.power] {
            assert!(r.left >= l.rect.left && r.right <= l.rect.right && r.top >= l.rect.top && r.bottom <= l.rect.bottom, "{s:?}: {r:?} in {:?}", l.rect);
        }
        assert!(l.user.right <= l.documents.left && l.documents.right <= l.power.left);
        // Six square-ish tiles a row, filling the body.
        assert_eq!(l.tile(COLUMNS - 1).right, l.body.left + l.body.width() / COLUMNS as i32 * COLUMNS as i32);
        assert_eq!(l.tile(COLUMNS).top, l.tile(0).bottom);
        // Kept on the screen near an edge.
        let edge = Layout::new(10, bottom, 1024, s);
        assert_eq!(edge.rect.left, s.px(12));
    }
    // A short screen: fewer rows of tiles, never off the top.
    let short = Layout::new(400, 500, 800, Scale(150));
    assert!(short.rect.top >= 0 && short.rows < super::layout::ROWS);
}

#[test]
fn arrows_move_through_the_grid_rows_and_columns() {
    let mut p = panel(8, &[]);
    assert_eq!(p.hot, Hot::Search);
    p.navigate(Key::Down, false);
    assert_eq!(p.hot, Hot::Tile(0));
    p.navigate(Key::Right, false);
    p.navigate(Key::Right, false);
    assert_eq!(p.hot, Hot::Tile(2));
    p.navigate(Key::Down, false);
    // (The second row has two tiles: the last of them.)
    assert_eq!(p.hot, Hot::Tile(7));
    p.navigate(Key::Up, false);
    assert_eq!(p.hot, Hot::Tile(1));
    p.navigate(Key::Up, false);
    assert_eq!(p.hot, Hot::Search);
    p.hot = Hot::Tile(7);
    p.navigate(Key::Down, false);
    assert_eq!(p.hot, Hot::User, "below the grid: the band");
    p.navigate(Key::Right, false);
    p.navigate(Key::Right, false);
    p.navigate(Key::Right, false);
    assert_eq!(p.hot, Hot::Power);
    p.navigate(Key::Up, false);
    assert_eq!(p.hot, Hot::Tile(7));
    p.navigate(Key::Home, false);
    assert_eq!(p.hot, Hot::Tile(0));
    assert!(p.keyboard);
}

#[test]
fn tab_goes_from_part_to_part_and_back() {
    let mut p = panel(3, &[]);
    let mut seen = Vec::new();
    for _ in 0..6 {
        p.navigate(Key::Tab, false);
        seen.push(p.hot);
    }
    assert_eq!(seen, [Hot::Tile(0), Hot::Switch, Hot::User, Hot::Documents, Hot::Power, Hot::Search]);
    p.navigate(Key::Tab, true);
    assert_eq!(p.hot, Hot::Power);
}

#[test]
fn every_program_is_listed_by_letter_and_the_arrows_skip_the_letters() {
    let list = rows(vec![entry("Alpha"), entry("Atlas"), entry("bravo"), entry("7-Zip")]);
    let letters: Vec<&str> = list.iter().filter_map(|r| match r { Row::Letter(l) => Some(l.as_str()), _ => None }).collect();
    assert_eq!(letters, ["A", "B", "#"]);
    let mut p = panel(0, &["Alpha", "Atlas", "bravo"]);
    p.show_all(true);
    assert_eq!(p.switch_label(), Some("Back"));
    p.navigate(Key::Down, false);
    assert_eq!((p.hot, p.hot_label().as_deref()), (Hot::Row(1), Some("Alpha")));
    p.navigate(Key::Down, false);
    p.navigate(Key::Down, false);
    assert_eq!(p.hot_label().as_deref(), Some("bravo"), "past the letter B");
    p.navigate(Key::Up, false);
    p.navigate(Key::Up, false);
    p.navigate(Key::Up, false);
    assert_eq!(p.hot, Hot::Switch);
    assert_eq!(p.labels(), ["Alpha", "Atlas", "bravo"]);
}

#[test]
fn a_long_list_scrolls_with_the_highlight_and_the_wheel() {
    let names: Vec<String> = (0..40).map(|i| format!("P{i:02}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut p = panel(0, &refs);
    p.show_all(true);
    let shown = p.layout.rows_shown();
    p.hot = Hot::Row(1);
    p.navigate(Key::End, false);
    assert_eq!(p.hot, Hot::Row(40));
    assert_eq!(p.scroll, 41 - shown);
    assert!(p.row_rect(40).is_some() && p.row_rect(0).is_none());
    p.wheel(100);
    assert_eq!(p.scroll, 0);
    p.wheel(-1);
    assert_eq!(p.scroll, 3);
}

#[test]
fn what_is_found_is_listed_with_the_best_first_highlighted() {
    let mut p = panel(2, &[]);
    p.query = "no".into();
    p.set_results(vec![Item::command("Notepad", Command::Run), Item::command("Nothing", Command::Run).enabled(false), Item::command("Notes", Command::Run)]);
    assert_eq!((p.view, p.hot), (View::Search, Hot::Row(0)));
    assert_eq!(p.switch_label(), None);
    p.navigate(Key::Down, false);
    assert_eq!(p.hot_label().as_deref(), Some("Notes"), "past the one that cannot be chosen");
    p.navigate(Key::Up, false);
    p.navigate(Key::Up, false);
    assert_eq!(p.hot, Hot::Row(0));
    // Nothing typed again: the tiles.
    p.query.clear();
    p.set_results(Vec::new());
    assert_eq!((p.view, p.hot), (View::Pinned, Hot::Search));
}

#[test]
fn the_pointer_hits_what_is_drawn() {
    let p = panel(8, &[]);
    let at = |r: crate::win32::gfx::Rect| (r.left + r.width() / 2, r.top + r.height() / 2);
    for i in 0..8 {
        let (x, y) = at(p.tile_rect(i).unwrap());
        assert_eq!(p.hit(x, y, 80), Some(Hot::Tile(i)));
    }
    let (x, y) = at(p.layout.switch(80));
    assert_eq!(p.hit(x, y, 80), Some(Hot::Switch));
    for (hot, rect) in [(Hot::User, p.layout.user), (Hot::Documents, p.layout.documents), (Hot::Power, p.layout.power), (Hot::Search, p.layout.search)] {
        let (x, y) = at(rect);
        assert_eq!(p.hit(x, y, 80), Some(hot));
    }
    // Where the ninth tile would be: nothing; outside: nothing.
    let (x, y) = at(p.layout.tile(9));
    assert_eq!(p.hit(x, y, 80), None);
    assert_eq!(p.hit(p.layout.rect.left - 1, p.layout.rect.top, 80), None);
}

#[test]
fn the_menu_is_as_tall_as_its_pins_rows_and_a_list_has_the_whole_height() {
    for s in SCALES {
        // (A screen high enough for three rows at every scale.)
        let bottom = 1080 - s.px(crate::win32::user::TASKBAR_HEIGHT) - s.px(12);
        let base = Layout::new(960, bottom, 1920, s);
        let tiles = |n: usize| (0..n).map(|i| entry(&format!("T{i}"))).collect::<Vec<_>>();
        let mut heights = Vec::new();
        for (pins, rows) in [(3, 1), (7, 2), (19, 3)] {
            let p = Panel::new(base, tiles(pins), Vec::new());
            assert_eq!(p.layout.rows, rows, "{s:?}: {pins} pins");
            assert_eq!(p.layout.rect.bottom, bottom, "kept over the taskbar");
            // The grid ends where its last row does: the band follows.
            assert_eq!(p.layout.body.height(), rows as i32 * s.px(super::layout::TILE));
            heights.push(p.layout.rect.height());
        }
        assert_eq!(heights[1] - heights[0], s.px(super::layout::TILE));
        assert_eq!(heights[2] - heights[1], s.px(super::layout::TILE));
        // Every program's list: the whole height; back to the tiles: fitted.
        let mut p = Panel::new(base, tiles(3), Vec::new());
        p.show_all(true);
        assert_eq!((p.layout.rows, p.layout.rect.bottom), (super::layout::ROWS, bottom));
        p.show_all(false);
        assert_eq!(p.layout.rect.height(), heights[0]);
        // Tiles 96 by 92 at 100 %, six across.
        assert_eq!((p.layout.tile(0).width(), p.layout.tile(0).height()), (s.px(96), s.px(92)), "{s:?}");
    }
}

#[test]
fn tile_names_take_two_lines_at_most_and_the_rest_is_cut() {
    let s = Scale::NORMAL;
    let width = 88;
    assert_eq!(super::layout::tile_name("Settings", width, s), ["Settings"]);
    let two = super::layout::tile_name("Task Manager of the whole computer system", width, s);
    assert_eq!(two.len(), 2);
    assert!(two.iter().all(|l| crate::shell::panel::width(l, false, crate::shell::panel::TEXT, s) <= width), "{two:?}");
    assert!(two[1].ends_with(crate::shell::glyphs::ELLIPSIS), "{two:?}");
    assert_eq!(super::layout::tile_name("Mozilla Firefox Browser", width, s), ["Mozilla Firefox", "Browser"]);
}

#[test]
fn the_bands_buttons_are_squares_power_at_the_right_and_the_user_at_the_left() {
    for s in SCALES {
        let l = Layout::new(512, 600, 1024, s);
        for r in [l.documents, l.power] {
            assert_eq!((r.width(), r.height()), (s.px(super::layout::BAND_BUTTON), s.px(super::layout::BAND_BUTTON)));
            assert_eq!(r.top - l.footer.top, l.footer.bottom - r.bottom, "centred in the band");
        }
        assert!(l.user.left < l.documents.left && l.documents.right < l.power.left);
        assert_eq!(l.rect.right - l.power.right, s.px(16), "{s:?}");
        assert_eq!(l.user.left - l.rect.left, s.px(16));
    }
}
