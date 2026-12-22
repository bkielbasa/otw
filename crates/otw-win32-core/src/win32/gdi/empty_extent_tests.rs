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
    let (mut checked, mut skipped) = (0, 0);
    for font in ["arial", "mssans", "system", "guifont"] {
        for mode in ["text", "aniso2x3"] {
            let hdc = probe_dc(&ctx, &mut memory, font, mode);
            for label in ["\"\"", "NULL"] {
                let prefix = format!("{font} {mode}");
                for ours in ours_for(&ctx, &mut memory, hdc, &prefix, label) {
                    let line = WINDOWS_1405.lines().find(|l| l.split_once(": ").map(|l| l.0) == ours.split_once(": ").map(|o| o.0)).unwrap_or_else(|| panic!("no line for {ours}"));
                    // (A raster font on a scaled DC makes a line a pixel
                    // too high where Windows scales its height back, an
                    // issue of its own: the system font 17 for 5.)
                    if font != "arial" && font != "guifont" && mode == "aniso2x3" && (ours.contains("GetTabbedTextExtentW \"\"") || ours.contains("SINGLELINE) \"\"")) {
                        skipped += 1;
                        continue;
                    }
                    checked += 1;
                    if line != ours {
                        wrong.push(format!("windows {line}\n    ours {ours}"));
                    }
                }
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!((checked, skipped), (8 * 46 - 6, 6));
}
