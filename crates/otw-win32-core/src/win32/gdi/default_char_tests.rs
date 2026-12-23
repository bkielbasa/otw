//! A raster font's default character (#1395), replaying what
//! scripts/windows-oracle/raster1290.c printed on Windows:
//! - `testdata/def1395-windows.txt` (round def1395, run 51232253089,
//!   Server 2025; 2022's the same line for line): MS Sans Serif regular
//!   and bold, System, Courier, MS Serif, Fixedsys, Small Fonts and
//!   Terminal at no height and cells 8 to 58: TEXTMETRICA's and
//!   TEXTMETRICW's first, last, default and break characters, the
//!   widths of 0x80, 0x81, 0x95, U+2022 and U+03B1, the ink boxes of the
//!   default character, 0x95, 0x81, 0x80 and U+03B1 alone, and which
//!   bytes of 0x7F-0xA0 draw as the default character;
//! - `testdata/raster1290-windows.txt`'s `font` lines (TEXTMETRICW's
//!   characters at lfHeight 0 and -11, six charsets);
//! - `testdata/hfont1270-windows.txt`'s `only` lines in MM_TEXT
//!   (GetCharWidth32W of four characters the faces lack, 19 heights).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::test_support::*;
use super::*;

const DEF1395: &str = include_str!("testdata/def1395-windows.txt");
const RASTER1290: &str = include_str!("testdata/raster1290-windows.txt");
const HFONT1270: &str = include_str!("testdata/hfont1270-windows.txt");

/// A `d` line of round def1395.
struct Line {
    face: String,
    weight: i32,
    height: i32,
    /// TEXTMETRICW's tmHeight.
    cell: i32,
    /// TEXTMETRICA's first, last, default and break characters, then W's.
    a: [u16; 4],
    w: [u16; 4],
    /// GetCharWidth32W of U+0081, U+2022, U+20AC and U+03B1.
    cww: [i32; 4],
    /// Ink boxes: of 0x95 and of U+03B1 drawn alone.
    x95: Option<[i32; 4]>,
    alpha: Option<[i32; 4]>,
    /// The ink box of TextOutA of 0x81 alone.
    x81: Option<[i32; 4]>,
    /// Bytes 0x7F to 0xA0: drawn as the default character.
    same: Vec<bool>,
}

/// The line's text after a quoted face: its words.
fn split(line: &str) -> (String, Vec<&str>) {
    let start = line.find('"').unwrap() + 1;
    let end = start + line[start..].find('"').unwrap();
    (line[start..end].to_string(), line[end + 1..].split_whitespace().collect())
}

fn after<const N: usize>(words: &[&str], key: &str) -> [i32; N] {
    let at = words.iter().position(|w| *w == key).unwrap_or_else(|| panic!("no {key}"));
    core::array::from_fn(|i| words[at + 1 + i].parse().unwrap())
}

fn ink_after(words: &[&str], key: &str) -> Option<[i32; 4]> {
    let at = words.iter().position(|w| *w == key).unwrap();
    assert_eq!(words[at + 1], "box");
    (words[at + 2] != "none").then(|| core::array::from_fn(|i| words[at + 2 + i].parse().unwrap()))
}

fn lines() -> Vec<Line> {
    DEF1395
        .lines()
        .filter(|l| l.starts_with("d "))
        .map(|l| {
            let (face, words) = split(l);
            let wide = |v: [i32; 4]| v.map(|c| c as u16);
            Line {
                face,
                weight: after::<1>(&words, "wt")[0],
                height: after::<1>(&words, "h")[0],
                cell: after::<1>(&words, "tm")[0],
                a: wide(after(&words, "a")),
                w: wide(after(&words, "w")),
                cww: after(&words, "cww"),
                x95: ink_after(&words, "x95"),
                alpha: ink_after(&words, "wa"),
                x81: ink_after(&words, "x81"),
                same: words[words.iter().position(|w| *w == "same").unwrap() + 1].chars().map(|c| c == 'D').collect(),
            }
        })
        .collect()
}

/// A DC with this raster font (DEFAULT_CHARSET, as the probes ask).
fn dc_with(ctx: &ApiContext, memory: &mut Reads, face: &str, height: i32, weight: i32) -> u32 {
    let font = LogFont { charset: 1, ..LogFont::named(face.as_bytes(), height, weight) };
    memory.write_bytes(0x200, &logfont_bytes(&font));
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    gdi(ctx, memory, "SelectObject", &[dc, font]);
    dc
}

/// TEXTMETRICA's and TEXTMETRICW's four characters, and tmHeight.
fn chars_of(ctx: &ApiContext, memory: &mut Reads, dc: u32) -> ([u16; 4], [u16; 4], i32) {
    assert_eq!(gdi(ctx, memory, "GetTextMetricsA", &[dc, 0x400]), 1);
    let a = memory.read_bytes(0x400 + 44, 4).unwrap();
    assert_eq!(gdi(ctx, memory, "GetTextMetricsW", &[dc, 0x500]), 1);
    let w = memory.read_bytes(0x500 + 44, 8).unwrap();
    let cell = words(memory, 0x500, 1)[0] as i32;
    (core::array::from_fn(|i| u16::from(a[i])), core::array::from_fn(|i| u16::from_le_bytes([w[2 * i], w[2 * i + 1]])), cell)
}

fn char_width(ctx: &ApiContext, memory: &mut Reads, dc: u32, unit: u32) -> i32 {
    assert_eq!(gdi(ctx, memory, "GetCharWidth32W", &[dc, unit, unit, 0x600]), 1);
    words(memory, 0x600, 1)[0] as i32
}

/// The device face the DC draws in.
fn face_of(ctx: &ApiContext, dc: u32) -> &'static gfx::FontFace {
    let shared = ctx.shared.borrow();
    let attrs = shared.gdi.dcs.get(&dc).unwrap().attrs.clone();
    shared.gdi.dc_raster(&attrs).face
}

/// The glyph's ink box drawn at 0: [left, top, right, bottom].
fn ink_box(face: &gfx::FontFace, byte: u8) -> Option<[i32; 4]> {
    let mut found: Option<[i32; 4]> = None;
    for y in 0..face.height {
        for x in 0..face.advance(byte) + face.overhang() {
            if face.inked(byte, x, y) {
                let [l, t, r, b] = found.unwrap_or([x, y, x + 1, y + 1]);
                found = Some([l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)]);
            }
        }
    }
    found
}

/// GetTextMetricsA and GetTextMetricsW give a raster font Windows'
/// first, last, default and break characters (MS Sans Serif 32 255 129
/// 32, W 32 8482 129 32; System, Courier, MS Serif, Fixedsys and Small
/// Fonts 32 255 128 32, W 32 8482 8364 32; Terminal 0 255 96 0, at 12
/// and 24 pixels 1 254 32 32, at 18 0 255 31 31; Courier's strike of 25
/// '@'), every line (Terminal's at 36 to 39 and 58 its 18 stretched, 31
/// 31, since its strikes are Windows', #1455).
#[test]
fn get_text_metrics_gives_a_raster_fonts_characters_as_windows() {
    let (ctx, mut memory) = setup();
    let mut differ = Vec::new();
    let mut checked = 0;
    for line in lines() {
        let dc = dc_with(&ctx, &mut memory, &line.face, line.height, line.weight);
        let (a, w, _) = chars_of(&ctx, &mut memory, dc);
        if (a, w) != (line.a, line.w) {
            differ.push(format!("{} h {}: {a:?} {w:?}", line.face, line.height));
        }
        checked += 1;
    }
    assert_eq!(checked, 240);
    assert_eq!(differ, Vec::<String>::new());
    // raster1290's: each raster font the mapper gives at lfHeight 0 and
    // -11 (the blocks of a charset it maps to Arial are TrueType's).
    let mut fonts = 0;
    for l in RASTER1290.lines().filter(|l| l.starts_with("font ")) {
        let (face, words) = split(l);
        if !l.contains(&format!("got \"{face}\"")) {
            continue;
        }
        let (charset, height) = (after::<1>(&words, "cs")[0], after::<1>(&words, "h")[0]);
        let want = [after::<1>(&words, "first")[0], after::<1>(&words, "last")[0], after::<1>(&words, "def")[0], after::<1>(&words, "brk")[0]].map(|c| c as u16);
        let font = LogFont { charset: charset as u8, ..LogFont::named(face.as_bytes(), height, 400) };
        memory.write_bytes(0x200, &logfont_bytes(&font));
        let hfont = gdi(&ctx, &mut memory, "CreateFontIndirectA", &[0x200]);
        let dc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
        gdi(&ctx, &mut memory, "SelectObject", &[dc, hfont]);
        assert_eq!(chars_of(&ctx, &mut memory, dc).1, want, "{l}");
        fonts += 1;
    }
    assert_eq!(fonts, 24);
}

/// A character MS Sans Serif or the System font lacks is the default
/// character: GetCharWidth32W of U+03B1 and of U+2022 (its 0x95) are
/// Windows' default width, and the face's default glyph and 0x95 inks
/// Windows' box (bold a column wider), at every cell OTW's face is
/// Windows' height; MS Serif and Small Fonts at 11 too (OTW's face of
/// 11). The System font's every byte Windows draws as its default
/// character is OTW's default glyph.
#[test]
fn a_lacking_character_has_windows_default_width_and_ink() {
    let (ctx, mut memory) = setup();
    let mut checked = Vec::new();
    for line in lines() {
        let eleven = matches!(line.face.as_str(), "MS Serif" | "Small Fonts") && line.cell == 11;
        if !(matches!(line.face.as_str(), "MS Sans Serif" | "System") || eleven) {
            continue;
        }
        let dc = dc_with(&ctx, &mut memory, &line.face, line.height, line.weight);
        let face = face_of(&ctx, dc);
        if face.height != line.cell {
            continue;
        }
        let at = format!("{} wt {} h {}", line.face, line.weight, line.height);
        assert_eq!([0x3B1, 0x2022].map(|u| char_width(&ctx, &mut memory, dc, u)), [line.cww[3], line.cww[1]], "{at}");
        assert_eq!(ink_box(&face.as_default(), mixed::DEFAULT_BYTE), line.alpha, "{at}");
        assert_eq!(ink_box(face, 0x95), line.x95, "{at}");
        if line.face == "System" {
            for (k, &same) in line.same.iter().enumerate() {
                let byte = 0x7F + k as u8;
                if same {
                    let (a, b) = (face.glyph(byte), face.default_glyph());
                    assert_eq!((a.advance, &a.bits), (b.advance, &b.bits), "{at} {byte:#x}");
                }
            }
        }
        checked.push((line.face.clone(), line.weight, line.cell));
    }
    checked.dedup();
    // (MS Sans Serif at no height (16), then 13, 16, 20, 24, 26 and 39
    // (13 stretched), 32, 40, 48 (16 three times) and 52, regular and
    // bold; System 16, 32 and 48; MS Serif and Small Fonts 11.)
    let count = |face: &str| checked.iter().filter(|(f, _, _)| f == face).count();
    assert_eq!((count("MS Sans Serif"), count("System"), count("MS Serif"), count("Small Fonts")), (22, 3, 1, 1), "{checked:?}");
}

/// GetCharWidth32W of four characters MS Sans Serif and the System font
/// lack (U+03B1, U+0436, U+6F22, U+2605) is Windows' default width in
/// MM_TEXT at each height OTW's face is Windows' cell (hfont1270.c's
/// `only` lines).
#[test]
fn hfont1270s_lacking_characters_are_the_default_width() {
    let (ctx, mut memory) = setup();
    let mut face = String::new();
    let mut checked = 0;
    for l in HFONT1270.lines() {
        if let Some(name) = l.strip_prefix("font \"") {
            face = name.trim_end_matches('"').to_string();
            continue;
        }
        if !(l.starts_with("text ") && l.contains(" s only ")) || face == "Courier" {
            continue;
        }
        let words: Vec<&str> = l.split_whitespace().collect();
        let height = after::<1>(&words, "h")[0];
        let cell = after::<1>(&words, "tm")[0];
        let cw: [i32; 4] = after(&words, "cw");
        let dc = dc_with(&ctx, &mut memory, &face, height, 400);
        if face_of(&ctx, dc).height != cell {
            continue;
        }
        assert_eq!([0x3B1, 0x436, 0x6F22, 0x2605].map(|u| char_width(&ctx, &mut memory, dc, u)), cw, "{face} h {height}");
        checked += 1;
    }
    assert_eq!(checked, 35);
}

/// TextOutA of the five bytes Windows-1252 leaves undefined (0x81, 0x8D,
/// 0x8F, 0x90, 0x9D) draws nothing in every raster family but Terminal
/// (OEM, they are its characters), at the default character's width
/// (round def1395's `x81` ink box and GetCharWidth32W of U+03B1); MS Sans
/// Serif's `same` bytes (those drawn as its 0x81) are those five, and
/// OTW's default glyph is not any byte's (#1513): it draws as the default
/// where `a_lacking_character_has_windows_default_width_and_ink` has it.
/// Courier's and Fixedsys' too, being Windows' strikes (#1455), and MS
/// Serif's and Small Fonts' own default character's width (#1514).
#[test]
fn the_five_undefined_bytes_draw_nothing_at_the_default_width() {
    let (ctx, mut memory) = setup();
    let mut checked = Vec::new();
    let mut differ = Vec::new();
    for line in lines().into_iter().filter(|l| l.face != "Terminal") {
        let dc = dc_with(&ctx, &mut memory, &line.face, line.height, line.weight);
        let face = face_of(&ctx, dc);
        if face.height != line.cell {
            continue;
        }
        let at = format!("{} wt {} h {}", line.face, line.weight, line.height);
        assert_eq!(line.x81, None, "{at}: Windows draws nothing");
        // (Nothing drawn, at the default's width, GetCharWidth32W's too.)
        let mut width = |byte: u8| char_width(&ctx, &mut memory, dc, u32::from(crate::win32::unicode::ansi_to_wide(&[byte])[0]));
        let agrees = gfx::default_glyph::UNDEFINED.into_iter().all(|byte| (ink_box(face, byte), face.advance(byte), width(byte)) == (None, line.cww[3], line.cww[3]));
        if !agrees || face.default_glyph().advance != line.cww[3] {
            differ.push(format!("{} h {}", line.face, line.height));
            continue;
        }
        if line.face == "MS Sans Serif" {
            let drawn: Vec<u8> = (0x7F..=0xA0u8).enumerate().filter(|&(k, _)| line.same[k]).map(|(_, b)| b).collect();
            assert_eq!(drawn, gfx::default_glyph::UNDEFINED, "{at}");
        }
        checked.push(line.face.clone());
    }
    // (Every line but Small Fonts' where OTW's face is not Windows' strike
    // stretched: its face of 20 and 24 and their double, whose default is
    // OTW's MS Sans Serif's, a column or two wider than Windows' 4 and 8.)
    let count = |f: &str| checked.iter().filter(|g| *g == f).count();
    assert_eq!(["MS Sans Serif", "System", "MS Serif", "Small Fonts", "Courier", "Fixedsys"].map(count), [42, 30, 13, 15, 29, 30]);
    assert_eq!(differ, [20, 21, 24, 25, 40, 43].map(|h| format!("Small Fonts h {h}")));
}

/// Courier, Fixedsys, MS Serif, Small Fonts and Terminal draw a character
/// they lack as their own default character (#1514), wherever OTW's face
/// is Windows' strike (as the mapper stretches it): GetCharWidth32W of
/// U+03B1 is Windows' (Courier's and Fixedsys' the cell's width), and
/// the default glyph inks Windows' box of TextOutW of U+03B1 (MS Serif's
/// and Small Fonts' 0x95 too), but where it is one of the face's own
/// characters, whose glyph it is: Courier's '@' at 25, Terminal's grave
/// accent, its blank.
#[test]
fn each_family_draws_a_lacking_character_as_its_own_default() {
    let (ctx, mut memory) = setup();
    let mut checked = Vec::new();
    for line in lines() {
        if !matches!(line.face.as_str(), "Courier" | "Fixedsys" | "MS Serif" | "Small Fonts" | "Terminal") {
            continue;
        }
        let dc = dc_with(&ctx, &mut memory, &line.face, line.height, line.weight);
        let (face, stretch) = {
            let shared = ctx.shared.borrow();
            let attrs = shared.gdi.dcs.get(&dc).unwrap().attrs.clone();
            let device = shared.gdi.dc_raster(&attrs);
            (device.face, device.font.stretch().unwrap())
        };
        if face.stretch != (stretch.along, stretch.up) || face.height != stretch.strike.cell * stretch.up || face.height != line.cell {
            continue;
        }
        let at = format!("{} h {}", line.face, line.height);
        assert_eq!(char_width(&ctx, &mut memory, dc, 0x3B1), line.cww[3], "{at}");
        let own = match line.a[2] {
            64 => Some(b'@'),
            96 => Some(b'`'),
            32 => Some(b' '),
            _ => None,
        };
        match own {
            Some(byte) => assert_eq!(face.default_glyph().bits, face.glyph(byte).bits, "{at}"),
            None => assert_eq!(ink_box(&face.as_default(), mixed::DEFAULT_BYTE), line.alpha, "{at}"),
        }
        if matches!(line.face.as_str(), "MS Serif" | "Small Fonts") {
            assert_eq!(ink_box(face, 0x95), line.x95, "{at}");
        }
        checked.push(line.face.clone());
    }
    let count = |face: &str| checked.iter().filter(|f| *f == face).count();
    assert_eq!([count("Courier"), count("Fixedsys"), count("MS Serif"), count("Small Fonts"), count("Terminal")], [29, 30, 13, 12, 30], "{checked:?}");
}
