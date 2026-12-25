//! GdiGetCharDimensions, GdiGetCodePage, GetFontUnicodeRanges and
//! CreateFontIndirectEx against Windows' answers to `gui2261.c`
//! (testdata/gui2261-windows-x64.txt; x86's the same), as a 32-bit and a
//! 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, error_after, field, gui2261, put, GUI2261};
use super::{average_width, charset_code_page, glyph_set, ranges};
use crate::win32::GuestMemory;

const GDI: &str = "GDI32.dll";
const METRICS: u32 = 0x2000;
const HEIGHT: u32 = 0x2100;
const TEXT: u32 = 0x2200;
const SIZE: u32 = 0x2300;
const SET: u32 = 0x4000;
const FONT: u32 = 0x3000;

#[test]
fn the_average_width_is_the_letters_extent_by_26_plus_1_halved() {
    let mut fonts = 0;
    for line in GUI2261.lines().filter(|l| l.starts_with("font dimensions ") && l.contains(" letters=")) {
        let extent: i32 = field(line, "letters").split(',').next().unwrap().parse().unwrap();
        assert_eq!(average_width(extent).to_string(), field(line, "width"), "{line}");
        // The height out is the TEXTMETRIC's.
        assert_eq!(field(line, "height"), field(line, "tm-height"), "{line}");
        fonts += 1;
    }
    assert_eq!(fonts, 11);
}

#[test]
fn char_dimensions_measure_the_dcs_font_and_fill_the_outs_that_are_there() {
    for (ctx, mut m) in both() {
        let dc = api(&ctx, &mut m, GDI, "CreateCompatibleDC", &[0]);
        let _ = m.write_bytes(METRICS, &[0x55; 64]);
        let _ = m.write_bytes(HEIGHT, &[0x55; 4]);
        let width = api(&ctx, &mut m, GDI, "GdiGetCharDimensions", &[dc, METRICS, HEIGHT]);
        put(&mut m, TEXT, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ", false);
        assert_ne!(api(&ctx, &mut m, GDI, "GetTextExtentPointA", &[dc, TEXT, 52, SIZE]), 0);
        assert_eq!(width as i32, average_width(m.read_u32(SIZE).unwrap() as i32));
        let filled = m.read_bytes(METRICS, 64).unwrap();
        assert_ne!(api(&ctx, &mut m, GDI, "GetTextMetricsW", &[dc, METRICS]), 0);
        // The whole TEXTMETRICW (60 bytes), nothing after it, and its
        // tmHeight in the height.
        assert_eq!(filled[..57], m.read_bytes(METRICS, 57).unwrap()[..]);
        assert_eq!(filled[57..], [0, 0, 0, 0x55, 0x55, 0x55, 0x55]);
        assert_eq!(m.read_u32(HEIGHT), m.read_u32(METRICS));
        // Without the outs the same width; no DC: 0, the last error left.
        assert_eq!(api(&ctx, &mut m, GDI, "GdiGetCharDimensions", &[dc, 0, 0]), width);
        let (none, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GdiGetCharDimensions", &[0, 0, 0]));
        assert_eq!(format!("{none} error={error}"), gui2261("font dimensions null-dc"));
    }
}

#[test]
fn a_fonts_code_page_is_its_character_sets() {
    let mut sets = 0;
    for line in GUI2261.lines().filter_map(|l| l.strip_prefix("font codepage asked=")) {
        let (_, rest) = line.split_once(": ").unwrap();
        let charset: u8 = field(rest, "charset").parse().unwrap();
        assert_eq!(charset_code_page(charset, false).to_string(), rest.split(' ').next().unwrap(), "{line}");
        sets += 1;
    }
    assert_eq!(sets, 20);
    assert_eq!(format!("{} charset=255", charset_code_page(255, true)), gui2261("font codepage oem-fixed"));
    assert_eq!(format!("{} charset=2", charset_code_page(2, false)), gui2261("font codepage Symbol"));
    for (ctx, mut m) in both() {
        let dc = api(&ctx, &mut m, GDI, "CreateCompatibleDC", &[0]);
        assert_eq!(format!("{} charset=0", api(&ctx, &mut m, GDI, "GdiGetCodePage", &[dc])), gui2261("font codepage new-dc"));
        let oem = api(&ctx, &mut m, GDI, "GetStockObject", &[10]);
        api(&ctx, &mut m, GDI, "SelectObject", &[dc, oem]);
        assert_eq!(format!("{} charset=255", api(&ctx, &mut m, GDI, "GdiGetCodePage", &[dc])), gui2261("font codepage oem-fixed"));
        let (page, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GdiGetCodePage", &[0]));
        assert_eq!(format!("{page} error={error}"), gui2261("font codepage null-dc"));
    }
}

#[test]
fn a_glyph_set_is_a_header_and_a_range_for_each_run_of_characters() {
    assert_eq!(ranges(&[0x20, 0x21, 0x22, 0x30, 0xFFFE, 0xFFFF]), [(0x20, 3), (0x30, 1), (0xFFFE, 2)]);
    assert_eq!(ranges(&[]), []);
    // As each font's line: 16 bytes and 4 a range, the glyphs their sum.
    let mut fonts = 0;
    for line in GUI2261.lines().filter(|l| l.starts_with("font ranges ") && l.contains(" cbThis=")) {
        let number = |key: &str| field(line, key).parse::<u32>().unwrap();
        assert_eq!(number("need"), number("header") + 4 * number("ranges"), "{line}");
        assert_eq!((number("got"), number("cbThis"), number("summed")), (number("need"), number("need"), number("glyphs")), "{line}");
        fonts += 1;
    }
    assert_eq!(fonts, 11);
    let set = glyph_set(&[(0x20, 96), (0xA0, 96)], true);
    let word = |at: usize| u32::from_le_bytes([set[at], set[at + 1], set[at + 2], set[at + 3]]);
    assert_eq!((set.len(), word(0), word(4), word(8), word(12)), (24, 24, 1, 192, 2));
    assert_eq!(set[16..], [0x20, 0, 96, 0, 0xA0, 0, 96, 0]);
    assert_eq!(glyph_set(&[], false)[..8], [16, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn a_dcs_font_names_its_ranges_in_the_buffer_and_their_size_without_one() {
    for (ctx, mut m) in both() {
        let dc = api(&ctx, &mut m, GDI, "CreateCompatibleDC", &[0]);
        let need = api(&ctx, &mut m, GDI, "GetFontUnicodeRanges", &[dc, 0]);
        assert!(need >= 20, "{need}");
        let _ = m.write_bytes(SET, &vec![0x55; need as usize + 4]);
        assert_eq!(api(&ctx, &mut m, GDI, "GetFontUnicodeRanges", &[dc, SET]), need);
        let set = m.read_bytes(SET, need as usize + 4).unwrap();
        let word = |at: usize| u32::from_le_bytes([set[at], set[at + 1], set[at + 2], set[at + 3]]);
        let count = word(12) as usize;
        assert_eq!((word(0), need as usize), (need, 16 + 4 * count));
        assert_eq!(set[need as usize..], [0x55; 4]);
        let runs: Vec<(u32, u32)> = (0..count).map(|i| (u32::from(u16::from_le_bytes([set[16 + 4 * i], set[17 + 4 * i]])), u32::from(u16::from_le_bytes([set[18 + 4 * i], set[19 + 4 * i]])))).collect();
        assert_eq!(runs.iter().map(|r| r.1).sum::<u32>(), word(8));
        assert!(runs.iter().any(|&(low, glyphs)| low <= u32::from(b'a') && u32::from(b'z') < low + glyphs), "{runs:?}");
        assert!(runs.windows(2).all(|pair| pair[0].0 + pair[0].1 < pair[1].0), "{runs:?}");
        let (none, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "GetFontUnicodeRanges", &[0, SET]));
        assert_eq!(format!("need={none} got={none} error={error}"), gui2261("font ranges null-dc"));
    }
}

#[test]
fn create_font_indirect_ex_makes_the_font_of_the_logfont_it_starts_with() {
    for (ctx, mut m) in both() {
        // An ENUMLOGFONTEXDVA: LOGFONTA (height -20, weight 700, "Arial"),
        // then names and a design vector this does not read.
        let mut logfont = vec![0u8; 420];
        logfont[..4].copy_from_slice(&(-20i32).to_le_bytes());
        logfont[16..20].copy_from_slice(&700u32.to_le_bytes());
        logfont[28..33].copy_from_slice(b"Arial");
        let _ = m.write_bytes(FONT, &logfont);
        let font = api(&ctx, &mut m, GDI, "CreateFontIndirectExA", &[FONT]);
        assert_ne!(font, 0);
        let kind = api(&ctx, &mut m, GDI, "GetObjectType", &[font]);
        let size = api(&ctx, &mut m, GDI, "GetObjectA", &[font, 0, 0]);
        let got = api(&ctx, &mut m, GDI, "GetObjectA", &[font, 60, METRICS]);
        let back = m.read_bytes(METRICS, 60).unwrap();
        let (height, weight) = (i32::from_le_bytes([back[0], back[1], back[2], back[3]]), u32::from_le_bytes([back[16], back[17], back[18], back[19]]));
        let line = format!("made type={kind} size={size} got={got} height={height} weight={weight} face={} ", String::from_utf8_lossy(&back[28..33]));
        assert!(gui2261("font CreateFontIndirectExA").starts_with(&line), "{line}");
        let (none, error) = error_after(&ctx, || api(&ctx, &mut m, GDI, "CreateFontIndirectExA", &[0]));
        assert_eq!(format!("{} error={error}", if none == 0 { "null" } else { "made" }), gui2261("font CreateFontIndirectExA null"));

        // The W form: a LOGFONTW first.
        let mut wide = vec![0u8; 700];
        wide[..4].copy_from_slice(&(-20i32).to_le_bytes());
        for (i, unit) in "Arial".encode_utf16().enumerate() {
            wide[28 + 2 * i..30 + 2 * i].copy_from_slice(&unit.to_le_bytes());
        }
        let _ = m.write_bytes(FONT, &wide);
        let font = api(&ctx, &mut m, GDI, "CreateFontIndirectExW", &[FONT]);
        let line = format!(
            "{} type={} size={} sizeW={}",
            if font == 0 { "null" } else { "made" },
            api(&ctx, &mut m, GDI, "GetObjectType", &[font]),
            api(&ctx, &mut m, GDI, "GetObjectA", &[font, 0, 0]),
            api(&ctx, &mut m, GDI, "GetObjectW", &[font, 0, 0])
        );
        assert_eq!(line, gui2261("font CreateFontIndirectExW"));
    }
}
