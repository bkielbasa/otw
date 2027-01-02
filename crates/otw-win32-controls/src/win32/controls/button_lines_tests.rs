//! Check boxes, radio buttons and push buttons of one and several lines
//! (#2555, #2560), replaying `testdata/npp2555-lines-windows.txt` and
//! `testdata/npp2560-buttons-windows.txt` (`npp2554.c`, run 52387855603,
//! Windows Server 2025, comctl32 6 and 5).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::button_lines::box_gaps;
use super::tests::*;
use super::*;

const WINDOWS: &str = include_str!("../testdata/npp2555-lines-windows.txt");
const BUTTONS_2560: &str = include_str!("../testdata/npp2560-buttons-windows.txt");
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
        "vcenter" => BS_TOP | BS_BOTTOM,
        "bottom" => BS_BOTTOM,
        "left" => BS_LEFT,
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
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, visible: true, width: 340, height: 220, ..Default::default() });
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

/// As the probe prints a push button: each run of rows in `5..h - 5` with
/// dark pixels in columns `6..w - 6`.
fn push_seen(rows: &[Vec<gfx::Rgb>]) -> Vec<[i32; 4]> {
    let dark = |c: &gfx::Rgb| (c >> 16 & 0xFF) + (c >> 8 & 0xFF) + (c & 0xFF) < 0x180;
    let (h, w) = (rows.len(), rows[0].len());
    let mut ink: Vec<[i32; 4]> = Vec::new();
    for (y, row) in rows.iter().enumerate().take(h - 5).skip(5) {
        let columns: Vec<usize> = (6..w - 6).filter(|&x| dark(&row[x])).collect();
        let (Some(&first), Some(&last)) = (columns.first(), columns.last()) else { continue };
        let (y, first, last) = (y as i32, first as i32, last as i32);
        match ink.last_mut().filter(|run| run[1] == y) {
            Some(run) => *run = [run[0], y + 1, run[2].min(first), run[3].max(last + 1)],
            None => ink.push([y, y + 1, first, last + 1]),
        }
    }
    ink
}

/// The bounding box of pixels changed when the button gains the focus,
/// from column `from_x` on (`13` for a check box or radio button).
fn focus_seen(before: &[Vec<gfx::Rgb>], after: &[Vec<gfx::Rgb>], from_x: usize) -> [i32; 4] {
    let (w, h) = (before[0].len() as i32, before.len() as i32);
    let (mut l, mut t, mut r, mut b) = (w, h, 0, 0);
    for (y, (row_a, row_b)) in before.iter().zip(after).enumerate() {
        for x in from_x..row_a.len() {
            if row_a[x] != row_b[x] {
                let (x, y) = (x as i32, y as i32);
                l = l.min(x);
                t = t.min(y);
                r = r.max(x + 1);
                b = y + 1;
            }
        }
    }
    [l, t, r, b]
}

/// "a..b x c..d" and "l,t..r,b" as four numbers.
fn numbers(text: &str) -> [i32; 4] {
    let found: Vec<i32> = text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(|n| n.parse().unwrap()).collect();
    found.try_into().unwrap_or_else(|_| panic!("{text}"))
}

/// A line's box, inks and focus rectangle.
fn answer(text: &str) -> (&str, Vec<[i32; 4]>, [i32; 4]) {
    let (head, focus) = match text.split_once(" focus ") {
        Some(pair) => pair,
        None => ("", text.trim_start_matches("focus ")),
    };
    let (boxed, inks) = match head.strip_prefix("ink ") {
        Some(inks) => ("", inks.split(" ink ").map(numbers).collect()),
        None => {
            let mut parts = head.split(" ink ");
            let boxed = parts.next().unwrap().trim_start_matches("box ");
            (boxed, parts.map(numbers).collect())
        }
    };
    (boxed, inks, numbers(focus))
}

/// Every kept multi-line check box and radio button line in DejaVu Sans:
/// the box, where each line of text is (at Windows' exact x from `13 +
/// width("0") / 2`), and the focus rectangle.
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
        let (boxed, inks, focus) = answer(want);
        for kind in [3, 9] {
            let Some((ctx, mut memory, hdc)) = button(kind | BS_MULTILINE | style_of(place), TEXTS[text.parse::<usize>().unwrap()], size, face, themed) else { return };
            let before = painted(&ctx, &mut memory, hdc);
            let (box_rows, ink) = seen(&before);
            if kind == 3 || themed {
                assert_eq!(box_rows, boxed, "{line}: the box of {kind}");
            }
            assert_eq!(ink, inks, "{line}: the text of {kind}");
            ctx.shared.borrow_mut().gui.focus_hwnd = BUTTON;
            let after = painted(&ctx, &mut memory, hdc);
            assert_eq!(focus_seen(&before, &after, 13), focus, "{line}: the focus rectangle of {kind}");
            checked += 1;
        }
    }
    assert_eq!(checked, 68, "every line replayed");
}

/// Check boxes and radio buttons of one line (and empty ones), with and
/// without BS_MULTILINE, follow BS_TOP, BS_VCENTER, BS_BOTTOM, BS_LEFT,
/// BS_CENTER and BS_RIGHT for the box, the label and the focus rectangle,
/// in comctl32 6 and 5 (#2560).
#[test]
fn a_check_box_or_radio_button_of_one_line_follows_its_alignment_and_font() {
    let (mut themed, mut checked) = (true, 0);
    for line in BUTTONS_2560.lines() {
        if let Some(version) = line.strip_prefix("comctl32 ") {
            themed = version == "6";
        }
        let Some((head, want)) = line.strip_prefix("check ").and_then(|l| l.split_once(": ")) else { continue };
        let (how, rest) = head.split_once(" text ").unwrap();
        let (text, size) = rest.split_once(' ').unwrap();
        let (multi, place) = match how.strip_prefix("multi ") {
            Some(place) => (BS_MULTILINE, place),
            None => (0, how.strip_prefix("single ").unwrap()),
        };
        let size = size.split_once('x').map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap())).unwrap();
        let (boxed, inks, focus) = answer(want);
        for kind in [3, 9] {
            let Some((ctx, mut memory, hdc)) = button(kind | multi | style_of(place), TEXTS[text.parse::<usize>().unwrap()], size, -16, themed) else { return };
            let before = painted(&ctx, &mut memory, hdc);
            let (box_rows, ink) = seen(&before);
            if kind == 3 || themed {
                assert_eq!(box_rows, boxed, "{line}: the box of {kind}");
            }
            assert_eq!(ink, inks, "{line}: the text of {kind}");
            ctx.shared.borrow_mut().gui.focus_hwnd = BUTTON;
            let after = painted(&ctx, &mut memory, hdc);
            assert_eq!(focus_seen(&before, &after, 13), focus, "{line}: the focus rectangle of {kind}");
            checked += 1;
        }
    }
    assert_eq!(checked, 368, "every one-line check and radio replayed");
}

/// Push buttons of one and several lines (`BS_MULTILINE`) break and place
/// their labels as Windows does across BS_TOP, BS_VCENTER, BS_BOTTOM,
/// BS_LEFT, BS_CENTER and BS_RIGHT, in comctl32 6 and 5 (#2560).
#[test]
fn a_push_button_breaks_and_places_its_label_as_windows() {
    let (mut themed, mut checked) = (true, 0);
    for line in BUTTONS_2560.lines() {
        if let Some(version) = line.strip_prefix("comctl32 ") {
            themed = version == "6";
        }
        let Some((head, want)) = line.strip_prefix("push ").and_then(|l| l.split_once(": ")) else { continue };
        let (how, rest) = head.split_once(" text ").unwrap();
        let (text, size) = rest.split_once(' ').unwrap();
        let (multi, place) = match how.strip_prefix("multi ") {
            Some(place) => (BS_MULTILINE, place),
            None => (0, how.strip_prefix("single ").unwrap()),
        };
        let size = size.split_once('x').map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap())).unwrap();
        let (_, inks, _) = answer(want);
        for kind in [0, 1] {
            let Some((ctx, mut memory, hdc)) = button(kind | multi | style_of(place), TEXTS[text.parse::<usize>().unwrap()], size, -16, themed) else { return };
            let ink = push_seen(&painted(&ctx, &mut memory, hdc));
            assert_eq!(ink, inks, "{line}: kind {kind}");
            checked += 1;
        }
    }
    assert_eq!(checked, 272, "every push line replayed");
}

/// The labels of push buttons of 20x13 and 24x16, larger than their room:
/// every pixel they change is one Windows' change, cut where Windows cuts
/// them ("..." in 16 pixels on 20x13 is blank in version 6 only).
#[test]
fn a_very_small_push_buttons_label_is_cut_where_windows_cuts_it() {
    let (mut themed, mut checked) = (true, 0);
    for line in include_str!("../testdata/bars2012-buttons-windows.txt").lines() {
        if let Some(version) = line.strip_prefix("comctl32 ") {
            themed = version == "6";
        }
        let Some((head, want)) = line.strip_prefix("button ").and_then(|l| l.split_once(": ")) else { continue };
        let words: Vec<&str> = head.split(' ').collect();
        let [multi, _, face, size, text] = words[..] else { panic!("{line}") };
        let style = if multi == "multi" { BS_MULTILINE } else { 0 };
        let size = size.split_once('x').map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap())).unwrap();
        let rows = |text: &str| {
            let (ctx, mut memory, hdc) = button(style, text, size, face.parse().unwrap(), themed)?;
            Some(painted(&ctx, &mut memory, hdc))
        };
        let (Some(empty), Some(labelled)) = (rows(""), rows(text)) else { return };
        let changed: Vec<String> = empty.iter().zip(&labelled).map(|(a, b)| a.iter().zip(b).map(|(a, b)| if a == b { '.' } else { '#' }).collect()).collect();
        assert_eq!(changed.join(" "), want.split_once(" = ").unwrap().0, "{head}, version 6: {themed}");
        checked += 1;
    }
    assert_eq!(checked, 16, "every line replayed");
}

/// The box beside the first or last line in every font measured, and how
/// wide a check box or push button is for its label to be one line in
/// comctl32 6 and 5.
#[test]
fn the_box_and_the_room_follow_the_font() {
    let (mut themed, mut heights, mut checked) = (true, std::collections::HashMap::new(), 0);
    for line in WINDOWS.lines() {
        if let Some(version) = line.strip_prefix("comctl32 ") {
            themed = version == "6";
        } else if let Some((font, rest)) = line.strip_prefix("room ").and_then(|l| l.split_once(": line ")) {
            heights.insert(font, rest.split(',').next().unwrap().parse::<i32>().unwrap());
        } else if let Some((place, rest)) = line.strip_prefix("check ").and_then(|l| l.split_once(' ')).filter(|(place, _)| *place != "multi") {
            let font = rest.split(" text ").next().unwrap();
            let rows = answer(rest.split_once(": ").unwrap().1).0;
            let (top, bottom) = rows.split_once("..").map(|(t, b)| (t.parse::<i32>().unwrap(), b.parse::<i32>().unwrap())).unwrap();
            let (above, below) = box_gaps(heights[font]);
            assert_eq!(if place == "top" { above } else { below }, if place == "top" { top } else { 101 - bottom }, "{line}");
            checked += 1;
        }
    }
    for line in BUTTONS_2560.lines() {
        if let Some(version) = line.strip_prefix("comctl32 ") {
            themed = version == "6";
        } else if let Some((font, rest)) = line.strip_prefix("room ").and_then(|l| l.split_once(": line ")) {
            let face = match font {
                "DejaVu Sans -16" => -16,
                "DejaVu Sans -24" => -24,
                _ => continue,
            };
            let after = rest.split("one line from ").nth(1).unwrap();
            let check_from: i32 = after.split(' ').next().unwrap().parse().unwrap();
            let push_from: i32 = after.split("(check) ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
            for (width, lines) in [(check_from, 1), (check_from - 1, 2)] {
                let Some((ctx, mut memory, hdc)) = button(3 | BS_MULTILINE | BS_TOP, "Hag one Hag two", (width, 190), face, themed) else { return };
                assert_eq!(seen(&painted(&ctx, &mut memory, hdc)).1.len(), lines, "{line}: check {width} wide");
            }
            for (width, lines) in [(push_from, 1), (push_from - 1, 2)] {
                let Some((ctx, mut memory, hdc)) = button(BS_MULTILINE | BS_TOP, "Hag one Hag two", (width, 190), face, themed) else { return };
                assert_eq!(push_seen(&painted(&ctx, &mut memory, hdc)).len(), lines, "{line}: push {width} wide");
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 18, "every room and font line replayed");
}

/// A label that is one line is drawn to the pixel as without
/// BS_MULTILINE, focused and disabled too, in a TrueType font and in the
/// bitmap face.
#[test]
fn a_label_of_one_line_is_drawn_as_it_was() {
    for (kind, face, themed, disabled) in [(3, -16, true, false), (3, -16, false, true), (9, -16, true, true), (9, 0, false, false), (3, 0, false, true), (0, -16, true, false), (0, 0, false, true)] {
        let paint = |style: u32| {
            let (ctx, mut memory, hdc) = button(kind | style, "&Hag one", (150, 30), face, themed)?;
            ctx.shared.borrow_mut().gui.focus_hwnd = BUTTON;
            ctx.shared.borrow_mut().gui.window_mut(BUTTON).unwrap().disabled = disabled;
            Some(painted(&ctx, &mut memory, hdc))
        };
        let (Some(plain), Some(multi)) = (paint(0), paint(BS_MULTILINE)) else { return };
        assert!(plain == multi, "kind {kind}, font {face}");
        if kind != 0 {
            let (_, ink) = seen(&plain);
            assert!(disabled || !ink.is_empty(), "the label is drawn");
        } else {
            let ink = push_seen(&plain);
            assert!(disabled || !ink.is_empty(), "the label is drawn");
        }
    }
}

/// The bitmap face's lines (an installer's MS Sans Serif), the mnemonic
/// under its own letter, and a disabled label.
#[test]
fn several_lines_in_the_bitmap_face_and_disabled() {
    let label = "Do not use the folder\n&Enable this to keep the settings beside the program. Another line it is";
    let Some((ctx, mut memory, hdc)) = button(3 | BS_MULTILINE | BS_TOP, label, (300, 80), 0, false) else { return };
    let height = label_extent(&ctx, hdc, &[0x48]).1;
    let zero = label_extent(&ctx, hdc, &[u16::from(b'0')]).0;
    let left = 13 + zero / 2 + 2;
    let rows = painted(&ctx, &mut memory, hdc);
    let count = (0..4).take_while(|&n| (1 + n * height..1 + (n + 1) * height).any(|y| rows[y as usize][15..].contains(&0))).count() as i32;
    assert!(count >= 3, "{count} lines of {height}");
    // The mnemonic is all that a label without the "&" lacks: under the
    // second line's first letter.
    let letter = label_extent(&ctx, hdc, &[0x45]).0;
    let Some((other, mut other_memory, other_hdc)) = button(3 | BS_MULTILINE | BS_TOP, &label.replace('&', ""), (300, 80), 0, false) else { return };
    let plain = painted(&other, &mut other_memory, other_hdc);
    let marked: Vec<(i32, i32)> = (0..80).flat_map(|y| (0..300).map(move |x| (x, y))).filter(|&(x, y)| rows[y as usize][x as usize] != plain[y as usize][x as usize]).collect();
    assert!(!marked.is_empty() && marked.iter().all(|&(x, y)| (left..=left + letter).contains(&x) && (1 + height..1 + 2 * height).contains(&y)), "the mnemonic is on its line: {marked:?}");
    ctx.shared.borrow_mut().gui.window_mut(BUTTON).unwrap().disabled = true;
    let grey = painted(&ctx, &mut memory, hdc);
    assert!(!grey.iter().any(|row| row[15..].contains(&0)), "disabled, nothing is black");
    assert!(grey.iter().any(|row| row[15..].contains(&sys_color(16))) && grey.iter().any(|row| row[15..].contains(&sys_color(20))), "but grey with a light edge");
}

/// A BS_MULTILINE push button shifts by (1, 1) when pressed in classic
/// mode, underlines its mnemonic on the wrapped line that holds it, dims
/// when disabled, and stays left of a split button's separator (#2560).
#[test]
fn a_multiline_push_button_handles_pressed_mnemonic_disabled_and_split() {
    let label = "Hag one\n&Hag two";
    let Some((ctx, mut memory, hdc)) = button(BS_MULTILINE, label, (150, 60), -16, false) else { return };
    let unpressed = push_seen(&painted(&ctx, &mut memory, hdc));
    assert_eq!(unpressed.len(), 2);
    ctx.shared.borrow_mut().gui.window_mut(BUTTON).unwrap().control.pressed = true;
    let pressed = push_seen(&painted(&ctx, &mut memory, hdc));
    assert_eq!(pressed, unpressed.iter().map(|&[t, b, l, r]| [t + 1, b + 1, l + 1, r + 1]).collect::<Vec<_>>(), "classic pressed shifts by (1, 1)");
    ctx.shared.borrow_mut().gui.window_mut(BUTTON).unwrap().control.pressed = false;
    // Mnemonic underline on the second line only.
    let with_amp = painted(&ctx, &mut memory, hdc);
    let Some((other, mut other_mem, other_hdc)) = button(BS_MULTILINE, &label.replace('&', ""), (150, 60), -16, false) else { return };
    let without_amp = painted(&other, &mut other_mem, other_hdc);
    let diff_rows: Vec<usize> = (5..55).filter(|&y| (6..144).any(|x| with_amp[y][x] != without_amp[y][x])).collect();
    assert!(!diff_rows.is_empty() && diff_rows.iter().all(|&y| y >= unpressed[1][0] as usize), "underline on the second line: {diff_rows:?}");
    // Disabled: no black text pixels in classic or themed mode.
    for themed in [false, true] {
        let Some((ctx, mut memory, hdc)) = button(BS_MULTILINE, label, (150, 60), -16, themed) else { return };
        ctx.shared.borrow_mut().gui.window_mut(BUTTON).unwrap().disabled = true;
        let grey = painted(&ctx, &mut memory, hdc);
        assert!(!grey.iter().skip(5).take(50).any(|row| row[6..144].contains(&0)), "themed {themed}: disabled text is not black");
    }
    // Split button (0xC): BS_RIGHT | BS_BOTTOM places lines left of the separator (150 - 15 - 1 = 134, inset 3 -> 132).
    let Some((ctx, mut memory, hdc)) = button(0xC | BS_MULTILINE | BS_RIGHT | BS_BOTTOM, "Hag one\nHag two", (150, 60), -16, true) else { return };
    let split_rows = painted(&ctx, &mut memory, hdc);
    assert_eq!(split_rows[4][134], split_button::SEPARATOR_DARK, "separator intact");
    let label_part: Vec<Vec<gfx::Rgb>> = split_rows.iter().map(|r| r[..134].to_vec()).collect();
    let split_ink = push_seen(&label_part);
    assert_eq!(split_ink.len(), 2);
    assert!(split_ink.iter().all(|r| r[3] <= 128 && r[2] > 60), "right-aligned inside split content: {split_ink:?}");
}

/// #2849: WinDirStat 2.9.3's radio button `"All Local Drives (\u{200E}C:\u{200E})"`
/// (and push buttons, right/center/multiline alignments, mnemonics,
/// `SetWindowTextW` and `BCM_GETIDEALSIZE`, in comctl32 5 and 6, TrueType
/// and bitmap faces) draws its closing bracket and lays out identically
/// to `"All Local Drives (C:)"`, matching `btn2849.c` on Windows Server
/// 2025 (run 53271822195).
#[test]
fn a_button_label_with_bidi_marks_draws_and_measures_as_without_them() {
    let pairs = [
        ("All Local Drives (C:)", "All Local Drives (\u{200E}C:\u{200E})", "All Local Drives (C:"),
        ("&All Local Drives (C:)", "&All Local Drives (\u{200E}C:\u{200E})", "&All Local Drives (C:"),
        ("All Local Drives (C:&)", "All Local Drives (\u{200E}C:\u{200E}&)", "All Local Drives (C:"),
    ];
    let styles = [
        ("radio", 9u32),
        ("radio_right", 9 | BS_RIGHT),
        ("radio_center", 9 | BS_CENTER),
        ("radio_multi", 9 | BS_MULTILINE),
        ("push", 0),
    ];
    for themed in [false, true] {
        for face in [-16, 0] {
            for &(plain, marked, truncated) in &pairs {
                for &(name, style) in &styles {
                    let render = |label: &str| {
                        let (ctx, mut memory, hdc) = button(style, label, (260, 40), face, themed)?;
                        let unfocused = painted(&ctx, &mut memory, hdc);
                        ctx.shared.borrow_mut().gui.focus_hwnd = BUTTON;
                        let focused = painted(&ctx, &mut memory, hdc);
                        let ideal = button_ideal_size(&ctx, BUTTON);
                        Some((unfocused, focused, ideal))
                    };
                    let (Some((pa, fa, ia)), Some((pb, fb, ib)), Some((pt, _, _))) =
                        (render(plain), render(marked), render(truncated))
                    else {
                        return;
                    };
                    assert!(
                        pb == pa,
                        "themed={themed} face={face} {name} {marked:?}: pixels differ from {plain:?}"
                    );
                    assert!(
                        pb != pt,
                        "themed={themed} face={face} {name} {marked:?}: closing ')' missing"
                    );
                    let from_x = if style == 0 { 0 } else { 13 };
                    assert_eq!(
                        focus_seen(&pa, &fa, from_x),
                        focus_seen(&pb, &fb, from_x),
                        "themed={themed} face={face} {name} {marked:?}: focus rect"
                    );
                    assert_eq!(ib, ia, "themed={themed} face={face} {name} {marked:?}: ideal size");
                }
            }
        }
    }
    // Setting the label via SetWindowTextW (WM_SETTEXT) on an existing radio button
    // preserves U+200E and still draws the closing bracket identically.
    let paint_settext = |label: &str| -> Option<Vec<Vec<gfx::Rgb>>> {
        let ctx = unicode_ctx();
        let (font, _) = dejavu(&ctx)?;
        let mut memory = Sparse::default();
        let hwnd = made(&ctx, &mut memory, true, "Button", "", 9);
        ctx.shared.borrow_mut().uxtheme.themed = true;
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().font = font;
        set_text_w(&ctx, &mut memory, hwnd, label);
        assert_eq!(get_text_w(&ctx, &mut memory, hwnd), label);
        let hdc = crate::win32::user::dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("GetDC".into()), &[hwnd], 0).unwrap().value;
        select_font(&ctx, hwnd, hdc);
        paint_button(&ctx, &mut memory, hwnd, hdc);
        let shared = ctx.shared.borrow();
        let (cw, ch) = client_size(shared.gui.window(hwnd).unwrap());
        let surface = &shared.gdi.surfaces[&0x20];
        Some((0..ch).map(|y| (0..cw).map(|x| surface.get(10 + x, 10 + y).unwrap() & 0xFF_FFFF).collect()).collect())
    };
    let (Some(via_settext), Some(via_plain)) = (paint_settext("All Local Drives (\u{200E}C:\u{200E})"), paint_settext("All Local Drives (C:)")) else { return };
    assert!(via_settext == via_plain, "SetWindowTextW radio button pixels");

    // Replay Windows' DejaVu Sans -16 ink and focus rectangles from btn2849v5/v6-windows.txt.
    for (themed, data) in [(false, include_str!("../testdata/btn2849v5-windows.txt")), (true, include_str!("../testdata/btn2849v6-windows.txt"))] {
        let mut replayed = 0;
        for line in data.lines() {
            let Some(rest) = line.strip_prefix("btn dejavu16 drives ") else { continue };
            let (kind, rest) = rest.split_once(": same=1 ink=").unwrap();
            let (inks, rest) = rest.split_once(" focus=").unwrap();
            let (focs, _) = rest.split_once(" ideal=").unwrap();
            let want_ink = numbers(inks.split_once('/').unwrap().1);
            let want_foc = numbers(focs.split_once('/').unwrap().1);
            let style = styles.iter().find(|&&(n, _)| n == kind).unwrap().1;
            let Some((ctx, mut memory, hdc)) = button(style, "All Local Drives (\u{200E}C:\u{200E})", (260, 40), -16, themed) else { return };
            let before = painted(&ctx, &mut memory, hdc);
            let got_ink = if style == 0 {
                let runs = push_seen(&before);
                [runs[0][2], runs[0][0], runs[0][3], runs.last().unwrap()[1]]
            } else {
                let (_, runs) = seen(&before);
                [runs[0][2], runs[0][0], runs[0][3], runs.last().unwrap()[1]]
            };
            assert_eq!(got_ink, want_ink, "themed={themed} {line}");
            if style != 0 {
                ctx.shared.borrow_mut().gui.focus_hwnd = BUTTON;
                let after = painted(&ctx, &mut memory, hdc);
                assert_eq!(focus_seen(&before, &after, 13), want_foc, "themed={themed} focus {line}");
            }
            replayed += 1;
        }
        assert_eq!(replayed, 5);
    }
}
