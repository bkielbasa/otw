//! ComboBoxEx32's item images (#2214), against what Windows does
//! (`scripts/windows-oracle/cbex2214.c`, run 51825337041, kept as
//! `testdata/cbex2214-windows.txt`: comctl32 5.82 and 6, x86): CBEM_SETIMAGELIST
//! moves the edit right of the images, the field draws the selected
//! item's iSelectedImage at 3,3 without its indent, the dropped list a
//! row's iImage at 3 + 10 a level and the selected row's iSelectedImage,
//! the callbacks are CBEN_GETDISPINFOW's, inserts and deletes are told.
//! Positions are compared, not the images' exact colours.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("../../testdata/cbex2214-windows.txt");

/// Solid images 0 to 5 (red, green, blue, yellow, magenta, cyan), as the
/// probe's list has them.
pub(super) const SOLID: [u32; 6] = [0xFF_0000, 0x00_FF00, 0x00_00FF, 0xFF_FF00, 0xFF_00FF, 0x00_FFFF];

/// A program's memory whose window `PARENT` records the CBEN_
/// notifications (code, mask, iItem, iImage, iSelectedImage, iOverlay,
/// iIndent, lParam) and answers CBEN_GETDISPINFO as the probe's does:
/// image 4, selected image 5, indent 2 (`says`), and with a text asked
/// `text` (cbex2423.c's parent: images 3 and 4, indent 1, "called").
pub(super) struct Parent {
    pub(super) memory: crate::win32::nt6::testing::Sparse,
    pub(super) seen: Vec<(i32, u32, i32, i32, i32, i32, i32, u64)>,
    pub(super) says: [u32; 3],
    pub(super) text: &'static str,
}

/// COMBOBOXEXITEMW's offsets as Windows has them (x86, x64): mask, iItem,
/// pszText, cchTextMax, iImage, iSelectedImage, iOverlay, iIndent,
/// lParam; its size; NMCOMBOBOXEXW's item and size.
pub(super) fn layout(x64: bool) -> ([u32; 9], u32, u32, u32) {
    if x64 {
        ([0, 8, 16, 24, 28, 32, 36, 40, 48], 56, 24, 80)
    } else {
        ([0, 4, 8, 12, 16, 20, 24, 28, 32], 36, 12, 48)
    }
}

impl GuestMemory for Parent {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest_ex(&mut self, func: u32, args: &[u32], _ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
        assert_eq!(func, PARENT_PROC);
        // WM_NOTIFYFORMAT: NFR_UNICODE.
        if args[1] == 0x0055 {
            return Some(2);
        }
        if args[1] != WM_NOTIFY {
            return Some(0);
        }
        let x64 = self.ptr_size() == 8;
        let (fields, _, at, _) = layout(x64);
        let block = args[3];
        let code = self.read_u32(block + if x64 { 16 } else { 8 }).unwrap() as i32;
        if !(-809..=-800).contains(&code) {
            return Some(0);
        }
        let item = block + at;
        let read = |m: &mut Self, n: usize| m.read_u32(item + fields[n]).unwrap();
        let mask = read(self, 0);
        let data = if x64 { self.read_u64(item + fields[8]).unwrap() } else { u64::from(read(self, 8)) };
        let values: Vec<i32> = (4..8).map(|n| read(self, n) as i32).collect();
        let index = read(self, 1) as i32;
        self.seen.push((code, mask, index, values[0], values[1], values[2], values[3], data));
        if code == -807 {
            for (flag, n, value) in [(0x2, 4, self.says[0]), (0x4, 5, self.says[1]), (0x10, 7, self.says[2])] {
                if mask & flag != 0 {
                    self.write_u32(item + fields[n], value).unwrap();
                }
            }
            let buffer = read(self, 2);
            if mask & 0x1 != 0 && buffer != 0 && !self.text.is_empty() {
                let units: Vec<u8> = self.text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
                self.write_bytes(buffer, &units).unwrap();
            }
        }
        Some(0)
    }
}

/// A context knowing the combo box procedures, its program's window
/// `PARENT` (400 x 300, Unicode) and the program's memory.
pub(super) fn program(ptr_size: u32) -> (ApiContext, Parent) {
    let names: Vec<(u32, String)> = PROCS.iter().map(|&(va, name)| (va, name.to_string())).chain(["OTW_ComboBoxExProc", "OTW_ComboBoxProc", "OTW_ListBoxProc", "OTW_EditProc"].iter().enumerate().map(|(n, name)| (0x7000_0500 + 4 * n as u32, name.to_string()))).collect();
    let ctx = ApiContext {
        builtin: std::rc::Rc::new(names.iter().map(|(va, name)| (name.clone(), *va)).collect()),
        procs: std::rc::Rc::new(names.iter().cloned().collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), wide_created: true, ..Default::default() });
    ctx.shared.borrow_mut().gui.unicode_procs.insert(PARENT_PROC);
    ctx.shared.borrow_mut().gui.active_hwnd = PARENT;
    (ctx, Parent { memory: crate::win32::nt6::testing::Sparse::new(ptr_size), seen: Vec::new(), says: [4, 5, 2], text: "" })
}

pub(super) fn send(ctx: &ApiContext, memory: &mut Parent, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    user::send(ctx, memory, hwnd, msg, wparam, lparam)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut Parent, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap().value
}

/// The probe's 16 x 16 list of six solid images.
fn solid_list(ctx: &ApiContext, memory: &mut Parent) -> u32 {
    solid_list_of(ctx, memory, 0x20)
}

/// The list made with `flags` (ILC_COLOR32 0x20; cbex2423.c's is
/// ILC_COLOR24, 0x18).
pub(super) fn solid_list_of(ctx: &ApiContext, memory: &mut Parent, flags: u32) -> u32 {
    let list = call(ctx, memory, "COMCTL32.dll", "ImageList_Create", &[16, 16, flags, 6, 0]);
    for colour in SOLID {
        let dc = call(ctx, memory, "GDI32.dll", "CreateCompatibleDC", &[0]);
        let bitmap = call(ctx, memory, "GDI32.dll", "CreateBitmap", &[16, 16, 1, 32, 0]);
        call(ctx, memory, "GDI32.dll", "SelectObject", &[dc, bitmap]);
        // (A COLORREF: blue in its high byte.)
        let brush = call(ctx, memory, "GDI32.dll", "CreateSolidBrush", &[(colour & 0xFF) << 16 | (colour & 0xFF00) | colour >> 16]);
        call(ctx, memory, "GDI32.dll", "SelectObject", &[dc, brush]);
        call(ctx, memory, "GDI32.dll", "PatBlt", &[dc, 0, 0, 16, 16, 0x00F0_0021]);
        call(ctx, memory, "GDI32.dll", "DeleteDC", &[dc]);
        call(ctx, memory, "COMCTL32.dll", "ImageList_Add", &[list, bitmap, 0]);
    }
    list
}

const ITEM: u32 = 0x3_0000;
const TEXT: u32 = 0x3_1000;

/// CBEM_INSERTITEMW of an item at `index` (`text` None: LPSTR_TEXTCALLBACK).
#[allow(clippy::too_many_arguments)]
pub(super) fn insert(ctx: &ApiContext, memory: &mut Parent, hwnd: u32, index: i32, text: Option<&str>, image: i32, selected: i32, indent: i32) -> u32 {
    let x64 = memory.ptr_size() == 8;
    let (fields, size, _, _) = layout(x64);
    memory.write_bytes(ITEM, &vec![0; size as usize]).unwrap();
    // CBEIF_TEXT | CBEIF_IMAGE | CBEIF_SELECTEDIMAGE | CBEIF_INDENT
    memory.write_u32(ITEM, 0x17).unwrap();
    memory.write_u32(ITEM + fields[1], index as u32).unwrap();
    let text_va = match text {
        Some(text) => {
            let units: Vec<u8> = text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
            memory.write_bytes(TEXT + 0x40 * index as u32, &units).unwrap();
            u64::from(TEXT + 0x40 * index as u32)
        }
        None if x64 => u64::MAX,
        None => u64::from(u32::MAX),
    };
    memory.write_bytes(ITEM + fields[2], &text_va.to_le_bytes()[..if x64 { 8 } else { 4 }]).unwrap();
    for (n, value) in [(4, image), (5, selected), (7, indent)] {
        memory.write_u32(ITEM + fields[n], value as u32).unwrap();
    }
    send(ctx, memory, hwnd, 0x040B, 0, ITEM)
}

/// The ComboBoxEx of the probe: CBS_DROPDOWN (or `kind`), 300 x 200 at
/// 10,10, its image list and three items (0 "zero" images 0 and 1; 1
/// "one" 2 and 3, indent 1; 2 all callbacks).
pub(super) fn probe_combo(ctx: &ApiContext, memory: &mut Parent, kind: u32) -> (u32, u32) {
    let params = user::CreateParams { class: "ComboBoxEx32".into(), style: 0x5020_0000 | kind, parent: PARENT, menu: 42, x: 10, y: 10, width: 300, height: 200, wide: true, ..Default::default() };
    let hwnd = user::create_window(ctx, memory, params);
    assert_ne!(hwnd, 0);
    // (The probe's font: DEFAULT_GUI_FONT, a field 22 high on Windows.)
    let font = call(ctx, memory, "GDI32.dll", "GetStockObject", &[17]);
    send(ctx, memory, hwnd, 0x0030, font, 1);
    let list = solid_list(ctx, memory);
    (hwnd, list)
}

fn add_probe_items(ctx: &ApiContext, memory: &mut Parent, hwnd: u32) {
    assert_eq!(insert(ctx, memory, hwnd, 0, Some("zero"), 0, 1, 0), 0);
    assert_eq!(insert(ctx, memory, hwnd, 1, Some("one"), 2, 3, 1), 1);
    assert_eq!(insert(ctx, memory, hwnd, 2, None, -1, -1, -1), 2);
}

/// Where each solid colour is in `hwnd`'s client area within `area`
/// (left, top, right, bottom), as on its top-level window's surface: the
/// bounding box of each image's colour, by image number.
fn boxes(ctx: &ApiContext, hwnd: u32, area: (i32, i32, i32, i32)) -> Vec<(usize, (i32, i32, i32, i32))> {
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let (top, ox, oy, _) = user::dc_geometry(&shared.gui, hwnd, true).unwrap();
    user::ensure_surface(shared, top);
    let surface = shared.gdi.surfaces.get(&top).unwrap();
    let mut out = Vec::new();
    for (n, &colour) in SOLID.iter().enumerate() {
        let mut found: Option<(i32, i32, i32, i32)> = None;
        for y in area.1..area.3 {
            for x in area.0..area.2 {
                if surface.get(ox + x, oy + y).map(|p| p & 0xFF_FFFF) == Some(colour) {
                    let b = found.get_or_insert((x, y, x + 1, y + 1));
                    *b = (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1));
                }
            }
        }
        if let Some(b) = found {
            out.push((n, b));
        }
    }
    out
}

/// The ComboBox a ComboBoxEx32 holds (#2362): it draws the field, and
/// the list is its.
pub(super) fn inner_of(ctx: &ApiContext, hwnd: u32) -> Option<u32> {
    let shared = ctx.shared.borrow();
    let is_ex = shared.gui.window(hwnd).is_some_and(|w| w.class.eq_ignore_ascii_case("ComboBoxEx32"));
    shared.gui.windows.iter().find(|w| is_ex && w.parent == hwnd && w.class.eq_ignore_ascii_case("ComboBox")).map(|w| w.hwnd)
}

/// `hwnd` painted, and a ComboBoxEx32's ComboBox after it.
fn paint(ctx: &ApiContext, memory: &mut Parent, hwnd: u32) {
    for window in [Some(hwnd), inner_of(ctx, hwnd)].into_iter().flatten() {
        user::invalidate(&mut ctx.shared.borrow_mut().gui, window, None, true, false);
        send(ctx, memory, window, 0x000F, 0, 0);
    }
}

fn edit_rect(ctx: &ApiContext, hwnd: u32) -> (i32, i32, i32, i32) {
    let shared = ctx.shared.borrow();
    let edit = shared.gui.window(hwnd).unwrap().control.combo_edit;
    let w = shared.gui.window(edit).unwrap();
    (w.x, w.y, w.x + w.width, w.y + w.height)
}

/// The probe's lines for the comctl32 5.82 x86 run, from `start` to the
/// next line as little indented as `start`'s.
fn windows_lines(start: &str) -> Vec<&'static str> {
    let mut lines = WINDOWS.lines().skip_while(|l| l.trim() != start);
    let first = lines.next().unwrap_or_else(|| panic!("{start} in the kept output"));
    let depth = first.len() - first.trim_start().len();
    lines.take_while(|l| l.len() - l.trim_start().len() > depth).collect()
}

#[test]
fn the_kept_output_says_what_these_tests_replay() {
    // (The field's images: the selected item's iSelectedImage at 3,3, no
    // indent; the edit right of it, 20 further than without images.)
    let lines = windows_lines("CBS_DROPDOWN:");
    let find = |what: &str| lines.iter().any(|l| l.trim() == what);
    assert!(find("child Edit id 42 style 54000000 parent combo rect 3 5 281 19"));
    assert!(find("child Edit id 42 style 54000000 parent combo rect 23 5 281 19"));
    assert!(find("green(1) 3 3 19 19"));
    assert!(find("yellow(3) 3 3 19 19"));
    assert!(find("cyan(5) 3 3 19 19"));
    assert!(find("GETDISPINFOW mask 17 iItem 2 iImage -1 iSelectedImage -1 iOverlay 0 iIndent 0 cchTextMax 260 text buffer"));
    assert!(find("INSERTITEM mask 17 iItem 1 iImage 2 iSelectedImage 3 iOverlay 0 iIndent 1 cchTextMax 0 text buffer"));
    assert!(find("DELETEITEM mask 20 iItem 2 iImage 0 iSelectedImage 0 iOverlay 0 iIndent 0 cchTextMax 0 text null"));
    // (Version 6's dropped list, the one PrintWindow gave: row 0's image
    // 0 at 3, row 2's image 4 at 23, row 1's, selected, at 13 its image 3
    // (ffff00) a quarter the highlight (0078d4): bfdd35.)
    let six = WINDOWS.split("== comctl32 6 (manifest), x86 ==").nth(1).unwrap();
    for line in ["red(0) 3 0 19 16", "magenta(4) 23 32 39 48", "ink 43 36 55 45", "pixel at 21 24 35ddbf", "highlight d47800"] {
        assert!(six.lines().any(|l| l.trim() == line), "{line}");
    }
    // (The layouts.)
    assert!(WINDOWS.starts_with("COMBOBOXEXITEMW size 36 mask 0 iItem 4 pszText 8 cchTextMax 12 iImage 16 iSelectedImage 20 iOverlay 24 iIndent 28 lParam 32\nNMCOMBOBOXEXW size 48 ceItem 12"));
}

#[test]
fn the_image_list_moves_the_edit_right_of_the_images_as_on_windows() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = program(ptr);
        let (hwnd, list) = probe_combo(&ctx, &mut memory, 0x2);
        let before = edit_rect(&ctx, hwnd);
        assert_eq!(send(&ctx, &mut memory, hwnd, 0x0402, 0, list), 0, "{ptr}: CBEM_SETIMAGELIST answers the list before");
        assert_eq!(send(&ctx, &mut memory, hwnd, 0x0403, 0, 0), list, "{ptr}: CBEM_GETIMAGELIST");
        let after = edit_rect(&ctx, hwnd);
        // (Windows: 3 to 23, version 6 4 to 24: the image's 16 and 4.)
        assert_eq!((before.0, after.0), (3, 23), "{ptr}");
        assert_eq!((after.1, after.2, after.3), (before.1, before.2, before.3), "{ptr}: only its left moves");
        assert_eq!(send(&ctx, &mut memory, hwnd, 0x0402, 0, 0), list, "{ptr}");
        assert_eq!(edit_rect(&ctx, hwnd).0, 3, "{ptr}: no list, no room");
    }
}

#[test]
fn inserts_and_deletes_are_told_in_the_programs_layout() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = program(ptr);
        let (hwnd, list) = probe_combo(&ctx, &mut memory, 0x2);
        send(&ctx, &mut memory, hwnd, 0x0402, 0, list);
        add_probe_items(&ctx, &mut memory, hwnd);
        // CBEN_INSERTITEM: the item as given, iItem where it went.
        assert_eq!(
            memory.seen,
            vec![(-801, 0x17, 0, 0, 1, 0, 0, 0), (-801, 0x17, 1, 2, 3, 0, 1, 0), (-801, 0x17, 2, -1, -1, 0, -1, 0)],
            "{ptr}"
        );
        memory.seen.clear();
        // CB_DELETESTRING (CBEM_DELETEITEM): CBEN_DELETEITEM, mask
        // CBEIF_LPARAM; the items after it move up with their images.
        assert_eq!(send(&ctx, &mut memory, hwnd, 0x0144, 0, 0), 2, "{ptr}: two left");
        assert_eq!(memory.seen, vec![(-802, 0x20, 0, 0, 0, 0, 0, 0)], "{ptr}");
        memory.seen.clear();
        let (fields, size, _, _) = layout(ptr == 8);
        memory.write_bytes(ITEM, &vec![0; size as usize]).unwrap();
        memory.write_u32(ITEM, 0x16).unwrap();
        memory.write_u32(ITEM + fields[1], 0).unwrap();
        assert_eq!(send(&ctx, &mut memory, hwnd, 0x040D, 0, ITEM), 1);
        let got: Vec<u32> = [4, 5, 7].iter().map(|&n| memory.read_u32(ITEM + fields[n]).unwrap()).collect();
        assert_eq!(got, vec![2, 3, 1], "{ptr}: item 0 is \"one\" now");
    }
}

#[test]
fn a_callback_items_images_are_the_parents_asked_all_at_once() {
    for ptr in [4, 8] {
        let (ctx, mut memory) = program(ptr);
        let (hwnd, list) = probe_combo(&ctx, &mut memory, 0x2);
        send(&ctx, &mut memory, hwnd, 0x0402, 0, list);
        add_probe_items(&ctx, &mut memory, hwnd);
        memory.seen.clear();
        // CBEM_GETITEMW of item 2: CBEN_GETDISPINFOW with its callback
        // fields (Windows' mask 17 has CBEIF_TEXT too, its text being one),
        // its stored images -1 and indent 0; the answers handed out.
        let (fields, size, _, _) = layout(ptr == 8);
        memory.write_bytes(ITEM, &vec![0; size as usize]).unwrap();
        memory.write_u32(ITEM, 0x16).unwrap();
        memory.write_u32(ITEM + fields[1], 2).unwrap();
        assert_eq!(send(&ctx, &mut memory, hwnd, 0x040D, 0, ITEM), 1);
        assert_eq!(memory.seen, vec![(-807, 0x16, 2, -1, -1, 0, 0, 0)], "{ptr}");
        let got: Vec<i32> = [4, 5, 7].iter().map(|&n| memory.read_u32(ITEM + fields[n]).unwrap() as i32).collect();
        assert_eq!(got, vec![4, 5, 2], "{ptr}");
        // An item with no callback asks nothing.
        memory.seen.clear();
        memory.write_u32(ITEM + fields[1], 1).unwrap();
        send(&ctx, &mut memory, hwnd, 0x040D, 0, ITEM);
        assert!(memory.seen.is_empty(), "{ptr}");
    }
}

#[test]
fn the_field_draws_the_selected_items_selected_image_at_3_3_without_its_indent() {
    // Windows (5.82 and 6, DROPDOWN and DROPDOWNLIST): none selected, no
    // image; item 0 its image 1 (green), item 1 its 3 (yellow) at 3 though
    // its indent is 1, item 2 the parent's 5 (cyan); 3,3 to 19,19.
    for kind in [0x2, 0x3] {
        for ptr in [4, 8] {
            let (ctx, mut memory) = program(ptr);
            let (hwnd, list) = probe_combo(&ctx, &mut memory, kind);
            send(&ctx, &mut memory, hwnd, 0x0402, 0, list);
            add_probe_items(&ctx, &mut memory, hwnd);
            let field = (0, 0, 280, 19);
            paint(&ctx, &mut memory, hwnd);
            assert_eq!(boxes(&ctx, hwnd, field), vec![], "{kind} {ptr}: none selected");
            for (item, image) in [(0, 1), (1, 3), (2, 5)] {
                memory.seen.clear();
                send(&ctx, &mut memory, hwnd, 0x014E, item, 0);
                paint(&ctx, &mut memory, hwnd);
                assert_eq!(boxes(&ctx, hwnd, field), vec![(image, (3, 3, 19, 19))], "{kind} {ptr}: item {item}");
                if item == 2 {
                    // (Drawn: its text too, mask 0x17, cbex2423.c; the
                    // text alone for the Edit.)
                    assert!(memory.seen.iter().all(|s| (s.0, s.2) == (-807, 2) && (s.1 == 0x17 || s.1 == 0x1)) && memory.seen.iter().any(|s| s.1 == 0x17) && !memory.seen.is_empty(), "{kind} {ptr}: {:?}", memory.seen);
                }
            }
        }
    }
}

#[test]
fn with_no_selection_the_field_shows_its_own_items_image_as_7_zip_sets_it() {
    // 7-Zip File Manager's address bar (PanelFolderChange.cpp): the
    // folder's text, then CBEM_SETITEM of iItem -1 with CBEIF_IMAGE |
    // CBEIF_SELECTEDIMAGE, its system image index as both; no item in the
    // list until it drops.
    for ptr in [4, 8] {
        let (ctx, mut memory) = program(ptr);
        let (hwnd, list) = probe_combo(&ctx, &mut memory, 0x2);
        send(&ctx, &mut memory, hwnd, 0x0402, 0, list);
        let (fields, size, _, _) = layout(ptr == 8);
        memory.write_bytes(ITEM, &vec![0; size as usize]).unwrap();
        memory.write_u32(ITEM, 0x6).unwrap();
        memory.write_u32(ITEM + fields[1], u32::MAX).unwrap();
        memory.write_u32(ITEM + fields[4], 2).unwrap();
        memory.write_u32(ITEM + fields[5], 2).unwrap();
        send(&ctx, &mut memory, hwnd, 0x040C, 0, ITEM);
        paint(&ctx, &mut memory, hwnd);
        assert_eq!(boxes(&ctx, hwnd, (0, 0, 280, 19)), vec![(2, (3, 3, 19, 19))], "{ptr}");
        // An item selected: its selected image instead.
        add_probe_items(&ctx, &mut memory, hwnd);
        send(&ctx, &mut memory, hwnd, 0x014E, 0, 0);
        paint(&ctx, &mut memory, hwnd);
        assert_eq!(boxes(&ctx, hwnd, (0, 0, 280, 19)), vec![(1, (3, 3, 19, 19))], "{ptr}");
    }
}

#[test]
fn the_dropped_list_draws_each_rows_image_at_its_indent_and_the_selected_rows_selected_image() {
    // Windows (version 6, x86): row 0 its image 0 (red) at 3..19, row 2
    // the parent's image 4 (magenta) at 23..39 (indent 2, 10 a level),
    // its text from 43; the selected row 1 its selected image 3 (yellow),
    // drawn selected on the highlight, at 13.
    for ptr in [4, 8] {
        let (ctx, mut memory) = program(ptr);
        let (hwnd, list) = probe_combo(&ctx, &mut memory, 0x2);
        send(&ctx, &mut memory, hwnd, 0x0402, 0, list);
        add_probe_items(&ctx, &mut memory, hwnd);
        send(&ctx, &mut memory, hwnd, 0x014E, 1, 0);
        send(&ctx, &mut memory, hwnd, 0x014F, 1, 0);
        let inner = inner_of(&ctx, hwnd).unwrap();
        let drop_list = ctx.shared.borrow().gui.windows.iter().find(|w| w.control.combo_of == inner && w.class.eq_ignore_ascii_case("ComboLBox")).map(|w| w.hwnd).unwrap();
        let rows = send(&ctx, &mut memory, drop_list, 0x01A1, 0, 0) as i32; // LB_GETITEMHEIGHT
        assert_eq!(rows, 16, "{ptr}: as high as an image");
        paint(&ctx, &mut memory, drop_list);
        let found = boxes(&ctx, drop_list, (0, 0, 298, 48));
        let at = |n: usize| found.iter().find(|f| f.0 == n).map(|f| f.1);
        assert_eq!(at(0), Some((3, 0, 19, 16)), "{ptr}: row 0 {found:?}");
        assert_eq!(at(4), Some((23, 32, 39, 48)), "{ptr}: row 2 {found:?}");
        let yellow = at(3).unwrap_or_else(|| panic!("{ptr}: row 1's selected image {found:?}"));
        assert!(yellow.0 >= 13 && yellow.2 <= 29 && yellow.1 >= 16 && yellow.3 <= 32, "{ptr}: {yellow:?}");
        assert_eq!((at(1), at(2)), (None, None), "{ptr}: not the selected row's other image, nor the field's");
    }
}
