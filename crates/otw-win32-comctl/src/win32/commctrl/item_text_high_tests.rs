//! A 64-bit program's common-control item text above 4 GiB (#2076): the
//! list view's LVITEM, LVCOLUMN and LVFINDINFO, the tree view's
//! TVINSERTSTRUCT and TVITEM, the tab control's TCITEM, the header's
//! HDITEM, the status bar's text and parts and the toolbar's strings and
//! TBBUTTON are read and written where the program has them. Every
//! pointer is at 0x8_0000_0000 and more, its low half under 0x10000 (a
//! toolbar's iString that low was taken for a string's number); nothing
//! is written in the low 64 KiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

type Proc = fn(&ApiContext, &mut dyn GuestMemory, u32, u32, u32, u32) -> u32;

/// A message as a 64-bit program's SendMessage hands it on: the 32-bit
/// values, the whole ones relayed beside them.
fn send(ctx: &ApiContext, m: &mut High, proc: Proc, hwnd: u32, msg: u32, wparam: u64, lparam: u64) -> u32 {
    crate::win32::x64::with_whole(ctx, &[u64::from(msg), wparam, lparam], || proc(ctx, m, hwnd, msg, wparam as u32, lparam as u32))
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    m.write_bytes_at(at, bytes).unwrap();
    at
}

fn text(m: &mut High, at: u64) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr_at(m, at)).into_owned()
}

/// A zeroed structure of `size` bytes at `at` with these fields:
/// (offset, value, 4 or 8 bytes).
fn structure(m: &mut High, at: u64, size: usize, fields: &[(u64, u64, usize)]) -> u64 {
    m.write_bytes_at(at, &vec![0; size]).unwrap();
    for &(offset, value, width) in fields {
        m.write_bytes_at(at + offset, &value.to_le_bytes()[..width]).unwrap();
    }
    at
}

fn window(ctx: &ApiContext, hwnd: u32, class: &str, style: u32) -> u32 {
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: class.into(), style, width: 300, height: 200, ..Default::default() });
    hwnd
}

#[test]
fn common_control_item_text_above_4_gib_is_read_and_written_where_it_is() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();

    // The list view (LVS_REPORT): LVCOLUMN (mask 0, cx 8, pszText 16,
    // cchTextMax 24), LVITEM (mask 0, iItem 4, iSubItem 8, pszText 24,
    // cchTextMax 32), LVFINDINFO (flags 0, psz 8).
    let lv: Proc = crate::win32::comctl32::listview_proc;
    let list = window(&ctx, 0x200, "SysListView32", 0x1);
    let name = put(&mut m, HEAP + 0x180, b"Name\0");
    let column = structure(&mut m, HEAP + 0x100, 56, &[(0, 0x6, 4), (8, 50, 4), (16, name, 8)]);
    assert_eq!(send(&ctx, &mut m, lv, list, 0x101B, 0, column), 0, "LVM_INSERTCOLUMNA");
    let first = put(&mut m, HEAP + 0x280, b"First\0");
    let item = structure(&mut m, HEAP + 0x200, 88, &[(0, 0x1, 4), (24, first, 8)]);
    assert_eq!(send(&ctx, &mut m, lv, list, 0x1007, 0, item), 0, "LVM_INSERTITEMA");
    let buffer = HEAP + 0x380;
    let item = structure(&mut m, HEAP + 0x300, 88, &[(24, buffer, 8), (32, 32, 4)]);
    assert_eq!(send(&ctx, &mut m, lv, list, 0x102D, 0, item), 5, "LVM_GETITEMTEXTA");
    assert_eq!(text(&mut m, buffer), "First");
    let item = structure(&mut m, HEAP + 0x300, 88, &[(0, 0x1, 4), (24, buffer, 8), (32, 32, 4)]);
    assert_eq!(send(&ctx, &mut m, lv, list, 0x1005, 0, item), 1, "LVM_GETITEMA");
    assert_eq!(text(&mut m, buffer), "First");
    let buffer = HEAP + 0x480;
    let column = structure(&mut m, HEAP + 0x400, 56, &[(0, 0x4, 4), (16, buffer, 8), (24, 32, 4)]);
    assert_ne!(send(&ctx, &mut m, lv, list, 0x1019, 0, column), 0, "LVM_GETCOLUMNA");
    assert_eq!(text(&mut m, buffer), "Name");
    let find = structure(&mut m, HEAP + 0x500, 40, &[(0, 0x2, 4), (8, first, 8)]);
    assert_eq!(send(&ctx, &mut m, lv, list, 0x100D, u64::MAX, find), 0, "LVM_FINDITEMA");
    assert!(send(&ctx, &mut m, lv, list, 0x1011, 0, first) > 0, "LVM_GETSTRINGWIDTHA");

    // The tree view: TVINSERTSTRUCT (hParent 0, hInsertAfter 8, item
    // 16), TVITEM (mask 0, hItem 8, pszText 24, cchTextMax 32).
    let tv: Proc = crate::win32::treeview::treeview_proc;
    let tree = window(&ctx, 0x300, "SysTreeView32", 0);
    let root = put(&mut m, HEAP + 0x1080, b"Root\0");
    let insert = structure(&mut m, HEAP + 0x1000, 96, &[(8, 0xFFFF_FFFF_FFFF_0002, 8), (16, 0x1, 4), (16 + 24, root, 8)]);
    let handle = send(&ctx, &mut m, tv, tree, 0x1100, 0, insert);
    assert_ne!(handle, 0, "TVM_INSERTITEMA");
    let buffer = HEAP + 0x1180;
    let get = |m: &mut High| structure(m, HEAP + 0x1100, 56, &[(0, 0x1, 4), (8, u64::from(handle), 8), (24, buffer, 8), (32, 32, 4)]);
    let item = get(&mut m);
    assert_eq!(send(&ctx, &mut m, tv, tree, 0x110C, 0, item), 1, "TVM_GETITEMA");
    assert_eq!(text(&mut m, buffer), "Root");
    let renamed = put(&mut m, HEAP + 0x1280, b"Renamed\0");
    let set = structure(&mut m, HEAP + 0x1200, 56, &[(0, 0x1, 4), (8, u64::from(handle), 8), (24, renamed, 8)]);
    assert_eq!(send(&ctx, &mut m, tv, tree, 0x110D, 0, set), 1, "TVM_SETITEMA");
    let item = get(&mut m);
    send(&ctx, &mut m, tv, tree, 0x110C, 0, item);
    assert_eq!(text(&mut m, buffer), "Renamed");

    // The tab control: TCITEM (mask 0, pszText 16, cchTextMax 24).
    let tc: Proc = crate::win32::tabs::tab_proc;
    let tabs = window(&ctx, 0x400, "SysTabControl32", 0);
    let label = put(&mut m, HEAP + 0x2080, b"Tab one\0");
    let tab = structure(&mut m, HEAP + 0x2000, 40, &[(0, 0x1, 4), (16, label, 8)]);
    assert_eq!(send(&ctx, &mut m, tc, tabs, 0x1307, 0, tab), 0, "TCM_INSERTITEMA");
    let buffer = HEAP + 0x2180;
    let tab = structure(&mut m, HEAP + 0x2100, 40, &[(0, 0x1, 4), (16, buffer, 8), (24, 32, 4)]);
    assert_eq!(send(&ctx, &mut m, tc, tabs, 0x1305, 0, tab), 1, "TCM_GETITEMA");
    assert_eq!(text(&mut m, buffer), "Tab one");

    // The header: HDITEM (mask 0, cxy 4, pszText 8, cchTextMax 24).
    let hd: Proc = crate::win32::header::header_proc;
    let header = window(&ctx, 0x500, "SysHeader32", 0);
    let title = put(&mut m, HEAP + 0x3080, b"Col\0");
    let hdi = structure(&mut m, HEAP + 0x3000, 72, &[(0, 0x3, 4), (4, 60, 4), (8, title, 8)]);
    assert_eq!(send(&ctx, &mut m, hd, header, 0x1201, 0, hdi), 0, "HDM_INSERTITEMA");
    let buffer = HEAP + 0x3180;
    let hdi = structure(&mut m, HEAP + 0x3100, 72, &[(0, 0x2, 4), (8, buffer, 8), (24, 32, 4)]);
    assert_eq!(send(&ctx, &mut m, hd, header, 0x1203, 0, hdi), 1, "HDM_GETITEMA");
    assert_eq!(text(&mut m, buffer), "Col");

    // The status bar: SB_SETTEXTA, SB_GETTEXTA, SB_SETPARTS, SB_GETPARTS.
    let sb: Proc = crate::win32::commctrl::status_proc;
    let bar = window(&ctx, 0x600, "msctls_statusbar32", 0);
    let ready = put(&mut m, HEAP + 0x4000, b"Ready\0");
    assert_eq!(send(&ctx, &mut m, sb, bar, 0x401, 0, ready), 1, "SB_SETTEXTA");
    let buffer = HEAP + 0x4080;
    assert_eq!(send(&ctx, &mut m, sb, bar, 0x402, 0, buffer) & 0xFFFF, 5, "SB_GETTEXTA");
    assert_eq!(text(&mut m, buffer), "Ready");
    let parts = put(&mut m, HEAP + 0x4100, &[100i32.to_le_bytes(), (-1i32).to_le_bytes()].concat());
    assert_eq!(send(&ctx, &mut m, sb, bar, 0x404, 2, parts), 1, "SB_SETPARTS");
    let got = HEAP + 0x4180;
    assert_eq!(send(&ctx, &mut m, sb, bar, 0x406, 2, got), 2, "SB_GETPARTS");
    assert_eq!((m.read_u32_at(got), m.read_u32_at(got + 4)), (Some(100), Some(u32::MAX)));

    // The toolbar: TB_ADDSTRINGA's list, TB_GETSTRINGA's buffer, a
    // TBBUTTON (idCommand 4, fsState 8, iString 24; 32 bytes) whose
    // iString points up there, TB_GETBUTTONTEXTA's buffer.
    let tb: Proc = crate::win32::commctrl::toolbar_proc;
    let toolbar = window(&ctx, 0x700, "ToolbarWindow32", 0);
    send(&ctx, &mut m, tb, toolbar, 0x41E, 32, 0);
    let strings = put(&mut m, HEAP + 0x5000, b"One\0Two\0\0");
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x41C, 0, strings), 0, "TB_ADDSTRINGA");
    let buffer = HEAP + 0x5080;
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x45C, (1 << 16) | 32, buffer), 3, "TB_GETSTRINGA");
    assert_eq!(text(&mut m, buffer), "Two");
    let go = put(&mut m, HEAP + 0x5180, b"Go\0");
    let button = structure(&mut m, HEAP + 0x5100, 32, &[(4, 7, 4), (8, 0x4, 1), (24, go, 8)]);
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x414, 1, button), 1, "TB_ADDBUTTONSA");
    let buffer = HEAP + 0x5280;
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x42D, 7, buffer), 2, "TB_GETBUTTONTEXTA: the label from up there, not string 0x5180");
    assert_eq!(text(&mut m, buffer), "Go");

    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}
