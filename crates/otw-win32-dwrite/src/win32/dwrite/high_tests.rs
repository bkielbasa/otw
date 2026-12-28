//! A 64-bit program's out pointers and buffers above 4 GiB (#1690): each
//! kind DirectWrite's methods write (interface pointers, structures,
//! arrays, strings, scalars) and read (strings, arrays, LOGFONTs) at its
//! whole address.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

/// Where the program's heap is: above 4 GiB.
const HEAP: u64 = 0x2_0000_0000;

fn x64() -> ApiContext {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx
}

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    super::call(ctx, m, name, args).and_then(|o| o.wide).unwrap_or_else(|| panic!("{name}: no result"))
}

fn ptr(m: &mut High, at: u64) -> u64 {
    crate::win32::nt6::typeinfo::read_ptr(m, at)
}

fn dword(m: &mut High, at: u64) -> u32 {
    let b = m.read_bytes_at(at, 4).unwrap();
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn put_text(m: &mut High, at: u64, text: &str) {
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes_at(at, &bytes);
}

/// The factory, the system collection, its first family, that family's
/// first font and the font's face, each handed out through an out
/// pointer above 4 GiB.
fn objects(ctx: &ApiContext, m: &mut High) -> (u64, u64, u64, u64, u64) {
    assert_eq!(call(ctx, m, "DWriteCreateFactory", &[0, 0, HEAP]), S_OK);
    let factory = ptr(m, HEAP);
    assert!(object_in(ctx, factory).is_some(), "the factory written whole at the program's pointer");
    assert_eq!(call(ctx, m, "DW_Factory_GetSystemFontCollection", &[factory, HEAP + 8, 0]), S_OK);
    let collection = ptr(m, HEAP + 8);
    assert!(matches!(object_in(ctx, collection), Some((Object::Collection, _))));
    assert_eq!(call(ctx, m, "DW_Collection_GetFontFamily", &[collection, 0, HEAP + 0x10]), S_OK);
    let family = ptr(m, HEAP + 0x10);
    assert_eq!(call(ctx, m, "DW_Family_GetFont", &[family, 0, HEAP + 0x18]), S_OK);
    let font = ptr(m, HEAP + 0x18);
    assert_eq!(call(ctx, m, "DW_Font_CreateFontFace", &[font, HEAP + 0x20]), S_OK);
    let face = ptr(m, HEAP + 0x20);
    assert!(matches!(object_in(ctx, face), Some((Object::Face(..), _))));
    (factory, collection, family, font, face)
}

#[test]
fn interface_pointers_and_scalars_go_to_a_64_bit_programs_outs_above_4_gib() {
    let (ctx, mut m) = (x64(), High::new());
    let (factory, collection, _, _, face) = objects(&ctx, &mut m);
    // QueryInterface: the IID read and `this` written whole.
    let _ = m.write_bytes_at(HEAP + 0x100, &guid_bytes("00000000-0000-0000-c000-000000000046"));
    assert_eq!(call(&ctx, &mut m, "DW_Factory_QueryInterface", &[factory, HEAP + 0x100, HEAP + 0x28]), S_OK);
    assert_eq!(ptr(&mut m, HEAP + 0x28), factory);
    // FindFamilyName: the name read above 4 GiB, index and exists written
    // there.
    let name = fonts::db().families[0].name.clone();
    put_text(&mut m, HEAP + 0x200, &name);
    let _ = m.write_bytes_at(HEAP + 0x30, &[0xFF; 8]);
    assert_eq!(call(&ctx, &mut m, "DW_Collection_FindFamilyName", &[collection, HEAP + 0x200, HEAP + 0x30, HEAP + 0x34]), S_OK);
    assert_eq!((dword(&mut m, HEAP + 0x30), dword(&mut m, HEAP + 0x34)), (0, 1));
    // A 64-bit value (the file's time) and a pointer and size pair (a
    // font table).
    assert_eq!(call(&ctx, &mut m, "DW_Face_GetFontFaceReference", &[face, HEAP + 0x38]), S_OK);
    let reference = ptr(&mut m, HEAP + 0x38);
    assert_eq!(call(&ctx, &mut m, "DW_Reference_GetFileTime", &[reference, HEAP + 0x40]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x40, 8).unwrap(), 0x01D0_0000_0000_0000u64.to_le_bytes());
    let tag = u32::from_le_bytes(*b"head");
    assert_eq!(call(&ctx, &mut m, "DW_Face_TryGetFontTable", &[face, u64::from(tag), HEAP + 0x48, HEAP + 0x50, HEAP + 0x58, HEAP + 0x60]), S_OK);
    let (data, size, exists) = (ptr(&mut m, HEAP + 0x48), dword(&mut m, HEAP + 0x50), dword(&mut m, HEAP + 0x60));
    assert_eq!((exists, ptr(&mut m, HEAP + 0x58)), (1, data));
    assert_eq!(&m.read_bytes_at(data, size as usize).unwrap()[12..16], &[0x5F, 0x0F, 0x3C, 0xF5], "the head table's magic");
    // Nothing went below 4 GiB at the outs' low halves.
    assert_eq!(m.low.read_bytes(0x28, 8), Some(vec![0; 8]));
    assert_eq!(m.low.read_bytes(0x30, 8), Some(vec![0; 8]));
}

#[test]
fn structures_and_arrays_go_to_a_64_bit_programs_buffers_above_4_gib() {
    let (ctx, mut m) = (x64(), High::new());
    let (_, _, _, font, face) = objects(&ctx, &mut m);
    // DWRITE_FONT_METRICS (20 bytes) above 4 GiB as below it.
    assert_eq!(call(&ctx, &mut m, "DW_Font_GetMetrics", &[font, 0x900]), S_OK);
    assert_eq!(call(&ctx, &mut m, "DW_Font_GetMetrics", &[font, HEAP + 0x100]), S_OK);
    let low = m.read_bytes_at(0x900, 20).unwrap();
    assert_ne!(low, vec![0; 20]);
    assert_eq!(m.read_bytes_at(HEAP + 0x100, 20).unwrap(), low);
    // GetGlyphIndices: the code points read and the glyphs written whole.
    let codes: Vec<u8> = ['H', 'i'].iter().flat_map(|&c| u32::from(c).to_le_bytes()).collect();
    let _ = m.write_bytes_at(HEAP + 0x200, &codes);
    assert_eq!(call(&ctx, &mut m, "DW_Face_GetGlyphIndices", &[face, HEAP + 0x200, 2, HEAP + 0x300]), S_OK);
    let glyphs = m.read_bytes_at(HEAP + 0x300, 4).unwrap();
    let (db, index) = match object_in(&ctx, face) {
        Some((Object::Face(index, _), set)) => (db_of(&ctx, set), index),
        _ => unreachable!(),
    };
    let data = db.face_data(index);
    let expected: Vec<u8> = ['H', 'i'].iter().flat_map(|&c| data.glyph_index(u32::from(c)).to_le_bytes()).collect();
    assert_eq!(glyphs, expected);
    assert_ne!(glyphs, vec![0; 4]);
    // GetDesignGlyphMetrics (28 bytes a glyph) and GetDesignGlyphAdvances
    // (an INT32 a glyph) from those glyphs, into buffers above 4 GiB.
    assert_eq!(call(&ctx, &mut m, "DW_Face_GetDesignGlyphMetrics", &[face, HEAP + 0x300, 2, HEAP + 0x400, 0]), S_OK);
    let advance = data.glyph_metrics_at(u16::from_le_bytes([glyphs[0], glyphs[1]]), &data.coords)[1];
    assert_ne!(advance, 0);
    assert_eq!(m.read_bytes_at(HEAP + 0x404, 4).unwrap(), advance.to_le_bytes(), "H's advance width");
    assert_eq!(call(&ctx, &mut m, "DW_Face_GetDesignGlyphAdvances", &[face, 2, HEAP + 0x300, HEAP + 0x500, 0]), S_OK);
    assert_eq!(m.read_bytes_at(HEAP + 0x500, 4).unwrap(), advance.to_le_bytes());
    // The GDI-compatible form, its outs after the size arguments.
    let _ = m.write_bytes_at(HEAP + 0x600, &[0xAA; 20]);
    assert_eq!(call(&ctx, &mut m, "DW_Face_GetGdiCompatibleMetrics", &[face, 0, 0, 0, HEAP + 0x600]), S_OK);
    assert_ne!(m.read_bytes_at(HEAP + 0x600, 20).unwrap(), vec![0xAA; 20]);
}

/// A font installed while a program runs is in the system collection
/// (the one it has and the one it asks for next), with its glyphs, and
/// has no family there once removed (#2445). The families before it
/// keep their numbers.
#[test]
fn an_installed_font_is_in_the_system_collection_without_a_restart() {
    use crate::win32::fonts::installed::{self, testing, Scope, User};
    let _drive = crate::win32::crt::TestDir::drive("dwrite-installed");
    let user = User { hkcu: "HKEY_USERS\\S-1-5-21-2445-1001".into(), local: "C:\\Users\\Alice\\AppData\\Local".into() };
    let (ctx, mut m) = (x64(), High::new());
    let (factory, collection, ..) = objects(&ctx, &mut m);
    let count = call(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]);
    let first = fonts::db().families[0].name.clone();
    put_text(&mut m, HEAP + 0x200, "Probe Sans");
    let mut find = |m: &mut High| {
        assert_eq!(call(&ctx, m, "DW_Collection_FindFamilyName", &[collection, HEAP + 0x200, HEAP + 0x30, HEAP + 0x34]), S_OK);
        (u64::from(dword(m, HEAP + 0x30)), dword(m, HEAP + 0x34))
    };
    assert_eq!(find(&mut m).1, 0, "not there yet");
    let font = installed::install("ProbeSans.ttf", &testing::font("Probe Sans", "Regular", false, &[]), Scope::User, &user, false).unwrap();
    assert_eq!(find(&mut m), (count, 1), "after the families that were there");
    assert_eq!(call(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]), count + 1);
    assert_eq!(fonts::db().families[0].name, first);
    // Asked for again: the same fonts.
    assert_eq!(call(&ctx, &mut m, "DW_Factory_GetSystemFontCollection", &[factory, HEAP + 0x60, 1]), S_OK);
    let again = ptr(&mut m, HEAP + 0x60);
    assert_eq!(call(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[again]), count + 1);
    // Its family, font and face: the file's glyphs.
    assert_eq!(call(&ctx, &mut m, "DW_Collection_GetFontFamily", &[collection, count, HEAP + 0x10]), S_OK);
    let family = ptr(&mut m, HEAP + 0x10);
    assert_eq!(call(&ctx, &mut m, "DW_Family_GetFontCount", &[family]), 1);
    assert_eq!(call(&ctx, &mut m, "DW_Family_GetFont", &[family, 0, HEAP + 0x18]), S_OK);
    let dw_font = ptr(&mut m, HEAP + 0x18);
    assert_eq!(call(&ctx, &mut m, "DW_Font_CreateFontFace", &[dw_font, HEAP + 0x20]), S_OK);
    let face = ptr(&mut m, HEAP + 0x20);
    assert_eq!(call(&ctx, &mut m, "DW_Face_GetGlyphCount", &[face]), 2);
    // Removed: no family of that name; the object the program holds has
    // no fonts.
    installed::remove(&font.path, &user).unwrap();
    assert_eq!(find(&mut m).1, 0);
    assert_eq!(call(&ctx, &mut m, "DW_Family_GetFontCount", &[family]), 0);
}

/// A removed font leaves no nameless family in the collection a program
/// asks for, while the one it holds keeps its numbers (#2475).
#[test]
fn a_removed_font_leaves_no_empty_family_in_the_system_collection() {
    use crate::win32::fonts::installed::{self, testing, Scope, User};
    let _drive = crate::win32::crt::TestDir::drive("dwrite-removed");
    let user = User { hkcu: "HKEY_USERS\\S-1-5-21-2475-1001".into(), local: "C:\\Users\\Alice\\AppData\\Local".into() };
    let (ctx, mut m) = (x64(), High::new());
    let (factory, first, ..) = objects(&ctx, &mut m);
    let install = |family: &str| installed::install(&format!("{family}.ttf"), &testing::font(family, "Regular", false, &[]), Scope::User, &user, false).unwrap().path;
    let system = |m: &mut High| {
        assert_eq!(call(&ctx, m, "DW_Factory_GetSystemFontCollection", &[factory, HEAP + 0x60, 1]), S_OK);
        ptr(m, HEAP + 0x60)
    };
    let count = |m: &mut High, collection: u64| call(&ctx, m, "DW_Collection_GetFontFamilyCount", &[collection]);
    let index = |m: &mut High, collection: u64, name: &str| {
        put_text(m, HEAP + 0x200, name);
        assert_eq!(call(&ctx, m, "DW_Collection_FindFamilyName", &[collection, HEAP + 0x200, HEAP + 0x30, HEAP + 0x34]), S_OK);
        (dword(m, HEAP + 0x34) == 1).then(|| u64::from(dword(m, HEAP + 0x30)))
    };
    // The name the collection has at an index, as a program lists them.
    let name_at = |m: &mut High, collection: u64, index: u64| {
        let got = call(&ctx, m, "DW_Collection_GetFontFamily", &[collection, index, HEAP + 0x10]);
        if got != S_OK {
            assert_eq!(ptr(m, HEAP + 0x10), 0);
            return Err(got);
        }
        let family = ptr(m, HEAP + 0x10);
        assert_ne!(call(&ctx, m, "DW_Family_GetFontCount", &[family]), 0);
        assert_eq!(call(&ctx, m, "DW_Family_GetFamilyNames", &[family, HEAP + 0x38]), S_OK);
        let strings = ptr(m, HEAP + 0x38);
        assert_eq!(call(&ctx, m, "DW_Strings_GetString", &[strings, 0, HEAP + 0x100, 64]), S_OK);
        Ok(crate::win32::nt6::typeinfo::wide_at(m, HEAP + 0x100))
    };
    let start = count(&mut m, first);
    let one = install("Probe One");
    install("Probe Two");
    let held = system(&mut m);
    assert_eq!((held, count(&mut m, held)), (first, start + 2), "nothing gone: the same collection");
    let (at_one, at_two) = (index(&mut m, held, "Probe One").unwrap(), index(&mut m, held, "Probe Two").unwrap());
    assert_eq!(call(&ctx, &mut m, "DW_Collection_GetFontFamily", &[held, at_two, HEAP + 0x18]), S_OK);
    let two = ptr(&mut m, HEAP + 0x18);
    assert_eq!(call(&ctx, &mut m, "DW_Collection_GetFontFamily", &[held, at_one, HEAP + 0x18]), S_OK);
    let gone = ptr(&mut m, HEAP + 0x18);
    assert_eq!(call(&ctx, &mut m, "DW_Family_GetFont", &[gone, 0, HEAP + 0x18]), S_OK);
    let gone_font = ptr(&mut m, HEAP + 0x18);
    installed::remove(&one, &user).unwrap();

    // Asked for now: one family less, each index a family with a name.
    let now = system(&mut m);
    assert_eq!(count(&mut m, now), start + 1);
    for i in 0..=start {
        assert!(name_at(&mut m, now, i).is_ok_and(|name| !name.is_empty()), "{i}");
    }
    assert_eq!(index(&mut m, now, "Probe Two"), Some(start));
    assert_eq!((index(&mut m, now, "Probe One"), index(&mut m, now, "")), (None, None));
    assert_eq!(system(&mut m), now, "and it stays the one");
    // The one the program holds: Probe Two where it was, Probe One's
    // place with no family.
    assert_eq!((count(&mut m, held), index(&mut m, held, "Probe Two")), (start + 2, Some(at_two)));
    assert_eq!(name_at(&mut m, held, at_two), Ok("Probe Two".to_string()));
    assert_eq!(name_at(&mut m, held, at_one), Err(DWRITE_E_NOFONT));
    assert_eq!(call(&ctx, &mut m, "DW_Family_GetFontCount", &[two]), 1);
    // A font of the removed file is of no family (not of the first one).
    assert_eq!(call(&ctx, &mut m, "DW_Font_GetFontFamily", &[gone_font, HEAP + 0x18]), DWRITE_E_NOFONT);
    // Installed again: in both, at the end.
    install("Probe One");
    assert_eq!((system(&mut m), count(&mut m, now), count(&mut m, held)), (now, start + 2, start + 3));
    assert_eq!((index(&mut m, now, "Probe One"), index(&mut m, held, "Probe One")), (Some(start + 1), Some(start + 2)));
}

/// The local loader's path of a font's file is where it is: a user's own
/// font in their profile, OTW's in the fonts folder (#2475), and that
/// path is the same font again.
#[test]
fn a_users_font_has_its_own_path() {
    use crate::win32::fonts::installed::{self, testing, Scope, User};
    let _drive = crate::win32::crt::TestDir::drive("dwrite-path");
    let user = User { hkcu: "HKEY_USERS\\S-1-5-21-2475-1001".into(), local: "C:\\Users\\Alice\\AppData\\Local".into() };
    let (ctx, mut m) = (x64(), High::new());
    let (factory, _, _, _, own_face) = objects(&ctx, &mut m);
    let mine = installed::install("Mine.ttf", &testing::font("Probe Mine", "Regular", false, &[]), Scope::User, &user, false).unwrap().path;
    let everyones = installed::install("Ours.ttf", &testing::font("Probe Ours", "Regular", false, &[]), Scope::Machine, &user, false).unwrap().path;
    let path_of = |m: &mut High, file: u64| {
        assert_eq!(call(&ctx, m, "DW_File_GetReferenceKey", &[file, HEAP + 0x40, HEAP + 0x48]), S_OK);
        assert_eq!(call(&ctx, m, "DW_File_GetLoader", &[file, HEAP + 0x50]), S_OK);
        let (key, size, loader) = (ptr(m, HEAP + 0x40), u64::from(dword(m, HEAP + 0x48)), ptr(m, HEAP + 0x50));
        assert_eq!(call(&ctx, m, "DW_Loader_GetFilePathLengthFromKey", &[loader, key, size, HEAP + 0x58]), S_OK);
        assert_eq!(call(&ctx, m, "DW_Loader_GetFilePathFromKey", &[loader, key, size, HEAP + 0x400, 260]), S_OK);
        let path = crate::win32::nt6::typeinfo::wide_at(m, HEAP + 0x400);
        assert_eq!(dword(m, HEAP + 0x58) as usize, path.encode_utf16().count());
        path
    };
    for (path, family) in [(&mine, "Probe Mine"), (&everyones, "Probe Ours")] {
        put_text(&mut m, HEAP + 0x200, path);
        assert_eq!(call(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, HEAP + 0x200, 0, HEAP + 0x10]), S_OK);
        let file = ptr(&mut m, HEAP + 0x10);
        let Some((Object::File(number), SYSTEM)) = object_in(&ctx, file) else { panic!("{path}: a file of the system's fonts") };
        let db = fonts::db();
        assert!(db.faces.iter().any(|f| f.file == number && f.family == family));
        assert!(path_of(&mut m, file).eq_ignore_ascii_case(path), "{path}");
        assert_eq!(call(&ctx, &mut m, "DW_Factory_CreateFontFaceReferenceFromPath", &[factory, HEAP + 0x200, 0, 0, 0, HEAP + 0x18]), S_OK);
    }
    // OTW's own, as before, by its name from any folder.
    let _ = m.write_bytes_at(HEAP + 0x20, &1u32.to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "DW_Face_GetFiles", &[own_face, HEAP + 0x20, HEAP + 0x28]), S_OK);
    let file = ptr(&mut m, HEAP + 0x28);
    assert!(path_of(&mut m, file).starts_with("C:\\WINDOWS\\FONTS\\"));
    let found = |guest: &str| installed::file_at(fonts::db(), guest, None);
    assert!(found("C:\\WINDOWS\\Fonts\\DejaVuSans.ttf").is_some() && found("DejaVuSans.ttf") == found("C:\\WINDOWS\\Fonts\\DejaVuSans.ttf"));
    // A user's font is not another file of its name.
    assert_eq!(found("D:\\App\\Mine.ttf"), None);
    // Removed: no file of the system's fonts any more.
    installed::remove(&mine, &user).unwrap();
    put_text(&mut m, HEAP + 0x200, &mine);
    assert_ne!(call(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, HEAP + 0x200, 0, HEAP + 0x10]), S_OK);
}

#[test]
fn strings_go_to_and_come_from_a_64_bit_programs_buffers_above_4_gib() {
    let (ctx, mut m) = (x64(), High::new());
    let (factory, _, family, font, _) = objects(&ctx, &mut m);
    let name = fonts::db().families[0].name.clone();
    assert_eq!(call(&ctx, &mut m, "DW_Family_GetFamilyNames", &[family, HEAP + 0x30]), S_OK);
    let strings = ptr(&mut m, HEAP + 0x30);
    assert_eq!(call(&ctx, &mut m, "DW_Strings_GetStringLength", &[strings, 0, HEAP + 0x38]), S_OK);
    assert_eq!(dword(&mut m, HEAP + 0x38) as usize, name.encode_utf16().count());
    assert_eq!(call(&ctx, &mut m, "DW_Strings_GetString", &[strings, 0, HEAP + 0x100, 64]), S_OK);
    assert_eq!(crate::win32::nt6::typeinfo::wide_at(&mut m, HEAP + 0x100), name);
    assert_eq!(call(&ctx, &mut m, "DW_Strings_GetLocaleName", &[strings, 0, HEAP + 0x200, 16]), S_OK);
    assert_eq!(crate::win32::nt6::typeinfo::wide_at(&mut m, HEAP + 0x200), "en-us");
    // A LOGFONTW out, then read back from above 4 GiB.
    assert_eq!(call(&ctx, &mut m, "DW_Factory_GetGdiInterop", &[factory, HEAP + 0x40]), S_OK);
    let interop = ptr(&mut m, HEAP + 0x40);
    assert_eq!(call(&ctx, &mut m, "DW_Interop_ConvertFontToLOGFONT", &[interop, font, HEAP + 0x300, HEAP + 0x48]), S_OK);
    assert_eq!(dword(&mut m, HEAP + 0x48), 1, "is system font");
    let face_name: Vec<u16> = m.read_bytes_at(HEAP + 0x300 + 28, 64).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    assert_eq!(String::from_utf16_lossy(&face_name), name.chars().take(31).collect::<String>());
    assert_eq!(call(&ctx, &mut m, "DW_Interop_CreateFontFromLOGFONT", &[interop, HEAP + 0x300, HEAP + 0x50]), S_OK);
    assert!(matches!(object_in(&ctx, ptr(&mut m, HEAP + 0x50)), Some((Object::Font(_), _))));
}
