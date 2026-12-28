//! Check boxes and radio buttons of several lines (#2555), replaying
//! `testdata/npp2555-lines-windows.txt` (`npp2554.c`, run 52387855603,
//! Windows Server 2025, comctl32 6 and 5), and that one line is drawn as
//! it was, BS_MULTILINE or not.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::button_lines::{box_gaps, lines_of};
use super::tests::*;
use super::*;

const WINDOWS: &str = include_str!("../testdata/npp2555-lines-windows.txt");
const PARENT: u32 = 0x20;
const BUTTON: u32 = 0x30;

/// The probe's labels.
const TEXTS: [&str; 8] = [
    "",
    "Hag one",
    "Hag first\nHag second",
    "Hag one Hag two Hag three Hag four",
    "Hag first\nHag one Hag two Hag three",
    "HagHagHagHagHagHagHagHag two",
    "H&ag one\r\nHag two",
    "Hag one Hag two Hag three Hag four Hag five Hag six Hag seven",
];

fn style_of(place: &str) -> u32 {
    match place {
        "-" => 0,
        "top" => BS_TOP,
        "bottom" => BS_BOTTOM,
        "center" => BS_CENTER,
        "right" => BS_RIGHT,
        "center-top" => BS_CENTER | BS_TOP,
        other => panic!("no style for {other}"),
    }
}

/// A button in a window, its font the probe's or 0 for the bitmap face.
fn button(style: u32, title: &str, (width, height): (i32, i32), face: i32, themed: bool) -> Option<(ApiContext, Sparse, u32)> {
    let ctx = ApiContext::default();
    dejavu(&ctx)?;
    // (NONANTIALIASED_QUALITY, as the probe's.)
    let font = GdiObject::Font(LogFont { height: face, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 1, pitch: 0, quality: 3, orientation: 0, out_precision: 0, clip_precision: 0, face: b"DejaVu Sans".to_vec() });
    let font = if face == 0 { 0 } else { ctx.shared.borrow_mut().gdi.insert(font) };
    ctx.shared.borrow_mut().uxtheme.themed = themed;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, visible: true, width: 340, height: 160, ..Default::default() });
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd: BUTTON,
        parent: PARENT,
        class: "Button".into(),
        style: WS_CHILD | WS_VISIBLE | style,
        title: title.into(),
        font,
        x: 10,
        y: 10,
        width,
        height,
        visible: true,
        ..Default::default()
    });
    let mut memory = Sparse::default();
    let hdc = crate::win32::user::dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[BUTTON], 0).unwrap().value;
    select_font(&ctx, BUTTON, hdc);
    Some((ctx, memory, hdc))
}

/// The button painted: its client area's pixels, row by row.
fn painted(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> Vec<Vec<gfx::Rgb>> {
    paint_button(ctx, memory, BUTTON, hdc);
    let shared = ctx.shared.borrow();
    let (cw, ch) = client_size(shared.gui.window(BUTTON).unwrap());
    let surface = &shared.gdi.surfaces[&PARENT];
    (0..ch).map(|y| (0..cw).map(|x| surface.get(10 + x, 10 + y).unwrap() & 0xFF_FFFF).collect()).collect()
}

/// As the probe prints them: the rows of the box, and each run of rows
/// with dark pixels beside it, with the columns they take.
fn seen(rows: &[Vec<gfx::Rgb>]) -> (String, Vec<[i32; 4]>) {
    let ground = *rows.last().unwrap().last().unwrap();
    let boxed: Vec<usize> = (0..rows.len()).filter(|&y| rows[y][..13].iter().any(|c| *c != ground)).collect();
    let dark = |c: &gfx::Rgb| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 0x180;
    let mut ink: Vec<[i32; 4]> = Vec::new();
    for (y, row) in rows.iter().enumerate() {
        let columns: Vec<usize> = (15..row.len()).filter(|&x| dark(&row[x])).collect();
        let (Some(&first), Some(&last)) = (columns.first(), columns.last()) else { continue };
        let (y, first, last) = (y as i32, first as i32, last as i32);
        match ink.last_mut().filter(|run| run[1] == y) {
            Some(run) => *run = [run[0], y + 1, run[2].min(first), run[3].max(last + 1)],
            None => ink.push([y, y + 1, first, last + 1]),
        }
    }
    (format!("{}..{}", boxed[0], boxed[boxed.len() - 1] + 1), ink)
}

/// "a..b x c..d" and "l,t..r,b" as four numbers.
fn numbers(text: &str) -> [i32; 4] {
    let found: Vec<i32> = text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect();
    found.try_into().unwrap_or_else(|_| panic!("{text}"))
}

/// A line's box, inks and focus rectangle.
fn answer(text: &str) -> (&str, Vec<[i32; 4]>, [i32; 4]) {
    let (text, focus) = text.split_once(" focus ").unwrap();
    let mut parts = text.split(" ink ");
    let boxed = parts.next().unwrap().trim_start_matches("box ");
    (boxed, parts.map(numbers).collect(), numbers(focus))
}

/// Every kept line in DejaVu Sans: the box, where each line of text is,
/// and the focus rectangle, of a check box and of a radio button. (A
/// label at the left starts at 17 in OTW, whatever the font.)
#[test]
fn the_lines_and_the_box_are_where_windows_draws_them() {
    let (mut themed, mut checked) = (true, 0);
    for line in WINDOWS.lines() {
        if let Some(version) = line.strip_prefix("comctl32 ") {
            themed = version == "6";
        }
        let Some((head, want)) = line.strip_prefix("check ").and_then(|l| l.split_once(": ")) else { continue };
        let (how, rest) = head.split_once(" text ").unwrap();
        let (text, size) = rest.split_once(' ').unwrap();
        let (place, face) = match how.strip_prefix("multi ") {
            Some(place) => (place, -16),
            None => match how.split_once(" DejaVu Sans ") {
                Some((place, face)) => (place, face.parse().unwrap()),
                None => continue,
            },
        };
        let size = size.split_once('x').map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap())).unwrap();
        let (boxed, mut inks, mut focus) = answer(want);
        let several = text != "1";
        // The places Windows gives, moved to where OTW's label starts:
        // 13, half a "0" and 2 of version 5 are Windows'.
        if style_of(place) & BS_CENTER == 0 {
            let windows = 13 + if face == -24 { 7 } else { 5 } + if themed { 0 } else { 2 };
            for ink in &mut inks {
                (ink[2], ink[3]) = (ink[2] + 17 - windows, ink[3] + 17 - windows);
            }
            focus = [15, focus[1], (focus[2] - 1 + 17 - windows + 2).min(size.0), focus[3]];
        }
        for kind in [3, 9] {
            let Some((ctx, mut memory, hdc)) = button(kind | BS_MULTILINE | style_of(place), TEXTS[text.parse::<usize>().unwrap()], size, face, themed) else { return };
            let window = ctx.shared.borrow().gui.window(BUTTON).cloned().unwrap();
            let lines = lines_of(&ctx, hdc, &window, &crate::win32::unicode::title_units(&window.title));
            assert_eq!(lines.is_some(), several, "{line}");
            if let Some(lines) = lines {
                assert_eq!([lines.focus.left, lines.focus.top, lines.focus.right, lines.focus.bottom], focus, "{line}: the focus rectangle");
            }
            let (box_rows, ink) = seen(&painted(&ctx, &mut memory, hdc));
            if kind == 3 || themed {
                assert_eq!(box_rows, boxed, "{line}: the box of {kind}");
            }
            assert_eq!(ink, inks, "{line}: the text of {kind}");
            checked += 1;
        }
    }
    assert_eq!(checked, 68, "every line replayed");
}

/// The box beside the first or last line in every font measured, and how
/// wide a box is for its label to be one line.
#[test]
fn the_box_and_the_room_follow_the_font() {
    let (mut themed, mut heights, mut checked) = (true, std::collections::HashMap::new(), 0);
    for line in WINDOWS.lines() {
        if let Some(version) = line.strip_prefix("comctl32 ") {
            themed = version == "6";
        } else if let Some((font, rest)) = line.strip_prefix("room ").and_then(|l| l.split_once(": line ")) {
            heights.insert(font, rest.split(',').next().unwrap().parse::<i32>().unwrap());
            if font != "DejaVu Sans -16" {
                continue;
            }
            let from: i32 = rest.split("one line from ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
            for (width, several) in [(from, false), (from - 1, true)] {
                let Some((ctx, _, hdc)) = button(3 | BS_MULTILINE, "Hag one Hag two", (width, 60), -16, themed) else { return };
                let window = ctx.shared.borrow().gui.window(BUTTON).cloned().unwrap();
                let units: Vec<u16> = "Hag one Hag two".encode_utf16().collect();
                assert_eq!(lines_of(&ctx, hdc, &window, &units).is_some(), several, "{line}: {width} wide");
            }
            checked += 1;
        } else if let Some((place, rest)) = line.strip_prefix("check ").and_then(|l| l.split_once(' ')).filter(|(place, _)| *place != "multi") {
            let font = rest.split(" text ").next().unwrap();
            let rows = answer(rest.split_once(": ").unwrap().1).0;
            let (top, bottom) = rows.split_once("..").map(|(t, b)| (t.parse::<i32>().unwrap(), b.parse::<i32>().unwrap())).unwrap();
            let (above, below) = box_gaps(heights[font]);
            assert_eq!(if place == "top" { above } else { below }, if place == "top" { top } else { 101 - bottom }, "{line}");
            checked += 1;
        }
    }
    assert_eq!(checked, 16, "every line replayed");
}

/// A label that is one line is drawn to the pixel as without
/// BS_MULTILINE, focused and disabled too, in a TrueType font and in the
/// bitmap face.
#[test]
fn a_label_of_one_line_is_drawn_as_it_was() {
    for (kind, face, themed, disabled) in [(3, -16, true, false), (3, -16, false, true), (9, -16, true, true), (9, 0, false, false), (3, 0, false, true)] {
        let paint = |style: u32| {
            let (ctx, mut memory, hdc) = button(kind | style, "&Hag one", (150, 30), face, themed)?;
            ctx.shared.borrow_mut().gui.focus_hwnd = BUTTON;
            ctx.shared.borrow_mut().gui.window_mut(BUTTON).unwrap().disabled = disabled;
            Some(painted(&ctx, &mut memory, hdc))
        };
        let (Some(plain), Some(multi)) = (paint(0), paint(BS_MULTILINE)) else { return };
        assert!(plain == multi, "kind {kind}, font {face}");
        let (_, ink) = seen(&plain);
        assert!(disabled || !ink.is_empty(), "the label is drawn");
    }
}

/// The bitmap face's lines (an installer's MS Sans Serif), the mnemonic
/// under its own letter, and a disabled label.
#[test]
fn several_lines_in_the_bitmap_face_and_disabled() {
    let label = "Do not use the folder\n&Enable this to keep the settings beside the program. Another line it is";
    let Some((ctx, mut memory, hdc)) = button(3 | BS_MULTILINE | BS_TOP, label, (300, 80), 0, false) else { return };
    let window = ctx.shared.borrow().gui.window(BUTTON).cloned().unwrap();
    let lines = lines_of(&ctx, hdc, &window, &crate::win32::unicode::title_units(label)).expect("several lines");
    let height = label_extent(&ctx, hdc, &[0x48]).1;
    let count = (lines.focus.bottom - lines.focus.top - 1) / height;
    assert!(count >= 3, "{count} lines of {height}");
    let rows = painted(&ctx, &mut memory, hdc);
    let inked = |rows: &[Vec<gfx::Rgb>], n: i32| (1 + n * height..1 + (n + 1) * height).any(|y| rows[y as usize][15..].contains(&0));
    assert!((0..count).all(|n| inked(&rows, n)), "each line is drawn");
    // The mnemonic is all that a label without the "&" lacks: under the
    // second line's first letter.
    let letter = label_extent(&ctx, hdc, &[0x45]).0;
    let Some((other, mut other_memory, other_hdc)) = button(3 | BS_MULTILINE | BS_TOP, &label.replace('&', ""), (300, 80), 0, false) else { return };
    let plain = painted(&other, &mut other_memory, other_hdc);
    let marked: Vec<(i32, i32)> = (0..80).flat_map(|y| (0..300).map(move |x| (x, y))).filter(|&(x, y)| rows[y as usize][x as usize] != plain[y as usize][x as usize]).collect();
    assert!(!marked.is_empty() && marked.iter().all(|&(x, y)| (17..=17 + letter).contains(&x) && (1 + height..1 + 2 * height).contains(&y)), "the mnemonic is on its line: {marked:?}");
    ctx.shared.borrow_mut().gui.window_mut(BUTTON).unwrap().disabled = true;
    let grey = painted(&ctx, &mut memory, hdc);
    assert!(!grey.iter().any(|row| row[15..].contains(&0)), "disabled, nothing is black");
    assert!(grey.iter().any(|row| row[15..].contains(&sys_color(16))) && grey.iter().any(|row| row[15..].contains(&sys_color(20))), "but grey with a light edge");
}
