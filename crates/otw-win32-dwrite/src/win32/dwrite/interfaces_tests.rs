//! The font face's vtable against the slots MSVC calls through the SDK's
//! headers (`dwvt1906.cpp`, #1906).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("testdata/dwvt1906-windows.txt");

#[test]
fn the_face_methods_sit_in_the_slots_msvc_calls() {
    let face = methods(Kind::Face);
    let mut checked = 0;
    for line in WINDOWS.lines() {
        let (call, slot) = line.strip_prefix("slot ").unwrap().rsplit_once('=').unwrap();
        // The probe's names to OTW's: a later interface's new slot of the
        // same name has the interface's number.
        let name = match call {
            "IDWriteFontFace1::GetMetrics" => "GetMetrics1",
            "IDWriteFontFace1::GetRecommendedRenderingMode" => "GetRecommendedRenderingMode1",
            "IDWriteFontFace2::GetRecommendedRenderingMode" => "GetRecommendedRenderingMode2",
            "IDWriteFontFace3::GetRecommendedRenderingMode" => "GetRecommendedRenderingMode3",
            "GetGlyphImageFormats()" => "GetGlyphImageFormats",
            "GetGlyphImageFormats(glyph)" => "GetGlyphImageFormatsOfGlyph",
            other => other,
        };
        let at = face.iter().position(|m| *m == name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(UNKNOWN.len() + at, slot.parse::<usize>().unwrap(), "{line}");
        checked += 1;
    }
    assert_eq!(checked, 17);
}
