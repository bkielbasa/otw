//! The highlight of a name in the menu bar (MENU part 8) lets the bar
//! through (#2953): on Windows Server 2025 it is f5f5f5 on white, 1f1f1f
//! on 202020 and nothing on black (`scripts/windows-oracle/lo2953.c`, group
//! bar). LibreOffice draws it on its own dark bar under its own light text;
//! an opaque light one left the open menu's name unreadable.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gfx::{Region, Surface};
use crate::win32::theme::LIGHT;

/// `look` drawn over `ground`, 24 x 16.
fn drawn(ground: u32, look: &Look, alpha: bool) -> Vec<u32> {
    let mut surface = Surface::try_new(24, 16, 32).unwrap();
    surface.alpha = alpha;
    surface.pixels.fill(ground);
    let rect = Rect::new(0, 0, 24, 16);
    let mut painter = Painter { surface: &mut surface, clip: Region { rects: vec![rect] }, ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    draw::draw(&mut painter, look, rect);
    surface.pixels
}

/// The middle pixel of part 8 in `state` drawn over `ground`.
fn over(ground: u32, state: i32, alpha: bool) -> u32 {
    let look = part_look(Theme::variant("DarkMode", look::Class::Menu).unwrap(), 8, state).unwrap();
    drawn(ground, &look, alpha)[8 * 24 + 12]
}

/// A toolbar's hot, pressed and checked buttons as well: their fill as it
/// was on white, dark on a dark bar with the border whole, which is
/// opaque on a surface with alpha.
#[test]
fn a_toolbars_buttons_let_a_dark_bar_through_inside_their_border() {
    for state in [2, 3, 5, 6] {
        let look = part_look(look::Class::Toolbar, 1, state).unwrap();
        let (fill, border) = (look.fill.unwrap(), look.border.unwrap());
        let at = |ground: u32, alpha: bool| {
            let pixels = drawn(ground, &look, alpha);
            (pixels[8 * 24 + 12], pixels[8 * 24])
        };
        assert_eq!(at(0xFF_FFFF, false), (fill, border), "{state}");
        let (inside, side) = at(0x19_1919, false);
        assert!(brightest(inside) < 0x50, "{state}: {inside:06x}");
        assert_eq!(side, border, "{state}");
        assert_eq!(at(0, true).1, border | 0xFF00_0000, "{state}");
    }
}

fn brightest(colour: u32) -> u32 {
    colour.to_le_bytes()[..3].iter().copied().max().unwrap().into()
}

#[test]
fn the_highlight_is_the_looks_on_white_and_hardly_there_on_dark() {
    for state in [2, 3] {
        assert_eq!(over(0xFF_FFFF, state, false), LIGHT.menu_hot);
        assert!(brightest(over(0x20_2020, state, false)) <= 0x28, "{:06x}", over(0x20_2020, state, false));
        assert!(brightest(over(0, state, false)) <= 0x08, "{:06x}", over(0, state, false));
    }
    for state in [1, 4, 5, 6] {
        assert_eq!(over(0x20_2020, state, false), 0x20_2020, "{state}");
    }
}

/// On a surface with alpha an opaque ground stays opaque and a clear one
/// gets only the highlight's own.
#[test]
fn the_grounds_alpha_is_blended_with_the_highlights() {
    assert_eq!(over(0xFF20_2020, 2, true) >> 24, 0xFF);
    let (colour, alpha) = look::Look::overlay(LIGHT.menu_hot);
    assert_eq!(over(0, 2, true), u32::from(alpha) << 24 | colour);
}

#[test]
fn an_overlay_is_the_thinnest_that_makes_its_colour_of_white() {
    assert_eq!(look::Look::overlay(0xDC_DCE2), (0x00_0006, 0x23));
    assert_eq!(look::Look::overlay(0xFF_FFFF), (0, 0));
    assert_eq!(look::Look::overlay(0), (0, 0xFF));
}
