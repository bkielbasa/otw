//! IDWriteFactory3 to IDWriteFactory6 and the collection, family and font
//! interfaces after them (#1882): what Qt 6.8's DirectWrite font database
//! walks to list the system's fonts (QWindowsDirectWriteFontDatabase::
//! populateFontDatabase and populateFamily). Without IDWriteFactory6 it
//! listed no fonts at all and Audacity 4 drew no text.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::wide32_tests::{OK, call32};
use crate::win32::nt6::testing::{read_wide, Sparse};

const IID_FACTORY6: &str = "f3744d80-21f7-42eb-b35d-995bc72fc223";
const IID_COLLECTION2: &str = "514039c6-4617-4064-bf8b-92ea83e506e0";
const IID_FAMILY2: &str = "3ed49e77-a398-4261-b9cf-c126c2131ef3";
const IID_FONT2: &str = "29748ed6-8c9c-4a6a-be0b-d912e8538944";

fn put_text(m: &mut Sparse, va: u32, text: &str) {
    let _ = m.write_bytes(va, &crate::win32::nt6::testing::wide(text));
}

fn slot(kind: Kind, name: &str) -> usize {
    3 + methods(kind).iter().position(|m| *m == name).unwrap_or_else(|| panic!("{name}"))
}

#[test]
fn the_later_interfaces_methods_sit_in_their_vtable_slots() {
    // IUnknown 3, IDWriteFactory 21, IDWriteFactory1 2, IDWriteFactory2
    // 5, IDWriteFactory3 9, IDWriteFactory4 3, IDWriteFactory5 5: the
    // fourth of IDWriteFactory6's is slot 51.
    assert_eq!(slot(Kind::Factory, "CreateGlyphRunAnalysis3"), 31);
    assert_eq!(slot(Kind::Factory, "GetSystemFontCollection3"), 38);
    assert_eq!(slot(Kind::Factory, "TranslateColorGlyphRun4"), 40);
    assert_eq!(slot(Kind::Factory, "CreateFontSetBuilder5"), 43);
    assert_eq!(slot(Kind::Factory, "CreateFontFaceReference6"), 48);
    assert_eq!(slot(Kind::Factory, "GetSystemFontCollection6"), 51);
    assert_eq!(slot(Kind::Factory, "CreateTextFormat6"), 54);
    // IDWriteFontCollection 4, IDWriteFontCollection1 2.
    assert_eq!(slot(Kind::Collection, "GetFontFamily1"), 8);
    assert_eq!(slot(Kind::Collection, "GetFontFamily2"), 9);
    assert_eq!(slot(Kind::Collection, "GetFontSet2"), 12);
    // IDWriteFontList 3, IDWriteFontFamily 3, IDWriteFontFamily1 3.
    assert_eq!(slot(Kind::Family, "GetFontLocality"), 9);
    assert_eq!(slot(Kind::Family, "GetMatchingFonts2"), 12);
    // IDWriteFont 11, IDWriteFont1 4, IDWriteFont2 1.
    assert_eq!(slot(Kind::Font, "IsColorFont"), 18);
    assert_eq!(slot(Kind::Font, "CreateFontFace3"), 19);
    assert_eq!(slot(Kind::Font, "GetLocality"), 23);
}

#[test]
fn every_new_method_has_its_32_bit_stack_slots() {
    for (name, slots) in [
        ("DW_Factory_GetSystemFontCollection3", 4),
        ("DW_Factory_GetSystemFontCollection6", 4),
        ("DW_Factory_CreateFontFaceReference", 5),
        ("DW_Factory_CreateFontFaceReferenceFromPath", 6),
        // A D2D1_POINT_2F by value: two slots.
        ("DW_Factory_TranslateColorGlyphRun4", 10),
        ("DW_Factory_ComputeGlyphOrigins", 7),
        ("DW_Factory_ComputeGlyphOriginsOfRun", 5),
        ("DW_Factory_CreateTextFormat6", 8),
        ("DW_Collection_GetFontFamily2", 3),
        ("DW_Collection_GetMatchingFonts", 5),
        ("DW_Collection_GetFontFamilyModel", 1),
        ("DW_Family_GetFont1", 3),
        ("DW_Family_GetMatchingFonts2", 4),
        ("DW_Font_IsColorFont", 1),
        ("DW_Font_HasCharacter3", 2),
    ] {
        assert_eq!(arg_count32(name), Some(slots), "{name}");
    }
}

/// Asks `object` (through `kind`'s QueryInterface) for `iid`: the same
/// pointer back.
fn answers(ctx: &ApiContext, m: &mut Sparse, kind: &str, object: u64, iid: &str) -> bool {
    let _ = m.write_bytes(0x900, &guid_bytes(iid));
    let _ = m.write_u64(0x910, 0);
    let hr = super::call(ctx, m, &format!("DW_{kind}_QueryInterface"), &[object, 0x900, 0x910]).and_then(|o| o.wide).unwrap();
    hr == S_OK && m.read_u64(0x910) == Some(object)
}

#[test]
fn qt_6_8s_font_database_lists_the_systems_fonts_through_idwritefactory6() {
    let db = fonts::db();
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let call = |m: &mut Sparse, name: &str, args: &[u64]| super::call(&ctx, m, name, args).and_then(|o| o.wide).unwrap();
    assert_eq!(call(&mut m, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
    let factory = m.read_u64(0x100).unwrap();
    assert!(answers(&ctx, &mut m, "Factory", factory, IID_FACTORY6), "IDWriteFactory6");
    // (downloadable, DWRITE_FONT_FAMILY_MODEL_TYPOGRAPHIC, &collection)
    assert_eq!(call(&mut m, "DW_Factory_GetSystemFontCollection6", &[factory, 0, 0, 0x108]), S_OK);
    let collection = m.read_u64(0x108).unwrap();
    assert_ne!(collection, 0);
    assert!(answers(&ctx, &mut m, "Collection", collection, IID_COLLECTION2));
    // IDWriteFactory3's form gives the same collection.
    assert_eq!(call(&mut m, "DW_Factory_GetSystemFontCollection3", &[factory, 0, 0x110, 0]), S_OK);
    assert_eq!(m.read_u64(0x110), Some(collection));
    assert_eq!(call(&mut m, "DW_Collection_GetFontFamilyCount", &[collection]) as usize, db.families.len());
    assert_eq!(call(&mut m, "DW_Collection_GetFontFamilyModel", &[collection]), 1);
    let family_index = db.families.iter().position(|f| !f.faces.is_empty()).expect("a family with fonts");
    assert_eq!(call(&mut m, "DW_Collection_GetFontFamily2", &[collection, family_index as u64, 0x118]), S_OK);
    let family = m.read_u64(0x118).unwrap();
    assert!(answers(&ctx, &mut m, "Family", family, IID_FAMILY2));
    // Its names in en-us.
    assert_eq!(call(&mut m, "DW_Family_GetFamilyNames", &[family, 0x120]), S_OK);
    let names = m.read_u64(0x120).unwrap();
    put_text(&mut m, 0x700, "en-us");
    assert_eq!(call(&mut m, "DW_Strings_FindLocaleName", &[names, 0x700, 0x128, 0x12C]), S_OK);
    assert_eq!((m.read_u32(0x128), m.read_u32(0x12C)), (Some(0), Some(1)));
    assert_eq!(call(&mut m, "DW_Strings_GetString", &[names, 0, 0x400, 128]), S_OK);
    assert_eq!(read_wide(&mut m, 0x400), db.families[family_index].name);
    // populateFamily: the regular-normal-normal matches, each an
    // IDWriteFont2 with its family, face names and face.
    assert_eq!(call(&mut m, "DW_Family_GetMatchingFonts", &[family, 400, 5, 0, 0x130]), S_OK);
    let list = m.read_u64(0x130).unwrap();
    assert_eq!(call(&mut m, "DW_FontList_GetFontCount", &[list]) as usize, db.families[family_index].faces.len());
    assert_eq!(call(&mut m, "DW_FontList_GetFont", &[list, 0, 0x138]), S_OK);
    let font = m.read_u64(0x138).unwrap();
    assert!(answers(&ctx, &mut m, "Font", font, IID_FONT2), "IDWriteFont2");
    let Some((Object::Font(face), _)) = object_in(&ctx, font) else { panic!("a font") };
    assert_eq!(call(&mut m, "DW_Font_IsColorFont", &[font]), u64::from(is_colour(&db.face_data(face))));
    assert_eq!(call(&mut m, "DW_Font_GetLocality", &[font]), 2, "DWRITE_LOCALITY_LOCAL");
    assert_eq!(call(&mut m, "DW_Font_HasCharacter3", &[font, u64::from('A')]), u64::from(db.face_data(face).glyph_index('A' as u32) != 0));
    assert_eq!(call(&mut m, "DW_Font_Equals", &[font, font]), 1);
    assert_eq!(call(&mut m, "DW_Font_GetFontFamily", &[font, 0x140]), S_OK);
    assert_eq!(call(&mut m, "DW_Font_CreateFontFace3", &[font, 0x148]), S_OK);
    let Some((Object::Face(of_face, 0), _)) = object_in(&ctx, m.read_u64(0x148).unwrap()) else { panic!("a face") };
    assert_eq!(of_face, face);
    // IDWriteFontFamily1's view of the same fonts.
    assert_eq!(call(&mut m, "DW_Family_GetFontLocality", &[family, 0]), 2);
    assert_eq!(call(&mut m, "DW_Family_GetFont1", &[family, 0, 0x150]), S_OK);
    assert!(matches!(object_in(&ctx, m.read_u64(0x150).unwrap()), Some((Object::Font(f), _)) if f == db.families[family_index].faces[0]));
    // The collection's GetMatchingFonts by name; none for a name it lacks.
    put_text(&mut m, 0x780, &db.families[family_index].name);
    assert_eq!(call(&mut m, "DW_Collection_GetMatchingFonts", &[collection, 0x780, 0, 0, 0x158]), S_OK);
    let list = m.read_u64(0x158).unwrap();
    assert_eq!(call(&mut m, "DW_FontList_GetFontCount", &[list]) as usize, db.families[family_index].faces.len());
    put_text(&mut m, 0x780, "No Such Family 1882");
    assert_eq!(call(&mut m, "DW_Collection_GetMatchingFonts", &[collection, 0x780, 0, 0, 0x158]), S_OK);
    let list = m.read_u64(0x158).unwrap();
    assert_eq!(call(&mut m, "DW_FontList_GetFontCount", &[list]), 0);
    // Font sets are not served: a failure and a null set.
    let _ = m.write_u64(0x160, 0xEE);
    assert_eq!(call(&mut m, "DW_Collection_GetFontSet2", &[collection, 0x160]), E_NOTIMPL);
    assert_eq!(m.read_u64(0x160), Some(0));
}

#[test]
fn a_32_bit_program_lists_the_fonts_through_idwritefactory6() {
    let db = fonts::db();
    let (ctx, mut m) = crate::win32::nt6::testing::x86();
    let _ = m.write_bytes(0x100, &[0xEE; 64]);
    assert_eq!(call32(&ctx, &mut m, "DWriteCreateFactory", &[0, 0x50, 0x100]), (OK, 3));
    let factory = m.read_u32(0x100).unwrap();
    assert_eq!(call32(&ctx, &mut m, "DW_Factory_GetSystemFontCollection6", &[factory, 0, 0, 0x104]), (OK, 4));
    let collection = m.read_u32(0x104).unwrap();
    assert_eq!(m.read_u32(0x108), Some(0xEEEE_EEEE), "a 4-byte pointer");
    assert_eq!(call32(&ctx, &mut m, "DW_Collection_GetFontFamily2", &[collection, 0, 0x108]), (OK, 3));
    let family = m.read_u32(0x108).unwrap();
    assert_eq!(call32(&ctx, &mut m, "DW_Family_GetMatchingFonts", &[family, 400, 5, 0, 0x10C]), (OK, 5));
    let list = m.read_u32(0x10C).unwrap();
    assert_eq!(call32(&ctx, &mut m, "DW_FontList_GetFont", &[list, 0, 0x110]), (OK, 3));
    let font = m.read_u32(0x110).unwrap();
    let face = db.best_match(0, 400, 5, 0).expect("a font of the first family");
    assert_eq!(call32(&ctx, &mut m, "DW_Font_IsColorFont", &[font]), (u32::from(is_colour(&db.face_data(face))), 1));
    assert_eq!(call32(&ctx, &mut m, "DW_Font_CreateFontFace3", &[font, 0x114]), (OK, 2));
    assert_ne!(m.read_u32(0x114), Some(0));
}

#[test]
fn a_face_reference_is_made_from_a_font_file_or_its_path() {
    // IDWriteFactory3's two CreateFontFaceReference overloads (Skia's
    // typefaces from streams take the file's): the face at the index,
    // which the reference makes again.
    let db = fonts::db();
    let (ctx, mut m) = crate::win32::nt6::testing::x64();
    let call = |m: &mut Sparse, name: &str, args: &[u64]| super::call(&ctx, m, name, args).and_then(|o| o.wide).unwrap();
    assert_eq!(call(&mut m, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
    let factory = m.read_u64(0x100).unwrap();
    let face = 0;
    let file = db.faces[face].file;
    let path = format!("C:\\WINDOWS\\FONTS\\{}", db.files[file].guest_name);
    put_text(&mut m, 0x600, &path);
    assert_eq!(call(&mut m, "DW_Factory_CreateFontFileReference", &[factory, 0x600, 0, 0x108]), S_OK);
    let file_object = m.read_u64(0x108).unwrap();
    // (file, index, simulations, &reference)
    assert_eq!(call(&mut m, "DW_Factory_CreateFontFaceReference", &[factory, file_object, u64::from(db.faces[face].index), 1, 0x110]), S_OK);
    assert!(matches!(object_in(&ctx, m.read_u64(0x110).unwrap()), Some((Object::Reference(f, 1), SYSTEM)) if f == face));
    // (path, &write time, index, simulations, &reference)
    assert_eq!(call(&mut m, "DW_Factory_CreateFontFaceReferenceFromPath", &[factory, 0x600, 0, u64::from(db.faces[face].index), 0, 0x118]), S_OK);
    let reference = m.read_u64(0x118).unwrap();
    assert!(matches!(object_in(&ctx, reference), Some((Object::Reference(f, 0), SYSTEM)) if f == face));
    assert_eq!(call(&mut m, "DW_Reference_CreateFontFace", &[reference, 0x120]), S_OK);
    assert!(matches!(object_in(&ctx, m.read_u64(0x120).unwrap()), Some((Object::Face(f, 0), _)) if f == face));
    // An index the file has not: no reference.
    let _ = m.write_u64(0x128, 0xEE);
    assert_eq!(call(&mut m, "DW_Factory_CreateFontFaceReference", &[factory, file_object, 77, 0, 0x128]), DWRITE_E_FILEFORMAT);
    assert_eq!(m.read_u64(0x128), Some(0));
    put_text(&mut m, 0x600, "C:\\WINDOWS\\FONTS\\NOSUCH1882.TTF");
    assert_eq!(call(&mut m, "DW_Factory_CreateFontFaceReferenceFromPath", &[factory, 0x600, 0, 0, 0, 0x128]), DWRITE_E_FILENOTFOUND);
}
