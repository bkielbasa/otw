//! A 64-bit program's list view (#2082): its items' lParams are
//! pointer-sized and kept whole (LVM_INSERTITEM, LVM_SETITEM,
//! LVM_GETITEM, LVM_FINDITEM's LVFI_PARAM, the NMLISTVIEW of
//! LVN_ITEMCHANGED, the NMLVDISPINFO of LVN_GETDISPINFO, the sort
//! function's arguments); its RECT, POINT and LVHITTESTINFO messages
//! (LVM_GETITEMRECT, LVM_GETSUBITEMRECT, LVM_HITTEST, LVM_SUBITEMHITTEST,
//! LVM_GETITEMPOSITION, LVM_GETVIEWRECT, LVM_SETITEMPOSITION32,
//! LVM_GETCOLUMNORDERARRAY) are read and written where the program has
//! them; and LVN_GETDISPINFO's answered pszText is read above 4 GiB.
//! Every pointer is at 0x8_0000_0000 and up, its low half under
//! 0x10000; nothing is written in the low 64 KiB.
//!
//! x64 layouts relied on: LVITEM (mask 0, iItem 4, iSubItem 8, state
//! 12, stateMask 16, pszText 24, cchTextMax 32, iImage 36, lParam 40),
//! LVFINDINFO (flags 0, psz 8, lParam 16), LVHITTESTINFO (pt 0, flags 8,
//! iItem 12, iSubItem 16), NMLISTVIEW (NMHDR 0..24, iItem 24, lParam
//! 56), NMLVDISPINFO (NMHDR, then the LVITEM at 24: pszText at 48,
//! lParam at 64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;
const PARENT: u32 = 0x100;
const PARENT_PROC: u64 = 0x0040_1000;
const DATA: u64 = 0x1234_5678_9ABC_DEF0;
const DATA2: u64 = 0xFFFF_FFFF_0000_0002;
/// The sort's function and lParamSort, both above 4 GiB.
const COMPARE: u64 = 0x7_0000_1000;
const SORT: u64 = 0x9_0000_0001;

fn send(ctx: &ApiContext, m: &mut High, hwnd: u32, msg: u32, wparam: u64, lparam: u64) -> u32 {
    crate::win32::x64::with_whole(ctx, &[u64::from(msg), wparam, lparam], || super::listview_proc(ctx, m, hwnd, msg, wparam as u32, lparam as u32))
}

fn structure(m: &mut High, at: u64, size: usize, fields: &[(u64, u64, usize)]) -> u64 {
    m.write_bytes_at(at, &vec![0; size]).unwrap();
    for &(offset, value, width) in fields {
        m.write_bytes_at(at + offset, &value.to_le_bytes()[..width]).unwrap();
    }
    at
}

fn ints(m: &mut High, at: u64, n: usize) -> Vec<i32> {
    m.read_bytes_at(at, 4 * n).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect()
}

fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

fn list() -> (ApiContext, High, u32) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, class: "Frame".into(), wndproc: PARENT_PROC as u32, width: 400, height: 300, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x200, class: "SysListView32".into(), style: 0x4000_0001, parent: PARENT, id: 5, width: 300, height: 200, ..Default::default() });
    }
    let mut m = High::new();
    // The WM_NOTIFY structures the parent gets (lParam, argument 3).
    m.peeks.push((PARENT_PROC, 3, None, 96));
    (ctx, m, 0x200)
}

/// The NMHDRs (and what follows) the parent got with `code`.
fn notified(m: &High, code: i32) -> Vec<Vec<u8>> {
    m.seen.iter().filter(|(_, args, bytes)| args.get(1) == Some(&0x4E) && bytes.len() >= 20 && i32::from_le_bytes(bytes[16..20].try_into().unwrap()) == code).map(|(_, _, b)| b.clone()).collect()
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

#[test]
fn list_view_lparams_and_rectangles_above_4_gib_are_whole() {
    let (ctx, mut m, lv) = list();
    let name = HEAP + 0x80;
    m.write_bytes_at(name, b"Name\0").unwrap();
    let column = structure(&mut m, HEAP, 56, &[(0, 0x6, 4), (8, 80, 4), (16, name, 8)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x101B, 0, column), 0, "LVM_INSERTCOLUMNA");
    assert_eq!(send(&ctx, &mut m, lv, 0x101B, 1, column), 1);
    // LVM_INSERTITEMA: LVIF_TEXT | LVIF_PARAM, the lParam whole.
    let first = HEAP + 0x180;
    m.write_bytes_at(first, b"First\0").unwrap();
    let item = structure(&mut m, HEAP + 0x100, 96, &[(0, 0x5, 4), (24, first, 8), (40, DATA, 8)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x1007, 0, item), 0, "LVM_INSERTITEMA");
    let item = structure(&mut m, HEAP + 0x100, 96, &[(0, 0x5, 4), (4, 1, 4), (24, first, 8), (40, DATA2, 8)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x1007, 0, item), 1);
    // LVM_GETITEMA: LVIF_PARAM.
    let get = |m: &mut High, index: u64| structure(m, HEAP + 0x200, 96, &[(0, 0x4, 4), (4, index, 4)]);
    let item = get(&mut m, 0);
    assert_eq!(send(&ctx, &mut m, lv, 0x1005, 0, item), 1, "LVM_GETITEMA");
    assert_eq!(m.read_u64_at(item + 40), Some(DATA), "lParam whole");
    // LVM_SETITEMA: a new one, and back.
    let set = structure(&mut m, HEAP + 0x300, 96, &[(0, 0x4, 4), (4, 1, 4), (40, u64::MAX, 8)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x1006, 0, set), 1, "LVM_SETITEMA");
    let item = get(&mut m, 1);
    send(&ctx, &mut m, lv, 0x1005, 0, item);
    assert_eq!(m.read_u64_at(item + 40), Some(u64::MAX), "-1 whole");
    let set = structure(&mut m, HEAP + 0x300, 96, &[(0, 0x4, 4), (4, 1, 4), (40, DATA2, 8)]);
    send(&ctx, &mut m, lv, 0x1006, 0, set);
    // LVM_FINDITEMA by lParam: one whose low half is another's would be
    // found first if cut.
    let find = structure(&mut m, HEAP + 0x400, 40, &[(0, 0x1, 4), (16, DATA2, 8)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x100D, u64::MAX, find), 1, "LVM_FINDITEMA LVFI_PARAM");
    // LVN_ITEMCHANGED's NMLISTVIEW carries the item's lParam whole.
    let state = structure(&mut m, HEAP + 0x500, 96, &[(12, 0x2, 4), (16, 0x2, 4)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x102B, 0, state), 1, "LVM_SETITEMSTATE");
    let changed = notified(&m, -101);
    assert!(!changed.is_empty(), "LVN_ITEMCHANGED");
    assert_eq!((u64_at(&changed[0], 24) as u32, u64_at(&changed[0], 56)), (0, DATA), "iItem and lParam");

    // LVM_SORTITEMS: the function above 4 GiB called with the items'
    // lParams and lParamSort whole.
    m.take_calls();
    assert_eq!(send(&ctx, &mut m, lv, 0x1030, SORT, COMPARE), 1, "LVM_SORTITEMS");
    let calls: Vec<Vec<u64>> = m.take_calls().into_iter().filter(|(f, _)| *f == COMPARE).map(|(_, args)| args).collect();
    assert!(!calls.is_empty(), "the compare function called");
    for args in &calls {
        assert_eq!(args[2], SORT, "lParamSort");
        assert!([DATA, DATA2].contains(&args[0]) && [DATA, DATA2].contains(&args[1]), "the items' lParams: {args:x?}");
    }

    // LVM_GETITEMRECT (LVIR_BOUNDS) and LVM_GETSUBITEMRECT (subitem 1).
    let rect = structure(&mut m, HEAP + 0x600, 16, &[]);
    assert_eq!(send(&ctx, &mut m, lv, 0x100E, 0, rect), 1, "LVM_GETITEMRECT");
    let bounds = ints(&mut m, rect, 4);
    assert!(bounds[3] > bounds[1] && bounds[2] > bounds[0], "{bounds:?}");
    let sub = structure(&mut m, HEAP + 0x700, 16, &[(4, 1, 4)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x1038, 0, sub), 1, "LVM_GETSUBITEMRECT");
    let cell = ints(&mut m, sub, 4);
    assert!(cell[0] >= 80 && cell[2] > cell[0], "the second column's cell: {cell:?}");
    // LVM_HITTEST on the first column's label, LVM_SUBITEMHITTEST at the
    // second column's cell.
    let y = ((bounds[1] + bounds[3]) / 2) as u64;
    let hit = structure(&mut m, HEAP + 0x800, 24, &[(0, (bounds[0] + 20) as u64, 4), (4, y, 4), (12, 0xEE, 4)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x1012, 0, hit), 0, "LVM_HITTEST: item 0");
    assert_eq!(ints(&mut m, hit + 12, 1), [0]);
    let x = (cell[0] + 2) as u64;
    let hit = structure(&mut m, HEAP + 0x900, 24, &[(0, x, 4), (4, y, 4)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x1039, 0, hit), 0, "LVM_SUBITEMHITTEST");
    assert_eq!(ints(&mut m, hit + 12, 2), [0, 1], "item 0, subitem 1");
    // LVM_GETITEMPOSITION, LVM_GETVIEWRECT.
    let point = structure(&mut m, HEAP + 0xA00, 8, &[(0, 0xEEEE, 4), (4, 0xEEEE, 4)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x1010, 0, point), 1, "LVM_GETITEMPOSITION");
    assert_eq!(ints(&mut m, point, 2)[1], bounds[1], "the row's top");
    let view = structure(&mut m, HEAP + 0xB00, 16, &[]);
    send(&ctx, &mut m, lv, 0x1022, 0, view);
    // LVM_SETITEMPOSITION32 in report view: TRUE, nothing moves.
    let to = structure(&mut m, HEAP + 0xC00, 8, &[(0, 10, 4), (4, 10, 4)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x1031, 0, to), 1, "LVM_SETITEMPOSITION32");
    // LVM_GETCOLUMNORDERARRAY.
    let order = structure(&mut m, HEAP + 0xD00, 8, &[(0, 0xEE, 4), (4, 0xEE, 4)]);
    assert_ne!(send(&ctx, &mut m, lv, 0x103B, 2, order), 0, "LVM_GETCOLUMNORDERARRAY");
    assert_eq!(ints(&mut m, order, 2), [0, 1]);
    nothing_low(&m);
}

#[test]
fn list_view_dispinfo_text_the_parent_points_above_4_gib_is_read_there() {
    let (ctx, mut m, lv) = list();
    let column = structure(&mut m, HEAP, 56, &[(0, 0x4, 4), (8, 80, 4)]);
    send(&ctx, &mut m, lv, 0x101B, 0, column);
    // An item whose label the parent gives (LPSTR_TEXTCALLBACK, -1).
    let item = structure(&mut m, HEAP + 0x100, 96, &[(0, 0x5, 4), (24, u64::MAX, 8), (40, DATA, 8)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x1007, 0, item), 0);
    // The parent answers LVN_GETDISPINFOA with pszText (NMLVDISPINFO's
    // 48) at its own text above 4 GiB.
    let given = HEAP + 0x1_0000;
    m.write_bytes_at(given, b"Given\0").unwrap();
    m.seen.clear();
    m.writes.push((PARENT_PROC, 3, 48, given.to_le_bytes().to_vec()));
    let buffer = HEAP + 0x300;
    let get = structure(&mut m, HEAP + 0x200, 96, &[(0, 0x1, 4), (24, buffer, 8), (32, 32, 4)]);
    assert_eq!(send(&ctx, &mut m, lv, 0x1005, 0, get), 1, "LVM_GETITEMA");
    assert_eq!(crate::win32::read_cstr_at(&mut m, buffer), b"Given");
    let asked = notified(&m, -150);
    assert_eq!(asked.len(), 1, "LVN_GETDISPINFOA");
    assert_eq!(u64_at(&asked[0], 64), DATA, "the item's lParam in it, whole");
    nothing_low(&m);
}
