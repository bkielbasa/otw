//! What the Font dialog lists (#2466), piece by piece.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

fn names(styles: &[Style]) -> Vec<&str> {
    styles.iter().map(|style| style.name.as_str()).collect()
}

/// The styles a face has, lightest first and upright before italic, then
/// the simulated ones (Windows: `screen` of font2466.c).
#[test]
fn styles_are_the_faces_own_then_the_simulated() {
    let real = |styles: &[(i32, bool)]| styles.iter().map(|(weight, italic)| (*weight, *italic, String::new())).collect::<Vec<_>>();
    // Arial, as GDI enumerates it: Regular, Bold, Bold Italic, Italic.
    let arial = styles_of(&real(&[(400, false), (700, false), (700, true), (400, true)]), true);
    assert_eq!(names(&arial), ["Regular", "Italic", "Bold", "Bold Italic"]);
    assert!(arial.iter().all(|style| !style.simulated));
    // Tahoma: Regular and Bold.
    let tahoma = styles_of(&real(&[(400, false), (700, false)]), true);
    assert_eq!(names(&tahoma), ["Regular", "Bold", "Oblique", "Bold Oblique"]);
    assert_eq!(tahoma.iter().map(|style| style.simulated).collect::<Vec<_>>(), [false, false, true, true]);
    assert_eq!((tahoma[2].weight, tahoma[2].italic, tahoma[3].weight, tahoma[3].italic), (400, true, 700, true));
    // A raster font, each size once: one Regular.
    let courier = styles_of(&real(&[(400, false), (400, false), (400, false)]), true);
    assert_eq!(names(&courier), ["Regular", "Oblique", "Bold", "Bold Oblique"]);
    // System: Bold alone.
    assert_eq!(names(&styles_of(&real(&[(700, false)]), true)), ["Bold", "Bold Oblique"]);
    // CF_NOSIMULATIONS.
    assert_eq!(names(&styles_of(&real(&[(400, false), (700, false)]), false)), ["Regular", "Bold"]);
    // A style's own name (Segoe UI Semilight's).
    let named = styles_of(&[(350, false, "Semilight".into()), (400, false, String::new())], false);
    assert_eq!(names(&named), ["Semilight", "Regular"]);
    assert_eq!(names(&plain_styles()), ["Regular", "Italic", "Bold", "Bold Italic"]);
}

/// CF_LIMITSIZE keeps the sizes from nSizeMin to nSizeMax (Windows: 10
/// to 14 lists 10, 11, 12, 14).
#[test]
fn sizes_are_limited() {
    assert_eq!(limited(&SIZES, CF_LIMITSIZE, (10, 14)), [10, 11, 12, 14]);
    assert_eq!(limited(&SIZES, 0, (10, 14)), SIZES);
    assert_eq!(limited(&[5, 6, 9, 12, 14], CF_LIMITSIZE, (20, 30)), [0i32; 0]);
}

/// Points to lfHeight at 96 DPI as Windows gave them (`size:` lines of
/// font2466.c), and back.
#[test]
fn points_and_pixels_round_as_muldiv() {
    let heights = [11, 12, 13, 15, 16, 19, 21, 24, 27, 29, 32, 35, 37, 48, 64, 96];
    assert_eq!(SIZES.map(|points| mul_div(points, 96, 72)), heights);
    assert_eq!(heights.map(|height| mul_div(height, 72, 96)), SIZES);
    assert_eq!((mul_div(13, 96, 72), mul_div(2000, 96, 72), mul_div(20, 72, 96), mul_div(40, 72, 96)), (17, 2667, 15, 30));
    assert_eq!((mul_div(-3, 1, 2), mul_div(3, 1, 2), mul_div(1, 1, 0)), (-2, 2, -1));
    // 120 DPI.
    assert_eq!(mul_div(10, 120, 72), 17);
}

/// Which faces Flags let into the list.
#[test]
fn flags_keep_or_drop_a_face() {
    let face = |name: &str, kind: u32, pitch: u8, charsets: &[u8]| Family { name: name.into(), kind, pitch, charsets: charsets.to_vec() };
    let arial = face("Arial", 4, 34, &[0, 161]);
    let courier = face("Courier", 1, 49, &[0]);
    let modern = face("Modern", 0, 0x32, &[255]);
    let symbol = face("Symbol", 4, 18, &[2]);
    let vertical = face("@MS Gothic", 4, 49, &[128]);
    let kept = |flags: u32, charset: u8| [&arial, &courier, &modern, &symbol, &vertical].map(|family| listed(family, flags, charset));
    assert_eq!(kept(0, 0), [true; 5]);
    assert_eq!(kept(CF_FIXEDPITCHONLY, 0), [false, true, false, false, true]);
    assert_eq!(kept(CF_TTONLY, 0), [true, false, false, true, true]);
    assert_eq!(kept(CF_SCALABLEONLY, 0), [true, false, true, true, true]);
    assert_eq!(kept(CF_NOVECTORFONTS, 0), [true, true, false, true, true]);
    assert_eq!(kept(CF_SCRIPTSONLY, 0), [true, true, false, false, true]);
    assert_eq!(kept(CF_NOVERTFONTS, 0), [true, true, true, true, false]);
    assert_eq!(kept(CF_SELECTSCRIPT, 161), [true, false, false, false, false]);
}
