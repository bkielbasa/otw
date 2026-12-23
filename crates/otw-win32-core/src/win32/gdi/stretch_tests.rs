//! A raster font the mapper stretches (#1269): one face, measured and
//! drawn alike. `testdata/str1269-windows.txt` is what
//! scripts/windows-oracle/hfont1255.c round str1269 printed on Windows
//! Server 2025 (run 51175070181; Server 2022 the same): MS Sans Serif,
//! Courier and the System font stretched, plain, bold, italic, underlined
//! and struck out, their TEXTMETRIC, widths, extents, inks and how much
//! of each ink is not the strike's replicated.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::*;
use super::*;

const WINDOWS: &str = include_str!("testdata/str1269-windows.txt");

const TEXT: u32 = 0x900;

/// A LOGFONT of this face, height, width and weight, underlined or not.
fn logfont(face: &str, height: i32, width: i32, weight: i32, underline: bool) -> LogFont {
    let mut font = LogFont::named(face.as_bytes(), height, weight);
    (font.width, font.underline, font.charset) = (width, underline, 1);
    font
}

/// CreateFontIndirectA of `font` selected into `hdc`.
fn select(ctx: &ApiContext, memory: &mut Reads, hdc: u32, font: &LogFont) {
    let bytes = font::logfont_bytes(font);
    memory.write_bytes(0x200, &bytes);
    let handle = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, handle]);
}

const W: i32 = 400;
const H: i32 = 160;

/// `text` drawn by TextOutA at (8, 8) on a white DC in `font`: the box of
/// its ink (None for none), the extent and the sum of GetCharWidth32.
fn drawn(ctx: &ApiContext, memory: &mut Reads, font: &LogFont, text: &[u8]) -> (Option<[i32; 4]>, [i32; 2], i32) {
    let (dc, bits) = section_dc(ctx, memory, W as u32, &vec![0x00FF_FFFF; (W * H) as usize], 0x1_0000);
    select(ctx, memory, dc, font);
    gdi(ctx, memory, "SetBkMode", &[dc, 1]);
    memory.write_bytes(TEXT, text);
    assert_eq!(gdi(ctx, memory, "TextOutA", &[dc, 8, 8, TEXT, text.len() as u32]), 1);
    let pixels = words(memory, bits, (W * H) as usize);
    let mut ink: Option<[i32; 4]> = None;
    for (i, p) in pixels.iter().enumerate() {
        if p & 0xFF_FFFF != 0xFF_FFFF {
            let (x, y) = (i as i32 % W, i as i32 / W);
            let b = ink.get_or_insert([x, y, x + 1, y + 1]);
            *b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
        }
    }
    assert_eq!(gdi(ctx, memory, "GetTextExtentPoint32A", &[dc, TEXT, text.len() as u32, 0xB00]), 1);
    let extent = words(memory, 0xB00, 2);
    let mut sum = 0;
    for &byte in text {
        gdi(ctx, memory, "GetCharWidth32A", &[dc, u32::from(byte), u32::from(byte), 0xB10]);
        sum += words(memory, 0xB10, 1)[0] as i32;
    }
    (ink, [extent[0] as i32, extent[1] as i32], sum)
}

/// The stretches the probe drew, and a few more.
fn stretched() -> Vec<LogFont> {
    let mut fonts = Vec::new();
    for weight in [400, 700] {
        for (face, height, width) in [("MS Sans Serif", 26, 0), ("MS Sans Serif", 32, 0), ("MS Sans Serif", 39, 0), ("MS Sans Serif", 64, 0), ("MS Sans Serif", 0, 14), ("MS Sans Serif", 32, 21), ("MS Sans Serif", -22, 0), ("Courier", 26, 0), ("System", 32, 0), ("System", 48, 0)] {
            fonts.push(logfont(face, height, width, weight, false));
        }
    }
    fonts
}

/// Measure and draw agree for every stretch, upright, italic and bold
/// italic: the realized face is the strike stretched, the ink of a drawn
/// line lies within its extent (and tmOverhang past it italic, #1476) and
/// the widths of its characters add up to the extent, which italic is
/// the upright one's.
#[test]
fn a_stretched_raster_font_is_drawn_as_it_is_measured() {
    let (ctx, mut memory) = setup();
    for (upright, italic) in stretched().into_iter().flat_map(|font| [(font.clone(), false), (font, true)]) {
        let mut font = upright.clone();
        font.italic = italic;
        let at = format!("{} {} {} {} {italic}", String::from_utf8_lossy(&font.face), font.height, font.width, font.weight);
        let face = font.face();
        assert_ne!(face.stretch, (1, 1), "{at}");
        let (ink, extent, sum) = drawn(&ctx, &mut memory, &font, b"Hello, World");
        let ink = ink.unwrap_or_else(|| panic!("no ink: {at}"));
        assert_eq!(sum, extent[0], "{at}");
        assert_eq!(extent[1], face.height, "{at}");
        assert_eq!(extent, drawn(&ctx, &mut memory, &upright, b"Hello, World").1, "{at}");
        let overhang = if italic { face.shear_overhang() } else { 0 };
        assert!(ink[0] >= 8 && ink[1] >= 8 && ink[2] <= 8 + extent[0] + overhang && ink[3] <= 8 + extent[1], "{at}: ink {ink:?} extent {extent:?}");
        // Underlined: the line's rows are the stretched row under the
        // ascent, as deep as the stretch up.
        let mut underlined = font.clone();
        underlined.underline = true;
        let (line, ..) = drawn(&ctx, &mut memory, &underlined, b"  ");
        let rows = face.underline_rows();
        assert_eq!(line.map(|l| (l[1], l[3])), Some((8 + rows.start, 8 + rows.end)), "{at}");
        assert_eq!(rows.len() as i32, face.stretch.1, "{at}");
    }
}

/// A stretch is the strike's pixels replicated, each a block as wide as
/// the stretch along and as high as the stretch up (round str1269: no
/// pixel of a plain, underlined or struck out stretch is not the
/// strike's); bold adds a column to each glyph after the stretch.
#[test]
fn a_stretch_is_its_strike_pixel_for_pixel() {
    for font in stretched() {
        let face = font.face();
        let (along, up) = face.stretch;
        let name = String::from_utf8_lossy(&font.face).to_string();
        let regular = match font.fixed_stretch() {
            // (Courier's strikes are its own, `gfx::fixed_face`, #1455.)
            Some(s) => gfx::fixed_face::fixed_face(fixed::face_of(&name, s.strike).unwrap(), false),
            None if font.face == b"System" => gfx::system_face(),
            None => gfx::pick_face(face.height / up, false),
        };
        assert_eq!(regular.height * up, face.height);
        let bold = i32::from(face.bold && !face.system);
        for byte in [b'H', b'e', b'l', b'W', b'g', b'_'] {
            assert_eq!(face.advance(byte), regular.advance(byte) * along + bold, "{}", byte as char);
            for y in 0..face.height {
                for x in 0..face.advance(byte) {
                    let at = |x: i32| regular.pixel(byte, x.div_euclid(along), y / up);
                    let want = at(x) || (bold == 1 && x >= 1 && at(x - 1));
                    assert_eq!(face.pixel(byte, x, y), want, "{} at {x} {y}", byte as char);
                }
            }
        }
    }
}

/// Windows' line of round str1269 for this face, height, width and style.
fn windows(face: &str, height: i32, width: i32, style: &str) -> Vec<String> {
    let head = format!("str {face} h {height} w {width} style {style} ");
    let line = WINDOWS.lines().find(|l| l.starts_with(&head)).unwrap_or_else(|| panic!("{head}"));
    line[head.len()..].split(' ').map(str::to_string).collect()
}

/// TEXTMETRIC's average and greatest widths, the widths of 'l' and 'W'
/// and the extent of "Hello" are Windows' for MS Sans Serif's cells of 13
/// and 16 stretched (OTW's faces of them are Wine's with Windows' widths),
/// plain and bold: bold is a column more a character after the stretch,
/// its average and greatest widths the bold strike's stretched.
#[test]
fn a_stretched_raster_fonts_widths_are_windows() {
    let (ctx, mut memory) = setup();
    let (mut checked, mut wrong) = (0, Vec::new());
    for (height, width) in [(13, 0), (16, 0), (26, 0), (32, 0), (39, 0), (64, 0), (0, 14), (32, 21)] {
        for (style, weight) in [("plain", 400), ("bold", 700)] {
            let line = windows("MS Sans Serif", height, width, style);
            // tm HEIGHT ASCENT DESCENT INTERNAL AVERAGE MAX OVERHANG ...
            // cw l W ext CX
            let field = |name: &str, i: usize| -> i32 { line[line.iter().position(|f| f == name).unwrap() + 1 + i].parse().unwrap() };
            let font = logfont("MS Sans Serif", height, width, weight, false);
            let hdc = gdi(&ctx, &mut memory, "CreateCompatibleDC", &[0]);
            select(&ctx, &mut memory, hdc, &font);
            let tm = {
                gdi(&ctx, &mut memory, "GetTextMetricsA", &[hdc, 0xA00]);
                words(&mut memory, 0xA00, 7).iter().map(|&v| v as i32).collect::<Vec<_>>()
            };
            let (_, extent, _) = drawn(&ctx, &mut memory, &font, b"Hello");
            let width_of = |memory: &mut Reads, c: u8| {
                gdi(&ctx, memory, "GetCharWidth32A", &[hdc, u32::from(c), u32::from(c), 0xB10]);
                words(memory, 0xB10, 1)[0] as i32
            };
            let mut ours = vec![tm[0], tm[1], tm[5], tm[6], width_of(&mut memory, b'l'), width_of(&mut memory, b'W'), extent[0]];
            let mut theirs = vec![field("tm", 0), field("tm", 1), field("tm", 4), field("tm", 5), field("cw", 0), field("cw", 1), field("ext", 0)];
            // (OTW's cell of 13 has a 'W' of 12, Windows' 11, and so its
            // greatest width: not the stretch's.)
            if font.face().height / font.face().stretch.1 == 13 {
                for v in [&mut ours, &mut theirs] {
                    v.remove(5);
                    v.remove(3);
                }
            }
            if ours != theirs {
                wrong.push(format!("h {height} w {width} {style}: ours {ours:?} windows {theirs:?}"));
            }
            checked += 1;
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(checked, 16);
}

/// Nothing is stretched at the sizes dialogs and the stock fonts ask for:
/// MS Sans Serif from lfHeight -21 to 25 (8 to 16 points), the System
/// font to 16, no height in any raster face but Small Fonts (Windows'
/// cell of 8 twice), and the stock fonts; each is the face it was before
/// the mapper stretched (`gfx::pick_face` by the cell, the System font's
/// own up to 16).
#[test]
fn ordinary_raster_sizes_are_not_stretched() {
    // (Terminal, Fixedsys and Courier are their strike's own face, MS
    // Serif's of 16 the face of 16 with its own default character: #1455,
    // #1514.)
    let before = |font: &LogFont| -> &'static gfx::FontFace {
        let name = String::from_utf8_lossy(&font.face).to_string();
        if let Some(s) = font.fixed_stretch() {
            gfx::fixed_face::fixed_face(fixed::face_of(&name, s.strike).unwrap(), font.weight >= 600)
        } else if font.face.eq_ignore_ascii_case(b"System") && font.cell_height() <= 16 {
            gfx::system_face()
        } else {
            gfx::default_glyph::family_face(gfx::pick_face(font.drawn_cell(), font.weight >= 600), &name)
        }
    };
    let mut fonts = Vec::new();
    for height in -21..=25 {
        fonts.extend([logfont("MS Sans Serif", height, 0, 400, false), logfont("MS Sans Serif", height, 0, 700, false)]);
    }
    for height in -13..=16 {
        fonts.push(logfont("System", height, 0, 700, false));
    }
    for face in ["MS Serif", "Courier", "Fixedsys", "Terminal"] {
        fonts.push(logfont(face, 0, 0, 400, false));
    }
    let state = GdiState::default();
    for handle in [10, 11, 12, 13, 14, 16, 17] {
        fonts.push(state.font(STOCK_BASE + handle * 4));
    }
    for font in &fonts {
        let at = format!("{} {}", String::from_utf8_lossy(&font.face), font.height);
        assert_eq!(font.face().stretch, (1, 1), "{at}");
        assert!(std::ptr::eq(font.face(), before(font)), "{at}");
    }
    // The System font from 17 to 28 is its one strike, not stretched (it
    // was OTW's face nearest the cell).
    for height in 17..=28 {
        assert!(std::ptr::eq(logfont("System", height, 0, 700, false).face(), gfx::system_face()), "System {height}");
    }
    // Small Fonts with no height is Windows' cell of 8 twice, a strike OTW
    // has no face of: the face nearest 16, as before.
    let small = logfont("Small Fonts", 0, 0, 400, false);
    assert_eq!(small.stretch().map(|s| (s.strike.cell, s.up)), Some((8, 2)));
    assert!(std::ptr::eq(small.face(), before(&small)));
}

/// What a DC where a logical unit is `up` pixels up the page (window 1
/// by `wy` to viewport 1 by `vy`) answers for `font`: TEXTMETRIC's height,
/// ascent and overhang, "X"'s extent.
fn up_the_page(ctx: &ApiContext, memory: &mut Reads, font: &LogFont, (wy, vy): (i32, i32)) -> Vec<i32> {
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    gdi(ctx, memory, "SetMapMode", &[hdc, 8]);
    gdi(ctx, memory, "SetWindowExtEx", &[hdc, 1, wy as u32, 0]);
    gdi(ctx, memory, "SetViewportExtEx", &[hdc, 1, vy as u32, 0]);
    select(ctx, memory, hdc, font);
    gdi(ctx, memory, "GetTextMetricsW", &[hdc, 0xA00]);
    let tm = words(memory, 0xA00, 7);
    memory.write_bytes(TEXT, b"X");
    gdi(ctx, memory, "GetTextExtentPoint32A", &[hdc, TEXT, 1, 0xB00]);
    let ext = words(memory, 0xB00, 2);
    gdi(ctx, memory, "DeleteDC", &[hdc]);
    [tm[0], tm[1], tm[6], ext[0], ext[1]].map(|v| v as i32).to_vec()
}

/// A raster font's answers on a scaled DC are the same whatever DCs and
/// fonts the context made before (#1489: MS Sans Serif -13 where a unit
/// is 8 pixels up the page was reported as another stretch after other
/// DCs): the faces stretched (`gfx::stretched_face`) and sheared
/// (`gfx::italic_face`) for one DC are made once each by everything
/// that makes them differ, the face, how many times along and up, bold,
/// the shear. MS Sans Serif, Courier and the System font, plain, bold
/// and italic, at window 1 to 12 over viewport 1 to 12 up the page, each
/// in a context of its own, then all in one context forwards and
/// backwards.
#[test]
fn a_raster_fonts_answers_do_not_depend_on_what_came_before() {
    let mut cases = Vec::new();
    for face in ["MS Sans Serif", "Courier", "System"] {
        for (weight, italic) in [(400, false), (700, false), (400, true), (700, true)] {
            let mut font = logfont(face, -13, 0, weight, false);
            font.italic = italic;
            for scale in [(1, 8), (3, 7), (5, 8), (1, 6), (1, 11), (1, 2), (2, 3), (1, 12), (7, 10), (1, 1)] {
                cases.push((font.clone(), scale));
            }
        }
    }
    let alone: Vec<Vec<i32>> = cases
        .iter()
        .map(|(font, scale)| {
            let (ctx, mut memory) = setup();
            up_the_page(&ctx, &mut memory, font, *scale)
        })
        .collect();
    let (ctx, mut memory) = setup();
    for pass in [false, true] {
        let order: Vec<usize> = if pass { (0..cases.len()).rev().collect() } else { (0..cases.len()).collect() };
        for i in order {
            let (font, scale) = &cases[i];
            let at = format!("{} {} italic {} at {scale:?}", String::from_utf8_lossy(&font.face), font.weight, font.italic);
            assert_eq!(up_the_page(&ctx, &mut memory, font, *scale), alone[i], "{at}");
        }
    }
}
