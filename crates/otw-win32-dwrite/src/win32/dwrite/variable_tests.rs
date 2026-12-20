//! Tests of font resources, face references and variable fonts (#374).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::core_tests::Sink;
use super::wide32_tests::{OK, call32};
use super::loader_tests::committed_font;
use super::face_tests::{face_of, x64_call};
use crate::win32::nt6::testing::Sparse;

#[test]
fn a_face_gives_its_font_resource_and_a_reference_that_make_it_again() {
    // Firefox makes faces of other variation values through the
    // resource (#358): IDWriteFontFace5::GetFontResource.
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, _) = face_of(&ctx, &mut m, "Caladea-Bold.ttf");
    let set = ctx.shared.borrow().ext.get::<State>().objects[&(face as u32)].2;
    let size = committed_font("Caladea-Bold.ttf").len() as u64;
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[face, 0x100]), S_OK);
    let resource = m.read_u64(0x100).unwrap();
    let _ = m.write_bytes(0x200, &guid_bytes("1f803a76-6871-48e8-987f-b975551c50f2"));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_QueryInterface", &[resource, 0x200, 0x208]), S_OK);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontFaceIndex", &[resource]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisCount", &[resource]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_HasVariations", &[resource]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetDefaultFontAxisValues", &[resource, 0x300, 0]), S_OK);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisNames", &[resource, 0, 0x310]), E_INVALIDARG);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontFile", &[resource, 0x318]), S_OK);
    let file = m.read_u64(0x318).unwrap();
    assert!(matches!(object_in(&ctx, file), Some((Object::File(0), s)) if s == set));
    // (simulations, axis values, count, &face): bold simulated.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 1, 0, 0, 0x320]), S_OK);
    assert_eq!(m.read_u64(0x320), Some(u64::from(face_object(&ctx, &mut m, set, 0, 1))));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0, 0, 0x320]), S_OK);
    assert_eq!(m.read_u64(0x320), Some(face), "the face itself");
    // A reference: its face again, its file and simulations.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontFaceReference", &[face, 0x330]), S_OK);
    let reference = m.read_u64(0x330).unwrap();
    for iid in ["5e7fa7ca-dde3-424c-89f0-9fcd6fed58cd", "c081fe77-2fd1-41ac-a5a3-34983c4ba61a"] {
        let _ = m.write_bytes(0x200, &guid_bytes(iid));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_QueryInterface", &[reference, 0x200, 0x208]), S_OK, "{iid}");
    }
    for method in ["CreateFontFace", "CreateFontFace1"] {
        let _ = m.write_u64(0x338, 0);
        assert_eq!(x64_call(&ctx, &mut m, &format!("DW_Reference_{method}"), &[reference, 0x338]), S_OK);
        assert_eq!(m.read_u64(0x338), Some(face), "{method}");
    }
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_CreateFontFaceWithSimulations", &[reference, 2, 0x338]), S_OK);
    assert_eq!(m.read_u64(0x338), Some(u64::from(face_object(&ctx, &mut m, set, 0, 2))));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetSimulations", &[reference]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetFontFaceIndex", &[reference]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetFileSize", &[reference]), size);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetLocalFileSize", &[reference]), size);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetLocality", &[reference]), 2, "local");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetFontAxisValueCount", &[reference]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_EnqueueFontDownloadRequest", &[reference]), S_OK);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFaceReference", &[resource, 1, 0, 0, 0x340]), S_OK);
    let simulated = m.read_u64(0x340).unwrap();
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetSimulations", &[simulated]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontFaceReference", &[face, 0x348]), S_OK);
    let again = m.read_u64(0x348).unwrap();
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_Equals", &[reference, again]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_Equals", &[reference, simulated]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_Equals", &[reference, face]), 0, "a face is no reference");
}

// ── Variable fonts (#374) ──

/// DWRITE_FONT_AXIS_VALUEs (tag, FLOAT) at `at`.
fn put_axis_values(m: &mut Sparse, at: u32, values: &[(&[u8; 4], f32)]) {
    let bytes: Vec<u8> = values.iter().flat_map(|(tag, v)| [u32::from_le_bytes(**tag).to_le_bytes(), v.to_le_bytes()].concat()).collect();
    let _ = m.write_bytes(at, &bytes);
}

fn read_f32s(m: &mut Sparse, at: u32, n: usize) -> Vec<f32> {
    (0..n).map(|i| f32::from_bits(m.read_u32(at + i as u32 * 4).unwrap())).collect()
}

#[test]
fn a_variable_fonts_resource_reports_its_axes() {
    // Noto Emoji: one axis, weight 300 to 700, 400 by default
    // ("Weight", name 256).
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, _) = face_of(&ctx, &mut m, "NotoEmoji-Regular.ttf");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[face, 0x100]), S_OK);
    let resource = m.read_u64(0x100).unwrap();
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisCount", &[resource]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_HasVariations", &[resource]), 1);
    let wght = u32::from_le_bytes(*b"wght");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetDefaultFontAxisValues", &[resource, 0x200, 1]), S_OK);
    assert_eq!(m.read_u32(0x200), Some(wght));
    assert_eq!(read_f32s(&mut m, 0x204, 1), [400.0]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetDefaultFontAxisValues", &[resource, 0x200, 0]), E_NOT_SUFFICIENT_BUFFER);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisRanges", &[resource, 0x210, 1]), S_OK);
    assert_eq!(m.read_u32(0x210), Some(wght));
    assert_eq!(read_f32s(&mut m, 0x214, 2), [300.0, 700.0]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisRanges", &[resource, 0x210, 0]), E_NOT_SUFFICIENT_BUFFER);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisAttributes", &[resource, 0]), 1, "variable, not hidden");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisAttributes", &[resource, 1]), 0, "no such axis");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisNames", &[resource, 0, 0x220]), S_OK);
    let names = m.read_u64(0x220).unwrap();
    assert!(matches!(object_in(&ctx, names), Some((Object::Strings(s), _)) if s == vec![("en-us".to_string(), "Weight".to_string())]));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisNames", &[resource, 1, 0x220]), E_INVALIDARG);
    assert_eq!(m.read_u64(0x220), Some(0));
    // The face from the font is the default instance.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasVariations", &[face]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValueCount", &[face]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValues", &[face, 0x230, 1]), S_OK);
    assert_eq!((m.read_u32(0x230), read_f32s(&mut m, 0x234, 1)), (Some(wght), vec![400.0]));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValues", &[face, 0x230, 0]), E_NOT_SUFFICIENT_BUFFER);
}

#[test]
fn a_face_made_at_axis_values_keeps_them_and_draws_its_glyphs_there() {
    // Firefox's font-variation-settings: IDWriteFontResource::
    // CreateFontFace with the values; the face is that instance.
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, data) = face_of(&ctx, &mut m, "NotoEmoji-Regular.ttf");
    let set = ctx.shared.borrow().ext.get::<State>().objects[&(face as u32)].2;
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[face, 0x100]), S_OK);
    let resource = m.read_u64(0x100).unwrap();
    // wght 700 and an axis the font lacks (left out).
    put_axis_values(&mut m, 0x200, &[(b"wdth", 75.0), (b"wght", 700.0)]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x200, 2, 0x300]), S_OK);
    let bold = m.read_u64(0x300).unwrap();
    assert_ne!(bold, face);
    // The face of the collection's Bold, Noto Emoji's named instance
    // at 700 (#392): its third face, after the default and Light.
    assert_eq!(db_of(&ctx, set).faces[2].face_name, "Bold");
    assert!(matches!(object_in(&ctx, bold), Some((Object::Face(2, 0), s)) if s == set));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValues", &[bold, 0x310, 1]), S_OK);
    assert_eq!(read_f32s(&mut m, 0x314, 1), [700.0]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetWeight", &[bold]), 700);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetWeight", &[face]), u64::from(db_of(&ctx, set).faces[0].weight));
    // The same values again: the same face; equal to no other.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x200, 2, 0x308]), S_OK);
    assert_eq!(m.read_u64(0x308), Some(bold));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[bold, face]), 0);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[bold, bold]), 1);
    // Beyond the range: clamped; the default value: the default face.
    put_axis_values(&mut m, 0x200, &[(b"wght", 2000.0)]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x200, 1, 0x308]), S_OK);
    assert_eq!(m.read_u64(0x308), Some(bold));
    put_axis_values(&mut m, 0x200, &[(b"wght", 400.0)]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x200, 1, 0x308]), S_OK);
    assert_eq!(m.read_u64(0x308), Some(face));
    // Its glyphs' metrics are the instance's, not the default's.
    let glyph = data.glyph_index(u32::from('#'));
    let coords = data.normalize(&[700.0]);
    assert_eq!(coords, [1.0]);
    let _ = m.write_bytes(0x400, &glyph.to_le_bytes());
    let metrics = |m: &mut Sparse, f: u64| {
        assert_eq!(x64_call(&ctx, m, "DW_Face_GetDesignGlyphMetrics", &[f, 0x400, 1, 0x410]), S_OK);
        (0..7).map(|i| m.read_u32(0x410 + i * 4).unwrap() as i32).collect::<Vec<i32>>()
    };
    assert_eq!(metrics(&mut m, bold), data.glyph_metrics_at(glyph, &coords).to_vec());
    assert_eq!(metrics(&mut m, face), data.glyph_metrics(glyph).to_vec());
    assert_ne!(metrics(&mut m, bold), metrics(&mut m, face));
    // A reference to it makes it again.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontFaceReference", &[bold, 0x500]), S_OK);
    let reference = m.read_u64(0x500).unwrap();
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetFontAxisValueCount", &[reference]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetFontAxisValues", &[reference, 0x510, 1]), S_OK);
    assert_eq!(read_f32s(&mut m, 0x514, 1), [700.0]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_CreateFontFace", &[reference, 0x520]), S_OK);
    assert_eq!(m.read_u64(0x520), Some(bold));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontFaceReference", &[face, 0x508]), S_OK);
    let plain = m.read_u64(0x508).unwrap();
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_Equals", &[reference, plain]), 0);
    // And one made from the resource with values.
    put_axis_values(&mut m, 0x200, &[(b"wght", 700.0)]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFaceReference", &[resource, 0, 0x200, 1, 0x530]), S_OK);
    let made = m.read_u64(0x530).unwrap();
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_Equals", &[reference, made]), 1);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_CreateFontFaceWithSimulations", &[made, 0, 0x538]), S_OK);
    assert_eq!(m.read_u64(0x538), Some(bold));
}

fn strings_of(ctx: &ApiContext, object: u64) -> Vec<String> {
    match object_in(ctx, object) {
        Some((Object::Strings(list), _)) => list.into_iter().map(|(_, text)| text).collect(),
        other => panic!("no strings: {other:?}"),
    }
}

/// A collection of OTW's test variable font (#392): Test Var, its
/// default instance Regular (400) and named Thin (100), Bold (700)
/// and Black (900); and that collection's family.
fn test_var_family(ctx: &ApiContext, m: &mut Sparse) -> (usize, u64) {
    let bytes = std::sync::Arc::new(crate::win32::fontvar::test_font::full_variable_font());
    let set = add_set(ctx, vec![("TESTVAR.TTF".into(), bytes, Origin::Local)]);
    (set, u64::from(new_object(ctx, m, set, Object::Family(0))))
}

#[test]
fn a_variable_fonts_named_instances_are_fonts_of_its_family() {
    // As Windows lists Bahnschrift Light and SemiBold: each named
    // instance a font, with its own names, weight and metrics.
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (set, family) = test_var_family(&ctx, &mut m);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Family_GetFontCount", &[family]), 4);
    let mut fonts = Vec::new();
    for i in 0..4 {
        assert_eq!(x64_call(&ctx, &mut m, "DW_Family_GetFont", &[family, i, 0x100]), S_OK);
        let font = m.read_u64(0x100).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Font_GetFaceNames", &[font, 0x108]), S_OK);
        let name = strings_of(&ctx, m.read_u64(0x108).unwrap()).concat();
        fonts.push((font, name, x64_call(&ctx, &mut m, "DW_Font_GetWeight", &[font])));
    }
    let names: Vec<(&str, u64)> = fonts.iter().map(|(_, n, w)| (n.as_str(), *w)).collect();
    assert_eq!(names, [("Regular", 400), ("Thin", 100), ("Bold", 700), ("Black", 900)]);
    // The matching font for a weight is the instance's.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Family_GetFirstMatchingFont", &[family, 700, 5, 0, 0x110]), S_OK);
    assert!(matches!(object_in(&ctx, m.read_u64(0x110).unwrap()), Some((Object::Font(2), _))));
    // DWRITE_FONT_METRICS: units per em, then the ascent, MVAR's
    // at the instance; the x-height sixth.
    let metrics = |m: &mut Sparse, method: &str, object: u64| {
        assert_eq!(x64_call(&ctx, m, method, &[object, 0x200]), S_OK);
        (0..6).map(|i| m.read_bytes(0x200 + i * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap()).collect::<Vec<u16>>()
    };
    assert_eq!(metrics(&mut m, "DW_Font_GetMetrics", fonts[0].0), [1000, 900, 250, 0, 650, 450]);
    assert_eq!(metrics(&mut m, "DW_Font_GetMetrics", fonts[2].0), [1000, 960, 250, 0, 650, 480]);
    assert_eq!(metrics(&mut m, "DW_Font_GetMetrics", fonts[3].0), [1000, 1000, 250, 0, 650, 500]);
    // The face of the Bold font is the instance at 700: its axis
    // values, metrics and glyphs; the face the resource makes at 700
    // is the same.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Font_CreateFontFace", &[fonts[2].0, 0x300]), S_OK);
    let bold = m.read_u64(0x300).unwrap();
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValues", &[bold, 0x310, 1]), S_OK);
    assert_eq!(read_f32s(&mut m, 0x314, 1), [700.0]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetWeight", &[bold]), 700);
    assert_eq!(metrics(&mut m, "DW_Face_GetMetrics", bold), [1000, 960, 250, 0, 650, 480]);
    let _ = m.write_bytes(0x400, &1u16.to_le_bytes());
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetDesignGlyphMetrics", &[bold, 0x400, 1, 0x410, 0]), S_OK);
    assert_eq!(m.read_u32(0x414), Some(660), "glyph 1's advance at 700");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[bold, 0x320]), S_OK);
    let resource = m.read_u64(0x320).unwrap();
    put_axis_values(&mut m, 0x330, &[(b"wght", 700.0)]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x330, 1, 0x340]), S_OK);
    assert_eq!(m.read_u64(0x340), Some(bold));
    // At the defaults: the Regular font's face; at values no instance
    // has: the default's face, its metrics varied there.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Font_CreateFontFace", &[fonts[0].0, 0x348]), S_OK);
    let regular = m.read_u64(0x348).unwrap();
    put_axis_values(&mut m, 0x330, &[(b"wght", 400.0)]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x330, 1, 0x350]), S_OK);
    assert_eq!(m.read_u64(0x350), Some(regular));
    put_axis_values(&mut m, 0x330, &[(b"wght", 650.0)]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x330, 1, 0x358]), S_OK);
    let between = m.read_u64(0x358).unwrap();
    assert!(matches!(object_in(&ctx, between), Some((Object::Face(0, 0), s)) if s == set));
    assert_eq!(metrics(&mut m, "DW_Face_GetMetrics", between), [1000, 950, 250, 0, 650, 475]);
    // The file holds one face, whatever its instances.
    let file = u64::from(new_object(&ctx, &mut m, set, Object::File(0)));
    assert_eq!(x64_call(&ctx, &mut m, "DW_File_Analyze", &[file, 0x360, 0x364, 0x368, 0x36C]), S_OK);
    assert_eq!(m.read_u32(0x36C), Some(1));
}

#[test]
fn stat_names_an_axiss_values_on_the_font_resource() {
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (set, _) = test_var_family(&ctx, &mut m);
    let face = u64::from(face_object(&ctx, &mut m, set, 0, 0));
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[face, 0x100]), S_OK);
    let resource = m.read_u64(0x100).unwrap();
    // Thin (100), Regular (400) and Bold (600 to 800); STAT's
    // combination of several axes' values is none of them.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisValueNameCount", &[resource, 0]), 3);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisValueNameCount", &[resource, 1]), 0, "no such axis");
    let wght = u32::from_le_bytes(*b"wght");
    let mut found = Vec::new();
    for i in 0..3 {
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisValueNames", &[resource, 0, i, 0x200, 0x210]), S_OK);
        assert_eq!(m.read_u32(0x200), Some(wght));
        let range = read_f32s(&mut m, 0x204, 2);
        found.push((range[0], range[1], strings_of(&ctx, m.read_u64(0x210).unwrap()).concat()));
    }
    assert_eq!(found, [(100.0, 100.0, "Thin".to_string()), (400.0, 400.0, "Regular".to_string()), (600.0, 800.0, "Bold".to_string())]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisValueNames", &[resource, 0, 3, 0x200, 0x210]), E_INVALIDARG);
    assert_eq!((m.read_u32(0x200), m.read_u64(0x210)), (Some(0), Some(0)));
}

#[test]
fn an_instances_sideways_advances_are_vvars() {
    // Glyph 1 is 1000 high, 1040 at 900 (VVAR); glyph 2 does not
    // vary.
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (set, _) = test_var_family(&ctx, &mut m);
    let black = u64::from(instance_object(&ctx, &mut m, set, 0, 0, vec![900.0]));
    assert!(matches!(object_in(&ctx, black), Some((Object::Face(3, 0), _))), "the named Black");
    let regular = u64::from(face_object(&ctx, &mut m, set, 0, 0));
    let _ = m.write_bytes(0x100, &[1, 0, 2, 0]);
    let heights = |m: &mut Sparse, face: u64| {
        assert_eq!(x64_call(&ctx, m, "DW_Face_GetDesignGlyphAdvances", &[face, 2, 0x100, 0x200, 1]), S_OK);
        [m.read_u32(0x200).unwrap(), m.read_u32(0x204).unwrap()]
    };
    assert_eq!(heights(&mut m, regular), [1000, 1000]);
    assert_eq!(heights(&mut m, black), [1040, 1000]);
    // Its vertical origin stays 100 above the square's top.
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetDesignGlyphMetrics", &[black, 0x100, 1, 0x300, 1]), S_OK);
    assert_eq!(m.read_u32(0x310), Some(1040));
    assert_eq!(m.read_u32(0x318), Some(600));
}

#[test]
fn an_instances_outline_is_its_glyphs_at_its_axis_values() {
    // GetGlyphRunOutline of the wght 700 face: the figures of the
    // outline at 700, not the default's.
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let (face, data) = face_of(&ctx, &mut m, "NotoEmoji-Regular.ttf");
    assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[face, 0x100]), S_OK);
    let resource = m.read_u64(0x100).unwrap();
    put_axis_values(&mut m, 0x200, &[(b"wght", 700.0)]);
    assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x200, 1, 0x300]), S_OK);
    let bold = m.read_u64(0x300).unwrap() as u32;
    let glyph = data.glyph_index(u32::from('#'));
    let em = 26.0f32;
    let scale = em / f32::from(data.units_per_em);
    let expected = outline_figures(&data.outline_at(glyph, &[1.0]), |x, y| (x * scale, -y * scale));
    assert_ne!(expected, outline_figures(&data.outline(glyph), |x, y| (x * scale, -y * scale)));
    // The program's sink (as in a_geometry_sink_hears_each_figure_
    // with_runs_of_lines_and_beziers), the em size in XMM1.
    struct EmSink(Sink, f32);
    impl GuestMemory for EmSink {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn xmm(&mut self, index: usize) -> u64 {
            if index == 1 { u64::from(self.1.to_bits()) } else { 0 }
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.0.call_guest_wide(func, args)
        }
    }
    let mut sink = EmSink(Sink { memory: m, calls: Vec::new() }, em);
    let (object, table) = (0x5000u32, 0x6000u32);
    let _ = sink.write_bytes(object, &(table as u64).to_le_bytes());
    for slot in 0..10u32 {
        let _ = sink.write_bytes(table + slot * 8, &(slot as u64).to_le_bytes());
    }
    let _ = sink.write_bytes(0x400, &glyph.to_le_bytes());
    // (em, indices, advances, offsets, count, sideways, rtl, sink)
    let result = super::call(&ctx, &mut sink, "DW_Face_GetGlyphRunOutline", &[u64::from(bold), 0, 0x400, 0, 0, 1, 0, 0, u64::from(object)]);
    assert_eq!(result.and_then(|o| o.wide), Some(S_OK));
    let point = |p: (f32, f32)| p.0.to_bits() as u64 | (p.1.to_bits() as u64) << 32;
    let starts: Vec<u64> = sink.0.calls.iter().filter(|c| c.0 == 5).map(|c| c.1[1]).collect();
    assert_eq!(starts, expected.iter().map(|f| point(f.start)).collect::<Vec<u64>>());
}

#[test]
fn references_and_resources_have_their_slots_and_32_bit_stack_slots() {
    let slot = |kind: Kind, name: &str| 3 + methods(kind).iter().position(|m| *m == name).unwrap();
    assert_eq!(slot(Kind::Resource, "CreateFontFaceReference"), 14);
    assert_eq!(slot(Kind::Reference, "EnqueueFileFragmentDownloadRequest"), 16);
    assert_eq!(slot(Kind::Reference, "CreateFontFace1"), 17, "IDWriteFontFaceReference1's first");
    assert_eq!(slot(Kind::Reference, "GetFontAxisValues"), 19);
    assert_eq!(slot(Kind::ColorRuns, "GetCurrentRun1"), 5);
    for (name, slots) in [
        ("DW_Resource_GetFontFile", 2),
        ("DW_Resource_GetAxisValueNames", 5),
        ("DW_Resource_CreateFontFace", 5),
        ("DW_Reference_CreateFontFaceWithSimulations", 3),
        ("DW_Reference_GetFileSize", 1),
        ("DW_Reference_EnqueueCharacterDownloadRequest", 3),
        // Two UINT64s by value: two slots each.
        ("DW_Reference_EnqueueFileFragmentDownloadRequest", 5),
        ("DW_ColorRuns_MoveNext", 2),
        ("DW_ColorRuns_GetCurrentRun1", 2),
    ] {
        assert_eq!(arg_count32(name), Some(slots), "{name}");
    }
    // A UINT64 result: all of it (EDX:EAX for a 32-bit caller).
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let (face, _) = face_of(&ctx, &mut m, "Caladea-Regular.ttf");
    assert_eq!(call32(&ctx, &mut m, "DW_Face_GetFontFaceReference", &[face as u32, 0x100]), (OK, 2));
    let reference = m.read_u32(0x100).unwrap();
    let outcome = super::call(&ctx, &mut m, "DW_Reference_GetFileSize", &[u64::from(reference)]).unwrap();
    assert_eq!((outcome.wide, outcome.arg_count), (Some(committed_font("Caladea-Regular.ttf").len() as u64), 1));
    assert_eq!(call32(&ctx, &mut m, "DW_Reference_EnqueueFileFragmentDownloadRequest", &[reference, 0, 1, 16, 0]), (OK, 5));
}
