//! SetTextCharacterExtra where the transform flips x or y (#1502):
//! `testdata/cell1502-windows.txt` is scripts/windows-oracle/cell1360.c
//! round 1502 on Windows Server 2025 (run 51225230883; Server 2022, x86
//! and x64 the same): MS Sans Serif and DejaVu Sans NONANTIALIASED in 16
//! modes (unflipped, scaled, world flips, mappings flipping x by 1 and 2
//! in both graphics modes, flipping y, MM_LOMETRIC, mirrored DCs), "H",
//! "Hi", "Hel", "Hello" and "Hello World" with extras of 0, 1, 2, 3, 5
//! and -2: GetTextExtentPoint32W and GetTextExtentExPointW; then "Hi"
//! and "Hello" with extras of 3 and 5 drawn as the main round's lines
//! TA_LEFT, TA_RIGHT and TA_UPDATECP.
//!
//! What Windows does (`gdi::extent_steps`): GetTextExtentPoint32 takes
//! the extra off each character where the transform flips x (a mapping of
//! -1 by 1 in GM_COMPATIBLE or GM_ADVANCED, a world transform of (-1, 1)
//! or (-1, -1); not a mirrored DC, not a flip of y), and keeps a
//! character's advance alone where its advance and the extra would come
//! to nothing or less, on the device; GetTextExtentExPoint never takes it
//! off; ExtTextOut draws it whole, along the run.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::gdi::extent_steps;

const WINDOWS_1502: &str = include_str!("testdata/cell1502-windows.txt");

/// An extent line: mode, font, text, extra, and GetTextExtentPoint32's
/// width and height.
struct ExtentLine {
    mode: String,
    font: String,
    text: String,
    extra: i32,
    ext: [i32; 2],
}

fn extent_lines() -> Vec<ExtentLine> {
    let mut out = Vec::new();
    for line in WINDOWS_1502.lines().filter_map(|l| l.strip_prefix("1502 ")) {
        let Some((head, rest)) = line.split_once(": ext ").filter(|(head, _)| head.contains("| extra ")) else { continue };
        let (mode, head) = head.split_once(' ').unwrap();
        let (font, head) = head.split_once(' ').unwrap();
        let (text, extra) = head[1..].split_once("| extra ").unwrap();
        let w: Vec<i32> = rest.split(' ').filter_map(|v| v.parse().ok()).collect();
        out.push(ExtentLine { mode: mode.into(), font: font.into(), text: text.replace('_', " "), extra: extra.parse().unwrap(), ext: [w[0], w[1]] });
    }
    out
}

/// OTW's GetTextExtentPoint32W of a line's case.
fn ours_extent(ctx: &ApiContext, memory: &mut Reads, canvas: &mut Canvas, line: &ExtentLine) -> [i32; 2] {
    let mode = CELL_MODES.iter().find(|m| m.name == line.mode).unwrap();
    let dc = cell_dc(ctx, memory, canvas, mode);
    cell_font(ctx, memory, dc, &line.font);
    gdi(ctx, memory, "SetTextCharacterExtra", &[dc, line.extra as u32]);
    let n = utf16(memory, WIDE_TEXT, &line.text);
    gdi(ctx, memory, "GetTextExtentPoint32W", &[dc, WIDE_TEXT, n, 0xB00]);
    let ext = ints(memory, 0xB00, 2);
    [ext[0], ext[1]]
}

/// GetTextExtentPoint32W with SetTextCharacterExtra is Windows' wherever
/// OTW's font measures the text as Windows' does without it: of the 960
/// lines, all but those of the modes where Windows draws MS Sans Serif in
/// a TrueType stand-in (world transforms that flip, the mirrored DC in
/// GM_ADVANCED, a mapping flipping x in GM_ADVANCED: #1511), whose
/// extents without an extra are not Windows' either. MM_LOMETRIC's too,
/// where the extra is a fraction of a pixel (#1512: in sixteenths each,
/// `DeviceFont::extra_sixteenths`).
#[test]
fn the_extent_with_an_extra_is_windows_where_the_text_is() {
    let dejavu = ours("DejaVu Sans");
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CELL_FRAME);
    let lines = extent_lines();
    assert_eq!(lines.len(), 960);
    let (mut same, mut wrong) = (0, Vec::new());
    for line in lines.iter().filter(|l| dejavu || l.font == "mssans") {
        let ours = ours_extent(&ctx, &mut memory, &mut canvas, line);
        if ours == line.ext {
            same += 1;
            continue;
        }
        // Not the extra's: the same text with none is not Windows' either.
        let plain = lines.iter().find(|l| l.mode == line.mode && l.font == line.font && l.text == line.text && l.extra == 0).unwrap();
        let plain_ours = ours_extent(&ctx, &mut memory, &mut canvas, plain);
        if plain_ours == plain.ext {
            wrong.push(format!("{} {} |{}| extra {}: windows {:?}, ours {:?}", line.mode, line.font, line.text, line.extra, line.ext, ours));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    if dejavu {
        // (Of the 960; the others are those of MS Sans Serif's TrueType
        // stand-in and two whose text without an extra is not Windows'
        // either. 718 of the 900 but MM_LOMETRIC's before #1512, when its
        // 60 were left out, 51 of them Windows'.)
        assert_eq!(same, 778);
    }
}

/// The lines drawn with an extra (round 1502's "eN", "eNR", "eNU"): where
/// OTW draws the text as Windows does (its extent and ink), the
/// background and the position TA_UPDATECP leaves are Windows'.
#[test]
fn a_run_with_an_extra_fills_and_moves_as_on_windows() {
    let dejavu = ours("DejaVu Sans");
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CELL_FRAME);
    let drawn: String = WINDOWS_1502.lines().filter_map(|l| l.strip_prefix("1502 ")).filter(|l| l.contains(" ink ")).map(|l| format!("{l}\n")).collect();
    let lines = cells_in(&drawn);
    assert_eq!(lines.len(), 384);
    let (mut same_text, mut wrong) = (0, Vec::new());
    for line in lines.iter().filter(|l| dejavu || l.font == "mssans") {
        let ours = ours_cell(&ctx, &mut memory, &mut canvas, line);
        if ours.ext != line.ext || ours.ink != line.ink {
            continue;
        }
        same_text += 1;
        if ours.cell != line.cell || ours.pos != line.pos {
            wrong.push(format!("{} {} |{}| {}: windows {:?} {:?}, ours {:?} {:?}", line.mode, line.font, line.text, line.align, line.cell, line.pos, ours.cell, ours.pos));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    if dejavu {
        // (Of 384: the others MS Sans Serif's stand-in's, #1511, or
        // lines whose ink is not Windows'. 216 of the 360 but
        // MM_LOMETRIC's before #1512, when its 24 were left out.)
        assert_eq!(same_text, 239);
    }
}

/// `testdata/cell1512-windows.txt`: cell1360.c round 1512 on Windows
/// Server 2025 (run 51237227649; Server 2022 the same): MS Sans Serif and
/// DejaVu Sans NONANTIALIASED where a logical unit is not a whole number
/// of pixels (world scales of 1.5 by 1 and 1.25, MM_LOMETRIC in both
/// graphics modes, a mapping of 3 by 2), "Hi", "Hello" and "Hello World"
/// with extras of 1, 2, 3, 5 and -2, TA_LEFT, TA_RIGHT, TA_CENTER and
/// each with TA_UPDATECP, from logical x 0 and 1; and round 1512b's
/// (run 51238980219, both the same): those lines with extras of -1, -2,
/// -3 and -6, which leave characters nothing or less, unscaled (comp,
/// adv), at world scales of 2 by 1 and 1.5 by 1 and on MM_LOMETRIC.
const WINDOWS_1512: &str = include_str!("testdata/cell1512-windows.txt");

/// Round 1512's lines: GetTextExtentPoint32 is Windows' in each (the
/// extra in sixteenths of a pixel, the line scaled back as a whole:
/// `DeviceFont::extra_sixteenths`), and where OTW draws the text as
/// Windows does (its ink), the background reaches the pixel the run's
/// exact length ends in (`text::run_reach`), TA_RIGHT and TA_CENTER
/// place it by its nearest pixel, and TA_UPDATECP moves the position by
/// the exact length (`cp::Along::Sixteenths`), as on Windows.
#[test]
fn a_fractional_extra_is_measured_filled_and_moved_as_on_windows() {
    let dejavu = ours("DejaVu Sans");
    let (ctx, mut memory) = setup();
    let mut canvas = Canvas::new(&ctx, &mut memory, &CELL_FRAME);
    let kept: String = WINDOWS_1512.lines().filter_map(|l| l.strip_prefix("1512 ").or_else(|| l.strip_prefix("1512b "))).map(|l| format!("{l}\n")).collect();
    let lines = cells_in(&kept);
    assert_eq!(lines.len(), 3240);
    let (mut extents, mut same_text, mut wrong) = (0, 0, Vec::new());
    for line in lines.iter().filter(|l| dejavu || l.font == "mssans") {
        let ours = ours_cell(&ctx, &mut memory, &mut canvas, line);
        if ours.ext != line.ext {
            wrong.push(format!("{} {} |{}| {}: extent windows {:?}, ours {:?}", line.mode, line.font, line.text, line.align, line.ext, ours.ext));
            continue;
        }
        extents += 1;
        if ours.ink != line.ink {
            continue;
        }
        same_text += 1;
        if ours.cell != line.cell || ours.pos != line.pos {
            wrong.push(format!("{} {} |{}| {} at {}: windows {:?} {:?}, ours {:?} {:?}", line.mode, line.font, line.text, line.align, line.at, line.cell, line.pos, ours.cell, ours.pos));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    if dejavu {
        // (Of the 3240 the extents all Windows'; the other 724 lines' ink
        // is not Windows', and their cells are not compared.)
        assert_eq!((extents, same_text), (3240, 2516));
    }
}

/// `extent_steps` on its own: Windows' steps of MS Sans Serif's "Hello"
/// (8 6 2 2 6) and "Hi" (8 2).
#[test]
fn an_extent_step_keeps_the_advance_where_the_extra_leaves_nothing() {
    let hello = [8, 6, 2, 2, 6];
    assert_eq!(extent_steps(&hello, &[3; 5], false), [11, 9, 5, 5, 9]);
    // Flipped x: 15, 9, 19 and 34 for extras of 3, 5, 1 and -2.
    assert_eq!(extent_steps(&hello, &[3; 5], true), [5, 3, 2, 2, 3]);
    assert_eq!(extent_steps(&hello, &[5; 5], true), [3, 1, 2, 2, 1]);
    assert_eq!(extent_steps(&hello, &[1; 5], true), [7, 5, 1, 1, 5]);
    assert_eq!(extent_steps(&hello, &[-2; 5], true), [10, 8, 4, 4, 8]);
    // Unflipped, -2: 18 (an 'l' of 2 less 2 is nothing: its 2).
    assert_eq!(extent_steps(&hello, &[-2; 5], false), [6, 4, 2, 2, 4]);
    // "Hi" flipped with 2: 8, not 6.
    assert_eq!(extent_steps(&[8, 2], &[2; 2], true), [6, 2]);
    // Fewer extras than advances: none after them.
    assert_eq!(extent_steps(&[8, 2], &[3], false), [11, 2]);
}
