//! A 64-bit program's list box, combo box and ComboBoxEx item data is
//! pointer-sized and kept whole (#2082): LB_ADDSTRING without
//! LBS_HASSTRINGS, LB_SETITEMDATA / LB_GETITEMDATA, LB_GETTEXT's item
//! data (8 bytes), CB_SETITEMDATA / CB_GETITEMDATA, CB_GETLBTEXT, the
//! COMBOBOXEXITEM's lParam, and the itemData of the owner-draw
//! WM_MEASUREITEM and WM_DRAWITEM the parent gets. Every pointer is at
//! 0x8_0000_0000 and up; nothing is written in the low 64 KiB.
//!
//! x64 layouts relied on: MEASUREITEMSTRUCT (CtlType 0, CtlID 4, itemID
//! 8, itemWidth 12, itemHeight 16, itemData 24; 32 bytes),
//! DRAWITEMSTRUCT (CtlType 0, CtlID 4, itemID 8, itemAction 12,
//! itemState 16, hwndItem 24, hDC 32, rcItem 40, itemData 56; 64 bytes),
//! COMBOBOXEXITEM (mask 0, iItem 8, pszText 16, cchTextMax 24, lParam
//! 48; 56 bytes).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests::unicode_ctx;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const WS_CHILD: u64 = 0x4000_0000;
const LBS_OWNERDRAWVARIABLE: u64 = 0x20;
const CBS_DROPDOWNLIST: u64 = 0x3;
const CBS_OWNERDRAWVARIABLE: u64 = 0x20;
/// The frame's window procedure: the program's own.
const PARENT_PROC: u64 = 0x0040_1000;
const DATA: u64 = 0x1234_5678_9ABC_DEF0;

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn control(ctx: &ApiContext, m: &mut High, class: &str, style: u64) -> u64 {
    let name = HEAP + 0xF000;
    m.write_bytes_at(name, &[class.as_bytes(), &[0]].concat()).unwrap();
    let hwnd = user32(ctx, m, "CreateWindowExA", &[0, name, 0, WS_CHILD | style, 0, 0, 200, 100, 0x20, 7, 0, 0]);
    assert_ne!(hwnd, 0, "{class}: error {}", ctx.shared.borrow().last_error);
    hwnd
}

fn x64() -> (ApiContext, High) {
    let ctx = unicode_ctx();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.gui.window_mut(0x20).unwrap().wndproc = PARENT_PROC as u32;
    }
    let mut m = High::new();
    // The parent's WM_MEASUREITEM and WM_DRAWITEM structures, as it
    // gets them (lParam, argument 3).
    m.peeks.push((PARENT_PROC, 3, None, 64));
    (ctx, m)
}

/// The structures the parent got with message `msg`.
fn got(m: &High, msg: u64) -> Vec<Vec<u8>> {
    m.seen.iter().filter(|(_, args, _)| args.get(1) == Some(&msg)).map(|(_, _, bytes)| bytes.clone()).collect()
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

#[test]
fn list_and_combo_item_data_is_kept_whole() {
    let (ctx, mut m) = x64();
    // The list: owner-drawn, without LBS_HASSTRINGS.
    let list = control(&ctx, &mut m, "ListBox", LBS_OWNERDRAWVARIABLE);
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0180, 0, DATA]), 0, "LB_ADDSTRING");
    let measured = got(&m, 0x002C);
    assert_eq!(measured.len(), 1, "WM_MEASUREITEM");
    assert_eq!((measured[0][0], u64_at(&measured[0], 24)), (2, DATA), "ODT_LISTBOX, itemData whole");
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0199, 0, 0]), DATA, "LB_GETITEMDATA");
    let buffer = HEAP + 0x100;
    m.write_bytes_at(buffer, &[0xAA; 16]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0189, 0, buffer]), 8, "LB_GETTEXT: the data's size");
    assert_eq!(m.read_bytes_at(buffer, 9).unwrap(), [&DATA.to_le_bytes()[..], &[0xAA]].concat(), "the data, 8 bytes");
    // Set as they are, given back as they are: no sign extension added
    // to 0xFFFFFFFF, -1 whole.
    for data in [0xFFFF_FFFF, u64::MAX, 0x1_0000_0000, DATA] {
        assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x019A, 0, data]), 1, "LB_SETITEMDATA {data:#x}");
        assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0199, 0, 0]), data, "LB_GETITEMDATA {data:#x}");
    }
    // The parent draws the item with its data whole.
    let window = ctx.shared.borrow().gui.window(list as u32).cloned().unwrap();
    super::list_box::listbox_paint_owner_drawn(&ctx, &mut m, &window, 0);
    let drawn = got(&m, 0x002B);
    assert_eq!(drawn.len(), 1, "WM_DRAWITEM");
    assert_eq!((drawn[0][0], u64_at(&drawn[0], 24), u64_at(&drawn[0], 56)), (2, list, DATA), "ODT_LISTBOX, hwndItem, itemData");

    // The combo box: owner-drawn, without CBS_HASSTRINGS.
    let combo = control(&ctx, &mut m, "ComboBox", CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE);
    m.seen.clear();
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[combo, 0x0143, 0, DATA]), 0, "CB_ADDSTRING");
    let measured = got(&m, 0x002C);
    assert_eq!(measured.last().map(|s| (s[0], u64_at(s, 24))), Some((3, DATA)), "ODT_COMBOBOX, itemData whole");
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[combo, 0x0150, 0, 0]), DATA, "CB_GETITEMDATA");
    m.write_bytes_at(buffer, &[0xAA; 16]).unwrap();
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[combo, 0x0148, 0, buffer]), 8, "CB_GETLBTEXT");
    assert_eq!(m.read_bytes_at(buffer, 9).unwrap(), [&DATA.to_le_bytes()[..], &[0xAA]].concat());
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[combo, 0x0151, 0, u64::MAX]), 1, "CB_SETITEMDATA -1");
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[combo, 0x0150, 0, 0]), u64::MAX);
    nothing_low(&m);
}

/// #2365: LB_SETITEMDATA(index, data) and CB_SETITEMDATA with an index
/// that holds something above its 32 bits: the data is the lParam, not
/// the first of the two that does not fit 32 bits and has its low half.
#[test]
fn item_data_is_the_lparam_not_an_index_with_its_low_half() {
    let (ctx, mut m) = x64();
    let list = control(&ctx, &mut m, "ListBox", LBS_OWNERDRAWVARIABLE);
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0180, 0, DATA]), 0, "LB_ADDSTRING");
    let combo = control(&ctx, &mut m, "ComboBox", CBS_DROPDOWNLIST | CBS_OWNERDRAWVARIABLE);
    assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[combo, 0x0143, 0, DATA]), 0, "CB_ADDSTRING");
    // Item 0, with 1 above its index.
    let index = 0x1_0000_0000;
    for data in [0, 0x2_0000_0000, 0x1_0000_0000] {
        assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x019A, index, data]), 1, "LB_SETITEMDATA {data:#x}");
        assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[list, 0x0199, 0, 0]), data, "LB_GETITEMDATA {data:#x}");
        assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[combo, 0x0151, index, data]), 1, "CB_SETITEMDATA {data:#x}");
        assert_eq!(user32(&ctx, &mut m, "SendMessageA", &[combo, 0x0150, 0, 0]), data, "CB_GETITEMDATA {data:#x}");
    }
}

#[test]
fn combo_box_ex_items_lparam_and_text_above_4_gib_are_whole() {
    let ctx = super::tests::classes_ctx();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let hwnd = 0x100;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: "ComboBoxEx32".into(), wndproc: super::tests::COMBO_EX_PROC, style: 0x42, width: 200, height: 21, ..Default::default() });
    let send = |m: &mut High, msg: u32, wparam: u64, lparam: u64| {
        crate::win32::x64::with_whole(&ctx, &[u64::from(msg), wparam, lparam], || super::combo_ex_proc(&ctx, m, hwnd, msg, wparam as u32, lparam as u32))
    };
    // CBEM_INSERTITEMA: CBEIF_TEXT | CBEIF_LPARAM, iItem -1, its text
    // and the structure above 4 GiB, the structure's low half 0.
    let (item, text) = (HEAP, HEAP + 0x100);
    m.write_bytes_at(text, b"C:\\\0").unwrap();
    let fill = |m: &mut High, mask: u32, index: u64, va: u64, capacity: u32, data: u64| {
        m.write_bytes_at(item, &[0; 56]).unwrap();
        m.write_bytes_at(item, &mask.to_le_bytes()).unwrap();
        m.write_bytes_at(item + 8, &index.to_le_bytes()).unwrap();
        m.write_bytes_at(item + 16, &va.to_le_bytes()).unwrap();
        m.write_bytes_at(item + 24, &capacity.to_le_bytes()).unwrap();
        m.write_bytes_at(item + 48, &data.to_le_bytes()).unwrap();
    };
    fill(&mut m, 0x21, u64::MAX, text, 0, DATA);
    assert_eq!(send(&mut m, 0x0401, 0, item), 0, "CBEM_INSERTITEMA");
    let low = send(&mut m, 0x0150, 0, 0);
    assert_eq!(crate::win32::x64::result_whole(&ctx, low), DATA, "CB_GETITEMDATA, given back whole");
    // CBEM_GETITEMA: the text and the lParam.
    let buffer = HEAP + 0x200;
    fill(&mut m, 0x21, 0, buffer, 16, 0);
    assert_eq!(send(&mut m, 0x0404, 0, item), 1, "CBEM_GETITEMA");
    assert_eq!(crate::win32::read_cstr_at(&mut m, buffer), b"C:\\");
    assert_eq!(m.read_u64_at(item + 48), Some(DATA), "its lParam whole");
    // CBEM_SETITEMA: a new lParam.
    fill(&mut m, 0x20, 0, 0, 0, 0xFEDC_BA98_7654_3210);
    assert_eq!(send(&mut m, 0x0405, 0, item), 1, "CBEM_SETITEMA");
    fill(&mut m, 0x20, 0, 0, 0, 0);
    send(&mut m, 0x0404, 0, item);
    assert_eq!(m.read_u64_at(item + 48), Some(0xFEDC_BA98_7654_3210));
    // What its ComboBox sends it for its items (#2423), the structures
    // above 4 GiB: WM_MEASUREITEM (itemWidth 55 stays, itemHeight the
    // System font's 18) and WM_DRAWITEM with the item's data.
    let inner = send(&mut m, 0x0406, 0, 0);
    let to_inner = |m: &mut High, msg: u32, wparam: u64, lparam: u64| {
        crate::win32::x64::with_whole(&ctx, &[u64::from(msg), wparam, lparam], || super::combo_proc(&ctx, m, inner, msg, wparam as u32, lparam as u32))
    };
    let low = to_inner(&mut m, 0x0150, 0, 0);
    let record = crate::win32::x64::result_whole(&ctx, low);
    assert!(record != 0 && record != 0xFEDC_BA98_7654_3210, "the ComboBox's item data is the control's record");
    let block = HEAP + 0x300;
    m.write_bytes_at(block, &[0; 64]).unwrap();
    m.write_bytes_at(block + 12, &55u32.to_le_bytes()).unwrap();
    assert_eq!(send(&mut m, 0x002C, 0, block), 0, "WM_MEASUREITEM");
    assert_eq!(m.read_u64_at(block + 12), Some(55 | 18 << 32));
    m.write_bytes_at(block, &[0; 64]).unwrap();
    m.write_bytes_at(block, &3u32.to_le_bytes()).unwrap();
    m.write_bytes_at(block + 12, &1u32.to_le_bytes()).unwrap();
    m.write_bytes_at(block + 48, &[16, 0, 0, 0, 16, 0, 0, 0]).unwrap();
    m.write_bytes_at(block + 56, &record.to_le_bytes()).unwrap();
    assert_eq!(send(&mut m, 0x002B, 0, block), 0, "WM_DRAWITEM");
    // Its ComboBox's text is its selected item's data, in a buffer
    // above 4 GiB too.
    assert_eq!(send(&mut m, 0x014E, 0, 0), 0, "CB_SETCURSEL");
    m.write_bytes_at(buffer, &[0x55; 16]).unwrap();
    assert_eq!(to_inner(&mut m, 0x000D, 30, buffer), 8, "WM_GETTEXT of the ComboBox");
    assert_eq!(m.read_u64_at(buffer), Some(record));
    nothing_low(&m);
}
