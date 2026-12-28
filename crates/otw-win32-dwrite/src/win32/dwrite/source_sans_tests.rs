//! Source Sans 3, the first font of OTW's set with CFF outlines (#2478),
//! in DirectWrite: in the system collection under its own name, each
//! style its own file, and a text format of the family laid out in it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::face_tests::x64_call;
use super::*;
use crate::win32::nt6::testing::{wide, x64, Sparse};

const FAMILY: &str = "Source Sans 3";

/// (weight, DWRITE_FONT_STYLE, the 'm' advance of that file's `hmtx`, of
/// 1000: another in each of the five).
const STYLES: [(u32, u32, f32); 5] = [(400, 0, 829.0), (400, 2, 799.0), (600, 0, 843.0), (700, 0, 857.0), (700, 2, 827.0)];

fn factory(ctx: &ApiContext, m: &mut Sparse) -> u64 {
    assert_eq!(x64_call(ctx, m, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
    m.read_ptr(0x100).unwrap()
}

#[test]
fn the_system_collection_has_the_family_with_its_five_faces() {
    let (ctx, mut m) = x64();
    let factory = factory(&ctx, &mut m);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Factory_GetSystemFontCollection", &[factory, 0x108, 0]), S_OK);
    let collection = m.read_ptr(0x108).unwrap();
    let _ = m.write_bytes(0x500, &wide(FAMILY));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Collection_FindFamilyName", &[collection, 0x500, 0x110, 0x114]), S_OK);
    assert_eq!(m.read_u32(0x114), Some(1), "the family exists");
    let index = u64::from(m.read_u32(0x110).unwrap());
    assert_eq!(x64_call(&ctx, &mut m, "DW_Collection_GetFontFamily", &[collection, index, 0x118]), S_OK);
    let family = m.read_ptr(0x118).unwrap();
    assert_eq!(x64_call(&ctx, &mut m, "DW_Family_GetFontCount", &[family]), 5);
    for (weight, style, _) in STYLES {
        assert_eq!(x64_call(&ctx, &mut m, "DW_Family_GetFirstMatchingFont", &[family, u64::from(weight), 5, u64::from(style), 0x120]), S_OK);
        let font = m.read_ptr(0x120).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Font_GetWeight", &[font]), u64::from(weight));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Font_GetStyle", &[font]), u64::from(style));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Font_GetSimulations", &[font]), 0, "{weight} {style}: a face of its own");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Font_CreateFontFace", &[font, 0x128]), S_OK);
        let face = m.read_ptr(0x128).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetType", &[face]), 0, "DWRITE_FONT_FACE_TYPE_CFF");
    }
}

#[test]
fn a_text_format_of_the_family_is_laid_out_in_its_faces() {
    let (ctx, mut m) = x64();
    let factory = factory(&ctx, &mut m);
    let _ = m.write_bytes(0x540, &wide("en-us"));
    let _ = m.write_bytes(0x560, &wide("m"));
    let float = |v: f32| u64::from(v.to_bits());
    // The width of an 'm' at an em of 100.
    let mut width = |name: &str, weight: u32, style: u32| {
        let _ = m.write_bytes(0x500, &wide(name));
        let args = [factory, 0x500, 0, u64::from(weight), u64::from(style), 5, float(100.0), 0x540, 0x108];
        assert_eq!(x64_call(&ctx, &mut m, "DW_Factory_CreateTextFormat", &args), S_OK);
        let format = m.read_ptr(0x108).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Factory_CreateTextLayout", &[factory, 0x560, 1, format, float(500.0), float(500.0), 0x110]), S_OK);
        let layout = m.read_ptr(0x110).unwrap();
        // DWRITE_TEXT_METRICS: left, top, width.
        assert_eq!(x64_call(&ctx, &mut m, "DW_TextLayout_GetMetrics", &[layout, 0x600]), S_OK);
        f32::from_bits(m.read_u32(0x608).unwrap())
    };
    for (weight, style, advance) in STYLES {
        let got = width(FAMILY, weight, style);
        assert!((got - advance / 10.0).abs() < 0.01, "{weight} {style}: {got}, its file's {advance}");
    }
    // Arial is Liberation Sans' still ('m' 1706 of 2048), and a name no
    // font has is not Source Sans.
    let arial = width("Arial", 400, 0);
    assert!((arial - 170_600.0 / 2048.0).abs() < 0.01, "{arial}");
    let unknown = width("No Such Family", 400, 0);
    assert!((unknown - 82.9).abs() > 0.05, "{unknown}");
}
