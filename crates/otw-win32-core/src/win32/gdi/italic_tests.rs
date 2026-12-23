//! A raster font asked bold or italic (#1476): sheared and emboldened as
//! Windows draws it, tmOverhang and the calls that count it.
//! `testdata/ita1476-windows.txt` is what scripts/windows-oracle/
//! hfont1255.c round ita1476 printed on Windows Server 2025 (run
//! 51189694175; Server 2022 the same): MS Sans Serif, the System font,
//! Courier and MS Serif at their strikes and stretched, regular, bold,
//! italic and bold italic (and italic underlined or struck out), their
//! TEXTMETRIC, extents, widths, ABC widths, DT_CALCRECT, OPAQUE
//! backgrounds and TA_RIGHT and TA_UPDATECP, and the ink of 'l', 'H' and
//! 'f' (and of two spaces underlined or struck out) pixel by pixel.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::*;
use super::*;

const WINDOWS: &str = include_str!("testdata/ita1476-windows.txt");

/// The cases the probe measured: face, height, width.
const CASES: [(&str, i32, i32); 14] = [
    ("MS Sans Serif", 13, 0),
    ("MS Sans Serif", 16, 0),
    ("MS Sans Serif", 26, 0),
    ("MS Sans Serif", 32, 0),
    ("MS Sans Serif", 0, 14),
    ("MS Sans Serif", 32, 21),
    ("System", 16, 0),
    ("System", 32, 0),
    ("Courier", 13, 0),
    ("Courier", 26, 0),
    ("MS Serif", 13, 0),
    ("MS Serif", 16, 0),
    ("MS Serif", 26, 0),
    ("MS Serif", 32, 0),
];

const STYLES: [&str; 4] = ["regular", "bold", "italic", "bolditalic"];

/// Windows' `ita` line of a case and style, from after its style.
fn windows(face: &str, height: i32, width: i32, style: &str) -> Vec<&'static str> {
    let head = format!("ita {face} h {height} w {width} style {style} ");
    let line = WINDOWS.lines().find(|l| l.starts_with(&head)).unwrap_or_else(|| panic!("{head}"));
    line[head.len()..].split(' ').collect()
}

/// Field `i` after the name `name` of a line.
fn field(line: &[&str], name: &str, i: usize) -> i32 {
    line[line.iter().position(|f| *f == name).unwrap_or_else(|| panic!("{name}")) + 1 + i].parse().unwrap()
}

/// The ink of Windows' dump of a case, style and character, as (x, y)
/// from where it was drawn (8, 8).
fn dump(face: &str, height: i32, width: i32, style: &str, ch: &str) -> Vec<(i32, i32)> {
    let head = format!("dump {face} h {height} w {width} style {style} ch {ch} ");
    let mut lines = WINDOWS.lines().skip_while(|l| !l.starts_with(&head));
    let header: Vec<&str> = lines.next().unwrap_or_else(|| panic!("{head}")).split(' ').collect();
    let x0 = field(&header, "x", 0);
    let mut ink = Vec::new();
    for (y, row) in lines.take_while(|l| l.starts_with('|')).enumerate() {
        ink.extend(row[1..].bytes().enumerate().filter(|(_, b)| *b == b'#').map(|(c, _)| (c as i32 + x0 - 8, y as i32)));
    }
    ink
}

/// A LOGFONT of a case in a style.
fn logfont(face: &str, height: i32, width: i32, style: &str) -> LogFont {
    let bold = style.starts_with("bold");
    let mut font = LogFont::named(face.as_bytes(), height, if bold { 700 } else { 400 });
    (font.width, font.charset, font.italic) = (width, 1, style.ends_with("italic"));
    font
}

/// A face of one glyph, `byte`, drawn as Windows drew it upright (its
/// ink and advance), at the case's cell and stretch.
fn one_glyph(byte: u8, ink: &[(i32, i32)], advance: i32, cell: (i32, i32), stretch: (i32, i32), bold: bool, system: bool) -> &'static gfx::FontFace {
    let stride = (advance as usize).div_ceil(8).max(1);
    let mut glyphs: Vec<gfx::Glyph> = (0..224).map(|_| gfx::Glyph { advance: 0, stride: 1, bits: vec![0; cell.0 as usize] }).collect();
    let mut bits = vec![0u8; stride * cell.0 as usize];
    for &(x, y) in ink {
        assert!((0..advance).contains(&x) && (0..cell.0).contains(&y), "{} ink at {x} {y} outside {advance}", byte as char);
        bits[y as usize * stride + x as usize / 8] |= 0x80 >> (x % 8);
    }
    glyphs[(byte - 32) as usize] = gfx::Glyph { advance, stride, bits };
    let face = gfx::FontFace { bold, system, heavy: false, height: cell.0, ascent: cell.1, average: 1, glyphs, stretch, widest: 0, italic: None };
    Box::leak(Box::new(face))
}

/// The ink `face` draws `byte` with at (8, 8), from there.
fn drawn_ink(face: &gfx::FontFace, byte: u8) -> Vec<(i32, i32)> {
    let (w, h) = (120, 80);
    let mut surface = gfx::Surface::new(w, h, 32);
    let clip = gfx::Region::from_rect(gfx::Rect::new(0, 0, w, h));
    gfx::draw_text(&mut gfx::Target { surface: &mut surface, clip: &clip }, face, 8, 8, &[byte], 0xFF, false);
    let mut ink: Vec<(i32, i32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| surface.get(x, y) == Some(0xFF)).map(|(x, y)| (x - 8, y - 8)).collect();
    ink.sort_by_key(|&(x, y)| (y, x));
    ink
}

/// Every italic and bold italic 'l', 'H' and 'f' Windows drew is OTW's
/// shear (`gfx::italic_face`) of the glyph Windows drew upright, pixel
/// for pixel: each row (tmHeight - 1) / 2 right at the top and one less
/// each two rows down, after a stretch; a stretch emboldened a column
/// further; an emboldened glyph's added column gone where the shear puts
/// it on a multiple of 8. tmOverhang is the face's.
#[test]
fn windows_italic_glyphs_are_their_upright_glyphs_sheared() {
    let (mut checked, mut wrong) = (0, Vec::new());
    for (face, height, width) in CASES {
        let stretch = logfont(face, height, width, "regular").stretch().map_or((1, 1), |s| (s.along, s.up));
        for (style, upright) in [("italic", "regular"), ("bolditalic", "bold")] {
            let line = windows(face, height, width, style);
            let cell = (field(&line, "tm", 0), field(&line, "tm", 1));
            let upright_line = windows(face, height, width, upright);
            for (ch, k) in [("l", 3), ("H", 1), ("f", 2)] {
                let byte = ch.as_bytes()[0];
                let glyph = one_glyph(byte, &dump(face, height, width, upright, ch), field(&upright_line, "cw", k), cell, stretch, upright == "bold", face == "System");
                let italic = gfx::italic_face(glyph, gfx::italic_top(glyph));
                let mut want = dump(face, height, width, style, ch);
                want.sort_by_key(|&(x, y)| (y, x));
                if drawn_ink(italic, byte) != want {
                    wrong.push(format!("{face} {height} {width} {style} {ch}"));
                }
                assert_eq!(italic.overhang(), field(&line, "tm", 4), "{face} {height} {width} {style}");
                checked += 1;
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(checked, 84);
}

/// The underline is drawn straight under an italic face, the strikeout
/// right by half the strike's rows from it to the ascent, both as wide
/// as the extent (Windows' two spaces underlined and struck out).
#[test]
fn an_italic_faces_strikeout_is_sheared_as_its_strikes_row() {
    for (face, height, width) in CASES {
        let stretch = logfont(face, height, width, "regular").stretch().map_or((1, 1), |s| (s.along, s.up));
        let mut widths = Vec::new();
        for style in ["italicunder", "italicstrike"] {
            let line = windows(face, height, width, style);
            let (cell, ascent) = (field(&line, "tm", 0), field(&line, "tm", 1));
            let glyph = one_glyph(b' ', &[], 1, (cell, ascent), stretch, false, face == "System");
            let italic = gfx::italic_face(glyph, gfx::italic_top(glyph));
            // line L T R B of two spaces drawn at (8, 8).
            let (left, top, right) = (field(&line, "line", 0), field(&line, "line", 1), field(&line, "line", 2));
            assert_eq!(left - 8, italic.line_slant(top - 8), "{face} {height} {width} {style}");
            if style == "italicstrike" {
                // (The row and its depth, #1485: all 14 cases.)
                let internal = logfont(face, height, width, "regular").stretch().map_or(0, |s| s.strike.internal);
                let bottom = field(&line, "line", 3);
                assert_eq!(italic.strikeout_rows(internal), top - 8..bottom - 8, "{face} {height} {width}");
            }
            widths.push(right - left);
        }
        assert_eq!(widths[0], widths[1], "{face} {height} {width}");
    }
}

/// What OTW's DC gives for a font and Windows' line gave, side by side.
struct Measured {
    ours: Vec<i32>,
    theirs: Vec<i32>,
}

const HELLO: u32 = 0x900;
/// The W calls' text: at 0x10000 or above, as a program's (#1467).
const WIDE: u32 = 0x1_0200;
const RECT: u32 = 0xA80;
const W: i32 = 400;
const H: i32 = 80;

/// The left and right of what differs from `fill` in a `W` by `H` DC.
fn span(memory: &mut Reads, bits: u32, fill: u32) -> (i32, i32) {
    let pixels = words(memory, bits, (W * H) as usize);
    let xs: Vec<i32> = pixels.iter().enumerate().filter(|(_, p)| **p & 0xFF_FFFF != fill).map(|(i, _)| i as i32 % W).collect();
    (xs.iter().copied().min().unwrap_or(0), xs.iter().copied().max().map_or(0, |r| r + 1))
}

/// TEXTMETRIC, the calls that count tmOverhang, the OPAQUE backgrounds and
/// TA_UPDATECP for a case and style: OTW's against Windows', each as it
/// differs from the extent (or the upright font's) where OTW's faces are
/// not Windows' strikes.
fn measured(ctx: &ApiContext, memory: &mut Reads, face: &str, height: i32, width: i32, style: &str, call: Call) -> Measured {
    let line = windows(face, height, width, style);
    let upright_style = if style.starts_with("bold") { "bold" } else { "regular" };
    let upright = windows(face, height, width, upright_style);
    let (dc, bits) = section_dc(ctx, memory, W as u32, &vec![0x0080_8080; (W * H) as usize], 0x1_0000);
    let select = |memory: &mut Reads, font: &LogFont| {
        memory.write_bytes(0x200, &font::logfont_bytes(font));
        let handle = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
        gdi(ctx, memory, "SelectObject", &[dc, handle]);
    };
    let tm = |memory: &mut Reads| {
        gdi(ctx, memory, "GetTextMetricsA", &[dc, 0xA00]);
        let mut tm: Vec<i32> = words(memory, 0xA00, 9).iter().map(|&v| v as i32).collect();
        tm.push(i32::from(memory.read_bytes(0xA00 + 48, 1).unwrap()[0]));
        tm
    };
    memory.write_bytes(HELLO, b"Hello");
    memory.write_bytes(WIDE, &"Hello".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    // (The A calls, or the W calls of the text as UTF-16, #1503.)
    let (text, suffix) = match call {
        Call::A => (HELLO, "A"),
        _ => (WIDE, "W"),
    };
    let extent = |memory: &mut Reads, name: &str| {
        gdi(ctx, memory, &format!("{name}{suffix}"), &[dc, text, 5, 0xB00]);
        words(memory, 0xB00, 1)[0] as i32
    };
    let text_out = |memory: &mut Reads, x: i32, y: i32| match call {
        Call::Wide => {
            let units: Vec<u16> = "Hello".encode_utf16().collect();
            mixed::gdi_text_out(ctx, memory, dc, x, y, 0, None, &units, None);
        }
        _ => {
            gdi(ctx, memory, &format!("TextOut{suffix}"), &[dc, x as u32, y as u32, text, 5]);
        }
    };
    select(memory, &logfont(face, height, width, upright_style));
    let upright_tm = tm(memory);
    select(memory, &logfont(face, height, width, style));
    let ours_tm = tm(memory);
    let ext = extent(memory, "GetTextExtentPoint32");
    let ext16 = extent(memory, "GetTextExtentPoint");
    memory.write_bytes(RECT, &[0u8; 16]);
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(format!("DrawText{suffix}")), &[dc, text, 5, RECT, 0x400 | 0x20 | 0x800], 0);
    let calc = words(memory, RECT + 8, 1)[0] as i32;
    gdi(ctx, memory, "GetCharWidth32A", &[dc, 'H' as u32, 'H' as u32, 0xB10]);
    let cw = words(memory, 0xB10, 1)[0] as i32;
    let abc_ok = gdi(ctx, memory, "GetCharABCWidthsA", &[dc, 'H' as u32, 'H' as u32, 0xB20]) as i32;
    let abc: Vec<i32> = words(memory, 0xB20, 3).iter().map(|&v| v as i32).collect();
    gdi(ctx, memory, "SetBkMode", &[dc, 2]);
    gdi(ctx, memory, "SetBkColor", &[dc, 0x00FF_FFFF]);
    text_out(memory, 8, 8);
    let bg = span(memory, bits, 0x80_8080);
    memory.write_bytes(bits, &vec![0x80u8; (W * H * 4) as usize]);
    gdi(ctx, memory, "SetTextAlign", &[dc, 2]);
    text_out(memory, 300, 8);
    let rbg = span(memory, bits, 0x80_8080);
    gdi(ctx, memory, "SetTextAlign", &[dc, 1]);
    gdi(ctx, memory, "MoveToEx", &[dc, 8, 8, 0]);
    text_out(memory, 0, 0);
    gdi(ctx, memory, "GetCurrentPositionEx", &[dc, 0xB40]);
    let cp = words(memory, 0xB40, 1)[0] as i32 - 8;
    gdi(ctx, memory, "DeleteDC", &[dc]);
    let wext = field(&line, "ext", 1);
    let ours = vec![
        ours_tm[8],
        ours_tm[7],
        ours_tm[9],
        ours_tm[5] - upright_tm[5],
        ours_tm[6] - upright_tm[6],
        ext16 - ext,
        calc - ext,
        abc_ok,
        abc[0],
        abc[1] - cw,
        abc[2],
        bg.1 - bg.0 - ext,
        bg.0,
        300 - rbg.0 - ext,
        rbg.1 - rbg.0 - ext,
        cp - ext,
    ];
    let theirs = vec![
        field(&line, "tm", 4),
        field(&line, "tm", 5),
        field(&line, "tm", 6),
        field(&line, "tm", 2) - field(&upright, "tm", 2),
        field(&line, "tm", 3) - field(&upright, "tm", 3),
        field(&line, "ext16", 0) - wext,
        field(&line, "calc", 0) - wext,
        field(&line, "abc", 0),
        field(&line, "abc", 1),
        field(&line, "abc", 2) - field(&line, "cw", 1),
        field(&line, "abc", 3),
        field(&line, "bg", 1) - field(&line, "bg", 0) - wext,
        field(&line, "bg", 0),
        300 - field(&line, "rbg", 0) - wext,
        field(&line, "rbg", 1) - field(&line, "rbg", 0) - wext,
        field(&line, "cp", 0) - wext,
    ];
    Measured { ours, theirs }
}

/// tmOverhang (1 bold, (tmHeight - 1) / 2 italic, their sum; 0 for the
/// System font's own bold), tmWeight and tmItalic (255) are Windows', and
/// the System font italic a column wider on average and at most; the
/// extent and GetCharWidth count no overhang, GetTextExtentPoint and
/// DT_CALCRECT it once, GetCharABCWidths the shear in B and back in C;
/// the OPAQUE background is the extent and the overhang wide, TA_RIGHT
/// putting the extent's end at the anchor; TA_UPDATECP moves the pen by
/// the extent. By the A calls, the W calls and the W calls' way for text
/// past the face alike (#1503).
#[test]
fn a_raster_fonts_overhang_is_counted_as_on_windows() {
    let (ctx, mut memory) = setup();
    let (mut checked, mut wrong) = (0, Vec::new());
    for call in CALLS {
        for (face, height, width) in CASES {
            for style in STYLES {
                let m = measured(&ctx, &mut memory, face, height, width, style, call);
                if m.ours != m.theirs {
                    wrong.push(format!("{call:?} {face} {height} {width} {style}: ours {:?} windows {:?}", m.ours, m.theirs));
                }
                checked += 1;
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(checked, 3 * 56);
}

/// Italic, OTW's own faces are drawn as Windows shears its strikes: the
/// ink of 'H' italic through a DC is its upright ink with each row moved
/// right by the face's shear, and at upright weights and styles nothing
/// is sheared and tmOverhang is 0 but for an emboldened face's 1.
#[test]
fn an_italic_raster_font_on_a_dc_is_its_upright_face_sheared() {
    for (face, height, width) in CASES {
        for (style, upright) in [("italic", "regular"), ("bolditalic", "bold")] {
            let at = format!("{face} {height} {width} {style}");
            let (font, upright_font) = (logfont(face, height, width, style), logfont(face, height, width, upright));
            let (italic, straight) = (font.face(), upright_font.face());
            assert_eq!(straight.italic, None, "{at}");
            assert_eq!(straight.overhang(), i32::from(straight.bold && !straight.system), "{at}");
            assert_eq!(italic.italic, Some(gfx::italic_top(straight)), "{at}");
            let sheared: Vec<(i32, i32)> = {
                let mut ink: Vec<(i32, i32)> = drawn_ink(straight, b'H').into_iter().map(|(x, y)| (x + italic.slant(y), y)).collect();
                ink.sort_by_key(|&(x, y)| (y, x));
                ink
            };
            let mut ink = drawn_ink(italic, b'H');
            // (An emboldened face's dropped column, `FontFace::inked`.)
            ink.extend(sheared.iter().filter(|p| !ink.contains(p) && (p.0 % 8 == 0)).copied().collect::<Vec<_>>());
            ink.sort_by_key(|&(x, y)| (y, x));
            assert_eq!(ink, sheared, "{at}");
        }
    }
}
