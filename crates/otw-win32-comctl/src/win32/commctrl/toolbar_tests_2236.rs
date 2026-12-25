//! #2236: a toolbar's button widths, TB_GETMAXSIZE, hot item and frames
//! against Windows' lines (`scripts/windows-oracle/tb2222.c`, run
//! 51854970594; `testdata/tb2236-windows.txt` and
//! `tb2236v6-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::{add_buttons, hot_toolbar, item_rect, labelled_toolbar, pixel, repaint, size_of_buttons};
use super::*;

const V5: &str = include_str!("../testdata/tb2236-windows.txt");
const V6: &str = include_str!("../testdata/tb2236v6-windows.txt");

type Memory = crate::win32::nt6::testing::Sparse;

fn numbers(text: &str) -> Vec<i32> {
    text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect()
}

/// What a "widths" section's name says of its toolbar: the window
/// style, the extended style, the buttons' style, which of the two
/// buttons are labelled (0: both, 1: the first, 2: the first "A longer
/// label", 3: neither) and the images' size.
fn section(name: &str) -> (u32, u32, u8, u8, i32) {
    let style = if name.contains(" list") { TBSTYLE_LIST } else { 0 } | if name.contains(" flat") { TBSTYLE_FLAT } else { 0 };
    let ex = if name.contains("with arrows") { TBSTYLE_EX_DRAWDDARROWS } else { 0 } | if name.contains(" mixed") { TBSTYLE_EX_MIXEDBUTTONS } else { 0 };
    let mut button = if name.contains("whole drop-down") {
        BTNS_WHOLEDROPDOWN
    } else if name.contains("drop-down") {
        BTNS_DROPDOWN
    } else {
        0
    };
    if name.contains("autosize") {
        button |= BTNS_AUTOSIZE;
    }
    if name.contains("show text") {
        button |= BTNS_SHOWTEXT;
    }
    let labels = if name.contains("no labels") {
        3
    } else if name.contains("after a long label") {
        2
    } else if name.contains("one label") || name.contains("show text") {
        1
    } else {
        0
    };
    let images = if name.contains("images of 24") {
        24
    } else if name.contains("images of 32") {
        32
    } else {
        16
    };
    (style, ex, button, labels, images)
}

/// The probe's toolbar of a "widths" line, its labels as wide as
/// Windows measured them in Segoe UI 9 (`extent` whole, `drawn` without
/// the prefix; lines 15 high): TB_GETBUTTONSIZE, the two buttons' left,
/// right and height, and TB_GETMAXSIZE.
fn measured(name: &str, v6: bool, text: &str, extent: i32, drawn: i32) -> Vec<i32> {
    let (style, ex, button, labels, images) = section(name);
    let (ctx, mut memory, hwnd): (ApiContext, Memory, u32) = labelled_toolbar(8, style);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    ctx.shared.borrow_mut().x64 = true;
    toolbar_proc(&ctx, &mut memory, hwnd, user::WM_NCCREATE, 0, 0);
    toolbar_proc(&ctx, &mut memory, hwnd, 0x420, 0, (images | images << 16) as u32);
    if ex != 0 {
        toolbar_proc(&ctx, &mut memory, hwnd, 0x454, 0, ex);
    }
    let first = match labels {
        3 => "",
        2 => "A longer label",
        _ => text,
    };
    let second = if labels == 1 || labels == 3 { "" } else { text };
    add_buttons(&ctx, &mut memory, hwnd, &[(0, 20, button, first), (0, 21, button, second)]);
    // The labels as wide as they are on Windows, and measured so.
    with_toolbar(&ctx, hwnd, |t| {
        t.line = 15;
        for b in t.buttons.iter_mut().filter(|b| !b.text.is_empty()) {
            (b.label_width, b.raw_width) = if b.text.len() == 14 { (73, 73) } else { (drawn, extent) };
        }
    });
    recalc_widths(&ctx, &mut memory, hwnd);
    let size = size_of_buttons(&ctx, &mut memory, hwnd);
    let (r0, r1) = (item_rect(&ctx, &mut memory, hwnd, 0), item_rect(&ctx, &mut memory, hwnd, 1));
    assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x453, 0, 0x2_9000), 1, "TB_GETMAXSIZE");
    let max = (memory.read_u32(0x2_9000).unwrap() as i32, memory.read_u32(0x2_9004).unwrap() as i32);
    vec![size.0, size.1, r0.left, r0.right, r0.height(), r1.left, r1.right, r1.height(), max.0, max.1]
}

/// Every "widths" line of the probe, in both versions of comctl32: two
/// buttons' common size, their rectangles and TB_GETMAXSIZE for each of
/// thirteen labels, plain, flat, with one label and none, BTNS_DROPDOWN
/// and BTNS_WHOLEDROPDOWN with and without TBSTYLE_EX_DRAWDDARROWS,
/// BTNS_AUTOSIZE, TBSTYLE_LIST with TBSTYLE_EX_MIXEDBUTTONS and
/// BTNS_SHOWTEXT, and images of 16, 24 and 32.
#[test]
fn button_widths_and_the_largest_size_are_windows() {
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let (mut name, mut lines, mut wrong) = ("", 0, Vec::new());
        for line in oracle.lines() {
            if line.starts_with("widths") {
                name = line.trim_end_matches(':');
            }
            let Some((label, rest)) = line.strip_prefix("    \"").and_then(|l| l.split_once("\" extent ")) else { continue };
            let n = numbers(rest);
            // extent, drawn, size, the two rectangles, the largest size.
            let windows = vec![n[2], n[3], n[4], n[6], n[7] - n[5], n[8], n[10], n[11] - n[9], n[12], n[13]];
            let ours = measured(name, v6, label, n[0], n[1]);
            lines += 1;
            if ours != windows {
                wrong.push(format!("{name} / {label}: ours {ours:?} windows {windows:?}"));
            }
        }
        assert_eq!(lines, 27 * 13, "v6 {v6}");
        assert!(wrong.is_empty(), "v6 {v6}: {} of {lines}\n{}", wrong.len(), wrong.join("\n"));
    }
}

/// TB_SETHOTITEM in a toolbar neither flat nor themed answers -1 and
/// tells nothing, as version 5's "plain" does ("tb TB_SETHOTITEM 2 0 ->
/// -1", then "tb TB_SETHOTITEM -1 0 -> -1"); a flat one's answers the
/// button that was hot.
#[test]
fn a_toolbar_that_tracks_no_hot_button_sets_none() {
    for (style, answers) in [(0, [u32::MAX, u32::MAX]), (TBSTYLE_FLAT, [u32::MAX, 2])] {
        let (ctx, mut memory, hwnd): (ApiContext, Memory, u32) = labelled_toolbar(4, style);
        add_buttons(&ctx, &mut memory, hwnd, &[(0, 10, 0, ""), (1, 11, 0, ""), (2, 12, 0, "")]);
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x448, 2, 0), answers[0], "{style:x}");
        assert_eq!(toolbar_proc(&ctx, &mut memory, hwnd, 0x448, u32::MAX, 0), answers[1], "{style:x}");
        assert_eq!(with_toolbar(&ctx, hwnd, |t| t.hot), None);
    }
}

/// The probe's points of "frames" and "frames flat", by name.
fn points(oracle: &str, section: &str) -> Vec<(String, i32, i32, char)> {
    oracle
        .lines()
        .skip_while(|l| *l != section)
        .skip(1)
        .take_while(|l| l.starts_with(' '))
        .filter_map(|l| l.strip_prefix("    pt "))
        .map(|l| {
            let (at, colour) = l.split_once(": ").unwrap();
            let n = numbers(&at[at.find(' ').map_or(0, |i| i + 3)..]);
            (at.to_string(), n[n.len() - 2], n[n.len() - 1], colour.chars().next().unwrap())
        })
        .collect()
}

/// Version 5 without a theme: a button's frame as it is, pressed and
/// checked, in a toolbar that is not flat and in a flat one: each pixel
/// the probe read ("pt b0 tl0 0 2: W" and the rest), as the letters of
/// its colours (W the highlight, F the face, S the shadow, D the dark
/// shadow, L the light).
#[test]
fn an_unthemed_buttons_frame_is_windows() {
    use crate::win32::gdi::sys_color;
    for (name, style) in [("frames:", 0), ("frames flat:", TBSTYLE_FLAT)] {
        let windows = points(V5, name);
        assert_eq!(windows.len(), 30, "{name}");
        let enabled = TBSTATE_ENABLED;
        let (ctx, mut program) = hot_toolbar(4, style, &[(I_IMAGENONE, 30, enabled, 0, "", 0), (I_IMAGENONE, 31, enabled | TBSTATE_PRESSED, 0, "", 0), (I_IMAGENONE, 32, enabled | TBSTATE_CHECKED, 0x02, "", 0)]);
        let rects: Vec<Rect> = (0..3).map(|i| program.rect_of(&ctx, i)).collect();
        assert_eq!(rects.iter().map(|r| (r.left, r.right, r.height())).collect::<Vec<_>>(), [(0, 23, 22), (23, 46, 22), (46, 69, 22)]);
        // (The probe's toolbar has its rows 2 down unless flat; this
        // one's are where `rects` says.)
        let down = if style == 0 { 2 - rects[0].top } else { -rects[0].top };
        let surface = repaint(&ctx, &mut program);
        let letter = |x: i32, y: i32| {
            let rgb = pixel(&surface, x, y - down);
            [('W', 20), ('F', 15), ('S', 16), ('D', 21), ('L', 22)].iter().find(|c| sys_color(c.1) == rgb).map_or('x', |c| c.0)
        };
        let wrong: Vec<String> = windows.iter().filter(|(_, x, y, colour)| letter(*x, *y) != *colour).map(|(at, x, y, colour)| format!("{at}: {} not {colour}", letter(*x, *y))).collect();
        assert!(wrong.is_empty(), "{name}\n{}", wrong.join("\n"));
    }
}

/// A separator is drawn in a flat toolbar only ("plain": "area button3
/// 126 2 132 40: F main F"; "flat": "WFS main F").
#[test]
fn only_a_flat_toolbar_draws_its_separators() {
    use crate::win32::gdi::sys_color;
    for (style, drawn) in [(0, false), (TBSTYLE_FLAT, true)] {
        let (ctx, mut program) = hot_toolbar(4, style, &[(I_IMAGENONE, 10, TBSTATE_ENABLED, 0, "", 0), (6, 11, TBSTATE_ENABLED, BTNS_SEP, "", 0), (I_IMAGENONE, 12, TBSTATE_ENABLED, 0, "", 0)]);
        let rect = program.rect_of(&ctx, 1);
        let surface = repaint(&ctx, &mut program);
        let lined = (rect.left..rect.right).any(|x| pixel(&surface, x, (rect.top + rect.bottom) / 2) != sys_color(15));
        assert_eq!(lined, drawn, "{style:x}");
    }
}
