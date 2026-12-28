//! Microsoft Sans Serif and MS Shell Dlg, DEFAULT_GUI_FONT's name for it,
//! over Liberation Sans (#1261): what is theirs alone. Their widths,
//! TEXTMETRIC, extents and DrawText's lines at every em measured are
//! replayed with the other faces' in `measured_tests.rs`;
//! `testdata/width1261-windows.txt` is what scripts/windows-oracle/
//! width1377.c round 1261 printed on Windows Server 2025 (run 52391317710).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{
    gdi::{stock_font, GdiObject},
    nt6::testing::Sparse,
    ttfont::{names_truetype, Font, State},
    ApiContext, GuestMemory,
};

const WINDOWS: &str = include_str!("testdata/width1261-windows.txt");

fn logfont(face: &str, height: i32, weight: i32, italic: bool) -> LogFont {
    LogFont { height, width: 0, escapement: 0, weight, italic, underline: false, strike: false, charset: 1, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() }
}

fn realized(lf: &LogFont) -> Font {
    let font = Font::realize(&State::default(), lf).unwrap();
    assert_eq!(font.face.full_name, "Liberation Sans", "{lf:?}: one face, whatever the style");
    font
}

fn width(font: &Font, text: &str) -> i32 {
    text.chars().map(|c| font.advance(font.glyph(c as u32))).sum()
}

fn tm(font: &Font) -> [i32; 7] {
    let tm = font.text_metrics();
    [tm.height, tm.ascent, tm.descent, tm.internal_leading, tm.external_leading, tm.average_width, tm.max_width]
}

/// Every cell height from 6 to 60 picks Windows' em and has its cell, by
/// both names and bold: "cell H tm ..." of the upright faces.
#[test]
fn a_cell_height_picks_windows_em() {
    let mut face = None;
    let (mut checked, mut wrong) = (0, Vec::new());
    for line in WINDOWS.lines() {
        if let Some(rest) = line.strip_prefix("font \"") {
            let (name, rest) = rest.split_once('"').unwrap();
            let v: Vec<i32> = rest.split(':').next().unwrap().replace("weight", "").replace("italic", "").split_whitespace().map(|n| n.parse().unwrap()).collect();
            face = Some((name, v[0], v[1] != 0));
        } else if let Some(rest) = line.strip_prefix("cell ") {
            let (name, weight, italic) = face.unwrap();
            let (height, theirs) = rest.split_once(" tm ").unwrap();
            let theirs: Vec<i32> = theirs.split_whitespace().map(|n| n.parse().unwrap()).collect();
            let ours = tm(&realized(&logfont(name, height.parse().unwrap(), weight, italic)));
            if ours[..] != theirs[..] {
                wrong.push(format!("{name} {weight} {italic}, cell {height}: {ours:?} for {theirs:?}"));
            }
            checked += 1;
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(checked, 6 * 55);
}

/// The ems and cell heights the round above has not, to 300 and 340 and
/// 2048 (`width1377.c` 1261 `big`, run 52399516842), by both names, and
/// bold, a pixel wider: titles, print and pages are as high as on Windows.
/// Four cells are the greater of two ems as high there.
#[test]
fn the_great_sizes_have_windows_cells() {
    let mut checked = 0;
    let mut wrong = Vec::new();
    for line in include_str!("testdata/big1261-windows.txt").lines().filter(|l| !l.starts_with('#')) {
        let (kind, rest) = line.split_once(' ').unwrap();
        let (height, theirs) = rest.split_once(" tm ").unwrap();
        let height: i32 = height.parse().unwrap();
        let theirs: Vec<i32> = theirs.split_whitespace().map(|n| n.parse().unwrap()).collect();
        for face in ["Microsoft Sans Serif", "MS Shell Dlg"] {
            for (weight, more) in [(400, 0), (700, 1)] {
                let mut ours = tm(&realized(&logfont(face, if kind == "em" { -height } else { height }, weight, false)));
                ours[5] -= more;
                ours[6] -= more;
                let lesser = kind == "cell" && matches!(height, 255 | 268 | 278 | 286);
                if lesser {
                    ours[3] -= 1;
                    ours[6] += 2;
                }
                if ours[..] != theirs[..] {
                    wrong.push(format!("{face} {weight}, {kind} {height}: {ours:?} for {theirs:?}"));
                }
                checked += 1;
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(checked, 4 * (5 + 236 + 1 + 5 + 280));
}

/// An average width asked for (lfWidth) is of the font's own 901 units,
/// not Liberation Sans' 1187: Windows' own width gives its own advances.
#[test]
fn a_width_asked_for_is_of_its_own_average() {
    let plain = realized(&logfont("MS Shell Dlg", -100, 400, false));
    let average = plain.text_metrics().average_width;
    let asked = realized(&LogFont { width: average, ..logfont("MS Shell Dlg", -100, 400, false) });
    assert_eq!((average, asked.text_metrics().average_width), (44, 44));
    assert!((width(&plain, "Hello, World") - width(&asked, "Hello, World")).abs() <= 6);
}

/// MS Shell Dlg has the ems 11 and 13 for those around them, by an em and
/// a cell height; Microsoft Sans Serif by its own name every em, and so
/// has MS Shell Dlg 2 (Tahoma).
#[test]
fn ms_shell_dlg_has_the_ems_of_8_and_10_points() {
    let em = |face: &str, height: i32| Font::realize(&State::default(), &logfont(face, height, 400, false)).unwrap().ppem as i32;
    let ems: Vec<i32> = (6..=18).map(|h| em("MS Shell Dlg", -h)).collect();
    assert_eq!(ems, [6, 7, 8, 11, 11, 11, 11, 13, 13, 13, 16, 17, 18]);
    assert_eq!([12, 13, 14, 15, 16, 17, 18, 19, 20].map(|h| em("ms shell dlg", h)), [11, 11, 11, 11, 13, 13, 13, 13, 16]);
    for face in ["Microsoft Sans Serif", "MS Shell Dlg 2"] {
        assert_eq!((6..=18).map(|h| em(face, -h)).collect::<Vec<_>>(), (6..=18).collect::<Vec<_>>(), "{face}");
    }
}

/// DEFAULT_GUI_FONT is drawn with the TrueType face at every display
/// setting, and grows with it: 8 points at 100, 125 and 150 % are ems of
/// 11, 13 and 16 pixels, with Windows' TEXTMETRIC and "Item 10" as wide.
#[test]
fn default_gui_font_scales_with_the_display_setting() {
    for (dpi, em, cell, item) in [(96, 11, [13, 11, 2, 2, 0, 5, 23], 35), (120, 13, [16, 13, 3, 3, 0, 6, 27], 42), (144, 16, [20, 16, 4, 4, 0, 7, 33], 54)] {
        let lf = stock_font(17, dpi).unwrap();
        assert!(names_truetype(fonts::db(), &State::default(), &lf), "{dpi}");
        let font = realized(&lf);
        assert_eq!((font.ppem as i32, tm(&font)), (em, cell), "{dpi}");
        assert_eq!(width(&font, "Item 10"), item, "{dpi}");
    }
}

/// Bold is the regular face emboldened (tmWeight 700, a pixel wider) from
/// 600, italic the regular one slanted with its widths; bold's i at an em
/// of 53 is 12 where the regular one is 13.
#[test]
fn the_other_styles_are_made_of_the_one_face() {
    let at = |height, weight, italic| realized(&logfont("Microsoft Sans Serif", height, weight, italic));
    let regular = at(-13, 400, false);
    for (weight, more) in [(550, 0), (599, 0), (600, 1), (700, 1), (900, 1)] {
        for italic in [false, true] {
            let font = at(-13, weight, italic);
            assert_eq!(width(&font, "Hello"), width(&regular, "Hello") + 5 * more, "{weight}");
            let tm = font.text_metrics();
            assert_eq!((tm.weight, tm.italic, font.oblique), (if more == 1 { 700 } else { 400 }, italic, italic));
        }
    }
    let i = |weight| ["i", "ł", "ï"].map(|c| width(&at(-53, weight, false), c));
    assert_eq!((i(400), i(700)), ([13; 3], [12; 3]));
}

/// An em between and past the measured ones has the design advances
/// scaled and rounded: the space's 544 units, not Liberation Sans' 569.
#[test]
fn an_em_not_measured_has_the_design_advances() {
    for (em, space, wide) in [(70, 19, 58), (100, 27, 83), (200, 53, 167)] {
        let font = realized(&logfont("MS Shell Dlg", -em, 400, false));
        // ('M': 1706 of 2048 units.)
        assert_eq!((width(&font, " "), width(&font, "M")), (space, wide), "{em}");
        let bold = realized(&logfont("MS Shell Dlg", -em, 700, false));
        assert_eq!(width(&bold, " "), space + 1, "{em}");
    }
}

/// No kerning, neither the pairs nor GCP_USEKERNING (Windows: 0 pairs),
/// where Arial over the same stand-in has them; and no side bearing under
/// 0, so an edit control in it has no margins.
#[test]
fn it_has_no_kerning_and_no_negative_side_bearing() {
    for face in ["Microsoft Sans Serif", "MS Shell Dlg"] {
        for height in [-11, -16, -200] {
            let font = realized(&logfont(face, height, 400, false));
            assert!(!font.has_kern_table() && font.kerning_pairs(true).is_empty(), "{face}");
            let glyph = |c: char| font.glyph(c as u32);
            assert_eq!(font.measured_kerning().map(|m| m.kerning(glyph('A'), glyph('V'))), Some(0), "{face}");
            assert_eq!(font.min_side_bearings(), (0, 0));
        }
    }
    let arial = realized(&logfont("Arial", -16, 400, false));
    assert!(arial.has_kern_table() && !arial.kerning_pairs(true).is_empty() && arial.min_side_bearings().0 < 0);
}

/// MS Sans Serif, the raster font, stays on its bitmap face where Windows
/// has it, and at another charset is the font Windows maps it to with
/// that font's widths, not Microsoft Sans Serif's.
#[test]
fn ms_sans_serif_is_not_it() {
    let (db, state) = (fonts::db(), State::default());
    let raster = logfont("MS Sans Serif", -11, 400, false);
    assert!(!names_truetype(db, &state, &raster));
    let greek = LogFont { charset: 161, ..raster };
    let arial = LogFont { charset: 161, ..logfont("Arial", -11, 400, false) };
    assert!(names_truetype(db, &state, &greek));
    let (greek, arial) = (realized(&greek), realized(&arial));
    assert_eq!((tm(&greek), greek.has_kern_table()), (tm(&arial), true));
}

/// GetStockObject(DEFAULT_GUI_FONT) on a DC, as a program has it: its own
/// name, TrueType, and Windows' extents of a label at 100 and 150 %.
#[test]
fn a_dc_has_default_gui_font_as_truetype() {
    let (ctx, mut memory) = (ApiContext::default(), Sparse::new(4));
    let gdi = |memory: &mut Sparse, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(&ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
    };
    let hdc = gdi(&mut memory, "CreateCompatibleDC", &[0]);
    let text: Vec<u8> = "Hello, World".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    memory.write_bytes(0x600, &text).unwrap();
    for (dpi, cx, cy) in [(96, 58, 13), (144, 85, 20)] {
        let font = ctx.shared.borrow_mut().gdi.insert(GdiObject::Font(stock_font(17, dpi).unwrap()));
        gdi(&mut memory, "SelectObject", &[hdc, font]);
        assert!(crate::win32::ttfont::is_truetype(&ctx, hdc));
        let length = gdi(&mut memory, "GetTextFaceA", &[hdc, 64, 0x700]);
        assert_eq!(memory.read_bytes(0x700, length as usize - 1).unwrap(), b"MS Shell Dlg");
        gdi(&mut memory, "GetTextExtentPoint32W", &[hdc, 0x600, 12, 0x800]);
        assert_eq!((memory.read_u32(0x800), memory.read_u32(0x804)), (Some(cx), Some(cy)), "{dpi}");
    }
}
