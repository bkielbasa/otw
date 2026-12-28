//! Source Sans 3, the first font of OTW's set with CFF outlines (#2478),
//! in GDI: its families in the enumerations, each style's own file, the
//! name GetTextFace answers, and ink. The files are the shipped ones
//! (`fonts/SourceSans3-*.otf`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::{dc_with_font, gdi};
use super::*;
use crate::win32::gdi::{enum_callbacks, EnumCall, EnumRequest};
use crate::win32::nt6::testing::Sparse;

const FAMILY: &str = "Source Sans 3";
const SEMIBOLD: &str = "Source Sans 3 Semibold";

/// A memory DC (64 by 48, white) with CreateFontIndirectA's font of this
/// name and style selected.
fn dc(ctx: &ApiContext, memory: &mut Sparse, face: &str, height: i32, weight: i32, italic: bool) -> u32 {
    let hdc = dc_with_font(ctx, memory, height, face);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&height.to_le_bytes());
    logfont[16..20].copy_from_slice(&weight.to_le_bytes());
    logfont[20] = u8::from(italic);
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, 64, 48, 0x00FF_0062]);
    hdc
}

fn text_face(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> String {
    let length = gdi(ctx, memory, "GetTextFaceA", &[hdc, 64, 0x700]);
    String::from_utf8(memory.read_bytes(0x700, length.saturating_sub(1) as usize).unwrap()).unwrap()
}

#[test]
fn each_style_is_its_own_file_and_none_is_simulated() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    for (name, weight, italic, file, full_name) in [
        (FAMILY, 400, false, "SOURCESANS3-REGULAR.OTF", "Source Sans 3"),
        (FAMILY, 400, true, "SOURCESANS3-IT.OTF", "Source Sans 3 Italic"),
        (FAMILY, 700, false, "SOURCESANS3-BOLD.OTF", "Source Sans 3 Bold"),
        (FAMILY, 700, true, "SOURCESANS3-BOLDIT.OTF", "Source Sans 3 Bold Italic"),
        (SEMIBOLD, 400, false, "SOURCESANS3-SEMIBOLD.OTF", "Source Sans 3 Semibold"),
    ] {
        let hdc = dc(&ctx, &mut memory, name, -16, weight, italic);
        let font = dc_font(&ctx, hdc).unwrap().0;
        assert_eq!((font.face.full_name.as_str(), fonts::db().files[font.face.file].guest_name.as_str()), (full_name, file));
        assert!(font.data.is_cff(), "{full_name}: CFF outlines");
        assert!(!font.bold && !font.oblique, "{full_name}: emboldened or slanted");
        assert_eq!(text_face(&ctx, &mut memory, hdc), name);
    }
}

#[test]
fn latin_text_has_ink_at_12_and_32_pixels() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let _ = memory.write_bytes(0x500, &[b'A', 0, b'g', 0]);
    // Black on white, a pixel's darkness is a level of 16 by Windows' curve
    // (`smoothed_alpha`: half covered is 66 of 255). Back in levels, the
    // text covers its outlines' area: that of A and g in each file, in ems
    // squared (fontTools' AreaPen).
    let level = |dark: u32| (0..=16u8).rev().find(|&l| u32::from(smoothed_alpha(l, 16)) <= dark).unwrap();
    for (weight, italic, outlines) in [(400, false, 0.2584f32), (400, true, 0.2359), (700, false, 0.4135), (700, true, 0.3882)] {
        for em in [12u32, 32] {
            let hdc = dc(&ctx, &mut memory, FAMILY, -(em as i32), weight, italic);
            assert_eq!(gdi(&ctx, &mut memory, "TextOutW", &[hdc, 4, 0, 0x500, 2]), 1);
            let mut inked: Vec<(u32, u32)> = Vec::new();
            let mut sum = 0;
            for (x, y) in (0..48).flat_map(|y| (0..64).map(move |x| (x, y))) {
                let ink = 255 - (gdi(&ctx, &mut memory, "GetPixel", &[hdc, x, y]) & 0xFF);
                if ink != 0 {
                    sum += u32::from(level(ink));
                }
                if ink >= 0x20 {
                    inked.push((x, y));
                }
            }
            let covered = sum as f32 / 16.0 / (em * em) as f32;
            let what = format!("{weight} italic {italic} at {em}: {covered} covered of {outlines}");
            assert!((covered / outlines - 1.0).abs() < 0.08, "{what}");
            let (top, bottom) = (inked.iter().map(|p| p.1).min().unwrap(), inked.iter().map(|p| p.1).max().unwrap());
            let (left, right) = (inked.iter().map(|p| p.0).min().unwrap(), inked.iter().map(|p| p.0).max().unwrap());
            // The A's top (656 of 1000) to the g's bottom (203 to 224 below
            // the line): about 0.87 of the em; the two letters about one
            // wide, an italic A from 51 or 62 left of the pen (at 4).
            assert!((em * 7 / 10..=em).contains(&(bottom - top + 1)), "{what}: rows {top} to {bottom}");
            assert!(left >= 2 && right <= 4 + em * 5 / 4 && right - left >= em * 3 / 4, "{what}: columns {left} to {right}");
        }
    }
}

#[test]
fn both_families_are_listed_as_device_fonts_after_windows_own() {
    // As scripts/windows-oracle/cff2443.c found of a CFF font on Windows:
    // DEVICE_FONTTYPE and NTM_PS_OPENTYPE. The order of the families that
    // Windows has not is OTW's own.
    let ctx = ApiContext::default();
    let named = enum_callbacks(&ctx, &EnumRequest::new(EnumCall::Families, Some(FAMILY.as_bytes().to_vec()), 1));
    let styles: Vec<(u32, &str, i32, bool, u32)> = named.iter().map(|e| (e.kind, e.full.as_str(), e.logfont.weight, e.logfont.italic, e.ntm[0])).collect();
    assert_eq!(
        styles,
        [
            (2, "Source Sans 3", 400, false, 0x2_0040),
            (2, "Source Sans 3 Bold", 700, false, 0x2_0020),
            (2, "Source Sans 3 Bold Italic", 700, true, 0x2_0021),
            (2, "Source Sans 3 Italic", 400, true, 0x2_0001),
        ]
    );
    // Variable pitch, FF_SWISS.
    assert!(named.iter().all(|e| e.logfont.pitch == 0x22 && e.logfont.face == FAMILY.as_bytes()));
    let all = enum_callbacks(&ctx, &EnumRequest::new(EnumCall::Families, None, 1));
    let last: Vec<(&[u8], u32, i32)> = all[all.len() - 2..].iter().map(|e| (e.logfont.face.as_slice(), e.kind, e.logfont.weight)).collect();
    assert_eq!(last, [(FAMILY.as_bytes(), 2, 400), (SEMIBOLD.as_bytes(), 2, 600)]);
    assert_eq!(all.iter().filter(|e| e.logfont.face.starts_with(b"Source")).count(), 2, "each once");
    // EnumFontFamiliesEx: the regular face at each charset of its code
    // pages: Western, Greek, Turkish, Baltic, Central European, Cyrillic
    // and Vietnamese.
    let ex = enum_callbacks(&ctx, &EnumRequest::new(EnumCall::Ex, Some(FAMILY.as_bytes().to_vec()), 1));
    let charsets: Vec<u8> = ex.iter().filter(|e| e.style == "Regular").map(|e| e.logfont.charset).collect();
    assert_eq!(charsets, [0, 161, 162, 186, 238, 204, 163]);
}

#[test]
fn it_stands_in_for_no_other_name() {
    // No Windows name, and no name no font has, is drawn with it.
    let db = fonts::db();
    let own: Vec<usize> = (0..db.faces.len()).filter(|&f| db.faces[f].family == FAMILY).collect();
    assert_eq!(own.len(), 5);
    let families: Vec<&str> = db.families.iter().filter(|f| f.faces.iter().any(|face| own.contains(face))).map(|f| f.name.as_str()).collect();
    assert_eq!(families, [FAMILY]);
    assert!(own.iter().all(|&f| db.windows_names(f).is_empty()));
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    for (name, family) in [("Arial", "Liberation Sans"), ("Segoe UI", "Selawik"), ("No Such Font", "Liberation Sans"), ("Source Sans Pro", "Liberation Sans")] {
        let hdc = dc(&ctx, &mut memory, name, -16, 400, false);
        assert_eq!(dc_font(&ctx, hdc).unwrap().0.face.family, family, "{name}");
    }
    // Nor is it linked to: the characters a face lacks come from the
    // fonts they came from before.
    for chain in [crate::win32::fontlink::LATIN, crate::win32::fontlink::CJK, crate::win32::fontlink::KOREAN, crate::win32::fontlink::EMOJI] {
        assert!(!chain.contains(&FAMILY));
    }
}
