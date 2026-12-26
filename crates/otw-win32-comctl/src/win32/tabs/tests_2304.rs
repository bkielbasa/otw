//! #2304: the tab control against what Windows printed of it
//! (`scripts/windows-oracle/tab2304.c`, run 51865895353, kept as
//! `testdata/tab2304-windows.txt`): the rows of a TCS_MULTILINE control
//! as tabs are selected, where an image and a label lie in a tab wider
//! than it needs, the rectangles WM_DRAWITEM names, WM_NOTIFYFORMAT and
//! WM_GETFONT, and the unthemed picture.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests_2222::{control, insert, rows_line, Host};
use super::*;

const ORACLE: &str = include_str!("../testdata/tab2304-windows.txt");
const IMAGES: u32 = 0x00A1_0001;
const NAMES: [&str; 9] = ["General", "Advanced settings", "Images", "Four", "Five", "Six", "Seven", "Eight", "Nine"];
/// WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP
const STYLE: u32 = 0x5401_0000;

/// The lines of the probe's section `name`.
fn section(name: &str) -> Vec<&'static str> {
    ORACLE.lines().skip_while(|line| line.strip_suffix(':') != Some(name)).skip(1).take_while(|line| line.starts_with(' ')).collect()
}

/// A "made" or "selected" line of the probe without its last field
/// (the up-down's place, which `rows_line` of tab2222 does not print).
fn rows_of(line: &str) -> &str {
    line.rsplit_once(" up-down ").unwrap().0
}

/// The probe's "hits y N" line: TCM_HITTEST along the row, where the
/// tab or the flags change.
fn hits(ctx: &ApiContext, host: &mut Host, tabs: u32, y: u32) -> String {
    let (mut found, mut last) = (Vec::new(), (i32::MIN, 0));
    for x in 0..300 {
        let _ = host.write_u32(0x7_2000, x);
        let _ = host.write_u32(0x7_2004, y);
        let now = (user::send(ctx, host, tabs, 0x130D, 0, 0x7_2000) as i32, host.read_u32(0x7_2008).unwrap());
        if now != last {
            found.push(format!("{x}:{},{}", now.0, now.1));
            last = now;
        }
    }
    format!("    hits y {y}: {}", found.join(" "))
}

/// "rows of nine": nine tabs in three rows, selected in turn, the
/// control made a pixel wider and as it was. A tab selected brings its
/// row next to the display area and leaves the others in the order they
/// are in; laid out again, the rows are in their own order but for the
/// selected tab's. The control asks its parent WM_NOTIFYFORMAT as it is
/// made, and its font is the stock System font until it is given one.
#[test]
fn the_rows_keep_their_order_as_tabs_are_selected() {
    let lines = section("rows of nine");
    assert_eq!(lines.len(), 12);
    for (ptr_size, themed) in [(4, false), (8, false), (4, true), (8, true)] {
        let (ctx, mut host, tabs) = control(ptr_size, themed, STYLE | TCS_MULTILINE, (300, 150));
        assert_eq!(host.made, lines[..1], "{ptr_size} {themed}: as it is made");
        // (A TCS_MULTILINE control's once its tabs were asked for, #2353.)
        assert_eq!(user::send(&ctx, &mut host, tabs, 0x0031, 0, 0), 0, "WM_GETFONT: none yet");
        for (at, name) in NAMES.iter().enumerate() {
            insert(&ctx, &mut host, tabs, at as u32, name, None);
        }
        rows_line(&ctx, &mut host, tabs, "made");
        assert_eq!(user::send(&ctx, &mut host, tabs, 0x0031, 0, 0), gdi::STOCK_BASE + 13 * 4, "WM_GETFONT: SYSTEM_FONT");
        for line in &lines[1..] {
            let what = line.trim_start().split_once(": count ").unwrap().0;
            match what {
                "made" => {}
                // SWP_NOMOVE | SWP_NOZORDER
                "1 wider" | "as before" => {
                    user::set_window_pos(&ctx, &mut host, tabs, 0, 0, 0, if what == "1 wider" { 301 } else { 300 }, 150, 0x6);
                }
                _ => {
                    user::send(&ctx, &mut host, tabs, 0x130C, what.strip_prefix("selected ").unwrap().parse().unwrap(), 0);
                }
            }
            assert_eq!(rows_line(&ctx, &mut host, tabs, what), rows_of(line), "{ptr_size} {themed}");
        }
    }
    // (The rule alone: rows A, B and C, the tabs selected in turn.)
    let rows: Vec<rows::Row> = [vec![0, 1], vec![2, 3, 4], vec![5, 6, 7, 8]].into_iter().map(|tabs| rows::Row { taken: vec![false; tabs.len()], tabs }).collect();
    assert_eq!((rows::steps(&rows, &[]), rows::steps(&rows, &[0]), rows::steps(&rows, &[0, 5]), rows::steps(&rows, &[0, 5, 2]), rows::steps(&rows, &[5, 2, 0])), (vec![2, 1, 0], vec![0, 2, 1], vec![1, 2, 0], vec![2, 0, 1], vec![0, 1, 2]));
}

/// "picture fixed width", "picture multiline" and "picture icon left":
/// three tabs 96 wide, or five in two stretched rows, the first and the
/// third with an image: where the tabs are and what TCM_HITTEST says
/// along them. What a tab wider than it needs shows is in its middle;
/// TCS_FORCEICONLEFT keeps the image at the padding.
#[test]
fn an_image_and_a_label_lie_in_the_middle_of_a_wider_tab() {
    for (name, style, count) in [("picture fixed width", TCS_FIXEDWIDTH, 3), ("picture multiline", TCS_MULTILINE, 5), ("picture icon left", TCS_FIXEDWIDTH | TCS_FORCEICONLEFT, 3)] {
        let lines = section(name);
        for themed in [false, true] {
            let (ctx, mut host, tabs) = control(4, themed, STYLE | style, (300, 150));
            user::send(&ctx, &mut host, tabs, 0x1303, 0, IMAGES);
            for (at, name) in NAMES[..count].iter().enumerate() {
                insert(&ctx, &mut host, tabs, at as u32, name, Some(if at == 1 { -1 } else { at as i32 % 3 }));
            }
            let y = lines[1].trim_start().strip_prefix("hits y ").unwrap().split(':').next().unwrap().parse().unwrap();
            assert_eq!([rows_line(&ctx, &mut host, tabs, "made"), hits(&ctx, &mut host, tabs, y)], [rows_of(lines[0]), lines[1]], "{name}, themed {themed}");
        }
    }
    // (The rules alone, with the numbers of those lines.)
    assert_eq!((classic::content_start(2, 98, 16 + 6 + 51), classic::content_start(98, 194, 119), classic::content_start(127, 298, 119)), (13, 100, 153));
    assert_eq!((classic::label_after_icon(2, 98, 28, 51), classic::label_after_icon(98, 194, 0, 119)), (38, 87));
}

/// What a WM_DRAWITEM line says of the tab: its state, its index and
/// its rectangle.
fn drawn(line: &str) -> Vec<i32> {
    let words: Vec<&str> = line.split(' ').collect();
    let after = |key: &str, count: usize| -> Vec<i32> {
        let at = words.iter().position(|word| *word == key).unwrap();
        words[at + 1..at + 1 + count].iter().map(|word| word.parse().unwrap()).collect()
    };
    [after("state", 1), after("item", 1), after("rc", 4)].concat()
}

/// "owner draw" and "owner draw buttons": the WM_DRAWITEM of each tab as
/// the control is painted, the selected tab's last and its rectangle 2
/// more all round, the others' 2 less at the sides and the bottom;
/// buttons as they come, 2 less all round.
#[test]
fn an_owner_drawn_tabs_rectangle_is_windows() {
    for (name, style) in [("owner draw", TCS_OWNERDRAWFIXED), ("owner draw buttons", TCS_OWNERDRAWFIXED | TCS_BUTTONS)] {
        let lines = section(name);
        let (ctx, mut host, tabs) = control(4, false, STYLE | style, (300, 150));
        for (at, name) in NAMES[..3].iter().enumerate() {
            insert(&ctx, &mut host, tabs, at as u32, name, None);
        }
        let mut windows = lines.iter().copied().filter(|line| !line.starts_with("  paint tab"));
        let mut paint = |host: &mut Host, what: &str| {
            assert_eq!(rows_line(&ctx, host, tabs, what), rows_of(windows.next().unwrap()), "{name}");
            host.made.clear();
            user::send(&ctx, host, tabs, user::WM_PAINT, 0, 0);
            let ours: Vec<Vec<i32>> = host.made.iter().map(|line| drawn(line)).collect();
            assert_eq!(ours, windows.by_ref().take(3).map(drawn).collect::<Vec<_>>(), "{name}: {what}");
        };
        paint(&mut host, "made");
        if style & TCS_BUTTONS == 0 {
            user::send(&ctx, &mut host, tabs, 0x130C, 1, 0);
            paint(&mut host, "tab 1 selected");
        }
    }
}

/// The probe's letter for a colour.
fn letter(colour: u32) -> char {
    [('W', 20), ('L', 22), ('S', 16), ('D', 21), ('F', 15)].into_iter().find(|&(_, index)| gdi::sys_color(index) == colour).map_or('x', |found| found.0)
}

/// The letters of row `y` from `x0` to `x1`.
fn letters(surface: &crate::win32::gfx::Surface, y: i32, x0: i32, x1: i32) -> String {
    (x0..x1).map(|x| letter(surface.get(x, y).unwrap() & 0xFF_FFFF)).collect()
}

/// A surface 300 x 150 of COLOR_3DFACE painted by `paint`.
fn painted(paint: impl FnOnce(&mut user::Painter<'_>)) -> crate::win32::gfx::Surface {
    let mut surface = crate::win32::gfx::Surface::new(300, 150, 32);
    let mut p = user::Painter { surface: &mut surface, clip: crate::win32::gfx::Region::from_rect(Rect::new(0, 0, 300, 150)), ox: 0, oy: 0, mirror: None, zoom: Default::default() };
    p.fill(Rect::new(0, 0, 300, 150), gdi::sys_color(15));
    paint(&mut p);
    surface
}

/// "picture without images", tabs 2,2,65,23 65,2,196,23 and 196,2,256,23
/// over a display area from 23 down, the first selected: the frame's
/// corners as the kept grids have them, and the tabs' edges as the
/// probe's grid "tab 0 selected" has them (rows 0 to 4, 23 and 24:
/// "FFWW...WWFFF", "FWLL...LLDFF", "WLFF...FFSDWWW", "WLFF...FFSDLLL",
/// and between the second and third tab "WWFFFFWW", "LLDFFWLL",
/// "FFSDWLFF"; the frame opened under the selected tab, "FFFFLLL").
#[test]
fn the_unthemed_picture_is_windows() {
    let tabs = [Rect::new(2, 2, 65, 23), Rect::new(65, 2, 196, 23), Rect::new(196, 2, 256, 23)];
    let s = painted(|p| {
        classic::body(p, Rect::new(0, 23, 300, 150));
        for (index, rect) in tabs.iter().enumerate().rev() {
            classic::tab(p, classic::grown(rect, index == 0, false), index == 0, false, 300);
        }
    });
    for (name, x0) in [("  grid tab the bottom left corner 0 138 12 150:", 0), ("  grid tab the bottom right corner 288 138 300 150:", 288)] {
        let lines = section("picture without images");
        let at = lines.iter().position(|line| *line == name).unwrap();
        for (row, line) in lines[at + 1..at + 13].iter().enumerate() {
            let y = 138 + row as i32;
            assert_eq!(format!("    {y} |{}|", letters(&s, y, x0, x0 + 12)), *line, "{name}");
        }
    }
    let rows = |x0: i32, x1: i32, ys: &[i32]| ys.iter().map(|&y| letters(&s, y, x0, x1)).collect::<Vec<_>>();
    assert_eq!(rows(0, 4, &[0, 1, 2, 23, 24]), ["FFWW", "FWLL", "WLFF", "WLFF", "WLFF"], "the selected tab's left");
    assert_eq!(rows(63, 70, &[0, 1, 2, 3, 23, 24]), ["WWFFFFF", "LLDFFFF", "FFSDWWW", "FFSDLLL", "FFSDWWW", "FFFFLLL"], "its right, over the next tab");
    assert_eq!(rows(192, 200, &[1, 2, 3, 4, 22]), ["FFFFFFFF", "WWFFFFWW", "LLDFFWLL", "FFSDWLFF", "FFSDWLFF"], "two tabs side by side");
    // At the bottom (tabs 127..148 down under a display area to 127):
    // "WLFF" down to 147, then "FWSS" and "FFDD"; the frame opened above.
    let s = painted(|p| {
        classic::body(p, Rect::new(0, 0, 300, 127));
        let rect = Rect::new(2, 127, 87, 148);
        classic::tab(p, classic::grown(&rect, true, true), true, true, 300);
    });
    let rows = |x0: i32, x1: i32, ys: &[i32]| ys.iter().map(|&y| letters(&s, y, x0, x1)).collect::<Vec<_>>();
    assert_eq!(rows(0, 4, &[125, 126, 147, 148, 149]), ["WLFF", "WLFF", "WLFF", "FWSS", "FFDD"], "a selected tab at the bottom");
    assert_eq!(rows(85, 92, &[125, 126, 147, 148, 149]), ["FFFFSSS", "FFSDDDD", "FFSDFFF", "SSDFFFF", "DDFFFFF"], "its right");
    // Buttons 2,0,87,24 and, selected, 90,0,221,24: a raised and a
    // sunken soft edge, the selected one over a dither ("WWWW", "WLLL",
    // "WLFF" and "DDDD", "DSSS", "DSFx" with the focus, "DSxF").
    let s = painted(|p| {
        classic::button(p, Rect::new(2, 0, 87, 24), false, false);
        classic::button(p, Rect::new(90, 0, 221, 24), true, false);
        classic::button(p, Rect::new(224, 0, 290, 24), true, true);
    });
    let rows = |x0: i32, x1: i32, ys: &[i32]| ys.iter().map(|&y| letters(&s, y, x0, x1)).collect::<Vec<_>>();
    assert_eq!(rows(2, 6, &[0, 1, 2, 22, 23]), ["WWWW", "WLLL", "WLFF", "WSSS", "DDDD"], "a button");
    assert_eq!(rows(83, 87, &[0, 1, 22, 23]), ["WWWD", "LLSD", "SSSD", "DDDD"], "its right");
    assert_eq!(rows(90, 96, &[0, 1, 2, 3, 22, 23]), ["DDDDDD", "DSSSSS", "DSFWFW", "DSWFWF", "DLLLLL", "WWWWWW"], "the selected button");
    assert_eq!(rows(224, 228, &[0, 1, 2]), ["SSSS", "SDDD", "SDFW"], "the selected flat button");
    // The focus rectangle: one in from a tab's rectangle, 2 in from a
    // button's, the pixels whose x + y is odd XORed with the face
    // (black over the face: "FTFTFT" along row 3 from 65).
    let s = painted(|p| {
        classic::focus(p, tabs[1], false);
        classic::focus(p, Rect::new(2, 30, 87, 54), true);
    });
    let dot = |x: i32, y: i32| s.get(x, y).unwrap() & 0xFF_FFFF == 0;
    assert_eq!((dot(66, 3), dot(67, 3), dot(68, 3), dot(66, 4), dot(66, 5), dot(194, 3), dot(195, 3), dot(66, 21), dot(67, 21), dot(66, 22)), (true, false, true, false, true, true, false, true, false, false), "a tab's");
    assert_eq!((dot(4, 33), dot(5, 32), dot(3, 32), dot(84, 51), dot(85, 51)), (true, true, false, true, false), "a button's");
    // Where an image of 16 goes down a tab 2..23, the selected one, tabs
    // at the bottom 127..148, and a button 0..24.
    let (tab, low, button) = (Rect::new(2, 2, 87, 23), Rect::new(2, 127, 87, 148), Rect::new(2, 0, 87, 24));
    let tops = [classic::image_top(&tab, 16, false, false, false), classic::image_top(&tab, 16, true, false, false), classic::image_top(&low, 16, false, true, false), classic::image_top(&low, 16, true, true, false), classic::image_top(&button, 16, false, false, true)];
    assert_eq!(tops, [5, 3, 129, 131, 3]);
}
