//! The popups OTW draws keep the look in use, ground and text, while
//! GetSysColor tells programs Windows' light menu colours (#2654).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::layout::{draw_popup, popup_layout, popup_lines};
use super::*;
use crate::win32::gfx::{Region, Surface};
use crate::win32::theme::{self, Mode, Palette, DARK, LIGHT};

/// The pixels of a popup of an item, a separator, a disabled item and a
/// highlighted one, and the rows it has.
fn drawn() -> (Surface, Vec<Rect>) {
    let item = |flags: u32, text: &str| MenuItem { flags, text: text.encode_utf16().collect(), ..Default::default() };
    let menu = GuestMenu { items: vec![item(0, "Open"), item(MF_SEPARATOR, ""), item(MF_GRAYED, "Stop"), item(0, "Quit")], popup: true };
    let ctx = ApiContext::default();
    let shared = ctx.shared.borrow();
    let (lines, layout) = (popup_lines(&shared, &menu), popup_layout(&shared, &menu));
    let mut surface = Surface::new(layout.width, layout.height, 24);
    let clip = Region::from_rect(surface.bounds());
    draw_popup(&mut Painter { surface: &mut surface, clip, ox: 0, oy: 0, mirror: None, zoom: Default::default() }, &menu, &lines, &layout, 3);
    (surface, layout.rows)
}

fn has(surface: &Surface, row: Rect, colour: u32) -> bool {
    (row.top..row.bottom).any(|y| (row.left..row.right).any(|x| surface.get(x, y) == Some(colour)))
}

fn is_in(palette: &Palette) {
    let (surface, rows) = drawn();
    let corner = |row: Rect| surface.get(row.left + 8, row.top + 1);
    assert_eq!(corner(rows[0]), Some(palette.surface), "the ground");
    assert!(has(&surface, rows[0], palette.text), "its text");
    assert!(has(&surface, rows[1], palette.border), "the separator");
    assert!(has(&surface, rows[2], palette.text_disabled) && !has(&surface, rows[2], palette.text), "a disabled item");
    assert_eq!(corner(rows[3]), Some(palette.menu_hot), "the highlight");
    assert!(has(&surface, rows[3], palette.text), "its text");
}

#[test]
fn otws_own_popups_keep_the_look_in_use() {
    is_in(&DARK);
    theme::set_mode(Mode::Light);
    is_in(&LIGHT);
    theme::set_mode(Mode::Dark);
}
