//! #771: a menu keeps its items' text in UTF-16, whole from a MENU or
//! MENUEX resource and from the W functions; the A functions convert
//! at their edge (a program's in the code page, OTW's own in UTF-8).
use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::unicode::{read_wstr, write_wide};
use crate::win32::{ApiContext, GuestMenu, MenuItem};

const BASE: u32 = 0x40_0000;

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn push_text(data: &mut Vec<u8>, text: &str) {
    for unit in units(text).into_iter().chain([0]) {
        data.extend(unit.to_le_bytes());
    }
}

/// A MENU template: "&Plik" { "&Żółw\tCtrl+Ż" (101), "日本語 😀" (102) },
/// "&Ędycja" { "Emoji 😀 ✓" (201) }.
fn menu_template() -> Vec<u8> {
    let mut data = vec![0, 0, 0, 0];
    let item = |data: &mut Vec<u8>, flags: u16, id: Option<u16>, text: &str| {
        data.extend(flags.to_le_bytes());
        if let Some(id) = id {
            data.extend(id.to_le_bytes());
        }
        push_text(data, text);
    };
    item(&mut data, 0x10, None, "&Plik");
    item(&mut data, 0, Some(101), "&Żółw\tCtrl+Ż");
    item(&mut data, 0x80, Some(102), "日本語 😀");
    item(&mut data, 0x10 | 0x80, None, "&Ędycja");
    item(&mut data, 0x80, Some(201), "Emoji 😀 ✓");
    data
}

/// A MENUEX template: "&Żółw" { "漢字 😀" (301) }.
fn menuex_template() -> Vec<u8> {
    let mut data = Vec::new();
    data.extend(1u16.to_le_bytes());
    data.extend(4u16.to_le_bytes());
    data.extend(0u32.to_le_bytes());
    let item = |data: &mut Vec<u8>, id: u32, flags: u16, text: &str| {
        data.extend(0u32.to_le_bytes());
        data.extend(0u32.to_le_bytes());
        data.extend(id.to_le_bytes());
        data.extend(flags.to_le_bytes());
        push_text(data, text);
        while data.len() % 4 != 0 {
            data.push(0);
        }
    };
    item(&mut data, 0, 0x01 | 0x80, "&Żółw");
    data.extend(0u32.to_le_bytes()); // the popup's help ID
    item(&mut data, 301, 0x80, "漢字 😀");
    data
}

/// A call as OTW's own code makes it (A text in UTF-8), or as the
/// program's (A text in the code page).
fn call(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32], program: bool) -> u32 {
    let name = ImportName::ByName(name.into());
    if program {
        let _code_page = crate::win32::crt::PathText::code_page(ctx, memory.current_thread());
        crate::win32::dispatch_forwarded(ctx, memory, "USER32.dll", &name, args, 0).unwrap().value
    } else {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &name, args, 0).unwrap().value
    }
}

fn string_w(ctx: &ApiContext, memory: &mut Sparse, menu: u32, item: u32, flags: u32) -> (u32, Vec<u16>) {
    let _ = memory.write_bytes(0x19000, &[0; 256]);
    let n = call(ctx, memory, "GetMenuStringW", &[menu, item, 0x19000, 100, flags], true);
    (n, read_wstr(memory, 0x19000))
}

fn string_a(ctx: &ApiContext, memory: &mut Sparse, menu: u32, item: u32, flags: u32) -> (u32, Vec<u8>) {
    let _ = memory.write_bytes(0x19000, &[0; 256]);
    let n = call(ctx, memory, "GetMenuStringA", &[menu, item, 0x19000, 100, flags], true);
    (n, crate::win32::read_cstr(memory, 0x19000))
}

#[test]
fn a_menu_resource_is_loaded_whole_by_load_menu_w_and_a() {
    for ptr_size in [4, 8] {
        for loader in ["LoadMenuW", "LoadMenuA", "LoadMenuW by name"] {
            let ctx = ApiContext::default();
            let mut memory = Sparse::new(ptr_size);
            crate::win32::user::resource_module(&mut memory, BASE, 4, 100, &menu_template());
            let menu = if loader == "LoadMenuW by name" {
                write_wide(&mut memory, 0x18000, &units("#100"), true);
                call(&ctx, &mut memory, "LoadMenuW", &[BASE, 0x18000], true)
            } else {
                call(&ctx, &mut memory, loader, &[BASE, 100], true)
            };
            assert_ne!(menu, 0, "{loader} {ptr_size}");
            let context = format!("{loader} {ptr_size}");
            // GetMenuStringW: whole, the length in UTF-16 units (the
            // emoji is two).
            assert_eq!(string_w(&ctx, &mut memory, menu, 101, 0), (12, units("&Żółw\tCtrl+Ż")), "{context}");
            assert_eq!(string_w(&ctx, &mut memory, menu, 102, 0), (6, units("日本語 😀")), "{context}");
            assert_eq!(string_w(&ctx, &mut memory, menu, 201, 0), (10, units("Emoji 😀 ✓")), "{context}");
            assert_eq!(string_w(&ctx, &mut memory, menu, 1, 0x400), (7, units("&Ędycja")), "{context}: a popup by position");
            // GetMenuStringA of the program: the code page's form
            // (best fits, '?' for the rest, #777), its length in bytes.
            assert_eq!(string_a(&ctx, &mut memory, menu, 101, 0), (12, b"&Z\xF3lw\tCtrl+Z".to_vec()), "{context}");
            assert_eq!(string_a(&ctx, &mut memory, menu, 102, 0).1, b"??? ??", "{context}: one '?' a UTF-16 unit");
            // No buffer: the length, in each side's characters.
            assert_eq!(call(&ctx, &mut memory, "GetMenuStringW", &[menu, 102, 0, 0, 0], true), 6, "{context}");
            assert_eq!(call(&ctx, &mut memory, "GetMenuStringA", &[menu, 102, 0, 0, 0], true), 6, "{context}");
            // Cut to the buffer, with its NUL.
            let _ = memory.write_bytes(0x19000, &[0xFF; 16]);
            assert_eq!(call(&ctx, &mut memory, "GetMenuStringW", &[menu, 101, 0x19000, 4, 0], true), 3, "{context}");
            assert_eq!(memory.read_bytes(0x19000, 8).unwrap(), [b'&', 0, 0x7B, 0x01, 0xF3, 0, 0, 0], "{context}");
        }
    }
}

#[test]
fn a_menuex_template_is_loaded_whole_by_load_menu_indirect() {
    for name in ["LoadMenuIndirectW", "LoadMenuIndirectA"] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(4);
        let _ = memory.write_bytes(0x18000, &menuex_template());
        let menu = call(&ctx, &mut memory, name, &[0x18000], true);
        assert_eq!(string_w(&ctx, &mut memory, menu, 0, 0x400), (5, units("&Żółw")), "{name}");
        assert_eq!(string_w(&ctx, &mut memory, menu, 301, 0), (5, units("漢字 😀")), "{name}");
    }
}

#[test]
fn the_w_functions_keep_text_whole_and_the_a_ones_convert_at_their_edge() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::new(4);
    let menu = call(&ctx, &mut memory, "CreatePopupMenu", &[], true);
    write_wide(&mut memory, 0x18000, &units("Zażółć 😀"), true);
    assert_eq!(call(&ctx, &mut memory, "AppendMenuW", &[menu, 0, 1, 0x18000], true), 1);
    write_wide(&mut memory, 0x18100, &units("日本語"), true);
    assert_eq!(call(&ctx, &mut memory, "InsertMenuW", &[menu, 0, 0x400, 2, 0x18100], true), 1);
    // A program's A text is in the code page (0xE9: é).
    let _ = memory.write_bytes(0x18200, b"caf\xE9\0");
    assert_eq!(call(&ctx, &mut memory, "AppendMenuA", &[menu, 0, 3, 0x18200], true), 1);
    // OTW's own A text is UTF-8.
    let _ = memory.write_bytes(0x18300, "Żółw\0".as_bytes());
    assert_eq!(call(&ctx, &mut memory, "AppendMenuA", &[menu, 0, 4, 0x18300], false), 1);
    assert_eq!(string_w(&ctx, &mut memory, menu, 1, 0).1, units("Zażółć 😀"));
    assert_eq!(string_w(&ctx, &mut memory, menu, 0, 0x400).1, units("日本語"), "inserted first");
    assert_eq!(string_w(&ctx, &mut memory, menu, 3, 0).1, units("café"));
    assert_eq!(string_w(&ctx, &mut memory, menu, 4, 0).1, units("Żółw"));
    // OTW's own GetMenuStringA: UTF-8, its length in bytes.
    let _ = memory.write_bytes(0x19000, &[0; 32]);
    assert_eq!(call(&ctx, &mut memory, "GetMenuStringA", &[menu, 4, 0x19000, 32, 0], false), "Żółw".len() as u32);
    assert_eq!(crate::win32::read_cstr(&mut memory, 0x19000), "Żółw".as_bytes());
    // ModifyMenuW: whole.
    write_wide(&mut memory, 0x18400, &units("Ędycja ✓"), true);
    assert_eq!(call(&ctx, &mut memory, "ModifyMenuW", &[menu, 3, 0, 3, 0x18400], true), 1);
    assert_eq!(string_w(&ctx, &mut memory, menu, 3, 0).1, units("Ędycja ✓"));
    // ModifyMenuW of a popup's item without MF_POPUP (Notepad++ naming
    // its menu bar in its language): the text changes, the submenu
    // stays.
    let bar = call(&ctx, &mut memory, "CreateMenu", &[], true);
    write_wide(&mut memory, 0x18500, &units("&File"), true);
    assert_eq!(call(&ctx, &mut memory, "AppendMenuW", &[bar, super::MF_POPUP, menu, 0x18500], true), 1);
    write_wide(&mut memory, 0x18600, &units("ファイル(&F)"), true);
    assert_eq!(call(&ctx, &mut memory, "ModifyMenuW", &[bar, 0, 0x400, 0, 0x18600], true), 1);
    assert_eq!(string_w(&ctx, &mut memory, bar, 0, 0x400).1, units("ファイル(&F)"));
    assert_eq!(call(&ctx, &mut memory, "GetSubMenu", &[bar, 0], true), menu, "the submenu kept");
    assert_eq!(call(&ctx, &mut memory, "GetMenuState", &[bar, 0, 0x400], true) & super::MF_POPUP, super::MF_POPUP);
    assert_eq!(string_w(&ctx, &mut memory, bar, 3, 0).1, units("Ędycja ✓"), "its items found through it");
}

#[test]
fn menu_item_info_sets_and_gives_text_whole_with_cch_in_each_sides_units() {
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(ptr_size);
        let bar = call(&ctx, &mut memory, "CreateMenu", &[], true);
        let file = call(&ctx, &mut memory, "CreatePopupMenu", &[], true);
        const INFO: u32 = 0x17000;
        let fill = |memory: &mut Sparse, mask: u32, id: u32, submenu: u32, text: u32, cch: u32| {
            let _ = memory.write_bytes(INFO, &[0; 80]);
            for (index, value) in [(0, if ptr_size == 8 { 80 } else { 48 }), (1, mask), (4, id), (5, submenu), (9, text), (10, cch)] {
                super::set_mii(memory, INFO, index, value);
            }
        };
        // InsertMenuItemW: a popup "&Plik ✓" on the bar, "Zażółć 😀" in it.
        write_wide(&mut memory, 0x18000, &units("&Plik ✓"), true);
        fill(&mut memory, super::MIIM_STRING | super::MIIM_SUBMENU, 0, file, 0x18000, 0);
        assert_eq!(call(&ctx, &mut memory, "InsertMenuItemW", &[bar, 0, 1, INFO], true), 1);
        write_wide(&mut memory, 0x18100, &units("Zażółć 😀"), true);
        fill(&mut memory, super::MIIM_STRING | super::MIIM_ID, 7, 0, 0x18100, 0);
        assert_eq!(call(&ctx, &mut memory, "InsertMenuItemW", &[file, 0, 1, INFO], true), 1);
        // GetMenuItemInfoW by command through the bar (in its popup):
        // no buffer, the length in units; a buffer, whole; a short one,
        // cut with its NUL, cch the units given.
        fill(&mut memory, super::MIIM_STRING, 0, 0, 0, 0);
        assert_eq!(call(&ctx, &mut memory, "GetMenuItemInfoW", &[bar, 7, 0, INFO], true), 1);
        assert_eq!(super::mii(&mut memory, INFO, 10), 9, "{ptr_size}");
        fill(&mut memory, super::MIIM_STRING, 0, 0, 0x19000, 10);
        assert_eq!(call(&ctx, &mut memory, "GetMenuItemInfoW", &[bar, 7, 0, INFO], true), 1);
        assert_eq!((super::mii(&mut memory, INFO, 10), read_wstr(&mut memory, 0x19000)), (9, units("Zażółć 😀")), "{ptr_size}");
        fill(&mut memory, super::MIIM_STRING, 0, 0, 0x19100, 4);
        call(&ctx, &mut memory, "GetMenuItemInfoW", &[bar, 7, 0, INFO], true);
        assert_eq!((super::mii(&mut memory, INFO, 10), read_wstr(&mut memory, 0x19100)), (3, units("Zaż")), "{ptr_size}");
        // GetMenuItemInfoA of the program: the code page's form, best
        // fits (#777).
        fill(&mut memory, super::MIIM_STRING, 0, 0, 0x19200, 32);
        call(&ctx, &mut memory, "GetMenuItemInfoA", &[bar, 7, 0, INFO], true);
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x19200), b"Zaz\xF3lc ??", "{ptr_size}");
        assert_eq!(super::mii(&mut memory, INFO, 10), 9);
        // SetMenuItemInfoW by command, in the popup: whole.
        write_wide(&mut memory, 0x18200, &units("漢字 ✓"), true);
        fill(&mut memory, super::MIIM_STRING, 0, 0, 0x18200, 0);
        assert_eq!(call(&ctx, &mut memory, "SetMenuItemInfoW", &[bar, 7, 0, INFO], true), 1);
        assert_eq!(string_w(&ctx, &mut memory, file, 7, 0).1, units("漢字 ✓"));
        // The bar's popup by position.
        assert_eq!(string_w(&ctx, &mut memory, bar, 0, 0x400).1, units("&Plik ✓"));
        assert_eq!(super::locate(&ctx, bar, 0, 0x400).map(|(m, i)| ctx.shared.borrow().gui.menus[&m].items[i].submenu), Some(file));
    }
}

#[test]
fn a_mnemonic_is_any_character_matched_without_case() {
    let item = |text: &str| MenuItem { text: units(text), ..MenuItem::default() };
    let items = [item("&Plik"), item("&&Nie && to"), item("&Żółw"), item("日本語(&J)"), item("&Ędycja")];
    assert_eq!(super::mnemonic_of(&units("&&a &b")), Some(u16::from(b'b')), "a doubled & is no mnemonic");
    assert_eq!(super::mnemonic_of(&units("koniec&")), None);
    let key = |c: char| c as u16;
    assert_eq!(super::mnemonic_position(&items, key('p')), Some(0));
    assert_eq!(super::mnemonic_position(&items, key('ż')), Some(2), "a Polish key, lower case");
    assert_eq!(super::mnemonic_position(&items, key('Ż')), Some(2));
    assert_eq!(super::mnemonic_position(&items, key('ę')), Some(4));
    assert_eq!(super::mnemonic_position(&items, key('j')), Some(3));
    assert_eq!(super::mnemonic_position(&items, key('n')), None, "&&N is no mnemonic");
    // Stripped for drawing: && as &, the mnemonics' units marked.
    assert_eq!(super::strip_mnemonics(&units("&&a &Żółw")), (units("&a Żółw"), vec![3]));
}

#[test]
fn wm_menuchar_answers_choose_close_or_ignore() {
    use super::KeyChoice::*;
    assert_eq!(super::menuchar_choice(0x0002_0001, 3), Item(1, true), "MNC_EXECUTE");
    assert_eq!(super::menuchar_choice(0x0003_0002, 3), Item(2, false), "MNC_SELECT");
    assert_eq!(super::menuchar_choice(0x0002_0005, 3), Nothing, "past the items");
    assert_eq!(super::menuchar_choice(0x0001_0000, 3), Close, "MNC_CLOSE");
    assert_eq!(super::menuchar_choice(0, 3), Nothing, "MNC_IGNORE");
    // The character to an ANSI window in the code page (its best fit,
    // else '?', #707), to a Unicode one as UTF-16; the flags kept.
    use crate::win32::unicode::menuchar_wparam;
    assert_eq!(menuchar_wparam(0x0010_00E9, false), 0x0010_00E9, "é: in the code page");
    assert_eq!(menuchar_wparam(0x0010_017B, false), 0x0010_005A, "Ż: its best fit Z");
    assert_eq!(menuchar_wparam(0x0010_65E5, false), 0x0010_003F, "日: '?'");
    assert_eq!(menuchar_wparam(0x0010_017B, true), 0x0010_017B);
}

/// The menu bar and a popup draw a label past the code page with its
/// own glyphs (the face's, the rest linked), measured as drawn, its
/// mnemonic underlined under its character; the code page's labels as
/// before.
#[test]
fn menu_labels_past_the_code_page_are_drawn_with_their_own_glyphs() {
    use crate::win32::ttfont::FaceLine;
    let db = crate::win32::fonts::db();
    if !["DejaVu Sans", "Droid Sans Fallback", "Noto Emoji"].iter().all(|f| db.family_index(f).is_some()) {
        eprintln!("skipping: the fonts folder lacks OTW's linked fonts");
        return;
    }
    let ctx = ApiContext::default();
    let face = super::menu_face();
    {
        let shared = ctx.shared.borrow();
        let plain = super::menu_line(&shared, face, &units("Zapisz &jako"));
        assert!(matches!(plain.line, FaceLine::Bytes(_)));
        assert_eq!(plain.underlines, vec![(face.text_width(b"Zapisz "), face.advance(b'j'))]);
        assert_eq!(plain.width, face.text_width(b"Zapisz jako"));
        let polish = super::menu_line(&shared, face, &units("Plik &Żółw 日本語 😀"));
        let FaceLine::Mixed(mixed) = &polish.line else { panic!("linked") };
        assert_eq!(mixed.units, units("Plik Żółw 日本語 😀").len(), "whole");
        let advances = mixed.unit_advances();
        assert_eq!(polish.underlines, vec![(advances[..5].iter().sum(), advances[5])], "under Ż");
        assert_eq!(polish.width, mixed.width());
    }
    // The bar: a window with a menu bar of one label.
    let shot = |label: &str| {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.menus.insert(0x6000, GuestMenu { items: vec![MenuItem { flags: 0, id: 1, text: units(label), submenu: 0, ..Default::default() }], popup: false });
        shared.gui.windows.retain(|w| w.hwnd != 0x20);
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, menu: 0x6000, style: crate::win32::user::WS_CAPTION | crate::win32::user::WS_VISIBLE, visible: true, width: 300, height: 100, ..Default::default() });
        crate::win32::user::paint_nc(&mut shared, 0x20);
        let rects = super::bar_rects(&shared, 0x20);
        let surface = shared.gdi.surfaces.get(&0x20).unwrap();
        let pixels: Vec<u32> = (0..60).flat_map(|y| (0..300).map(move |x| (x, y))).map(|(x, y)| surface.get(x, y).unwrap_or(0)).collect();
        (pixels, rects[0].width())
    };
    let name = "&Żółw 漢字";
    let (whole, width) = shot(name);
    let (code_page, _) = shot(&crate::win32::unicode::ansi_to_string(&crate::win32::unicode::wide_to_ansi(&units(name))));
    assert_ne!(whole, code_page, "drawn with its own glyphs, not '?'");
    let measured = super::menu_line(&ctx.shared.borrow(), face, &units(name)).width;
    assert_eq!(width, measured + super::BAR_ITEM_PAD, "the bar's item as wide as its label is drawn");
    // A popup: as wide as its widest label, drawn whole.
    let menu = GuestMenu { items: vec![MenuItem { text: units("日本語のテキスト\tCtrl+Ż"), id: 1, ..Default::default() }], popup: true };
    let shared = ctx.shared.borrow();
    let lines = super::popup_lines(&shared, &menu);
    let layout = super::popup_layout(&shared, &menu);
    assert_eq!(layout.width, 3 + 20 + lines[0].0.width + 24 + lines[0].1.as_ref().unwrap().width + 20 + 3);
    assert!(matches!(lines[0].1.as_ref().unwrap().line, FaceLine::Mixed(_)), "the accelerator's Ż linked too");
}

/// PSHEET.EXE's MENU resource 200 (psheet.rc until #1048): "&Żółw"
/// { "&Zażółć\tCtrl+Ż" (2001), "日本語(&J)" (2002), a separator,
/// "Emoji 😀 ✓" (2003) }, "&Plik ✓" { "&Koniec" (2010) }.
fn psheet_menu() -> Vec<u8> {
    let mut data = vec![0, 0, 0, 0];
    let item = |data: &mut Vec<u8>, flags: u16, id: Option<u16>, text: &str| {
        data.extend(flags.to_le_bytes());
        if let Some(id) = id {
            data.extend(id.to_le_bytes());
        }
        push_text(data, text);
    };
    item(&mut data, 0x10, None, "&Żółw");
    item(&mut data, 0, Some(2001), "&Zażółć\tCtrl+Ż");
    item(&mut data, 0, Some(2002), "日本語(&J)");
    item(&mut data, 0, Some(0), "");
    item(&mut data, 0x80, Some(2003), "Emoji 😀 ✓");
    item(&mut data, 0x10 | 0x80, None, "&Plik ✓");
    item(&mut data, 0x80, Some(2010), "&Koniec");
    data
}

/// Its MENUEX resource 201: "&Kanji 漢字" { "漢字 😀" (2101) }.
fn psheet_menuex() -> Vec<u8> {
    let mut data = Vec::new();
    data.extend(1u16.to_le_bytes());
    data.extend(4u16.to_le_bytes());
    data.extend(0u32.to_le_bytes());
    let item = |data: &mut Vec<u8>, id: u32, flags: u16, text: &str| {
        data.extend(0u32.to_le_bytes());
        data.extend(0u32.to_le_bytes());
        data.extend(id.to_le_bytes());
        data.extend(flags.to_le_bytes());
        push_text(data, text);
        while data.len() % 4 != 0 {
            data.push(0);
        }
    };
    item(&mut data, 0, 0x01 | 0x80, "&Kanji 漢字");
    data.extend(0u32.to_le_bytes());
    item(&mut data, 2101, 0x80, "漢字 😀");
    data
}

/// The window whose menu it is: its procedure writes down each
/// WM_MENUCHAR's wParam and answers as PSHEET's does: from the bar
/// (flags 0) MNC_EXECUTE of item 1, from a popup MNC_EXECUTE of item 0.
struct Owner(Sparse, Vec<u32>);

const OWNER_PROC: u32 = 0x40_3000;

impl Owner {
    fn asked(&mut self, msg: u32, wparam: u32) -> u32 {
        if msg != crate::win32::unicode::WM_MENUCHAR {
            return 0;
        }
        self.1.push(wparam);
        if wparam >> 16 == 0 {
            2 << 16 | 1
        } else {
            2 << 16
        }
    }
}

impl GuestMemory for Owner {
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
        self.0.ptr_size()
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        assert_eq!(func, OWNER_PROC);
        Some(self.asked(args[1], args[2]))
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        assert_eq!(func, u64::from(OWNER_PROC));
        Some(u64::from(self.asked(args[1] as u32, args[2] as u32)))
    }
}

/// What PSHEET.EXE and PSHEET32.EXE (psheet.c until #1048, #771)
/// print of their menus, line by line as on Windows (the comments
/// quote them: "menu WHAT N same" is GetMenuStringW's or
/// GetMenuItemInfoW's length N and the text whole; "menua" the A
/// function's, in the code page): resource 200 by LoadMenuW and
/// LoadMenuA, 201 (MENUEX) by LoadMenuIndirectW, items added and
/// changed by the W functions. Then the keys the real-program test
/// typed in its menu bar: Alt+Ż opens "&Żółw", J chooses "日本語(&J)"
/// ("command 2002"); Alt+Ł is no item's: WM_MENUCHAR with Ł as UTF-16
/// and flags 0 ("menuchar 0142 0"), answered with "&Plik ✓"; X there
/// none's: WM_MENUCHAR with MF_POPUP ("menuchar 0078 16"), answered
/// with "&Koniec" ("command 2010"). Both layouts.
#[test]
fn psheets_menus_keep_their_text_whole_and_take_unicode_keys() {
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(ptr_size);
        crate::win32::user::resource_module(&mut memory, BASE, 4, 200, &psheet_menu());
        let bar = call(&ctx, &mut memory, "LoadMenuW", &[BASE, 200], true);
        assert_ne!(bar, 0, "{ptr_size}");
        let first = call(&ctx, &mut memory, "GetSubMenu", &[bar, 0], true);
        let text = |memory: &mut Sparse, address: u32, text: &str| {
            write_wide(memory, address, &units(text), true);
            address
        };
        let same = |n: u32, text: &str| (n, units(text));
        // "menu bar0 5 same", "menu bar1 7 same", "menu 2001 14 same",
        // "menu 2002 7 same", "menu 2003 10 same".
        assert_eq!(string_w(&ctx, &mut memory, bar, 0, 0x400), same(5, "&Żółw"), "{ptr_size}");
        assert_eq!(string_w(&ctx, &mut memory, bar, 1, 0x400), same(7, "&Plik ✓"), "{ptr_size}");
        assert_eq!(string_w(&ctx, &mut memory, bar, 2001, 0), same(14, "&Zażółć\tCtrl+Ż"), "{ptr_size}");
        assert_eq!(string_w(&ctx, &mut memory, bar, 2002, 0), same(7, "日本語(&J)"), "{ptr_size}");
        assert_eq!(string_w(&ctx, &mut memory, first, 2003, 0), same(10, "Emoji 😀 ✓"), "{ptr_size}");
        // "menua 2002 7 ???(&J)", "menulength 10".
        assert_eq!(string_a(&ctx, &mut memory, bar, 2002, 0), (7, b"???(&J)".to_vec()), "{ptr_size}");
        assert_eq!(call(&ctx, &mut memory, "GetMenuStringW", &[bar, 2003, 0, 0, 0], true), 10, "{ptr_size}");
        // "menu loadmenua 14 same".
        let by_a = call(&ctx, &mut memory, "LoadMenuA", &[BASE, 200], true);
        assert_eq!(string_w(&ctx, &mut memory, by_a, 2001, 0), same(14, "&Zażółć\tCtrl+Ż"), "{ptr_size}");
        // "menu menuex 9 same", "menu menuex2101 5 same".
        let _ = memory.write_bytes(0x1A000, &psheet_menuex());
        let ex = call(&ctx, &mut memory, "LoadMenuIndirectW", &[0x1A000], true);
        assert_eq!(string_w(&ctx, &mut memory, ex, 0, 0x400), same(9, "&Kanji 漢字"), "{ptr_size}");
        assert_eq!(string_w(&ctx, &mut memory, ex, 2101, 0), same(5, "漢字 😀"), "{ptr_size}");
        // "menu append 12 same", "menu insert 12 same", "menu modify
        // 13 same".
        let at = text(&mut memory, 0x18000, "Dodany ąę 😀");
        assert_eq!(call(&ctx, &mut memory, "AppendMenuW", &[first, 0, 2004, at], true), 1);
        assert_eq!(string_w(&ctx, &mut memory, first, 2004, 0), same(12, "Dodany ąę 😀"), "{ptr_size}");
        let at = text(&mut memory, 0x18100, "Wstawiony 漢字");
        assert_eq!(call(&ctx, &mut memory, "InsertMenuW", &[first, 0, 0x400, 2005, at], true), 1);
        assert_eq!(string_w(&ctx, &mut memory, first, 0, 0x400), same(12, "Wstawiony 漢字"), "{ptr_size}");
        let at = text(&mut memory, 0x18200, "Zmieniony ✓ ż");
        assert_eq!(call(&ctx, &mut memory, "ModifyMenuW", &[bar, 2003, 0, 2003, at], true), 1);
        assert_eq!(string_w(&ctx, &mut memory, first, 2003, 0), same(13, "Zmieniony ✓ ż"), "{ptr_size}");
        // "menu insertitem 11 same", "menu setitem 12 same".
        const INFO: u32 = 0x17000;
        let fill = |memory: &mut Sparse, mask: u32, id: u32, text: u32, cch: u32| {
            let _ = memory.write_bytes(INFO, &[0; 80]);
            for (index, value) in [(0, if ptr_size == 8 { 80 } else { 48 }), (1, mask), (4, id), (9, text), (10, cch)] {
                super::set_mii(memory, INFO, index, value);
            }
        };
        let at = text(&mut memory, 0x18300, "Nowy ółę 日本");
        fill(&mut memory, super::MIIM_ID | super::MIIM_STRING, 2006, at, 0);
        assert_eq!(call(&ctx, &mut memory, "InsertMenuItemW", &[first, 2004, 0, INFO], true), 1);
        assert_eq!(string_w(&ctx, &mut memory, first, 2006, 0), same(11, "Nowy ółę 日本"), "{ptr_size}");
        let at = text(&mut memory, 0x18400, "Ustawiony 😀");
        fill(&mut memory, super::MIIM_STRING, 0, at, 0);
        assert_eq!(call(&ctx, &mut memory, "SetMenuItemInfoW", &[bar, 2006, 0, INFO], true), 1);
        assert_eq!(string_w(&ctx, &mut memory, first, 2006, 0), same(12, "Ustawiony 😀"), "{ptr_size}");
        // "menuinfolength 12", "menu menuinfo 12 same", "menua
        // menuinfo 12 Ustawiony ??".
        fill(&mut memory, super::MIIM_STRING, 0, 0, 0);
        assert_eq!(call(&ctx, &mut memory, "GetMenuItemInfoW", &[bar, 2006, 0, INFO], true), 1);
        assert_eq!(super::mii(&mut memory, INFO, 10), 12, "{ptr_size}");
        fill(&mut memory, super::MIIM_STRING, 0, 0x19000, 64);
        assert_eq!(call(&ctx, &mut memory, "GetMenuItemInfoW", &[bar, 2006, 0, INFO], true), 1);
        assert_eq!((super::mii(&mut memory, INFO, 10), read_wstr(&mut memory, 0x19000)), same(12, "Ustawiony 😀"), "{ptr_size}");
        fill(&mut memory, super::MIIM_STRING, 0, 0x19200, 64);
        assert_eq!(call(&ctx, &mut memory, "GetMenuItemInfoA", &[bar, 2006, 0, INFO], true), 1);
        assert_eq!((super::mii(&mut memory, INFO, 10), crate::win32::read_cstr(&mut memory, 0x19200)), (12, b"Ustawiony ??".to_vec()), "{ptr_size}");

        // The keys, in the menu bar of a Unicode window.
        let plik = call(&ctx, &mut memory, "GetSubMenu", &[bar, 1], true);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: OWNER_PROC, menu: bar, visible: true, width: 300, height: 100, ..Default::default() });
            shared.gui.unicode_procs.insert(OWNER_PROC);
        }
        let tracker = super::Tracker { owner: 0x20, bar_hwnd: 0x20, bar_menu: bar, bar_hot: -1, stack: Vec::new(), notify: true, rtl: false, sys_menu: 0, mouse: false, dropped: false };
        let mut owner = Owner(memory, Vec::new());
        let id_at = |menu: u32, index: i32| ctx.shared.borrow().gui.menus[&menu].items[index as usize].id;
        use super::KeyChoice::Item;
        // Alt+Ż: "&Żółw"; J: "command 2002"; neither asks the owner.
        assert_eq!(super::item_by_key(&ctx, &mut owner, &tracker, bar, 'ż' as u16), Item(0, true), "{ptr_size}");
        let Item(index, true) = super::item_by_key(&ctx, &mut owner, &tracker, first, 'j' as u16) else { panic!("{ptr_size}: J chooses an item") };
        assert_eq!(id_at(first, index), 2002, "{ptr_size}");
        assert_eq!(owner.1, [], "{ptr_size}: mnemonics are the menu's own");
        // Alt+Ł: "menuchar 0142 0", answered with item 1, "&Plik ✓".
        assert_eq!(super::item_by_key(&ctx, &mut owner, &tracker, bar, 'ł' as u16), Item(1, true), "{ptr_size}");
        // X in it: "menuchar 0078 16", answered with item 0:
        // "command 2010".
        assert_eq!(super::item_by_key(&ctx, &mut owner, &tracker, plik, 'x' as u16), Item(0, true), "{ptr_size}");
        assert_eq!(owner.1, [0x0142, 16 << 16 | 0x78], "{ptr_size}: the WM_MENUCHARs' wParams");
        assert_eq!(id_at(plik, 0), 2010, "{ptr_size}");
    }
}
