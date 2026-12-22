//! What the text-extent calls answer for no text (#1405):
//! `testdata/ext1405-windows.txt` is what scripts/windows-oracle/ext1405.c
//! printed on Windows Server 2025 (run 51130718525; Server 2022 and the
//! 32-bit program the same, but for last errors, which are left out) for
//! Arial -16, the raster MS Sans Serif -13, the stock system and
//! default GUI fonts, in MM_TEXT and a mapping of 1 by 1 window to 2 by 3
//! viewport, count 0 with the text a valid empty string or NULL: every
//! GetTextExtentPoint and GetTextExtentExPoint, A, W and glyph indices,
//! answers 1 with 0 by 0 and no character fitting, alpDx untouched (not
//! the font's height, as OTW did); GetTabbedTextExtentW the font's height
//! (0 for NULL text), GetTabbedTextExtentA 0; DrawTextW with
//! DT_CALCRECT the height of one line with DT_SINGLELINE, else 1 with the
//! rectangle empty, DrawTextA 0 and the rectangle untouched.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const WINDOWS_1405: &str = include_str!("testdata/ext1405-windows.txt");

fn user(ctx: &ApiContext, memory: &mut Reads, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

const SIZE: u32 = 0x900;
const FIT: u32 = 0xA00;
const DX: u32 = 0xA10;
const RECT: u32 = 0xB00;
const WIDE: u32 = 0x1000;
const ANSI: u32 = 0x1100;
const SENTINEL: u32 = 7777;

/// The lines OTW gives for the empty text `label` ("\"\"" or "NULL") in a
/// font and a mode, as ext1405.c prints them (without the last error).
fn ours_for(ctx: &ApiContext, memory: &mut Reads, hdc: u32, prefix: &str, label: &str) -> Vec<String> {
    let (w, a) = if label == "NULL" { (0, 0) } else { (WIDE, ANSI) };
    memory.write_bytes(WIDE, &[0, 0]);
    memory.write_bytes(ANSI, &[0]);
    let mut out = Vec::new();
    let fresh = |memory: &mut Reads| {
        memory.write_u32(SIZE, SENTINEL);
        memory.write_u32(SIZE + 4, SENTINEL);
        memory.write_u32(FIT, 77);
        memory.write_u32(DX, SENTINEL);
    };
    let size = |memory: &mut Reads, ret: u32, fit: bool| {
        let s = ints(memory, SIZE, 2);
        let mut line = format!("ret {ret} cx {} cy {}", s[0], s[1]);
        if fit {
            line += &format!(" fit {} dx {}", ints(memory, FIT, 1)[0], ints(memory, DX, 1)[0]);
        }
        line
    };
    let push = |out: &mut Vec<String>, call: &str, tail: String| out.push(format!("{prefix} {call} {label}: {tail}"));
    for (call, text) in [("GetTextExtentPoint32W", w), ("GetTextExtentPoint32A", a), ("GetTextExtentPointW", w), ("GetTextExtentPointA", a)] {
        fresh(memory);
        let ret = gdi(ctx, memory, call, &[hdc, text, 0, SIZE]);
        push(&mut out, call, size(memory, ret, false));
    }
    for max in [0, 100] {
        for call in ["GetTextExtentExPointW", "GetTextExtentExPointA"] {
            let text = if call.ends_with('W') { w } else { a };
            fresh(memory);
            let ret = gdi(ctx, memory, call, &[hdc, text, 0, max, FIT, DX, SIZE]);
            push(&mut out, &format!("{call}(max {max},fit,dx)"), size(memory, ret, true));
            fresh(memory);
            let ret = gdi(ctx, memory, call, &[hdc, text, 0, max, 0, 0, SIZE]);
            push(&mut out, &format!("{call}(max {max},nofit,nodx)"), size(memory, ret, false));
        }
    }
    fresh(memory);
    let ret = gdi(ctx, memory, "GetTextExtentPointI", &[hdc, WIDE, 0, SIZE]);
    push(&mut out, "GetTextExtentPointI(0 glyphs)", size(memory, ret, false));
    fresh(memory);
    let ret = gdi(ctx, memory, "GetTextExtentPointI", &[hdc, 0, 0, SIZE]);
    push(&mut out, "GetTextExtentPointI(NULL,0)", size(memory, ret, false));
    for max in [0, 100] {
        fresh(memory);
        let ret = gdi(ctx, memory, "GetTextExtentExPointI", &[hdc, WIDE, 0, max, FIT, DX, SIZE]);
        push(&mut out, &format!("GetTextExtentExPointI(0 glyphs,max {max},fit,dx)"), size(memory, ret, true));
    }
    fresh(memory);
    let ret = gdi(ctx, memory, "GetTextExtentExPointI", &[hdc, 0, 0, 100, 0, 0, SIZE]);
    push(&mut out, "GetTextExtentExPointI(NULL,max 100,nofit)", size(memory, ret, false));
    for (call, text) in [("GetTabbedTextExtentW", w), ("GetTabbedTextExtentA", a)] {
        let ret = user(ctx, memory, call, &[hdc, text, 0, 0, 0]);
        push(&mut out, call, format!("ret {ret:#x} cx {} cy {}", ret & 0xFFFF, ret >> 16));
    }
    let rect = |memory: &mut Reads| memory.write_bytes(RECT, &[0, 0, 0, 0, 0, 0, 0, 0, 100, 0, 0, 0, 100, 0, 0, 0]);
    let drawn = |memory: &mut Reads, ret: u32| {
        let r = ints(memory, RECT, 4);
        format!("ret {ret} rect {} {} {} {}", r[0], r[1], r[2], r[3])
    };
    for (single, kind) in [(0, "multi"), (0x20, "SINGLELINE")] {
        for count in [0, u32::MAX] {
            if count != 0 && label == "NULL" {
                continue;
            }
            rect(memory);
            let ret = user(ctx, memory, "DrawTextW", &[hdc, w, count, RECT, 0x400 | single]);
            push(&mut out, &format!("DrawTextW(count {},{kind})", count as i32), drawn(memory, ret));
        }
    }
    rect(memory);
    let ret = user(ctx, memory, "DrawTextA", &[hdc, a, 0, RECT, 0x400]);
    push(&mut out, "DrawTextA(count 0,multi)", drawn(memory, ret));
    out
}

/// A font and a mode of the probe, as the keys of its lines name them.
fn probe_dc(ctx: &ApiContext, memory: &mut Reads, font: &str, mode: &str) -> u32 {
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    match font {
        "arial" => select_font(ctx, memory, hdc, "Arial", 400, -16, 0),
        "mssans" => select_font(ctx, memory, hdc, "MS Sans Serif", 400, -13, 0),
        "system" => {
            let stock = gdi(ctx, memory, "GetStockObject", &[13]);
            gdi(ctx, memory, "SelectObject", &[hdc, stock]);
        }
        _ => {
            let stock = gdi(ctx, memory, "GetStockObject", &[17]);
            gdi(ctx, memory, "SelectObject", &[hdc, stock]);
        }
    }
    if mode == "aniso2x3" {
        gdi(ctx, memory, "SetMapMode", &[hdc, MM_ANISOTROPIC]);
        gdi(ctx, memory, "SetWindowExtEx", &[hdc, 1, 1, 0]);
        gdi(ctx, memory, "SetViewportExtEx", &[hdc, 2, 3, 0]);
    }
    hdc
}

/// Every call Windows answers for no text, OTW answers as it does.
#[test]
fn text_extents_of_no_text_are_zero_by_zero_as_windows() {
    let (ctx, mut memory) = setup();
    let mut wrong = Vec::new();
    let mut checked = 0;
    for font in ["arial", "mssans", "system", "guifont"] {
        for mode in ["text", "aniso2x3"] {
            let hdc = probe_dc(&ctx, &mut memory, font, mode);
            for label in ["\"\"", "NULL"] {
                let prefix = format!("{font} {mode}");
                for ours in ours_for(&ctx, &mut memory, hdc, &prefix, label) {
                    let line = WINDOWS_1405.lines().find(|l| l.split_once(": ").map(|l| l.0) == ours.split_once(": ").map(|o| o.0)).unwrap_or_else(|| panic!("no line for {ours}"));
                    checked += 1;
                    if line != ours {
                        wrong.push(format!("windows {line}\n    ours {ours}"));
                    }
                }
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(checked, 8 * 46);
}

const WINDOWS_1436: &str = include_str!("testdata/scale1436-windows.txt");

/// A raster font's line height on a scaled DC (#1436, `testdata/
/// scale1436-windows.txt`, ext1405.c's round scale1436, run 51159216125,
/// Server 2025 and 2022 the same): MS Sans Serif -13, the stock System
/// font and the System font at 16, with and without a width of 7, in
/// MM_ANISOTROPIC with a window of 1, 2 and 3 and seven viewports:
/// tmHeight, the extent of "X", DrawTextW DT_SINGLELINE|DT_CALCRECT's
/// and GetTabbedTextExtentW's height of "" and "X". A cell of 16 where a
/// logical unit is 2, 3 or 4 pixels up the page is stretched that many
/// times and scaled back (16, as MM_TEXT's); the stock System font is no
/// height (16 device pixels: 5 at three).
#[test]
fn a_raster_fonts_line_height_on_a_scaled_dc_is_the_stretched_face_scaled_back() {
    let (ctx, mut memory) = setup();
    let (mut checked, mut halves, mut wrong, mut no_face) = (0, Vec::new(), Vec::new(), Vec::new());
    for line in WINDOWS_1436.lines() {
        // scale FONT VXxVY/WxW: tm H A D EL X CX CY dt0 R B dtX R B tab0 H tabX H
        let (head, tail) = line.split_once(": ").unwrap();
        let mut head = head.split(' ').skip(1);
        let (name, mode) = (head.next().unwrap(), head.next().unwrap());
        let (view, win) = mode.split_once('/').unwrap();
        let n = |t: &str, i: usize| -> u32 { t.split('x').nth(i).unwrap().parse().unwrap() };
        let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        match name {
            "mssans13" => select_font(&ctx, &mut memory, hdc, "MS Sans Serif", 400, -13, 0),
            "systemstock" => {
                let stock = gdi(&ctx, &mut memory, "GetStockObject", &[13]);
                gdi(&ctx, &mut memory, "SelectObject", &[hdc, stock]);
            }
            "system16" => select_font(&ctx, &mut memory, hdc, "System", 700, 16, 0),
            _ => select_font(&ctx, &mut memory, hdc, "System", 700, 16, 7),
        }
        gdi(&ctx, &mut memory, "SetMapMode", &[hdc, MM_ANISOTROPIC]);
        gdi(&ctx, &mut memory, "SetWindowExtEx", &[hdc, n(win, 0), n(win, 1), 0]);
        gdi(&ctx, &mut memory, "SetViewportExtEx", &[hdc, n(view, 0), n(view, 1), 0]);
        memory.write_bytes(WIDE, &[b'X', 0, 0, 0]);
        let tm = {
            gdi(&ctx, &mut memory, "GetTextMetricsW", &[hdc, 0x900]);
            ints(&mut memory, 0x900, 3)
        };
        gdi(&ctx, &mut memory, "GetTextExtentPoint32W", &[hdc, WIDE, 1, SIZE]);
        let x = ints(&mut memory, SIZE, 2);
        let mut draw = |text: u32, count: u32| {
            memory.write_bytes(RECT, &[0, 0, 0, 0, 0, 0, 0, 0, 100, 0, 0, 0, 100, 0, 0, 0]);
            let ret = user(&ctx, &mut memory, "DrawTextW", &[hdc, text, count, RECT, 0x420]);
            (ret, ints(&mut memory, RECT, 4)[3] as u32)
        };
        let (d0, dx) = (draw(WIDE + 2, 0), draw(WIDE, 1));
        let tab0 = user(&ctx, &mut memory, "GetTabbedTextExtentW", &[hdc, WIDE + 2, 0, 0, 0]) >> 16;
        let tabx = user(&ctx, &mut memory, "GetTabbedTextExtentW", &[hdc, WIDE, 1, 0, 0]) >> 16;
        let ours = format!("tm {} {} {} 0 X {} {} dt0 {} {} dtX {} {} tab0 {} tabX {}", tm[0], tm[1], tm[0] - tm[1], x[0], x[1], d0.0, d0.1, dx.0, dx.1, tab0, tabx);
        // Every line is Windows' where OTW has a face of the strike the
        // mapper gives the font at its device size; where it has none
        // (MS Sans Serif's 25, 29, 36 and 37, #1455), the face nearest
        // the cell is not Windows' strike, and the line is counted.
        let device = {
            let shared = ctx.shared.borrow();
            shared.gdi.dc_raster(&shared.gdi.dcs[&hdc].attrs)
        };
        let has_face = device.font.stretch().is_none_or(|s| [11, 13, 16, 20, 24].contains(&s.strike.cell));
        checked += 1;
        if ours == tail {
            continue;
        }
        if HALVES.contains(&format!("{name} {mode}").as_str()) {
            halves.push(format!("{name} {mode}\n  windows {tail}\n  ours    {ours}"));
        } else if has_face {
            wrong.push(format!("{name} {mode}\n  windows {tail}\n  ours    {ours}"));
        } else {
            no_face.push(format!("{name} {mode} {}", device.font.stretch().unwrap().strike.cell));
        }
    }
    assert_eq!((checked, halves.len()), (84, HALVES.len()), "{halves:#?}");
    assert_eq!(wrong, Vec::<String>::new());
    // (MS Sans Serif's strikes of 25, 29 and 36, where Windows' device
    // em is 20, 23 and 30 or 31.)
    assert_eq!(no_face, ["mssans13 5x7/1x1 36", "mssans13 2x3/2x2 25", "mssans13 4x3/2x2 25", "mssans13 5x7/2x2 29", "mssans13 5x7/3x3 36"]);
}

/// The line where Windows takes a half down that OTW takes up: the stock
/// System font's "X" of 9 device pixels where a unit is two thirds of a
/// pixel along the page and a third up it is 13 (13.5) on Windows, where
/// the reciprocal (1.5) every other extent of the rounds is scaled back
/// by (`mapping::Back::x`; MS Sans Serif's 7 in the same DC is 11, 10.5)
/// gives 14 (#1441, #1472, #1488).
const HALVES: [&str; 1] = ["systemstock 2x1/3x3"];
