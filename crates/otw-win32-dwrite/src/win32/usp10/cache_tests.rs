//! What a SCRIPT_CACHE keeps of the DC it was first used on (#1376):
//! `testdata/usp1376-windows.txt` is what scripts/windows-oracle/usp1289.c
//! printed with `usp1289.exe 1376 N`, each case in a process of its own,
//! on Windows Server 2025 (run 51073258479; Server 2022 the same line
//! for line): one cache used at a state A, then at B, at A again, then
//! freed and a new one used at B ("a", "b", "back", "f"), for MS Sans
//! Serif at no height (family 0) and Arial at -16 (family 1), the states
//! MM_TEXT, window 2 viewport 3, window 3 viewport 2, MM_LOMETRIC, a
//! world transform of 2, a second DC (MM_TEXT, window 2 viewport 3) and
//! the first DC with another height, another face and the other family
//! selected. Each line: ScriptShape's glyphs and ScriptPlace's advances
//! and ABC of "Ab cd", the advances of "Wmil" (glyphs the cache had not
//! met), ScriptGetGlyphABCWidth of 'A' and 'W', ScriptCacheGetHeight,
//! ScriptGetFontProperties and the device columns ScriptTextOut inks.
//! The `x` lines (run 51073887058): SetTextCharacterExtra and no DC.
//!
//! What it shows: the cache keeps everything of its first use, the
//! font's glyphs and every glyph's width as that DC realized it, the
//! height and the properties, and nothing revalidates it: given another
//! mapping, DC or font it answers as at first, until freed. Only
//! ScriptTextOut draws with the DC's font as it is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::gdi_support::*;
use crate::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("testdata/usp1376-windows.txt");

const MM_TEXT: u32 = 1;
const MM_LOMETRIC: u32 = 2;
const MM_ANISOTROPIC: u32 = 8;

/// A state: its name, the DC (0 or 1), the mapping mode, the window and
/// viewport extents, the world transform's scale and the font (0 the
/// family's, 1 another height, 2 another face, 3 the other family).
type State = (&'static str, usize, u32, i32, i32, f32, usize);

const STATES: [State; 10] = [
    ("text", 0, MM_TEXT, 0, 0, 1.0, 0),
    ("a15", 0, MM_ANISOTROPIC, 2, 3, 1.0, 0),
    ("d3", 0, MM_ANISOTROPIC, 3, 2, 1.0, 0),
    ("lom", 0, MM_LOMETRIC, 0, 0, 1.0, 0),
    ("w2", 0, MM_TEXT, 0, 0, 2.0, 0),
    ("dc2", 1, MM_TEXT, 0, 0, 1.0, 0),
    ("dc2a15", 1, MM_ANISOTROPIC, 2, 3, 1.0, 0),
    ("height", 0, MM_TEXT, 0, 0, 1.0, 1),
    ("face", 0, MM_TEXT, 0, 0, 1.0, 2),
    ("cross", 0, MM_TEXT, 0, 0, 1.0, 3),
];

/// Each family's fonts: face and lfHeight.
const FONTS: [[(&str, i32); 4]; 2] = [
    [("MS Sans Serif", 0), ("MS Sans Serif", -24), ("Courier", 0), ("Arial", -16)],
    [("Arial", -16), ("Arial", -24), ("Times New Roman", -16), ("MS Sans Serif", 0)],
];

/// Where the logical origin is on the device.
const ORIGIN: (i32, i32) = (20, 8);

struct Bench {
    dcs: [u32; 2],
    fonts: [[u32; 4]; 2],
}

fn bench(ctx: &ApiContext, memory: &mut Sparse) -> Bench {
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let mut dcs = [0; 2];
    for dc in &mut dcs {
        *dc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
        let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, W, H]);
        gdi(ctx, memory, "SelectObject", &[*dc, bitmap]);
        gdi(ctx, memory, "SetBkMode", &[*dc, 1]);
    }
    let mut fonts = [[0; 4]; 2];
    for (f, family) in FONTS.iter().enumerate() {
        for (k, &(face, height)) in family.iter().enumerate() {
            let mut logfont = vec![0u8; 60];
            logfont[..4].copy_from_slice(&height.to_le_bytes());
            logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
            logfont[23] = 1;
            logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
            let _ = memory.write_bytes(0x200, &logfont);
            fonts[f][k] = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
        }
    }
    for dc in dcs {
        gdi(ctx, memory, "SelectObject", &[dc, fonts[0][0]]);
    }
    Bench { dcs, fonts }
}

/// Puts the DC of `state` in it (SaveDC first): its DC and the saved
/// state's number.
fn enter(ctx: &ApiContext, memory: &mut Sparse, bench: &Bench, state: &State, family: usize) -> (u32, u32) {
    let &(_, dc, map, window, viewport, world, font) = state;
    let hdc = bench.dcs[dc];
    let saved = gdi(ctx, memory, "SaveDC", &[hdc]);
    gdi(ctx, memory, "SetMapMode", &[hdc, map]);
    if map == MM_ANISOTROPIC {
        gdi(ctx, memory, "SetWindowExtEx", &[hdc, window as u32, window as u32, 0]);
        gdi(ctx, memory, "SetViewportExtEx", &[hdc, viewport as u32, viewport as u32, 0]);
    }
    gdi(ctx, memory, "SetViewportOrgEx", &[hdc, ORIGIN.0 as u32, ORIGIN.1 as u32, 0]);
    if world != 1.0 {
        gdi(ctx, memory, "SetGraphicsMode", &[hdc, 2]);
        let xform: Vec<u8> = [world, 0.0, 0.0, world, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes(0x600, &xform);
        assert_eq!(gdi(ctx, memory, "SetWorldTransform", &[hdc, 0x600]), 1);
    }
    gdi(ctx, memory, "SelectObject", &[hdc, bench.fonts[family][font]]);
    (hdc, saved)
}

/// The device columns with ink, from the origin, as "A-B" runs.
fn columns(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> String {
    let p = pixels(ctx, memory, hdc);
    let inked: Vec<bool> = (0..W).map(|x| (0..H).any(|y| p[(y * W + x) as usize] != 0xFFFFFF)).collect();
    let mut out = Vec::new();
    let mut start = None;
    for (x, &ink) in inked.iter().chain([false].iter()).enumerate() {
        match (ink, start) {
            (true, None) => start = Some(x as i32),
            (false, Some(s)) => {
                out.push(format!("{}-{}", s - ORIGIN.0, x as i32 - 1 - ORIGIN.0));
                start = None;
            }
            _ => {}
        }
    }
    if out.is_empty() {
        "none".into()
    } else {
        out.join(" ")
    }
}

fn joined(values: &[i32]) -> String {
    values.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ")
}

/// Shapes and places `text` (at 0x1000 + 0x100 * at) with the cache at
/// 0x2200, its buffers at 0x3000 + 0x1000 * at: ScriptShape's HRESULT
/// and glyphs, ScriptPlace's HRESULT, advances and ABC.
fn shape_place(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, text: &str, at: u32) -> (u32, Vec<u16>, u32, Vec<i32>, Vec<i32>) {
    let chars = 0x1000 + 0x100 * at;
    let base = 0x3000 + 0x1000 * at;
    let len = put(memory, chars, text);
    assert_eq!(usp(ctx, memory, "ScriptItemize", &[chars, len, 16, 0, 0, base, base + 0x180]), S_OK);
    let shaped = usp(ctx, memory, "ScriptShape", &[hdc, 0x2200, chars, len, 64, base + 4, base + 0x300, base + 0x400, base + 0x500, base + 0x600]);
    let count = if shaped == S_OK { memory.read_u32(base + 0x600).unwrap() } else { 0 };
    let glyphs = u16s(memory, base + 0x300, count as usize);
    let placed = usp(ctx, memory, "ScriptPlace", &[hdc, 0x2200, base + 0x300, count, base + 0x500, base + 4, base + 0x700, base + 0x800, base + 0x900]);
    (shaped, glyphs, placed, i32s(memory, base + 0x700, count as usize), i32s(memory, base + 0x900, 3))
}

/// The probe's line for the cache at 0x2200 in `state`, from "shape" on.
fn line(ctx: &ApiContext, memory: &mut Sparse, bench: &Bench, state: &State, family: usize) -> String {
    let hdc = bench.dcs[state.1];
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, W, H, 0x00FF_0062]);
    let (hdc, saved) = enter(ctx, memory, bench, state, family);
    let (hr, glyphs, placed, advances, abc) = shape_place(ctx, memory, hdc, "Ab cd", 0);
    let glyph_list = glyphs.iter().map(|g| g.to_string()).collect::<Vec<_>>().join(" ");
    let mut out = format!("shape {hr:08x} {glyph_list} place {placed:08x} {} abc {}", joined(&advances), joined(&abc));
    let (new_shaped, new_glyphs, new_placed, new_advances, _) = shape_place(ctx, memory, hdc, "Wmil", 1);
    let new_hr = if new_shaped != S_OK { new_shaped } else { new_placed };
    out += &format!(" new {new_hr:08x} {}", joined(&new_advances));
    out += " gabc";
    for (k, glyph) in [glyphs[0], new_glyphs[0]].into_iter().enumerate() {
        let hr = usp(ctx, memory, "ScriptGetGlyphABCWidth", &[hdc, 0x2200, u32::from(glyph), 0x2A00]);
        if k == 0 {
            out += &format!(" {hr:08x}");
        }
        out += &format!(" {}", joined(&i32s(memory, 0x2A00, 3)));
    }
    let hr = usp(ctx, memory, "ScriptCacheGetHeight", &[hdc, 0x2200, 0x2B00]);
    out += &format!(" cheight {hr:08x} {}", memory.read_u32(0x2B00).unwrap() as i32);
    let _ = memory.write_u32(0x2C00, 16);
    let hr = usp(ctx, memory, "ScriptGetFontProperties", &[hdc, 0x2200, 0x2C00]);
    let props = u16s(memory, 0x2C04, 4).iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
    out += &format!(" props {hr:08x} {props}");
    let hr = usp(ctx, memory, "ScriptTextOut", &[hdc, 0x2200, 0, 0, 0, 0, 0x3004, 0, 0, 0x3300, glyphs.len() as u32, 0x3700, 0, 0x3800]);
    gdi(ctx, memory, "RestoreDC", &[hdc, saved]);
    if hr == S_OK {
        out += &format!(" sto {}", columns(ctx, memory, hdc));
    } else {
        out += &format!(" sto failed {hr:08x}");
    }
    out
}

fn free(ctx: &ApiContext, memory: &mut Sparse) {
    assert_eq!(usp(ctx, memory, "ScriptFreeCache", &[0x2200]), S_OK);
}

/// Windows' lines of each case: (case, family, A, B) and the a, b, back
/// and f lines from "shape" on.
fn cases() -> Vec<((usize, usize, String, String), Vec<(String, String)>)> {
    let mut out: Vec<((usize, usize, String, String), Vec<(String, String)>)> = Vec::new();
    for l in WINDOWS.lines() {
        let t: Vec<&str> = l.splitn(3, ' ').collect();
        if t[0] == "case" {
            let h: Vec<&str> = l.split_whitespace().collect();
            out.push(((h[1].parse().unwrap(), h[2].parse().unwrap(), h[3].into(), h[4].into()), Vec::new()));
        } else if t[0] != "x" {
            out.last_mut().unwrap().1.push((t[0].into(), t[2].into()));
        }
    }
    out
}

/// What of a line is compared with Windows': ScriptGetFontProperties'
/// HRESULT and wgBlank alone (which font the cache is for: 32 a raster
/// font's, 3 Arial's; OTW gives every raster font the System font's
/// wgDefault of 128, MS Sans Serif's is 129), and of a TrueType font's
/// (OTW's Arial is Liberation Sans, of other heights and ink) neither
/// ScriptPlace's ABC, ScriptCacheGetHeight nor ScriptTextOut's ink.
fn compared(line: &str) -> String {
    let raster = line.starts_with("shape 00000000 65 98 32 99 100 ");
    let (head, rest) = line.split_once(" props ").unwrap();
    let props: Vec<&str> = rest.split_whitespace().take(2).collect();
    let sto = rest.split_once(" sto ").map_or("", |s| s.1);
    if raster {
        return format!("{head} props {} sto {sto}", props.join(" "));
    }
    let (shape, place) = head.split_once(" abc ").unwrap();
    let (_, new) = place.split_once(" new ").unwrap();
    let (new, _) = new.split_once(" cheight ").unwrap();
    format!("{shape} new {new} props {}", props.join(" "))
}

/// A cache used first at A and then at B, at A again and freed, and a
/// new one at B: OTW's cache answers at B and back at A as OTW's at A in
/// every case of the probe (the cache keeps its first DC's font and
/// widths), and as Windows' wherever OTW's first use is Windows' (the
/// lines listed are first uses whose widths OTW does not yet have, so
/// their reuse is not compared either).
#[test]
fn a_script_cache_keeps_the_font_and_widths_of_its_first_dc() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let bench = bench(&ctx, &mut memory);
    let state = |name: &str| *STATES.iter().find(|s| s.0 == name).unwrap();
    let mut differ: Vec<String> = Vec::new();
    let mut reused = 0;
    let all = cases();
    assert_eq!(all.len(), 40);
    for ((n, family, a, b), windows) in all {
        let (a, b) = (state(&a), state(&b));
        let _ = memory.write_u32(0x2200, 0);
        let first = line(&ctx, &mut memory, &bench, &a, family);
        let then = line(&ctx, &mut memory, &bench, &b, family);
        let back = line(&ctx, &mut memory, &bench, &a, family);
        free(&ctx, &mut memory);
        let fresh = line(&ctx, &mut memory, &bench, &b, family);
        free(&ctx, &mut memory);
        // The cache answers as at first, at B and back at A; ScriptTextOut
        // alone draws with the DC.
        let measures = |l: &str| l.split_once(" sto ").unwrap().0.to_string();
        assert_eq!(measures(&then), measures(&first), "case {n}: at B");
        assert_eq!(back, first, "case {n}: back at A");
        let ours = [("a", &first), ("b", &then), ("back", &back), ("f", &fresh)];
        let same = |o: &str, w: &str| compared(o) == compared(w);
        let first_is_windows = same(&first, &windows[0].1);
        for ((tag, o), (wtag, w)) in ours.iter().zip(&windows) {
            assert_eq!(tag, wtag);
            // Where OTW's first use differs, its reuse is not compared.
            if (*tag == "b" || *tag == "back") && !first_is_windows {
                continue;
            }
            if (*tag == "b" || *tag == "back") && same(o, w) {
                reused += 1;
            }
            if !same(o, w) {
                eprintln!("{n} {tag}\n  ours    {o}\n  windows {w}");
                differ.push(format!("{n} {tag}"));
            }
        }
    }
    // What OTW does not yet give on first use (the cache then keeps it):
    let known = [
        // MS Sans Serif in MM_LOMETRIC: "Wmil" 34 30 7 8 for 34 29 8 8.
        "2 f", "11 a",
        // MS Sans Serif at -24: another strike in OTW (19 18 9 15 18 for
        // 15 14 6 12 14), so drawn with it its ink is other too.
        "6 b", "6 f", "14 a",
        // Courier: no strike of its own in OTW (MS Sans Serif's widths
        // for its 9s), drawn so too.
        "7 b", "7 f", "15 a",
        // A raster font's cache drawn on Arial's DC: its codes are drawn
        // as glyph indices ('^' at 0-6 in both), and Liberation Sans's
        // glyphs 98, 99 and 100 are not Arial's.
        "8 b", "36 b",
        // Arial where a unit is 3/2 of a pixel, in MM_LOMETRIC and under
        // a world transform of 2 (10 9 5 8 9 for 10 9 4 8 9; 11 8 5 8 8
        // for 11 5 5 8 8; 11 9 5 8 9 for 10 8 4 8 8).
        "20 f", "22 f", "25 f", "29 a", "31 a", "32 a", "33 a", "37 a", "38 f", "39 a",
        // Uniscribe's own font cache in the process: a fresh cache under
        // the world transform of 2 after one in MM_TEXT has MM_TEXT's
        // widths (11 9 4 8 9), and one in MM_TEXT after one under the
        // transform has the transform's (10 8 4 8 8): it does not tell the
        // two apart. Each case alone in a process gives the transform's.
        "23 f", "32 f",
    ];
    let mut known = known.to_vec();
    known.sort();
    differ.sort();
    assert_eq!(differ, known);
    // (Of the 80 reused lines, 62 follow a first use that is Windows';
    // all but the four drawn with fonts listed above are Windows'.)
    assert_eq!(reused, 58, "the reused lines that are Windows'");
}

/// Windows' `x` lines of a family: (tag, the rest).
fn extra_lines(family: usize) -> Vec<(String, String)> {
    let prefix = format!("x {family} ");
    WINDOWS.lines().filter_map(|l| l.strip_prefix(prefix.as_str())).map(|l| {
        let (tag, rest) = l.split_once(' ').unwrap();
        (tag.to_string(), rest.to_string())
    }).collect()
}

/// ScriptPlace leaves SetTextCharacterExtra out, a fresh cache's and a
/// reused one's alike ("Ab cd" 9 8 3 7 8 with an extra of 3), and a cache
/// used once places and gives its height with no DC, as at first, after
/// its DC's mapping changed.
#[test]
fn scriptplace_leaves_the_character_extra_out_and_a_cache_needs_no_dc() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let bench = bench(&ctx, &mut memory);
    for family in 0..2 {
        let (hdc, saved) = enter(&ctx, &mut memory, &bench, &STATES[0], family);
        let mut ours = Vec::new();
        let mut place = |memory: &mut Sparse, tag: &str, dc: u32| {
            let (shaped, _, placed, advances, _) = shape_place(&ctx, memory, dc, "Ab cd", 0);
            let hr = if shaped != S_OK { shaped } else { placed };
            ours.push((tag.to_string(), format!("{hr:08x} {}", joined(&advances))));
        };
        let _ = memory.write_u32(0x2200, 0);
        gdi(&ctx, &mut memory, "SetTextCharacterExtra", &[hdc, 0]);
        place(&mut memory, "e0", hdc);
        gdi(&ctx, &mut memory, "SetTextCharacterExtra", &[hdc, 3]);
        place(&mut memory, "e0then3", hdc);
        free(&ctx, &mut memory);
        place(&mut memory, "e3", hdc);
        gdi(&ctx, &mut memory, "SetTextCharacterExtra", &[hdc, 0]);
        place(&mut memory, "e3then0", hdc);
        free(&ctx, &mut memory);
        place(&mut memory, "plain", hdc);
        gdi(&ctx, &mut memory, "SetMapMode", &[hdc, MM_ANISOTROPIC]);
        gdi(&ctx, &mut memory, "SetWindowExtEx", &[hdc, 2, 2, 0]);
        gdi(&ctx, &mut memory, "SetViewportExtEx", &[hdc, 3, 3, 0]);
        place(&mut memory, "null", 0);
        place(&mut memory, "dc", hdc);
        let hr = usp(&ctx, &mut memory, "ScriptCacheGetHeight", &[0, 0x2200, 0x2B00]);
        ours.push(("cheight".into(), format!("{hr:08x} {}", memory.read_u32(0x2B00).unwrap() as i32)));
        free(&ctx, &mut memory);
        gdi(&ctx, &mut memory, "RestoreDC", &[hdc, saved]);
        let mut windows = extra_lines(family);
        if family == 1 {
            // (OTW's Arial, Liberation Sans, is 17 high at -16, Arial 18.)
            assert_eq!(ours.pop().unwrap().1, format!("{S_OK:08x} 17"));
            windows.pop();
        }
        assert_eq!(ours, windows, "family {family}");
    }
}

/// The scale a cache first used at window 3 viewport 2 places with is the
/// mapping's, wherever the viewport's origin is (#1396: at (40, 10) the
/// scale read from two device points came out a hair over 2/3 and placed
/// "Ab cd" 13 12 3 11 12; Windows has the 14 12 6 10 12 of `d3` at any
/// origin, measured at (20, 8) and (400, 400)).
#[test]
fn a_caches_scale_does_not_depend_on_the_viewports_origin() {
    let (ctx, mut memory) = crate::win32::nt6::testing::x86();
    let bench = bench(&ctx, &mut memory);
    let hdc = bench.dcs[0];
    for origin in [(0, 0), (20, 8), (40, 10), (400, 400), (-3000, 7), (100_000, 100_000)] {
        let saved = gdi(&ctx, &mut memory, "SaveDC", &[hdc]);
        gdi(&ctx, &mut memory, "SetMapMode", &[hdc, MM_ANISOTROPIC]);
        gdi(&ctx, &mut memory, "SetWindowExtEx", &[hdc, 3, 3, 0]);
        gdi(&ctx, &mut memory, "SetViewportExtEx", &[hdc, 2, 2, 0]);
        gdi(&ctx, &mut memory, "SetViewportOrgEx", &[hdc, origin.0 as u32, origin.1 as u32, 0]);
        let _ = memory.write_u32(0x2200, 0);
        let (shaped, _, placed, advances, _) = shape_place(&ctx, &mut memory, hdc, "Ab cd", 0);
        assert_eq!((shaped, placed, advances), (S_OK, S_OK, vec![14, 12, 6, 10, 12]), "origin {origin:?}");
        free(&ctx, &mut memory);
        gdi(&ctx, &mut memory, "RestoreDC", &[hdc, saved]);
    }
}
