//! A raster font's tmDigitizedAspectX and Y (#1494): its file's 96 or 120
//! times the stretch along and up.

use super::*;
use super::aspect::enum_dpi;

fn aspect(face: &str, height: i32, width: i32) -> (i32, i32) {
    let mut font = LogFont::named(face.as_bytes(), height, 400);
    font.width = width;
    let bytes = textmetric_bytes(&font);
    (i32::from_le_bytes(bytes[36..40].try_into().unwrap()), i32::from_le_bytes(bytes[40..44].try_into().unwrap()))
}

/// Windows' lines (face, lfHeight, lfWidth, aspect X, aspect Y), round
/// fon1473, run 51202673563 (the `asp` lines of Server 2025): both files,
/// unstretched, twice, three to five times, and uneven (X is the stretch
/// up, Y along: Small Fonts 8 is 384 192 four times up, twice along).
#[test]
fn a_raster_fonts_aspect_is_its_files_times_the_stretch() {
    for (face, height, width, x, y) in [
        ("MS Sans Serif", 4, 0, 96, 96),
        ("MS Sans Serif", 25, 0, 120, 120),
        ("MS Sans Serif", 35, 0, 192, 192),
        ("MS Sans Serif", 51, 0, 240, 240),
        ("MS Sans Serif", 54, 0, 384, 384),
        ("MS Serif", 3, 0, 96, 96),
        ("MS Serif", 24, 0, 120, 120),
        ("MS Serif", 32, 0, 192, 192),
        ("MS Serif", 46, 0, 240, 240),
        ("MS Serif", 53, 0, 384, 384),
        ("MS Serif", 55, 0, 480, 480),
        ("Courier", 0, 0, 96, 96),
        ("Courier", 25, 0, 120, 120),
        ("Courier", 33, 0, 192, 192),
        ("Courier", 51, 0, 240, 240),
        ("Courier", 55, 0, 384, 384),
        ("System", 3, 0, 96, 96),
        ("System", 32, 0, 192, 192),
        ("System", 60, 0, 384, 384),
        ("Fixedsys", 3, 0, 96, 96),
        ("Fixedsys", 30, 0, 192, 192),
        ("Fixedsys", 59, 0, 384, 384),
        ("Small Fonts", 4, 0, 96, 96),
        ("Small Fonts", 13, 0, 120, 120),
        ("Small Fonts", 10, 11, 120, 240),
        ("Small Fonts", 0, 0, 192, 192),
        ("Small Fonts", 32, 8, 384, 192),
        ("Small Fonts", 44, 0, 384, 384),
        ("Small Fonts", 24, 0, 240, 240),
        ("Small Fonts", 32, 6, 384, 192),
        ("Small Fonts", 54, 0, 480, 480),
    ] {
        assert_eq!(aspect(face, height, width), (x, y), "{face} {height} {width}");
    }
}

#[test]
fn a_truetype_fonts_aspect_stays_96() {
    assert_eq!(aspect("Arial", -16, 0), (96, 96));
    assert_eq!(aspect("Arial", 48, 0), (96, 96));
}

/// EnumFontFamiliesEx's `enum` lines: a size of the 120 dpi file is 120,
/// of the 96 dpi file 96 (MS Serif's last two, and Courier's first three).
#[test]
fn an_enumerated_sizes_file_gives_its_dpi() {
    let dpi = |face, at| enum_dpi(face, at);
    assert_eq!([0, 5, 6, 11].map(|i| dpi("MS Sans Serif", i)), [96, 96, 120, 120]);
    assert_eq!([0, 5, 6, 11, 12, 13].map(|i| dpi("MS Serif", i)), [96, 96, 120, 120, 96, 96]);
    assert_eq!([0, 2, 3, 5].map(|i| dpi("Courier", i)), [96, 96, 120, 120]);
    assert_eq!([0, 5, 6, 11].map(|i| dpi("Small Fonts", i)), [96, 96, 120, 120]);
    assert_eq!(dpi("System", 0), 96);
}
