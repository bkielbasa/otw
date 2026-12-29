//! What a WS_EX_TRANSPARENT window leaves of its parent's and its
//! siblings' visible regions (#2801), against `clip2801.c`'s output.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::see_through::WS_EX_TRANSPARENT;

const WINDOWS: &str = include_str!("../testdata/clip2801-windows.txt");

fn window(hwnd: u32, parent: u32, style: u32, ex_style: u32, (x, y, width, height): (i32, i32, i32, i32)) -> GuestWindow {
    GuestWindow { hwnd, parent, style, ex_style, x, y, width, height, visible: true, ..Default::default() }
}

/// The visible region of `hwnd`'s DC is Windows' for the line `label`.
fn check(windows: Vec<GuestWindow>, hwnd: u32, label: &str) {
    let gui = GuiState { windows, ..Default::default() };
    let line = WINDOWS.lines().find_map(|l| l.strip_prefix(label)?.strip_prefix(": got=1")).unwrap_or_else(|| panic!("no line {label}"));
    let rects: Vec<Vec<i32>> = line.split_whitespace().map(|r| r.split(',').map(|n| n.parse().unwrap()).collect()).collect();
    let (_, ox, oy, clip) = dc_geometry(&gui, hwnd, true).unwrap();
    for y in 0..100 {
        for x in 0..200 {
            let there = rects.iter().any(|r| (r[0]..r[2]).contains(&x) && (r[1]..r[3]).contains(&y));
            assert_eq!(clip.contains(ox + x, oy + y), there, "{label}: at {x},{y}");
        }
    }
}

#[test]
fn a_transparent_window_takes_nothing_from_its_parents_and_siblings_regions() {
    const TOP: u32 = 0x10;
    let top = || window(TOP, 0, WS_POPUP | WS_CLIPCHILDREN, 0, (0, 0, 200, 100));
    for (kind, ex) in [("plain", 0), ("transparent", WS_EX_TRANSPARENT)] {
        let part = |place| window(0x20, TOP, WS_CHILD, ex, place);
        for label in ["parent", "DCX_CLIPCHILDREN", "BeginPaint"] {
            check(vec![part((20, 10, 50, 40)), top()], TOP, &format!("{kind} child, {label}"));
        }
        let inside = window(0x21, 0x20, WS_CHILD, 0, (5, 5, 10, 10));
        check(vec![part((20, 10, 50, 40)), inside, top()], TOP, &format!("{kind} child with a plain child, parent"));
        // Chromium's "legacy window" over its whole browser window.
        check(vec![part((0, 0, 200, 100)), top()], TOP, &format!("{kind} child over all, parent"));

        // The list runs from the bottom of the z-order up.
        let siblings = || {
            vec![
                window(0x30, TOP, WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN, 0, (0, 0, 100, 60)),
                window(0x31, 0x30, WS_CHILD | WS_CLIPSIBLINGS, 0, (0, 0, 80, 50)),
                window(0x20, TOP, WS_CHILD | WS_CLIPSIBLINGS, ex, (20, 10, 50, 40)),
                top(),
            ]
        };
        check(siblings(), 0x31, &format!("{kind} sibling above its parent, a child"));
        let mut alone = siblings();
        alone.remove(1);
        check(alone, 0x30, &format!("{kind} sibling above, the one below"));
    }
}
