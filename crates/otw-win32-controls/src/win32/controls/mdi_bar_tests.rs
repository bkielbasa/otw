//! #1557: what GetMenuItemInfo, GetMenuState, GetMenuItemID and
//! GetMenuString answer for a maximized MDI child's items in the frame's
//! menu bar and for items made with bitmaps, owner data and HBMMENU_*
//! values. scripts/windows-oracle/mdi1557.c round m (windows-oracle run
//! 51663057236, Server 2022; Server 2025 the same), kept as
//! testdata/mdi1557m-windows.txt (the 64-bit run's; the 32-bit one
//! differs only in the old MENUITEMINFO's size and the guard's width),
//! replayed here call by call, the lines compared whole.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::user::mdi::*;
use super::mdi_tests::{context, program};
mod user_test_env {
    #![allow(unused_imports)]
    pub use crate::kernel::pe::ImportName;
    pub use crate::win32::gdi::{read_rect, sys_color, DcTarget, SYSBRUSH_BASE};
    pub use crate::win32::gfx::{Rect, Region, Rgb, Surface, Target};
    pub use crate::win32::user::*;
    pub use crate::win32::{caret, read_cstr, ApiContext, ApiOutcome, GuestClass, GuestHook, GuestMemory, GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SharedState};
}
#[allow(unused_imports)]
use user_test_env::*;
use crate::win32::nt6::testing::Sparse;
use crate::win32::x64::{View, MENUITEMINFO};

const KEPT: &str = include_str!("../testdata/mdi1557m-windows.txt");
const BM1: u32 = 0x0405_0011;
const BM2: u32 = 0x0405_0012;
const TEXT: u32 = 0x50_0000;
const INFO: u32 = 0x50_1000;
const STRING: u32 = 0x50_2000;
const UNTOUCHED: &str = "(untouched)";

/// Names of the menus, windows and bitmaps, as the probe prints them.
#[derive(Default)]
struct Names {
    menus: Vec<(u32, String)>,
    windows: Vec<(u32, String)>,
}

impl Names {
    fn menu(&self, m: u32) -> String {
        match m {
            0 => "0".into(),
            _ => self.menus.iter().find(|(h, _)| *h == m).map_or_else(|| format!("?menu{m:x}"), |(_, n)| n.clone()),
        }
    }

    fn bitmap(&self, b: u64) -> String {
        match b {
            _ if b == u64::from(BM1) => "bm1".into(),
            _ if b == u64::from(BM2) => "bm2".into(),
            _ => format!("{b:x}"),
        }
    }

    fn data(&self, d: u64) -> String {
        self.windows.iter().find(|(h, _)| u64::from(*h) == d && d > 0x10000).map_or_else(|| format!("{d:x}"), |(_, n)| n.clone())
    }
}

fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::menu::dispatch(ctx, memory, name, args, args.len()).unwrap().value
}

fn put_text(memory: &mut dyn GuestMemory, va: u32, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    crate::win32::unicode::write_wide(memory, va, &units, true);
}

fn text_at(memory: &mut dyn GuestMemory, va: u32) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr(memory, va))
}

/// A MENUITEMINFO at INFO: `fill` everywhere (and past it), then cbSize
/// `size`, fMask, dwTypeData and cch set.
fn info(memory: &mut dyn GuestMemory, fill: u8, size: u32, mask: u32, type_data: u32, cch: u32) {
    let _ = memory.write_bytes(INFO, &[fill; 96]);
    let view = View::new(memory, &MENUITEMINFO, INFO);
    view.set(memory, 0, size);
    view.set(memory, 1, mask);
    view.set(memory, 9, type_data);
    view.set(memory, 10, cch);
}

fn field(memory: &mut dyn GuestMemory, index: usize) -> u64 {
    View::new(memory, &MENUITEMINFO, INFO).get(memory, index)
}

/// The probe's lines for item `i` of `m`.
fn item_lines(ctx: &ApiContext, memory: &mut dyn GuestMemory, names: &Names, m: u32, i: u32) -> Vec<String> {
    let x64 = memory.ptr_size() == 8;
    let size = MENUITEMINFO.size(x64);
    let old = size - memory.ptr_size();
    let sub = call(ctx, memory, "GetSubMenu", &[m, i]);
    let state = call(ctx, memory, "GetMenuState", &[m, i, 0x400]);
    // (A popup's id is its menu's handle on Windows, written "(menu)".)
    let id = |id: u64| if sub != 0 && state & 4 == 0 { "(menu)".to_string() } else { format!("{id:04X}") };
    let mut out = Vec::new();
    // Everything.
    put_text(memory, TEXT, UNTOUCHED);
    info(memory, 0, size, 0x1EF, TEXT, 128);
    let r = call(ctx, memory, "GetMenuItemInfoW", &[m, i, 1, INFO]);
    let f: Vec<u64> = (0..12).map(|k| field(memory, k)).collect();
    out.push(format!(
        "   {i} all: ret {r} type {:04X} state {:04X} id {} sub {} checked {} unchecked {} data {} bitmap {} cch {} \"{}\"",
        f[2], f[3], id(f[4]), names.menu(f[5] as u32), names.bitmap(f[6]), names.bitmap(f[7]), names.data(f[8]), names.bitmap(f[11]), f[10], text_at(memory, TEXT)
    ));
    // MIIM_TYPE alone.
    put_text(memory, TEXT, UNTOUCHED);
    info(memory, 0, size, 0x10, TEXT, 128);
    let r = call(ctx, memory, "GetMenuItemInfoW", &[m, i, 1, INFO]);
    let f: Vec<u64> = (0..12).map(|k| field(memory, k)).collect();
    let typedata = if f[9] == u64::from(TEXT) { "buffer".to_string() } else { names.bitmap(f[9]) };
    out.push(format!("   {i} type: ret {r} type {:04X} typedata {typedata} cch {} bitmap {} \"{}\"", f[2], f[10], names.bitmap(f[11]), text_at(memory, TEXT)));
    // The old MENUITEMINFO, MIIM_BITMAP asked.
    info(memory, 0xCC, old, 0x1A2, 0, 0);
    let r = call(ctx, memory, "GetMenuItemInfoW", &[m, i, 1, INFO]);
    let f: Vec<u64> = (0..12).map(|k| field(memory, k)).collect();
    out.push(format!("   {i} old size {old}, MIIM_BITMAP asked: ret {r} error 0 type {:04X} id {} data {} hbmpItem field {}", f[2], id(f[4]), names.data(f[8]), names.bitmap(f[11])));
    // The old MENUITEMINFO, MIIM_TYPE.
    put_text(memory, TEXT, UNTOUCHED);
    info(memory, 0xCC, old, 0x32, TEXT, 128);
    let r = call(ctx, memory, "GetMenuItemInfoW", &[m, i, 1, INFO]);
    let f: Vec<u64> = (0..12).map(|k| field(memory, k)).collect();
    let typedata = if f[9] == u64::from(TEXT) { "buffer".to_string() } else { names.bitmap(f[9]) };
    out.push(format!(
        "   {i} old size, MIIM_TYPE: ret {r} error 0 type {:04X} id {} data {} typedata {typedata} hbmpItem field {} \"{}\"",
        f[2], id(f[4]), names.data(f[8]), names.bitmap(f[11]), text_at(memory, TEXT)
    ));
    // The older calls.
    put_text(memory, STRING, UNTOUCHED);
    let length = call(ctx, memory, "GetMenuStringW", &[m, i, STRING, 64, 0x400]);
    let item_id = call(ctx, memory, "GetMenuItemID", &[m, i]) as i32;
    out.push(format!("   {i} GetMenuState {state:04X} GetMenuItemID {item_id} GetMenuString {length} \"{}\" GetSubMenu {}", text_at(memory, STRING), names.menu(sub)));
    out
}

fn items(ctx: &ApiContext, memory: &mut dyn GuestMemory, names: &Names, what: &str, m: u32) -> Vec<String> {
    let count = call(ctx, memory, "GetMenuItemCount", &[m]);
    let mut out = vec![format!("  {what}: {count} items")];
    for i in 0..count {
        out.extend(item_lines(ctx, memory, names, m, i));
    }
    out
}

/// A string for a W call, at its own place.
fn wide(memory: &mut dyn GuestMemory, at: u32, text: &str) -> u32 {
    let va = 0x51_0000 + at * 0x100;
    put_text(memory, va, text);
    va
}

/// The probe's menu of its own: made, then SetMenuItemInfo, then
/// ModifyMenu.
fn own_menu(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<String> {
    let own = call(ctx, memory, "CreatePopupMenu", &[]);
    let names = Names { menus: vec![(own, "own".into())], ..Default::default() };
    let mut out = vec!["step a menu of the probe's own".to_string()];
    let one = wide(memory, 1, "one");
    out.push(format!("  AppendMenu string {}", call(ctx, memory, "AppendMenuW", &[own, 0, 1, one])));
    out.push(format!("  AppendMenu MF_BITMAP bm1 {}", call(ctx, memory, "AppendMenuW", &[own, 4, 2, BM1])));
    out.push(format!("  AppendMenu MF_OWNERDRAW 1234 {}", call(ctx, memory, "AppendMenuW", &[own, 0x100, 3, 0x1234])));
    out.push(format!("  AppendMenu MF_BITMAP HBMMENU_MBAR_CLOSE {}", call(ctx, memory, "AppendMenuW", &[own, 4, 4, 5])));
    let mut insert = |memory: &mut dyn GuestMemory, mask: u32, kind: u32, id: u32, text: u32, bitmap: u32, data: u32| {
        let at = 0x52_0000;
        crate::win32::x64::write_struct(memory, &MENUITEMINFO, at, &[mask, kind, 0, id, 0, 0, 0, data, text, 0, bitmap]);
        let count = call(ctx, memory, "GetMenuItemCount", &[own]);
        let r = call(ctx, memory, "InsertMenuItemW", &[own, count, 1, at]);
        out.push(format!("  InsertMenuItem mask {mask:04X} type {kind:04X} id {id} returned {r}"));
    };
    let five = wide(memory, 5, "five");
    let nine = wide(memory, 9, "nine");
    insert(memory, 0xE2, 0, 5, five, 2, 0x5678);
    insert(memory, 0x82, 0, 6, 0, 1, 0);
    insert(memory, 0x12, 4, 7, BM2, 0, 0);
    insert(memory, 0x182, 0, 8, 0, BM1, 0);
    insert(memory, 0x162, 0x100, 9, nine, 0, 0x9999);
    out.extend(items(ctx, memory, &names, "own", own));
    out.push("step SetMenuItemInfo".into());
    let two = wide(memory, 2, "two");
    let seven = wide(memory, 7, "seven");
    for (pos, mask, kind, text, bitmap, data) in [(0, 0xA0, 0, 0, 8, 0xABCD), (1, 0x40, 0, two, 0, 0), (2, 0x20, 0, 0, 0, 0x4321), (4, 0x80, 0, 0, 0, 0), (6, 0x10, 0, seven, 0, 0), (7, 0x10, 4, BM2, 0, 0)] {
        let at = 0x52_0000;
        crate::win32::x64::write_struct(memory, &MENUITEMINFO, at, &[mask, kind, 0, 0, 0, 0, 0, data, text, 0, bitmap]);
        let r = call(ctx, memory, "SetMenuItemInfoW", &[own, pos, 1, at]);
        out.push(format!("  SetMenuItemInfo {pos} mask {mask:04X} type {kind:04X} returned {r}"));
    }
    out.extend(items(ctx, memory, &names, "own", own));
    out.push("step ModifyMenu".into());
    let uno = wide(memory, 11, "uno");
    let tres = wide(memory, 13, "tres");
    out.push(format!("  ModifyMenu 0 MF_STRING {}", call(ctx, memory, "ModifyMenuW", &[own, 0, 0x400, 1, uno])));
    out.push(format!("  ModifyMenu 1 MF_BITMAP bm2 {}", call(ctx, memory, "ModifyMenuW", &[own, 1, 0x404, 2, BM2])));
    out.push(format!("  ModifyMenu 2 MF_STRING {}", call(ctx, memory, "ModifyMenuW", &[own, 2, 0x400, 3, tres])));
    out.push(format!("  ModifyMenu 3 MF_OWNERDRAW 77 {}", call(ctx, memory, "ModifyMenuW", &[own, 3, 0x500, 4, 0x77])));
    out.extend(items(ctx, memory, &names, "own", own));
    out
}

/// The kept lines from `from` to the end, as a process of `ptr_size`
/// bytes prints them.
fn kept(from: &str, until: Option<&str>, ptr_size: u32) -> Vec<String> {
    let lines: Vec<&str> = KEPT.lines().collect();
    let start = lines.iter().position(|l| *l == from).unwrap();
    let end = until.and_then(|u| lines.iter().position(|l| *l == u)).unwrap_or(lines.len());
    lines[start..end]
        .iter()
        .filter(|l| **l != "done")
        .map(|l| if ptr_size == 4 { l.replace("old size 72", "old size 44").replace("cccccccccccccccc", "cccccccc") } else { l.to_string() })
        .collect()
}

fn compare(ours: &[String], windows: &[String]) {
    for (n, (a, b)) in ours.iter().zip(windows).enumerate() {
        assert_eq!(a, b, "line {n} differs; ours before it: {:#?}", &ours[n.saturating_sub(4)..n]);
    }
    assert_eq!(ours.len(), windows.len(), "ours: {ours:#?}");
}

#[test]
fn items_with_bitmaps_and_data_answer_as_on_windows_32_and_64_bit() {
    for ptr_size in [4, 8] {
        let ctx = ApiContext::default();
        let mut memory = Sparse::new(ptr_size);
        let ours = own_menu(&ctx, &mut memory);
        compare(&ours, &kept("step a menu of the probe's own", None, ptr_size));
    }
}

#[test]
fn a_maximized_childs_bar_items_say_their_bitmaps_and_the_child() {
    let ctx = context();
    let mut p = program(&ctx);
    let (client, frame) = (p.client, p.frame);
    let cw = CW_USEDEFAULT;
    let mut out = vec!["step two children, B maximized".to_string()];
    let (own_bar, window_menu) = (p.bar, p.window_menu);
    let file = call(&ctx, &mut p, "GetSubMenu", &[own_bar, 0]);
    let a = p.mdi_create("A", cw, cw, cw, cw, 0, 0);
    let b = p.mdi_create("B", cw, cw, cw, cw, 0, 0);
    send(&ctx, &mut p, client, WM_MDIMAXIMIZE, b, 0);
    let mut names = Names { windows: vec![(a, "childA".into()), (b, "childB".into())], ..Default::default() };
    names.menus = vec![(own_bar, "bar".into()), (file, "file".into()), (window_menu, "window".into())];
    for (child, name) in [(a, "sysA"), (b, "sysB")] {
        let sys = call(&ctx, &mut p, "GetSystemMenu", &[child, 0]);
        names.menus.push((sys, name.into()));
    }
    let bar = call(&ctx, &mut p, "GetMenu", &[frame]);
    out.extend(items(&ctx, &mut p, &names, "bar", bar));
    out.push("step A activated, maximized".into());
    send(&ctx, &mut p, client, WM_MDIACTIVATE, a, 0);
    out.extend(items(&ctx, &mut p, &names, "bar", bar));
    out.push("step restored".into());
    send(&ctx, &mut p, client, WM_MDIRESTORE, a, 0);
    out.extend(items(&ctx, &mut p, &names, "bar", bar));
    compare(&out, &kept("step two children, B maximized", Some("step a menu of the probe's own"), 4));
}
