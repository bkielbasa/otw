//! The menu and accelerator calls take a 64-bit program's pointers whole
//! (#2028): item texts, menu templates, resource names, MSGs, TPMPARAMS
//! and ACCEL arrays above 4 GiB (the 64-bit MSYS2 runtime's heap at
//! 0x8_0000_0000, whose low half is 0) are read and written there, a name
//! whose low half is under 0x10000 is no resource ID, and nothing is
//! written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
/// A module of the program's with one named resource.
const MODULE: u32 = 0x40_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn user32(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn read_a(m: &mut High, at: u64) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr_at(m, at)).into_owned()
}

fn read_w(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// The module at `MODULE` with one resource (`testing::resource_module`).
fn module_with(m: &mut High, kind: u32, name: &str, data: &[u8]) {
    crate::win32::nt6::testing::resource_module(m, u64::from(MODULE), kind, name, data);
}

/// A MENU template: { version 0, offset 0 }, one item (MF_END) `id`
/// named `text`.
fn menu_template(id: u16, text: &str) -> Vec<u8> {
    let mut bytes = vec![0u8; 4];
    bytes.extend_from_slice(&0x80u16.to_le_bytes());
    bytes.extend_from_slice(&id.to_le_bytes());
    bytes.extend(wide(text));
    bytes
}

/// A window of the program's (its procedure at 0x40_1000 answers 1).
fn window(ctx: &ApiContext, m: &mut High) -> u64 {
    let class = put(m, HEAP + 0x7000, b"OtwMenuHigh\0");
    let mut wndclass = vec![0u8; 72];
    wndclass[8..16].copy_from_slice(&0x40_1000u64.to_le_bytes());
    wndclass[64..72].copy_from_slice(&class.to_le_bytes());
    put(m, HEAP + 0x7100, &wndclass);
    assert!(user32(ctx, m, "RegisterClassA", &[HEAP + 0x7100]) >= 0xC000);
    m.low.result = 1;
    let hwnd = user32(ctx, m, "CreateWindowExA", &[0, class, 0, 0, 0, 0, 100, 50, 0, 0, 0, 0]);
    assert_ne!(hwnd, 0);
    m.take_calls();
    hwnd
}

#[test]
fn items_are_made_changed_and_named_through_texts_above_4_gib() {
    let (ctx, mut m) = x64();
    let menu = user32(&ctx, &mut m, "CreateMenu", &[]);
    // The text at the heap's start: its low half 0 is no NULL.
    let open = put(&mut m, HEAP, b"&Open\0");
    assert_eq!(user32(&ctx, &mut m, "AppendMenuA", &[menu, 0, 100, open]), 1);
    let save = put(&mut m, HEAP + 0x40, &wide("&Save"));
    assert_eq!(user32(&ctx, &mut m, "AppendMenuW", &[menu, 0, 101, save]), 1);
    // InsertMenu (menu, position, flags: MF_BYCOMMAND, id, text).
    let new = put(&mut m, HEAP + 0x80, b"&New\0");
    assert_eq!(user32(&ctx, &mut m, "InsertMenuA", &[menu, 100, 0, 99, new]), 1);
    let quit = put(&mut m, HEAP + 0xC0, &wide("&Quit"));
    assert_eq!(user32(&ctx, &mut m, "InsertMenuW", &[menu, 0xFFFF_FFFF, 0x400, 102, quit]), 1);
    let close = put(&mut m, HEAP + 0x100, b"&Close\0");
    assert_eq!(user32(&ctx, &mut m, "ModifyMenuA", &[menu, 101, 0, 103, close]), 1);
    let exit = put(&mut m, HEAP + 0x140, &wide("E&xit"));
    assert_eq!(user32(&ctx, &mut m, "ModifyMenuW", &[menu, 102, 0, 104, exit]), 1);
    // GetMenuString (menu, item, buffer, size, flags) into buffers above
    // 4 GiB.
    let names = [(99, "&New"), (100, "&Open"), (103, "&Close"), (104, "E&xit")];
    for (id, text) in names {
        assert_eq!(user32(&ctx, &mut m, "GetMenuStringA", &[menu, id, HEAP + 0x1_0000_0000, 32, 0]) as usize, text.len());
        assert_eq!(read_a(&mut m, HEAP + 0x1_0000_0000), text);
        assert_eq!(user32(&ctx, &mut m, "GetMenuStringW", &[menu, id, HEAP + 0x2_0000_0000, 32, 0]) as usize, text.len());
        assert_eq!(read_w(&mut m, HEAP + 0x2_0000_0000), text);
    }
    low_half_untouched(&m);
}

#[test]
fn menus_load_from_templates_and_names_above_4_gib() {
    let (ctx, mut m) = x64();
    // LoadMenuIndirect's template at the heap's start.
    let template = put(&mut m, HEAP, &menu_template(7, "Go"));
    for name in ["LoadMenuIndirectA", "LoadMenuIndirectW"] {
        let menu = user32(&ctx, &mut m, name, &[template]);
        assert_eq!(user32(&ctx, &mut m, "GetMenuItemID", &[menu, 0]), 7, "{name}");
        assert_eq!(user32(&ctx, &mut m, "GetMenuStringW", &[menu, 7, HEAP + 0x100, 16, 0]), 2);
        assert_eq!(read_w(&mut m, HEAP + 0x100), "Go");
    }
    // LoadMenu by a name whose low half (0x20) is under 0x10000: the
    // name, no ID 0x20.
    module_with(&mut m, 4, "MAIN", &menu_template(9, "Run"));
    let name_a = put(&mut m, HEAP + 0x1_0000_0020, b"Main\0");
    let menu = user32(&ctx, &mut m, "LoadMenuA", &[u64::from(MODULE), name_a]);
    assert_ne!(menu, 0);
    assert_eq!(user32(&ctx, &mut m, "GetMenuItemID", &[menu, 0]), 9);
    let name_w = put(&mut m, HEAP + 0x2_0000_0020, &wide("main"));
    let menu = user32(&ctx, &mut m, "LoadMenuW", &[u64::from(MODULE), name_w]);
    assert_eq!(user32(&ctx, &mut m, "GetMenuItemID", &[menu, 0]), 9);
    low_half_untouched(&m);
}

#[test]
fn accelerators_load_copy_and_translate_through_pointers_above_4_gib() {
    let (ctx, mut m) = x64();
    // An ACCELTABLEENTRY: FVIRTKEY | FCONTROL | the last (0x89), 'N', 41.
    let entry = [0x89u8, 0, b'N', 0, 41, 0, 0, 0];
    module_with(&mut m, 9, "KEYS", &entry);
    let name = put(&mut m, HEAP + 0x30, b"keys\0");
    let table = user32(&ctx, &mut m, "LoadAcceleratorsA", &[u64::from(MODULE), name]);
    assert_ne!(table, 0);
    // CopyAcceleratorTable (table, ACCEL array, count): six bytes each.
    assert_eq!(user32(&ctx, &mut m, "CopyAcceleratorTableA", &[table, 0, 0]), 1);
    assert_eq!(user32(&ctx, &mut m, "CopyAcceleratorTableA", &[table, HEAP + 0x100, 1]), 1);
    assert_eq!(m.read_bytes_at(HEAP + 0x100, 6).unwrap(), [0x09, 0, b'N', 0, 41, 0]);
    // TranslateAccelerator (window, table, MSG) with the MSG (x64: hwnd,
    // message at 8, wParam at 16) above 4 GiB: Ctrl+N's WM_KEYDOWN is a
    // WM_COMMAND to the window.
    let hwnd = window(&ctx, &mut m);
    let mut msg = vec![0u8; 48];
    msg[..8].copy_from_slice(&hwnd.to_le_bytes());
    msg[8..12].copy_from_slice(&0x100u32.to_le_bytes());
    msg[16..24].copy_from_slice(&u64::from(b'N').to_le_bytes());
    put(&mut m, HEAP + 0x200, &msg);
    ctx.shared.borrow_mut().gui.keys[0x11] = 0x80;
    assert_eq!(user32(&ctx, &mut m, "TranslateAcceleratorA", &[hwnd, table, HEAP + 0x200]), 1);
    let commands: Vec<Vec<u64>> = m.take_calls().into_iter().map(|(_, args)| args).filter(|args| args.get(1) == Some(&0x111)).collect();
    assert_eq!(commands.len(), 1, "one WM_COMMAND");
    assert_eq!(commands[0][2] & 0xFFFF, 41);
    low_half_untouched(&m);
}

#[test]
fn track_popup_menu_ex_reads_its_tpmparams_above_4_gib() {
    let (ctx, mut m) = x64();
    let hwnd = window(&ctx, &mut m);
    let menu = user32(&ctx, &mut m, "CreatePopupMenu", &[]);
    // TPMPARAMS of 16 bytes (not 20) at the heap's start: refused, not
    // taken for NULL and tracked.
    put(&mut m, HEAP, &16u32.to_le_bytes());
    assert_eq!(user32(&ctx, &mut m, "TrackPopupMenuEx", &[menu, 0, 10, 10, hwnd, HEAP]), 0);
    assert_eq!(ctx.shared.borrow().last_error, 87);
}

/// A 64-bit MENUITEMINFO (80 bytes) at `at`: fMask, wID, dwItemData,
/// dwTypeData and cch.
fn item_info(m: &mut High, at: u64, mask: u32, id: u32, data: u64, text: u64, cch: u32) -> u64 {
    let mut info = vec![0u8; 80];
    info[..4].copy_from_slice(&80u32.to_le_bytes());
    info[4..8].copy_from_slice(&mask.to_le_bytes());
    info[16..20].copy_from_slice(&id.to_le_bytes());
    info[48..56].copy_from_slice(&data.to_le_bytes());
    info[56..64].copy_from_slice(&text.to_le_bytes());
    info[64..68].copy_from_slice(&cch.to_le_bytes());
    put(m, at, &info)
}

#[test]
fn menu_item_infos_above_4_gib_are_read_and_written_there() {
    const MIIM_ID: u32 = 0x2;
    const MIIM_DATA: u32 = 0x20;
    const MIIM_STRING: u32 = 0x40;
    let (ctx, mut m) = x64();
    let menu = user32(&ctx, &mut m, "CreateMenu", &[]);
    // The MENUITEMINFO at the heap's start (its low half 0), its text
    // above 4 GiB too.
    let text = put(&mut m, HEAP + 0x1_0000_0000, &wide("&Print"));
    let info = item_info(&mut m, HEAP, MIIM_ID | MIIM_DATA | MIIM_STRING, 7, 0x1234_5678_9ABC, text, 0);
    assert_eq!(user32(&ctx, &mut m, "InsertMenuItemW", &[menu, 0, 1, info]), 1);
    // SetMenuItemInfoA renames it from an info above 4 GiB.
    let name = put(&mut m, HEAP + 0x2_0000_0000, b"P&review\0");
    let change = item_info(&mut m, HEAP + 0x3_0000_0000, MIIM_STRING, 0, 0, name, 0);
    assert_eq!(user32(&ctx, &mut m, "SetMenuItemInfoA", &[menu, 7, 0, change]), 1);
    // GetMenuItemInfoW fills an info above 4 GiB, its text a buffer there.
    let buffer = HEAP + 0x4_0000_0000;
    let out = item_info(&mut m, HEAP + 0x5_0000_0000, MIIM_ID | MIIM_DATA | MIIM_STRING, 0, 0, buffer, 32);
    assert_eq!(user32(&ctx, &mut m, "GetMenuItemInfoW", &[menu, 0, 1, out]), 1);
    assert_eq!(m.read_u32_at(out + 16), Some(7));
    assert_eq!(m.read_u64_at(out + 48), Some(0x1234_5678_9ABC));
    assert_eq!(read_w(&mut m, buffer), "P&review");
    assert_eq!(m.read_u32_at(out + 64), Some(8));
    // #2726: a separator ignores lpNewItem above 4 GiB and is disabled;
    // a menu given itself as a submenu through pointers above 4 GiB gets
    // another empty popup menu while keeping its handle as wID.
    assert_eq!(user32(&ctx, &mut m, "AppendMenuW", &[menu, 0x800, 0, HEAP]), 1);
    assert_eq!(user32(&ctx, &mut m, "GetMenuState", &[menu, 1, 0x400]), 0x803);
    let self_label = put(&mut m, HEAP + 0x6_0000_0000, &wide("&Self"));
    assert_eq!(user32(&ctx, &mut m, "AppendMenuW", &[menu, 0x10, menu, self_label]), 1);
    let made = user32(&ctx, &mut m, "GetSubMenu", &[menu, 2]);
    assert!(made != 0 && made != menu);
    let sub_out = item_info(&mut m, HEAP + 0x7_0000_0000, MIIM_ID | 0x4 | 0x1, 0, 0, 0, 0);
    assert_eq!(user32(&ctx, &mut m, "GetMenuItemInfoW", &[menu, 2, 1, sub_out]), 1);
    assert_eq!(m.read_u32_at(sub_out + 16), Some(menu as u32));
    assert_eq!(m.read_u64_at(sub_out + 24), Some(made));
    low_half_untouched(&m);
}
