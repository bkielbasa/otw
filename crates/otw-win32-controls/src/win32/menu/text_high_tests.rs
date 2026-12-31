//! A 64-bit program's menu calls with their strings, structures and
//! buffers above 4 GiB (#2168): AppendMenu, InsertMenu and ModifyMenu
//! (A and W) read an item's text at its whole address, InsertMenuItem
//! and SetMenuItemInfo read the MENUITEMINFO (x64: 80 bytes) and its
//! dwTypeData whole, GetMenuItemInfo and GetMenuString give the text to
//! a whole buffer, Set/GetMenuInfo take the MENUINFO (40 bytes) whole,
//! TrackPopupMenuEx reads its TPMPARAMS whole, CopyAcceleratorTable
//! writes the ACCEL array whole and TranslateAccelerator reads the MSG
//! whole. The menu comes out (and is laid out) as from low addresses;
//! nothing lands in the low 64 KiB, where the cut addresses would be.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt, GuestWindow};

/// The program's heap: every low half under 0x10000.
const HEAP: u64 = 0x8_0000_0000;
/// The same calls' memory in a process whose heap is low.
const LOW: u64 = 0x2_0000;
const OWNER: u32 = 0x20;
const OWNER_PROC: u32 = 0x0040_1000;

const MIIM_ID: u32 = 0x2;
const MIIM_DATA: u32 = 0x20;
const MIIM_STRING: u32 = 0x40;
const MF_BYPOSITION: u64 = 0x400;
const MIM_STYLE: u32 = 0x10;
const MIM_MENUDATA: u32 = 0x8;
const ITEM_DATA: u64 = 0x9_8765_4321;
const MENU_DATA: u64 = 0xA_1111_2222;

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn ansi(m: &mut High, at: u64, text: &str) -> u64 {
    m.write_bytes_at(at, &[text.as_bytes(), &[0]].concat()).unwrap();
    at
}

fn wide(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    unicode::write_wide_at(m, at, &units, true);
    at
}

fn wide_at(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&unicode::read_wstr_at(m, at))
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// A 64-bit process with a window to own a popup.
fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        shared.gui.screen = (1024, 768);
        shared.gui.windows.push(GuestWindow { hwnd: OWNER, class: "Frame".into(), wndproc: OWNER_PROC, visible: true, width: 300, height: 200, ..Default::default() });
    }
    (ctx, High::new())
}

/// A MENUITEMINFO in the x64 layout (80 bytes): cbSize, fMask, fType,
/// fState, wID at 16, hSubMenu 24, hbmpChecked 32, hbmpUnchecked 40,
/// dwItemData 48, dwTypeData 56, cch 64, hbmpItem 72.
fn item_info(m: &mut High, at: u64, mask: u32, id: u32, data: u64, text: u64, cch: u32) -> u64 {
    let mut bytes = vec![0u8; 80];
    bytes[0..4].copy_from_slice(&80u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&mask.to_le_bytes());
    bytes[16..20].copy_from_slice(&id.to_le_bytes());
    bytes[48..56].copy_from_slice(&data.to_le_bytes());
    bytes[56..64].copy_from_slice(&text.to_le_bytes());
    bytes[64..68].copy_from_slice(&cch.to_le_bytes());
    m.write_bytes_at(at, &bytes).unwrap();
    at
}

/// A popup made with the program's memory at `base`: "Nowy" (100),
/// "Otworz plik" (101, first "Otwórz"), "Zapisz jako" (102), "Zamknij" (103, its data
/// ITEM_DATA).
fn build(ctx: &ApiContext, m: &mut High, base: u64) -> u32 {
    let popup = user32(ctx, m, "CreatePopupMenu", &[]);
    // (Its low half 0 at HEAP: an empty text if cut.)
    let open = wide(m, base, "Otwórz");
    assert_eq!(user32(ctx, m, "AppendMenuW", &[popup, 0, 101, open]), 1);
    let save = ansi(m, base + 0x100, "Zapisz");
    assert_eq!(user32(ctx, m, "AppendMenuA", &[popup, 0, 102, save]), 1);
    let new = wide(m, base + 0x200, "Nowy");
    assert_eq!(user32(ctx, m, "InsertMenuW", &[popup, 0, MF_BYPOSITION, 100, new]), 1);
    let save_as = ansi(m, base + 0x300, "Zapisz jako");
    assert_eq!(user32(ctx, m, "ModifyMenuA", &[popup, 102, 0, 102, save_as]), 1);
    let close = wide(m, base + 0x400, "Zamknij");
    let info = item_info(m, base + 0x1000, MIIM_ID | MIIM_STRING | MIIM_DATA, 103, ITEM_DATA, close, 0);
    assert_eq!(user32(ctx, m, "InsertMenuItemW", &[popup, 3, 1, info]), 1);
    let renamed = ansi(m, base + 0x500, "Otworz plik");
    let info = item_info(m, base + 0x1100, MIIM_STRING, 0, 0, renamed, 0);
    assert_eq!(user32(ctx, m, "SetMenuItemInfoA", &[popup, 101, 0, info]), 1);
    popup as u32
}

/// The popup's items (id, text, data) and its size as laid out to draw.
fn made(ctx: &ApiContext, popup: u32) -> (Vec<(u32, String, u64)>, (i32, i32)) {
    let shared = ctx.shared.borrow();
    let menu = shared.gui.menus.get(&popup).expect("the popup").clone();
    let layout = super::popup_layout(&shared, &menu);
    (menu.items.iter().map(|i| (i.id, String::from_utf16_lossy(&i.text), i.data)).collect(), (layout.width, layout.height))
}

#[test]
fn menu_item_texts_and_menuiteminfo_above_4_gib_make_the_menu_a_low_one_makes() {
    let (ctx, mut m) = x64();
    let popup = build(&ctx, &mut m, HEAP);
    let high = made(&ctx, popup);
    assert_eq!(
        high.0,
        [(100, "Nowy".to_string(), 0), (101, "Otworz plik".to_string(), 0), (102, "Zapisz jako".to_string(), 0), (103, "Zamknij".to_string(), ITEM_DATA)]
    );
    nothing_low(&m);
    let (low_ctx, mut low_m) = x64();
    let low = build(&low_ctx, &mut low_m, LOW);
    assert_eq!(made(&low_ctx, low), high, "as from low addresses, laid out the same");
}

#[test]
fn get_menu_string_and_get_menu_item_info_give_the_text_to_buffers_above_4_gib() {
    let (ctx, mut m) = x64();
    let popup = u64::from(build(&ctx, &mut m, HEAP));
    let buffer = HEAP + 0x2000;
    assert_eq!(user32(&ctx, &mut m, "GetMenuStringW", &[popup, 1, buffer, 32, MF_BYPOSITION]), 11);
    assert_eq!(wide_at(&mut m, buffer), "Otworz plik");
    assert_eq!(user32(&ctx, &mut m, "GetMenuStringA", &[popup, 103, buffer + 0x100, 32, 0]), 7);
    assert_eq!(crate::win32::read_cstr_at(&mut m, buffer + 0x100), b"Zamknij");
    // GetMenuItemInfoW: the ID, the data whole, the text and its length.
    let text = HEAP + 0x4000;
    let info = item_info(&mut m, HEAP + 0x3000, MIIM_ID | MIIM_STRING | MIIM_DATA, 0, 0, text, 32);
    assert_eq!(user32(&ctx, &mut m, "GetMenuItemInfoW", &[popup, 103, 0, info]), 1);
    assert_eq!(m.read_u32_at(info + 16), Some(103), "wID");
    assert_eq!(m.read_u64_at(info + 48), Some(ITEM_DATA), "dwItemData");
    assert_eq!(m.read_u64_at(info + 56), Some(text), "dwTypeData kept");
    assert_eq!(m.read_u32_at(info + 64), Some(7), "cch");
    assert_eq!(wide_at(&mut m, text), "Zamknij");
    let info = item_info(&mut m, HEAP + 0x3100, MIIM_STRING, 0, 0, text + 0x100, 32);
    assert_eq!(user32(&ctx, &mut m, "GetMenuItemInfoA", &[popup, 0, 1, info]), 1);
    assert_eq!(crate::win32::read_cstr_at(&mut m, text + 0x100), b"Nowy");
    assert_eq!(m.read_u32_at(info + 64), Some(4));
    nothing_low(&m);
}

/// MENUINFO in the x64 layout (40 bytes): cbSize, fMask, dwStyle,
/// cyMax, hbrBack at 16, dwContextHelpID 24, dwMenuData 32.
#[test]
fn set_and_get_menu_info_take_a_menuinfo_above_4_gib() {
    let (ctx, mut m) = x64();
    let popup = u64::from(build(&ctx, &mut m, HEAP));
    let mut bytes = vec![0u8; 40];
    bytes[0..4].copy_from_slice(&40u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&(MIM_STYLE | MIM_MENUDATA).to_le_bytes());
    bytes[8..12].copy_from_slice(&0x0400_0000u32.to_le_bytes());
    bytes[32..40].copy_from_slice(&MENU_DATA.to_le_bytes());
    m.write_bytes_at(HEAP + 0x5000, &bytes).unwrap();
    assert_eq!(user32(&ctx, &mut m, "SetMenuInfo", &[popup, HEAP + 0x5000]), 1);
    let mut asked = vec![0u8; 40];
    asked[0..4].copy_from_slice(&40u32.to_le_bytes());
    asked[4..8].copy_from_slice(&(MIM_STYLE | MIM_MENUDATA).to_le_bytes());
    m.write_bytes_at(HEAP + 0x5100, &asked).unwrap();
    assert_eq!(user32(&ctx, &mut m, "GetMenuInfo", &[popup, HEAP + 0x5100]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x5108), Some(0x0400_0000), "dwStyle");
    assert_eq!(m.read_u64_at(HEAP + 0x5120), Some(MENU_DATA), "dwMenuData whole");
    nothing_low(&m);
}

/// A TPMPARAMS of 20 bytes above 4 GiB is one (its low half, 0, would
/// be an ERROR_INVALID_PARAMETER): with a menu up already the call
/// fails for that instead, ERROR_POPUP_ALREADY_ACTIVE.
#[test]
fn track_popup_menu_ex_reads_its_tpmparams_above_4_gib() {
    let (ctx, mut m) = x64();
    let popup = u64::from(build(&ctx, &mut m, HEAP));
    let params = HEAP + 0x6000;
    m.write_bytes_at(params, &20u32.to_le_bytes()).unwrap();
    ctx.shared.borrow_mut().gui.menu_tracking = true;
    assert_eq!(user32(&ctx, &mut m, "TrackPopupMenuEx", &[popup, 0x100, 10, 10, u64::from(OWNER), params]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 1446);
    m.write_bytes_at(params, &21u32.to_le_bytes()).unwrap();
    assert_eq!(user32(&ctx, &mut m, "TrackPopupMenuEx", &[popup, 0x100, 10, 10, u64::from(OWNER), params]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 87, "a size of 21");
    nothing_low(&m);
}

/// CopyAcceleratorTableA/W write the ACCEL array (six bytes each) whole;
/// TranslateAcceleratorA/W read the MSG (x64: message at 8, wParam at
/// 16) whole.
#[test]
fn accelerator_tables_and_messages_above_4_gib_are_whole() {
    let (ctx, mut m) = x64();
    // FVIRTKEY | FCONTROL 'S' 100; FVIRTKEY F5 101.
    let table = [[0x09u8, 0, 0x53, 0, 100, 0], [0x01, 0, 0x74, 0, 101, 0]].concat();
    m.write_bytes_at(HEAP + 0x7000, &table).unwrap();
    let handle = user32(&ctx, &mut m, "CreateAcceleratorTableA", &[HEAP + 0x7000, 2]);
    assert_ne!(handle, 0);
    for (name, out) in [("CopyAcceleratorTableA", HEAP + 0x7100), ("CopyAcceleratorTableW", HEAP + 0x7200)] {
        assert_eq!(user32(&ctx, &mut m, name, &[handle, 0, 0]), 2, "{name}: the count");
        assert_eq!(user32(&ctx, &mut m, name, &[handle, out, 2]), 2, "{name}");
        assert_eq!(m.read_bytes_at(out, 12).unwrap(), table, "{name}");
    }
    for name in ["TranslateAcceleratorA", "TranslateAcceleratorW"] {
        // WM_KEYDOWN of F5 to the owner (a MSG low half 0x8000).
        let msg = HEAP + 0x8000;
        let mut bytes = vec![0u8; 48];
        bytes[0..4].copy_from_slice(&OWNER.to_le_bytes());
        bytes[8..12].copy_from_slice(&0x0100u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&0x74u32.to_le_bytes());
        m.write_bytes_at(msg, &bytes).unwrap();
        m.take_calls();
        assert_eq!(user32(&ctx, &mut m, name, &[u64::from(OWNER), handle, msg]), 1, "{name}");
        // WM_COMMAND (0x111) of command 101 from an accelerator (1).
        let commands: Vec<Vec<u64>> = m.take_calls().into_iter().filter(|(f, a)| *f == u64::from(OWNER_PROC) && a.get(1) == Some(&0x111)).map(|(_, a)| a).collect();
        assert_eq!(commands.len(), 1, "{name}: {commands:x?}");
        assert_eq!(commands[0][2], 0x1_0065, "{name}: wParam");
    }
    nothing_low(&m);
}
