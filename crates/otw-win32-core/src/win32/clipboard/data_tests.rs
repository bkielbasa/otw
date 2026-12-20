//! Tests of the formats: text, DIBs, their conversions, locales and format names.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{Bytes, global, process_with, user32, wide, wide_at};

#[test]
fn dib_round_trip() {
    let mut surface = Surface::new(5, 3, 24);
    surface.put(0, 0, 0xFF0000);
    surface.put(4, 2, 0x00FF00);
    let dib = surface_to_dib(&surface);
    let back = dib_to_surface(&dib).unwrap();
    assert_eq!(back.get(0, 0), Some(0xFF0000));
    assert_eq!(back.get(4, 2), Some(0x00FF00));
}

#[test]
fn unicode_text_keeps_the_characters_outside_the_ansi_page() {
    use crate::win32::nt6::testing::x64;
    let (ctx, mut memory) = x64();
    let units: Vec<u16> = "Zażółć".encode_utf16().collect();
    set_unicode_text(&ctx, &mut memory, 0, &units);
    // Unicode readers get every character back.
    assert_eq!(get_unicode_text(&ctx, &mut memory), Some(units.clone()));
    let handle = render(&ctx, &mut memory, CF_UNICODETEXT).unwrap();
    let bytes = memory.read_bytes(handle, units.len() * 2 + 2).unwrap();
    let back: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
    assert_eq!(back, units);
    // ANSI readers get the code page's form: ó is in Windows-1252,
    // ż ł ć are not: their best fits, as Windows synthesises CF_TEXT
    // with WideCharToMultiByte (#707).
    assert_eq!(get_text(&ctx, &mut memory), Some(b"Zaz\xF3lc".to_vec()));
}

#[test]
fn host_text_conversion_uses_crlf() {
    assert_eq!(from_host_text("a\nb"), b"a\r\nb");
    assert_eq!(to_host_text(b"a\r\nb"), "a\nb");
}

#[test]
fn windows_synthesises_text_and_dib_formats() {
    assert_eq!(synthesized(&[CF_UNICODETEXT]), vec![CF_UNICODETEXT, CF_TEXT, CF_OEMTEXT, CF_LOCALE]);
    assert_eq!(synthesized(&[CF_TEXT]), vec![CF_TEXT, CF_OEMTEXT, CF_UNICODETEXT, CF_LOCALE]);
    assert_eq!(synthesized(&[CF_DIBV5]), vec![CF_DIBV5, CF_DIB, CF_BITMAP]);
    assert_eq!(synthesized(&[CF_DIB, CF_HDROP]), vec![CF_DIB, CF_HDROP, CF_BITMAP, CF_DIBV5]);
    assert_eq!(synthesized(&[0xC001]), vec![0xC001]);
}

#[test]
fn text_converts_between_the_code_page_and_unicode() {
    let unicode = |id: u32| (id == CF_UNICODETEXT).then(|| wide("Zażółć 😀"));
    let wide_back = convert(CF_UNICODETEXT, &unicode).unwrap();
    assert_eq!(wide_back, wide("Zażółć 😀"), "kept whole, emoji and all");
    let ansi = convert(CF_TEXT, &unicode).unwrap();
    assert_eq!(ansi, b"Zaz\xF3lc ??\0", "best fits (#707), the emoji's halves '?'");
    assert_eq!(convert(CF_OEMTEXT, &unicode), Some(ansi));
    assert_eq!(convert(CF_LOCALE, &unicode), Some(0x0409u32.to_le_bytes().to_vec()));
    let text = |id: u32| (id == CF_TEXT).then(|| b"caf\xE9".to_vec());
    assert_eq!(convert(CF_UNICODETEXT, &text), Some(wide("café")));
    assert_eq!(convert(CF_TEXT, &text), Some(b"caf\xE9\0".to_vec()));
    let nothing = |_: u32| None;
    assert_eq!(convert(CF_LOCALE, &nothing), None);
    assert_eq!(convert(CF_UNICODETEXT, &nothing), None);
}

#[test]
fn a_dib_and_a_dibv5_convert_both_ways() {
    // 24-bit: the same pixels behind either header.
    let mut surface = Surface::new(3, 2, 24);
    surface.put(0, 0, 0xFF0000);
    surface.put(2, 1, 0x0000FF);
    let dib = surface_to_dib(&surface);
    let v5 = dib_to_dibv5(&dib).unwrap();
    assert_eq!(u32::from_le_bytes(v5[..4].try_into().unwrap()), 124);
    assert_eq!(&v5[56..60], &0x7352_4742u32.to_le_bytes(), "sRGB");
    assert_eq!(v5.len(), dib.len() - 40 + 124);
    let back = dib_to_surface(&v5).unwrap();
    assert_eq!((back.get(0, 0), back.get(2, 1)), (Some(0xFF0000), Some(0x0000FF)));
    assert_eq!(dibv5_to_dib(&v5), Some(dib.clone()));
    // 32-bit with bit fields: the masks after a BITMAPINFOHEADER, in a
    // BITMAPV5HEADER.
    let mut fields = Vec::new();
    for value in [40u32, 1, 1] {
        fields.extend_from_slice(&value.to_le_bytes());
    }
    fields.extend_from_slice(&1u16.to_le_bytes());
    fields.extend_from_slice(&32u16.to_le_bytes());
    for value in [3u32, 4, 0, 0, 0, 0, 0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0x8040_2010] {
        fields.extend_from_slice(&value.to_le_bytes());
    }
    let v5 = dib_to_dibv5(&fields).unwrap();
    assert_eq!(&v5[40..52], &fields[40..52], "the masks, inside the header");
    assert_eq!(&v5[124..], &0x8040_2010u32.to_le_bytes(), "the pixel");
    assert_eq!(dibv5_to_dib(&v5), Some(fields.clone()));
    // Through the clipboard: a DIB put there is there as a DIBV5.
    let stored = |id: u32| (id == CF_DIB).then(|| fields.clone());
    assert_eq!(convert(CF_DIBV5, &stored), Some(v5));
}

#[test]
fn processes_that_share_a_clipboard_see_each_others_text() {
    let (one, two) = (process_with(0x10), process_with(0x20));
    two.shared.borrow_mut().clipboard.system = one.shared.borrow().clipboard.system.clone();
    let (mut m1, mut m2) = (Bytes(Default::default(), 4), Bytes(Default::default(), 4));
    let before = user32(&two, &mut m2, "GetClipboardSequenceNumber", &[]);
    assert_eq!(user32(&one, &mut m1, "OpenClipboard", &[0x10]), 1);
    assert_eq!(user32(&one, &mut m1, "EmptyClipboard", &[]), 1);
    let handle = global(&one, &mut m1, &wide("Zażółć 😀"));
    assert_eq!(user32(&one, &mut m1, "SetClipboardData", &[CF_UNICODETEXT, handle]), handle);
    assert_eq!(user32(&one, &mut m1, "CloseClipboard", &[]), 1);
    assert!(user32(&two, &mut m2, "GetClipboardSequenceNumber", &[]) > before);
    assert_eq!(user32(&two, &mut m2, "GetClipboardOwner", &[]), 0x10);
    assert_eq!(user32(&two, &mut m2, "IsClipboardFormatAvailable", &[CF_TEXT]), 1);
    assert_eq!(user32(&two, &mut m2, "OpenClipboard", &[0x20]), 1);
    let got = user32(&two, &mut m2, "GetClipboardData", &[CF_UNICODETEXT]);
    assert_ne!(got, 0);
    assert_eq!(wide_at(&mut m2, got), "Zażółć 😀");
    user32(&two, &mut m2, "CloseClipboard", &[]);
    // And back: the second's copy replaces the first's.
    set_unicode_text(&two, &mut m2, 0x20, &"ąę".encode_utf16().collect::<Vec<_>>());
    assert_eq!(get_unicode_text(&one, &mut m1), Some("ąę".encode_utf16().collect()));
    assert_eq!(user32(&one, &mut m1, "GetClipboardOwner", &[]), 0x20);
    // A process of its own session sees none of it.
    let other = process_with(0x30);
    assert_eq!(user32(&other, &mut Bytes(Default::default(), 4), "CountClipboardFormats", &[]), 0);
}

#[test]
fn a_moveable_hglobal_is_read_through_its_handle_and_freed_with_it() {
    // #661: programs give SetClipboardData GMEM_MOVEABLE blocks, whose
    // handle is not their data; the other process gets the text, and
    // EmptyClipboard frees the block and its handle.
    let (one, two) = (process_with(0x10), process_with(0x20));
    two.shared.borrow_mut().clipboard.system = one.shared.borrow().clipboard.system.clone();
    let (mut m1, mut m2) = (Bytes(Default::default(), 4), Bytes(Default::default(), 4));
    let handle = crate::win32::kernel32::global_alloc(&one, &mut m1, true, 0x2002, 6);
    let (data, size) = one.shared.borrow().heap.global_data(handle).unwrap();
    assert_ne!(data, handle);
    assert_eq!(size, 6);
    m1.write_bytes(data, b"moved\0").unwrap();
    assert_eq!(user32(&one, &mut m1, "OpenClipboard", &[0x10]), 1);
    assert_eq!(user32(&one, &mut m1, "EmptyClipboard", &[]), 1);
    assert_eq!(user32(&one, &mut m1, "SetClipboardData", &[CF_TEXT, handle]), handle);
    assert_eq!(user32(&one, &mut m1, "CloseClipboard", &[]), 1);
    assert_eq!(get_text(&two, &mut m2), Some(b"moved".to_vec()));
    assert_eq!(user32(&one, &mut m1, "OpenClipboard", &[0x10]), 1);
    assert_eq!(user32(&one, &mut m1, "EmptyClipboard", &[]), 1);
    user32(&one, &mut m1, "CloseClipboard", &[]);
    assert_eq!(one.shared.borrow().heap.global_data(handle), None, "freed");
    assert_eq!(one.shared.borrow().heap.size_of(data), None, "its data too");
}

/// #696: text on the clipboard converts between CF_TEXT and
/// CF_UNICODETEXT in its locale's code page (Wine's
/// `get_format_codepage`); a program's text without a locale gets its
/// input language, as Windows sets CF_LOCALE when the clipboard
/// closes: Polish's CF_TEXT is Windows-1250.
#[test]
fn clipboard_text_converts_in_its_locales_code_page() {
    let polish = 0x0415u32.to_le_bytes().to_vec();
    let text = |id: u32| match id {
        CF_TEXT => Some(b"\xB9\xBF\x80".to_vec()),
        CF_LOCALE => Some(polish.clone()),
        _ => None,
    };
    assert_eq!(convert(CF_UNICODETEXT, &text), Some(wide("ąż€")));
    let unicode = |id: u32| match id {
        CF_UNICODETEXT => Some(wide("ąż€")),
        CF_LOCALE => Some(0x0419u32.to_le_bytes().to_vec()),
        _ => None,
    };
    assert_eq!(convert(CF_TEXT, &unicode), Some(b"az\x88\0".to_vec()), "1251's euro is 0x88, ą and ż their best fits (#707)");
    assert_eq!(locale_code_page(&polish), 1250);
    assert_eq!(locale_code_page(&[]), 1252);
    // Set by a program under the Polish layout.
    let ctx = ApiContext::default();
    let mut memory = Bytes(Default::default(), 4);
    ctx.shared.borrow_mut().gui.keyboard_layout = 0x0415_0415;
    set_unicode_text(&ctx, &mut memory, 0, &"zażółć".encode_utf16().collect::<Vec<_>>());
    assert_eq!(stored(&ctx, &ClipFormat::Standard(CF_TEXT)), Some(b"za\xBF\xF3\xB3\xE6".to_vec()));
    assert_eq!(stored(&ctx, &ClipFormat::Standard(CF_LOCALE)), Some(polish.clone()));
    set_text(&ctx, &mut memory, 0, b"\xB9");
    assert_eq!(get_unicode_text(&ctx, &mut memory), Some(vec![0x0105]), "ą");
    // Under US, Windows-1252.
    ctx.shared.borrow_mut().gui.keyboard_layout = 0x0409_0409;
    set_text(&ctx, &mut memory, 0, b"\xB9\x80");
    assert_eq!(get_unicode_text(&ctx, &mut memory), Some(vec![0x00B9, 0x20AC]));
}

#[test]
fn format_names_come_back_in_either_character_set() {
    let ctx = ApiContext::default();
    let mut memory = Bytes(Default::default(), 4);
    let id = id_of(&ctx, &ClipFormat::Named("html format".into()));
    assert_eq!(user32(&ctx, &mut memory, "GetClipboardFormatNameW", &[id, 0x100, 64]), 11);
    assert_eq!(wide_at(&mut memory, 0x100), "html format");
    assert_eq!(user32(&ctx, &mut memory, "GetClipboardFormatNameW", &[id, 0x200, 5]), 4, "cut to fit");
    assert_eq!(wide_at(&mut memory, 0x200), "html");
    assert_eq!(user32(&ctx, &mut memory, "GetClipboardFormatNameW", &[CF_TEXT, 0x300, 64]), 0, "a standard format has none");
    // GetUpdatedClipboardFormats: all of them, or how many there are.
    set_text(&ctx, &mut memory, 0, b"x");
    assert_eq!(user32(&ctx, &mut memory, "GetUpdatedClipboardFormats", &[0x400, 2, 0x500]), 0);
    assert_eq!(memory.read_u32(0x500), Some(4));
    assert_eq!(user32(&ctx, &mut memory, "GetUpdatedClipboardFormats", &[0x400, 8, 0x500]), 1);
    // (The text's locale is stored with it, before the formats made
    // from it, as Wine's server adds it when the clipboard closes, #696.)
    assert_eq!(memory.read_bytes(0x400, 16).unwrap(), [1u32, 16, 7, 13].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
}

#[test]
fn a_registered_name_keeps_its_first_spelling_and_matches_without_case() {
    // #520: Windows compares the names without case and gives back the
    // spelling first registered; Qt reads every name back.
    let ctx = ApiContext::default();
    let mut memory = Bytes(Default::default(), 4);
    let register = |memory: &mut Bytes, name: &str, text: &str| {
        crate::win32::dispatch_with_memory(
            &ctx,
            memory,
            "USER32.dll",
            &crate::kernel::pe::ImportName::ByName(name.into()),
            &[0x100],
            0,
        )
        .map(|o| o.value)
        .unwrap_or_else(|| panic!("{name} for {text}"))
    };
    memory.write_bytes(0x100, b"HTML Format\0").unwrap();
    let first = register(&mut memory, "RegisterClipboardFormatA", "HTML Format");
    assert!(first >= 0xC000);
    memory.write_bytes(0x100, b"html format\0").unwrap();
    assert_eq!(register(&mut memory, "RegisterClipboardFormatA", "html format"), first);
    memory.write_bytes(0x100, &wide("Html FORMAT")).unwrap();
    assert_eq!(register(&mut memory, "RegisterClipboardFormatW", "Html FORMAT"), first);
    // Read back, A and W: the first spelling.
    assert_eq!(user32(&ctx, &mut memory, "GetClipboardFormatNameA", &[first, 0x200, 64]), 11);
    assert_eq!(memory.read_bytes(0x200, 12).unwrap(), b"HTML Format\0");
    assert_eq!(user32(&ctx, &mut memory, "GetClipboardFormatNameW", &[first, 0x300, 64]), 11);
    assert_eq!(wide_at(&mut memory, 0x300), "HTML Format");
    // Another name is another format.
    memory.write_bytes(0x100, b"HTML Format 2\0").unwrap();
    assert_ne!(register(&mut memory, "RegisterClipboardFormatA", "HTML Format 2"), first);
    // A format another process put there under another spelling is
    // the same one.
    assert_eq!(id_of(&ctx, &ClipFormat::Named("hTmL fOrMaT".into())), first);
    assert_eq!(ClipFormat::Named("HTML Format".into()), ClipFormat::Named("html format".into()));
    assert_ne!(ClipFormat::Named("HTML Format".into()), ClipFormat::Standard(first));
}
