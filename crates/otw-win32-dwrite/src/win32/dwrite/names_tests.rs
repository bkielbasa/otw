//! TryGetFontTable's `name` table of a stand-in (#2364, #2317), as VS
//! Code 1.151.1 asks for it: its browser process finds "Consolas" in the
//! system collection and names the family's file; its renderer reads the
//! file, hands it back through a font file loader of its own in a custom
//! collection, reads the face's `name` table and keeps the font only
//! when a family name in it is "Consolas". OTW's said "Inconsolata"
//! alone: the terminal's font, and "Courier New" after it, were dropped,
//! and its text drawn in a proportional font in cells of its widest letter.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::loader_tests::{committed_font, dw, factory_with_loaders, Given, Program, COLLECTION_LOADER};
use super::*;

/// The family names (name ID 1) of a `name` table, in its order.
fn families(table: &[u8]) -> Vec<String> {
    let be16 = |at: usize| u16::from_be_bytes([table[at], table[at + 1]]) as usize;
    let strings = be16(4);
    (0..be16(2))
        .map(|i| 6 + i * 12)
        .filter(|&r| be16(r + 6) == 1)
        .map(|r| {
            let bytes = &table[strings + be16(r + 10)..strings + be16(r + 10) + be16(r + 8)];
            if be16(r) == 1 {
                bytes.iter().map(|&b| b as char).collect()
            } else {
                String::from_utf16_lossy(&bytes.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<u16>>())
            }
        })
        .collect()
}

/// TryGetFontTable(tag) of a face: where the table is and its bytes.
fn table(ctx: &ApiContext, m: &mut Program, face: u64, tag: &[u8; 4]) -> (u64, Vec<u8>) {
    // (tag, &data, &size, &context, &exists)
    assert_eq!(dw(ctx, m, "DW_Face_TryGetFontTable", &[face, u32::from_le_bytes(*tag) as u64, 0x240, 0x248, 0x250, 0x258]), S_OK);
    assert_eq!(m.read_u32(0x258), Some(1), "the table exists");
    let (at, size) = (m.read_ptr(0x240).unwrap(), m.read_u32(0x248).unwrap());
    assert_eq!(m.read_ptr(0x250), Some(at));
    (at, m.read_bytes(at as u32, size as usize).unwrap())
}

/// The face of the only font of family `index` of a collection.
fn face_of_family(ctx: &ApiContext, m: &mut Program, collection: u64, index: u64) -> u64 {
    assert_eq!(dw(ctx, m, "DW_Collection_GetFontFamily", &[collection, index, 0x218]), S_OK);
    let family = m.read_ptr(0x218).unwrap();
    assert_eq!(dw(ctx, m, "DW_Family_GetFont", &[family, 0, 0x220]), S_OK);
    let font = m.read_ptr(0x220).unwrap();
    assert_eq!(dw(ctx, m, "DW_Font_CreateFontFace", &[font, 0x238]), S_OK);
    m.read_ptr(0x238).unwrap()
}

#[test]
fn a_system_stand_ins_name_table_lists_the_windows_family_after_its_own() {
    let (ctx, _) = crate::win32::nt6::testing::x64();
    let mut m = Program::new(8, Vec::new(), Vec::new());
    let db = fonts::db();
    for (full_name, windows) in [("Inconsolata SemiExpanded", "Consolas"), ("Liberation Mono", "Courier New"), ("Selawik", "Segoe UI")] {
        let face = db.faces.iter().position(|f| f.full_name == full_name).unwrap();
        let object = face_object(&ctx, &mut m, SYSTEM, face, 0) as u64;
        let own = families(&db.table(face, b"name").unwrap().1);
        assert!(!own.iter().any(|n| n == windows), "{full_name}: {own:?}");
        let (at, name) = table(&ctx, &mut m, object, b"name");
        let listed = families(&name);
        assert!(listed.iter().any(|n| n == windows), "{full_name}: {listed:?}");
        // Its own names are all still there, in their order, and first.
        assert_eq!(listed.iter().filter(|n| own.contains(n)).collect::<Vec<_>>(), own.iter().collect::<Vec<_>>(), "{full_name}");
        assert_eq!(fonts::name_string(&name, (0, name.len()), 1), fonts::name_string(&own_table(db, face), (0, own_table(db, face).len()), 1));
        // Asked again: the same copy.
        assert_eq!(table(&ctx, &mut m, object, b"name"), (at, name));
        // Its other tables are the file's.
        assert_eq!(table(&ctx, &mut m, object, b"head").1, *db.table(face, b"head").unwrap().1);
    }
}

fn own_table(db: &FontDb, face: usize) -> Vec<u8> {
    db.table(face, b"name").unwrap().1.to_vec()
}

/// A DirectWrite method that gives an object at its last argument.
fn made(ctx: &ApiContext, m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u64]) -> u64 {
    let args: Vec<u64> = args.iter().copied().chain([0x300]).collect();
    assert_eq!(super::call(ctx, m, name, &args).and_then(|o| o.wide), Some(S_OK), "{name}");
    m.read_ptr(0x300).unwrap()
}

/// The first string of a localized strings object.
fn string(ctx: &ApiContext, m: &mut crate::win32::nt6::testing::Sparse, strings: u64) -> String {
    assert_eq!(super::call(ctx, m, "DW_Strings_GetString", &[strings, 0, 0x400, 64]).and_then(|o| o.wide), Some(S_OK));
    crate::win32::nt6::testing::read_wide(m, 0x400)
}

/// What Qt 6 asks each font of a family for: its Windows and typographic
/// family names, and its face's.
fn names_told(ctx: &ApiContext, m: &mut crate::win32::nt6::testing::Sparse, font: u64) -> [String; 4] {
    let info = |m: &mut crate::win32::nt6::testing::Sparse, object: u64, kind: &str, id: u64| {
        assert_eq!(super::call(ctx, m, &format!("DW_{kind}_GetInformationalStrings"), &[object, id, 0x300, 0x310]).and_then(|o| o.wide), Some(S_OK));
        let strings = m.read_ptr(0x300).unwrap();
        string(ctx, m, strings)
    };
    let (win, typographic) = (info(m, font, "Font", 11), info(m, font, "Font", 13));
    let face = made(ctx, m, "DW_Font_CreateFontFace", &[font]);
    let face_win = info(m, face, "Face", 11);
    let strings = made(ctx, m, "DW_Face_GetFamilyNames", &[face]);
    [win, typographic, face_win, string(ctx, m, strings)]
}

/// #2763: MuseScore's and Wireshark's Qt fills a family with the fonts
/// it finds in it under the names the fonts tell. "Segoe UI" and
/// "Courier New", whose fonts said Selawik and Liberation Mono, stayed
/// empty, and the text was drawn in some other font.
#[test]
fn a_font_taken_from_a_windows_family_says_that_family() {
    let db = fonts::db();
    for (ctx, mut m) in [crate::win32::nt6::testing::x86(), crate::win32::nt6::testing::x64()] {
        let m = &mut m;
        let mut told = Vec::new();
        for name in ["Segoe UI", "Courier New", "Consolas", "Arial", "Selawik", "Liberation Mono"] {
            let index = db.family_index(name).unwrap();
            let family = u64::from(new_object(&ctx, m, SYSTEM, Object::Family(index)));
            let list = made(&ctx, m, "DW_Family_GetMatchingFonts", &[family, 400, 5, 0]);
            for font in [
                made(&ctx, m, "DW_Family_GetFirstMatchingFont", &[family, 400, 5, 0]),
                made(&ctx, m, "DW_FontList_GetFont", &[list, 0]),
            ] {
                assert_eq!(names_told(&ctx, m, font), [name; 4], "{name}");
                // The way back, and a reference's face.
                let of = made(&ctx, m, "DW_Font_GetFontFamily", &[font]);
                let strings = made(&ctx, m, "DW_Family_GetFamilyNames", &[of]);
                assert_eq!(string(&ctx, m, strings), name);
                let reference = made(&ctx, m, "DW_Font_GetFontFaceReference", &[font]);
                let face = made(&ctx, m, "DW_Reference_CreateFontFace", &[reference]);
                let strings = made(&ctx, m, "DW_Face_GetFamilyNames", &[face]);
                assert_eq!(string(&ctx, m, strings), name);
                assert_eq!(face, made(&ctx, m, "DW_Font_CreateFontFace", &[font]), "one face for the family and font");
                told.push((name, face));
            }
        }
        // Segoe UI's face is not Selawik's, though they are one file.
        let face_of = |name: &str| told.iter().find(|(n, _)| *n == name).unwrap().1;
        assert_ne!(face_of("Segoe UI"), face_of("Selawik"));
        assert_ne!(face_of("Courier New"), face_of("Liberation Mono"));
    }
}

#[test]
fn a_weight_windows_has_as_a_family_of_its_own_says_both() {
    let db = fonts::db();
    let semibold = db.faces.iter().position(|f| f.full_name == "Selawik Semibold").unwrap();
    let family = |name: &str| db.family_index(name);
    let names = |named| family_names(db, semibold, named);
    assert_eq!(names(family("Segoe UI")), ("Segoe UI".into(), "Segoe UI Semibold".into()));
    assert_eq!(names(family("Segoe UI Semibold")), ("Segoe UI Semibold".into(), "Segoe UI Semibold".into()));
    // Taken from its own family, it says its own names.
    assert_eq!(names(None), ("Selawik".into(), db.faces[semibold].win_family.clone()));
}

#[test]
fn a_system_font_that_is_no_stand_in_has_its_files_name_table() {
    let (ctx, _) = crate::win32::nt6::testing::x64();
    let mut m = Program::new(8, Vec::new(), Vec::new());
    let db = fonts::db();
    let face = (0..db.faces.len()).find(|&f| db.windows_names(f).is_empty()).expect("a font of the set that stands for no Windows family");
    let object = face_object(&ctx, &mut m, SYSTEM, face, 0) as u64;
    assert_eq!(table(&ctx, &mut m, object, b"name").1, own_table(db, face));
}

#[test]
fn a_system_fonts_file_handed_back_by_the_programs_loader_lists_them_too() {
    // Keys 0 to 2: Inconsolata (Consolas), Liberation Mono (Courier New)
    // and a file that is not of the set: Gelasio with a byte after it.
    let mut other = committed_font("Gelasio-Regular.ttf");
    other.push(0);
    let fonts = vec![committed_font("Inconsolata-SemiExpanded.ttf"), committed_font("LiberationMono-Regular.ttf"), other.clone()];
    let (ctx, _) = crate::win32::nt6::testing::x64();
    let mut m = Program::new(8, fonts.clone(), vec![Given::Key(0), Given::Key(1), Given::Key(2)]);
    let factory = factory_with_loaders(&ctx, &mut m);
    let _ = m.write_bytes(0x180, b"bundled");
    assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &[factory, u64::from(COLLECTION_LOADER), 0x180, 7, 0x108]), S_OK);
    let collection = m.read_ptr(0x108).unwrap();
    assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]), 3);
    // The collection's families are the files' own, by name: Gelasio,
    // Inconsolata, Liberation Mono.
    let own_names = |bytes: &[u8]| families(fonts::FaceData::parse(std::sync::Arc::new(bytes.to_vec()), 0).table(b"name").unwrap());
    for (index, file, windows) in [(1, 0, Some("Consolas")), (2, 1, Some("Courier New")), (0, 2, None)] {
        let face = face_of_family(&ctx, &mut m, collection, index);
        let listed = families(&table(&ctx, &mut m, face, b"name").1);
        let own = own_names(&fonts[file]);
        match windows {
            Some(windows) => {
                assert!(!own.iter().any(|n| n == windows), "{own:?}");
                assert!(listed.iter().any(|n| n == windows), "{listed:?}");
                assert_eq!(listed.iter().filter(|n| own.contains(n)).collect::<Vec<_>>(), own.iter().collect::<Vec<_>>());
            }
            None => assert_eq!(listed, own, "a file that is not of OTW's set is as the program gave it"),
        }
    }
}
