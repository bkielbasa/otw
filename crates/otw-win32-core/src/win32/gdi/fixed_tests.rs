//! The fixed-pitch raster fonts (#1455), replaying what
//! scripts/windows-oracle/raster1290.c printed on Windows Server 2025
//! (2022 the same line for line):
//! - `testdata/fix1455-windows.txt` (round fix1455, run 51237736581):
//!   EnumFontFamiliesExW's strikes of Terminal, Courier and Fixedsys
//!   (`fe`), and their TEXTMETRICA at lfHeight -60 to 100, regular and
//!   bold, Terminal at widths 1 to 40 too, with the extent of "Hello,
//!   World", GetCharWidthA of seven bytes and three ink boxes (`f`);
//! - `testdata/fix1455b-windows.txt` (round fix1455b, run 51239361712):
//!   Terminal's characters and the ink of a character it lacks;
//! - `testdata/hfont1255-windows.txt`'s `pick` lines of Terminal.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::test_support::*;
use super::super::*;
use super::*;
use crate::win32::gfx::fixed_face::Default;

const FIX1455: &str = include_str!("testdata/fix1455-windows.txt");
const FIX1455B: &str = include_str!("testdata/fix1455b-windows.txt");
const HFONT1255: &str = include_str!("testdata/hfont1255-windows.txt");

/// An `f` line: the face, weight, height and width asked; TEXTMETRICA's
/// height, ascent, descent, internal leading, average and greatest
/// width, weight, overhang, digitized aspect x and y, default character;
/// the extent of "Hello, World"; GetCharWidthA of 'A', 'i', 'W', 0x01,
/// 0xB0, 0xDB and 0x80.
struct Line {
    face: String,
    weight: i32,
    height: i32,
    width: i32,
    tm: [i32; 11],
    ext: i32,
    cw: [i32; 7],
}

fn after<const N: usize>(words: &[&str], key: &str) -> [i32; N] {
    let at = words.iter().position(|w| *w == key).unwrap_or_else(|| panic!("no {key}"));
    core::array::from_fn(|i| words[at + 1 + i].parse().unwrap())
}

fn lines() -> Vec<Line> {
    FIX1455
        .lines()
        .filter(|l| l.starts_with("f \""))
        .map(|l| {
            let (face, rest) = l["f \"".len()..].split_once('"').unwrap();
            let words: Vec<&str> = rest.split_whitespace().collect();
            Line {
                face: face.to_string(),
                weight: after::<1>(&words, "wt")[0],
                height: after::<1>(&words, "h")[0],
                width: after::<1>(&words, "w")[0],
                tm: after(&words, "tm"),
                ext: after::<1>(&words, "ext")[0],
                cw: after(&words, "cw"),
            }
        })
        .collect()
}

/// Terminal's strikes are those EnumFontFamiliesExW gives, in its order:
/// cell, ascent, average width, weight, aspect and characters.
#[test]
fn terminals_strikes_are_the_fonts_windows_enumerates() {
    let enumerated: Vec<Vec<i32>> = FIX1455
        .lines()
        .filter(|l| l.starts_with("fe \"Terminal\""))
        .map(|l| {
            let words: Vec<&str> = l.split_whitespace().collect();
            after::<15>(&words, "tm").to_vec()
        })
        .collect();
    assert_eq!(enumerated.len(), TERMINAL.len());
    for (t, tm) in TERMINAL.iter().zip(&enumerated) {
        let ours = [t.face.cell, t.face.ascent, t.face.cell - t.face.ascent, 0, t.face.advance, t.face.advance, if t.face.heavy { 700 } else { 400 }, 0, t.aspect.0, t.aspect.1];
        assert_eq!(ours[..], tm[..10], "{t:?}");
        // (TEXTMETRICW's first, default and break characters.)
        assert_eq!([i32::from(t.chars[0]), i32::from(t.chars[2]), i32::from(t.chars[3])], [tm[10], tm[12], tm[13]], "{t:?}");
    }
    // Courier's and Fixedsys' strikes, as `face_of` has them.
    for l in FIX1455.lines().filter(|l| l.starts_with("fe \"Courier\"") || l.starts_with("fe \"Fixedsys\"")) {
        let (face, rest) = l["fe \"".len()..].split_once('"').unwrap();
        let words: Vec<&str> = rest.split_whitespace().collect();
        let tm = after::<4>(&words, "tm");
        let strike = strikes::Strike { cell: tm[0], internal: tm[3], average: after::<6>(&words, "tm")[4] };
        let fixed = face_of(face, strike).unwrap_or_else(|| panic!("{l}"));
        assert_eq!([fixed.cell, fixed.ascent], [tm[0], tm[1]], "{l}");
    }
}

/// What a strike and stretch give: the cell, ascent and average width.
fn realized(s: strikes::Stretch) -> [i32; 3] {
    [s.strike.cell * s.up, terminal_strike(s.strike).face.ascent * s.up, s.strike.average * s.along]
}

/// `pick_terminal` against every Terminal line Windows printed: with no
/// width all 161 of hfont1255's `pick` lines and all 161 of round
/// fix1455's, their cell, ascent, average width and aspect; with a width
/// all but 6 of hfont1255's 80 and 9 of fix1455's 160 (8 by 7 is the 8 by
/// 6 strike, not its 8 by 8; 32 by 15 to 17 the 16 twice up, not the 8 by
/// 6 four times up and three along; 32 by 29, 38 and 39 a stretch along
/// one less; 0 by 22 and 23 the 16 twice each way, alike but for the
/// aspect).
#[test]
fn terminals_strike_is_the_one_windows_picks() {
    let mut face = String::new();
    let (mut checked, mut wrong) = ([0; 2], [Vec::new(), Vec::new()]);
    for l in HFONT1255.lines() {
        if let Some(name) = l.strip_prefix("font \"") {
            face = name.trim_end_matches('"').to_string();
        }
        let Some(rest) = l.strip_prefix("pick h ").filter(|_| face == "Terminal") else { continue };
        let n: Vec<i32> = rest.replace(" w ", " ").replace(" tm ", " ").split_whitespace().map(|v| v.parse().unwrap()).collect();
        let kind = usize::from(n[1] != 0);
        checked[kind] += 1;
        if realized(pick_terminal(n[0], n[1], false, true)) != [n[2], n[3], n[7]] {
            wrong[kind].push((n[0], n[1]));
        }
    }
    assert_eq!(checked, [161, 80]);
    assert_eq!(wrong[0], []);
    assert_eq!(wrong[1], [(32, 15), (32, 16), (32, 17), (32, 29), (32, 38), (32, 39)]);
    let (mut checked, mut wrong) = ([0; 2], [Vec::new(), Vec::new()]);
    for line in lines().iter().filter(|l| l.face == "Terminal" && l.weight == 400) {
        let s = pick_terminal(line.height, line.width, false, true);
        let t = terminal_strike(s.strike);
        let kind = usize::from(line.width != 0);
        checked[kind] += 1;
        let [cell, ascent, average] = realized(s);
        if [cell, ascent, average, t.aspect.0 * s.up, t.aspect.1 * s.along] != [line.tm[0], line.tm[1], line.tm[4], line.tm[8], line.tm[9]] {
            wrong[kind].push((line.height, line.width));
        }
    }
    assert_eq!(checked, [161, 160]);
    assert_eq!(wrong[0], []);
    assert_eq!(wrong[1], [(0, 22), (0, 23), (8, 7), (32, 15), (32, 16), (32, 17), (32, 29), (32, 38), (32, 39)]);
    // The headline cases: no height is the 16 by 12, 8 to 11 the 8 by 6
    // (bold of its own), 12 to 15 the 12 by 8, 18 to 23 the 18 by 10, 40
    // the 8 by 6 five times, 46 the 16 three times, 100 the 18 five times;
    // under PROOF_QUALITY 24 the 18 unstretched.
    let at = |h: i32, w: i32| {
        let s = pick_terminal(h, w, false, true);
        (s.strike.cell, s.strike.average, s.up)
    };
    assert_eq!([at(0, 0), at(8, 0), at(11, 0), at(12, 0), at(18, 0), at(40, 0), at(46, 0), at(100, 0)], [(16, 12, 1), (8, 6, 1), (8, 6, 1), (12, 8, 1), (18, 10, 1), (8, 6, 5), (16, 12, 3), (18, 10, 5)]);
    assert_eq!([at(12, 1), at(12, 7), at(12, 12), at(8, 12), at(0, 16)], [(12, 5, 1), (12, 7, 1), (12, 16, 1), (8, 16, 1), (8, 8, 2)]);
    // Asked bold, 24 to 29 is the 8 by 6 (bold of its own) three times.
    let bold = pick_terminal(24, 0, true, true);
    assert_eq!((bold.strike.cell, bold.up), (8, 3));
    let proof = pick_terminal(24, 0, false, false);
    assert_eq!((proof.strike.cell, proof.up, proof.along), (18, 1, 1));
}

/// CreateFontIndirectA of this face, weight, height and width (at
/// DEFAULT_CHARSET, as the probe asks) in a DC.
fn dc_with(ctx: &ApiContext, memory: &mut Reads, face: &str, weight: i32, height: i32, width: i32) -> u32 {
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&height.to_le_bytes());
    logfont[4..8].copy_from_slice(&width.to_le_bytes());
    logfont[16..20].copy_from_slice(&weight.to_le_bytes());
    logfont[23] = 1;
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    gdi(ctx, memory, "SelectObject", &[dc, font]);
    dc
}

/// The line's values as OTW gives them.
fn measure(ctx: &ApiContext, memory: &mut Reads, dc: u32) -> ([i32; 11], i32, [i32; 7]) {
    assert_eq!(gdi(ctx, memory, "GetTextMetricsA", &[dc, 0x400]), 1);
    let tm = words(memory, 0x400, 11).iter().map(|&v| v as i32).collect::<Vec<_>>();
    let default = memory.read_bytes(0x400 + 46, 1).unwrap()[0];
    memory.write_bytes(0x900, b"Hello, World");
    assert_eq!(gdi(ctx, memory, "GetTextExtentPoint32A", &[dc, 0x900, 12, 0xB00]), 1);
    let ext = words(memory, 0xB00, 1)[0] as i32;
    let cw = [b'A', b'i', b'W', 0x01, 0xB0, 0xDB, 0x80].map(|b| {
        assert_eq!(gdi(ctx, memory, "GetCharWidthA", &[dc, u32::from(b), u32::from(b), 0xB10]), 1);
        words(memory, 0xB10, 1)[0] as i32
    });
    // (TEXTMETRICA: height, ascent, descent, internal and external
    // leading, average and greatest width, weight, overhang, aspect x, y.)
    let ours = [tm[0], tm[1], tm[2], tm[3], tm[5], tm[6], tm[7], tm[8], tm[9], tm[10], i32::from(default)];
    (ours, ext, cw)
}

/// GetTextMetricsA, GetTextExtentPoint32A and GetCharWidthA give Windows'
/// values for Terminal, Courier and Fixedsys at every line of round
/// fix1455 where OTW's mapper picks Windows' strike (all of Fixedsys',
/// Terminal's with no width but bold at 30 and -30, Courier's but where
/// `strikes::pick` differs, #1473): the strike's cell, ascent and
/// internal leading, its one width for every byte, regular and bold
/// (a pixel wider, GetCharWidthA a pixel more again: the overhang; but
/// Terminal's 8 by 6, bold of its own, the same), each stretched.
#[test]
fn a_fixed_pitch_raster_fonts_metrics_are_windows() {
    let (ctx, mut memory) = setup();
    let (mut checked, mut picked_elsewhere) = (Vec::new(), Vec::new());
    for line in lines().iter().filter(|l| ["Terminal", "Courier", "Fixedsys"].contains(&l.face.as_str())) {
        let dc = dc_with(&ctx, &mut memory, &line.face, line.weight, line.height, line.width);
        let (tm, ext, cw) = measure(&ctx, &mut memory, dc);
        let at = format!("{} wt {} h {} w {}", line.face, line.weight, line.height, line.width);
        if [tm[0], tm[1], tm[4], tm[8], tm[9]] != [line.tm[0], line.tm[1], line.tm[4], line.tm[8], line.tm[9]] {
            picked_elsewhere.push(at);
            continue;
        }
        assert_eq!((tm, ext), (line.tm, line.ext), "{at}");
        // (GetCharWidthA of a bold raster font is its advance on Windows
        // and the overhang more; OTW's leaves the overhang out, #1516.)
        let overhang = line.tm[7];
        assert_eq!(cw, line.cw.map(|w| w - overhang), "{at}");
        checked.push(line.face.clone());
    }
    let count = |face: &str| checked.iter().filter(|f| *f == face).count();
    assert_eq!((count("Terminal"), count("Courier"), count("Fixedsys")), (161 * 2 + 160 - 11, 161 * 2 - 16, 161 * 2), "{picked_elsewhere:?}");
    let courier: Vec<String> = [-58, 58, 72, 90, 94, 95, 97, 98].iter().flat_map(|h| [400, 700].map(|wt| format!("Courier wt {wt} h {h} w 0"))).collect();
    let terminal = ["wt 700 h -30 w 0", "wt 700 h 30 w 0", "wt 400 h 0 w 22", "wt 400 h 0 w 23", "wt 400 h 8 w 7", "wt 400 h 32 w 15", "wt 400 h 32 w 16", "wt 400 h 32 w 17", "wt 400 h 32 w 29", "wt 400 h 32 w 38", "wt 400 h 32 w 39"];
    let mut want: Vec<String> = courier.into_iter().chain(terminal.map(|t| format!("Terminal {t}"))).collect();
    want.sort();
    picked_elsewhere.sort();
    assert_eq!(picked_elsewhere, want);
}

/// A character Terminal lacks is drawn as its default character at each
/// strike (round fix1455b's TextOutW of U+03B1): the grave accent where
/// that is 96, nothing where 32, a filled box where 31.
#[test]
fn terminal_draws_a_lacking_character_as_its_strikes_default() {
    let (ctx, mut memory) = setup();
    let mut checked = 0;
    for l in FIX1455B.lines().filter(|l| l.starts_with("t ")) {
        let fields: Vec<&str> = l.split_whitespace().collect();
        let [height, width] = [after::<1>(&fields, "h")[0], after::<1>(&fields, "w")[0]];
        let dc = dc_with(&ctx, &mut memory, "Terminal", 400, height, width);
        assert_eq!(gdi(&ctx, &mut memory, "GetTextMetricsA", &[dc, 0x400]), 1);
        // (Not where OTW's mapper picks another strike: 8 by 7, its 8 by 6.)
        let tm = words(&mut memory, 0x400, 6);
        if [tm[0] as i32, tm[5] as i32] != after::<2>(&fields, "tm") {
            continue;
        }
        let chars = memory.read_bytes(0x400 + 44, 4).unwrap();
        assert_eq!(chars[..], after::<4>(&fields, "a").map(|c| c as u8), "{l}");
        let device = {
            let shared = ctx.shared.borrow();
            let attrs = shared.gdi.dcs.get(&dc).unwrap().attrs.clone();
            shared.gdi.dc_raster(&attrs)
        };
        let at = fields.iter().position(|w| *w == "wa").unwrap();
        let want = (fields[at + 2] != "none").then(|| core::array::from_fn::<i32, 4, _>(|i| fields[at + 2 + i].parse().unwrap()));
        let t = terminal_strike(device.font.stretch().unwrap().strike);
        match t.face.default {
            Default::Filled(_) => assert_eq!(ink(&device.face.as_default(), mixed::DEFAULT_BYTE), want, "{l}"),
            Default::Byte(byte) => {
                assert_eq!(want.is_some(), byte == b'`', "{l}");
                assert_eq!(device.face.default_glyph().bits, device.face.glyph(byte).bits, "{l}");
            }
        }
        checked += 1;
    }
    assert_eq!(checked, 22);
}

/// The ink box of a glyph drawn at 0: [left, top, right, bottom].
fn ink(face: &gfx::FontFace, byte: u8) -> Option<[i32; 4]> {
    let mut found: Option<[i32; 4]> = None;
    for y in 0..face.height {
        for x in 0..face.advance(byte) {
            if face.inked(byte, x, y) {
                let [l, t, r, b] = found.unwrap_or([x, y, x + 1, y + 1]);
                found = Some([l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)]);
            }
        }
    }
    found
}
