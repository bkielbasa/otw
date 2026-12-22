//! Tests of caption titles and string tables.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// #727: a W window's caption past the code page ("Zażółć 😀 漢字"
/// from SetWindowTextW, Notepad++'s file names) is laid out as
/// TextOutW lays it out, the face for what it has and the rest linked,
/// and drawn so, not as the code page's '?'s; cut with "..." where the
/// room before the caption's buttons ends; a title the code page
/// holds is drawn as before.
#[test]
fn a_captions_title_past_the_code_page_is_drawn_with_its_own_glyphs() {
    use crate::win32::ttfont::FaceLine;
    let db = crate::win32::fonts::db();
    if !["DejaVu Sans", "Droid Sans Fallback", "Noto Emoji"].iter().all(|f| db.family_index(f).is_some()) {
        eprintln!("skipping: the fonts folder lacks OTW's linked fonts");
        return;
    }
    let ctx = ApiContext::default();
    let style = WS_CAPTION | WS_SYSMENU | WS_VISIBLE;
    let window = |title: &str, width: i32| crate::win32::GuestWindow { hwnd: 0x20, title: title.into(), style, visible: true, width, height: 100, ..Default::default() };
    let name = "Zażółć 😀 漢字.txt - Notepad++";
    let units: Vec<u16> = name.encode_utf16().collect();
    let face = gfx::pick_face(13, false);
    {
        let shared = ctx.shared.borrow();
        assert!(caption_title(&shared, &window("Okno", 400)).is_none(), "the code page's title as bytes");
        let Some(FaceLine::Mixed(mixed)) = caption_title(&shared, &window(name, 400)) else { panic!("laid out with linked fonts") };
        assert_eq!(mixed.units, units.len(), "whole");
        let lf = crate::win32::gdi::LogFont { height: face.height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: Vec::new() };
        assert_eq!(mixed.advances, crate::win32::gdi::mixed::layout(&ctx, face, &lf, 0, &units).advances, "as TextOutW lays it out");
        // Too wide for its room: cut whole characters, "..." after.
        let Some(FaceLine::Mixed(cut)) = caption_title(&shared, &window(name, 150)) else { panic!() };
        assert!(cut.units < units.len());
        let (close, max, min) = caption_buttons(&window(name, 150));
        let room = min.or(max).or(close).unwrap().left - 2 - (frame_width(style, 0) + 20);
        assert!(cut.width() <= room, "{} in {room}", cut.width());
    }
    let shot = |title: &str| {
        ctx.shared.borrow_mut().gui.windows.retain(|w| w.hwnd != 0x20);
        ctx.shared.borrow_mut().gui.windows.push(window(title, 400));
        paint_nc(&mut ctx.shared.borrow_mut(), 0x20);
        let shared = ctx.shared.borrow();
        let surface = shared.gdi.surfaces.get(&0x20).unwrap();
        (0..CAPTION_HEIGHT).flat_map(|y| (0..300).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y).unwrap_or(0)).collect::<Vec<u32>>()
    };
    let whole = shot(name);
    let code_page = shot(&crate::win32::unicode::ansi_to_string(&crate::win32::unicode::wide_to_ansi(&units)));
    assert_ne!(whole, code_page, "drawn with its own glyphs, not '?'");
    assert_eq!(shot("Okno"), shot("Okno"));
}

/// A module at `base` whose resources hold one RT_STRING block, number
/// `block`, with `entries` (ids (block - 1) * 16 on).
fn string_table_module(memory: &mut dyn GuestMemory, base: u32, block: u32, entries: &[&str]) {
    let mut data = Vec::new();
    for index in 0..16 {
        let units: Vec<u16> = entries.get(index).map(|text| text.encode_utf16().collect()).unwrap_or_default();
        data.extend((units.len() as u16).to_le_bytes());
        data.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    }
    super::resource_module(memory, base, 6, block, &data);
}

/// #767: LoadStringW gives a string table entry's UTF-16 whole (text
/// past any code page included), cut to the buffer and NUL-terminated,
/// returning its length in units; with a buffer length of 0 a pointer to
/// the read-only text in the resource, pointer-sized, and the entry's
/// whole length. A 32- and a 64-bit process alike.
#[test]
fn load_string_w_gives_the_entry_whole() {
    use crate::kernel::pe::ImportName;
    const BASE: u32 = 0x40_0000;
    let polish = "Zażółć gęślą jaźń 漢字 😀";
    let units: Vec<u16> = polish.encode_utf16().collect();
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(ptr_size);
        // Ids 16-18: block 2.
        string_table_module(&mut memory, BASE, 2, &[polish, "", "OK"]);
        let load = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
        };
        assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 16, 0x9000, 100]), units.len() as u32, "{ptr_size}: the length in UTF-16 units");
        assert_eq!(crate::win32::unicode::read_wstr(&mut memory, 0x9000), units, "{ptr_size}: whole, not through the code page");
        // Cut to the buffer (one unit kept for the NUL).
        assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 16, 0x9400, 5]), 4);
        assert_eq!(memory.read_bytes(0x9400, 10).unwrap(), [b'Z', 0, b'a', 0, 0x7C, 0x01, 0xF3, 0, 0, 0]);
        // A buffer length of 0: where the text is in the resource.
        let _ = memory.write_bytes(0x9800, &[0xEE; 8]);
        assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 16, 0x9800, 0]), units.len() as u32);
        let pointer = if ptr_size == 8 { memory.read_u64(0x9800).unwrap() } else { u64::from(memory.read_u32(0x9800).unwrap()) };
        assert_eq!(pointer, u64::from(BASE + 0x2002), "{ptr_size}: the first entry's text, after its length");
        if ptr_size == 4 {
            assert_eq!(memory.read_u32(0x9804), Some(0xEEEE_EEEE), "4 bytes only in a 32-bit process");
        }
        assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 18, 0x9800, 0]), 2);
        let third = BASE + 0x2000 + 2 + 2 * units.len() as u32 + 2 + 2;
        assert_eq!(memory.read_u32(0x9800), Some(third));
        // An empty entry or none: 0 and an empty string.
        let _ = memory.write_bytes(0x9c00, &[0xEE; 4]);
        assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 17, 0x9c00, 10]), 0);
        assert_eq!(memory.read_bytes(0x9c00, 2).unwrap(), [0, 0]);
        assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 40, 0x9c00, 10]), 0, "no such block");
        assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 40, 0x9c00, 0]), 0);
        assert_eq!(load(&mut memory, "LoadStringW", &[BASE, 16, 0, 10]), 0, "no buffer");
        // LoadStringA still gives the code page's text, best fits
        // for what it lacks (#777).
        assert_eq!(load(&mut memory, "LoadStringA", &[BASE, 18, 0xa000, 10]), 2);
        assert_eq!(crate::win32::read_cstr(&mut memory, 0xa000), b"OK");
        let ansi = crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &units);
        assert_eq!(load(&mut memory, "LoadStringA", &[BASE, 16, 0xa000, 100]), ansi.len() as u32);
        assert_eq!(crate::win32::read_cstr(&mut memory, 0xa000), ansi);
    }
}

/// PSHEET.EXE's string table (psheet.rc until #1048, ids 101 to
/// 103: Polish, Japanese, an emoji) read as the guest reads it
/// (psheet.c until #1048, #767), with what it prints on Windows:
/// "loadstring 101 17 same", "loadstring 102 8 same", "loadstring 103
/// 10 same", "loadstringcut 4 same" (a 5-unit buffer), "loadstringptr
/// 10 same" (no buffer: a pointer to the resource's text),
/// "loadstringmissing 0". Both layouts.
#[test]
fn psheets_string_table_is_read_whole_by_load_string_w() {
    use crate::kernel::pe::ImportName;
    const BASE: u32 = 0x40_0000;
    let strings = ["Zażółć gęślą jaźń", "日本語のテキスト", "Emoji 😀 ✓"];
    let units = |text: &str| text.encode_utf16().collect::<Vec<u16>>();
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(ptr_size);
        // Ids 96 to 111 are block 7: 101 its sixth entry.
        string_table_module(&mut memory, BASE, 7, &["", "", "", "", "", strings[0], strings[1], strings[2]]);
        let load = |memory: &mut crate::win32::nt6::testing::Sparse, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName("LoadStringW".into()), args, 0).unwrap().value;
        for (id, (text, length)) in (101..).zip(strings.into_iter().zip([17, 8, 10])) {
            let _ = memory.write_bytes(0x9000, &[0xEE; 128]);
            assert_eq!(load(&mut memory, &[BASE, id, 0x9000, 64]), length, "{ptr_size}: loadstring {id}");
            assert_eq!(crate::win32::unicode::read_wstr(&mut memory, 0x9000), units(text), "{ptr_size}: loadstring {id}");
        }
        let _ = memory.write_bytes(0x9000, &[0xEE; 128]);
        assert_eq!(load(&mut memory, &[BASE, 101, 0x9000, 5]), 4, "{ptr_size}: loadstringcut");
        assert_eq!(crate::win32::unicode::read_wstr(&mut memory, 0x9000), units("Zażó"), "{ptr_size}: loadstringcut");
        let _ = memory.write_bytes(0x9800, &[0; 8]);
        assert_eq!(load(&mut memory, &[BASE, 103, 0x9800, 0]), 10, "{ptr_size}: loadstringptr");
        let pointer = memory.read_u32(0x9800).unwrap();
        let text: Vec<u16> = memory.read_bytes(pointer, 20).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(text, units(strings[2]), "{ptr_size}: loadstringptr, the text in the resource");
        assert_eq!(load(&mut memory, &[BASE, 999, 0x9000, 64]), 0, "{ptr_size}: loadstringmissing");
    }
}

#[test]
fn a_string_tables_entries_are_found_by_their_lengths() {
    let block: Vec<u8> = [&[1u8, 0, b'A', 0][..], &[0, 0], &[2, 0, b'B', 0, b'C', 0]].concat();
    assert_eq!(super::string_table_entry(&block, 0), Some((2, vec![u16::from(b'A')])));
    assert_eq!(super::string_table_entry(&block, 1), Some((6, vec![])));
    assert_eq!(super::string_table_entry(&block, 2), Some((8, vec![u16::from(b'B'), u16::from(b'C')])));
    assert_eq!(super::string_table_entry(&block, 3), None, "past the block");
    assert_eq!(super::string_table_entry(&block[..9], 2), None, "cut short");
}
