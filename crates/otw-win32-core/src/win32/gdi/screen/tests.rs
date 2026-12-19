//! The screen DC: the desktop's screen as a program reads it (#957).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// #957: the desktop's copy of the screen as a program reads it: the
/// rows asked for, as 0x00RRGGBB whether the screen is BGR or RGB, black
/// where nothing was shown yet; the surface made the screen's size.
#[test]
fn the_desktops_screen_is_read_as_rgb_rows() {
    let pixels = [0x0011_2233, 0x0044_5566, 0xFF00_0000, 0x0077_8899, 0x00AA_BBCC, 0x00DD_EEFF];
    let mut surface = Surface::new(1, 1, 24);
    shown_rows(&mut surface, 1..2, (3, 2), true, &pixels);
    assert_eq!((surface.width, surface.height), (3, 2));
    assert_eq!(surface.pixels, [0, 0, 0, 0x0077_8899, 0x00AA_BBCC, 0x00DD_EEFF], "row 1 only");
    shown_rows(&mut surface, 0..i32::MAX, (3, 2), false, &pixels);
    assert_eq!(surface.pixels, [0x0033_2211, 0x0066_5544, 0, 0x0099_8877, 0x00CC_BBAA, 0x00FF_EEDD], "swapped; the unshown pixel black");
    shown_rows(&mut surface, -5..0, (3, 2), true, &pixels);
    assert_eq!(surface.pixels[0], 0x0033_2211, "no rows: nothing");
}
