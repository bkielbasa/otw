//! A 64-bit program's tree view (#2082): TVM_GETITEMRECT's in-out RECT,
//! TVM_HITTEST's TVHITTESTINFO and TVM_SORTCHILDRENCB's TVSORTCB are
//! read and written where the program has them, above 4 GiB, the sort
//! function above 4 GiB called with the items' lParams and lParamSort
//! whole; NM_CUSTOMDRAW's lItemlParam is the item's whole. Nothing is
//! written in the low 64 KiB.
//!
//! x64 layouts relied on: TVINSERTSTRUCT (hParent 0, hInsertAfter 8,
//! item 16: TVITEM mask 0, hItem 8, pszText 24, lParam 48),
//! TVHITTESTINFO (pt 0, flags 8, hItem 16), TVSORTCB (hParent 0,
//! lpfnCompare 8, lParam 16), NMCUSTOMDRAW (dwDrawStage 24, dwItemSpec
//! 56, lItemlParam 72).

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
const COMPARE: u64 = 0x7_0000_1000;
const SORT: u64 = 0x9_0000_0001;

fn send(ctx: &ApiContext, m: &mut High, hwnd: u32, msg: u32, wparam: u64, lparam: u64) -> u32 {
    crate::win32::x64::with_whole(ctx, &[u64::from(msg), wparam, lparam], || super::treeview_proc(ctx, m, hwnd, msg, wparam as u32, lparam as u32))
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

#[test]
fn tree_view_rectangles_hit_tests_and_sorts_above_4_gib_are_whole() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, class: "Frame".into(), wndproc: PARENT_PROC as u32, width: 400, height: 300, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x300, class: "SysTreeView32".into(), style: 0x4000_0000, parent: PARENT, id: 6, width: 300, height: 200, ..Default::default() });
    }
    let tree = 0x300;
    let mut m = High::new();
    m.peeks.push((PARENT_PROC, 3, None, 96));
    // Two top items, TVIF_TEXT | TVIF_PARAM, TVI_LAST.
    let insert = |m: &mut High, text: &[u8], data: u64| {
        let label = HEAP + 0x80;
        m.write_bytes_at(label, text).unwrap();
        let at = structure(m, HEAP, 96, &[(8, 0xFFFF_FFFF_FFFF_0002, 8), (16, 0x5, 4), (16 + 24, label, 8), (16 + 48, data, 8)]);
        send(&ctx, m, tree, 0x1100, 0, at)
    };
    let first = insert(&mut m, b"b\0", DATA);
    let second = insert(&mut m, b"a\0", DATA2);
    assert!(first != 0 && second != 0, "TVM_INSERTITEMA");
    // TVM_GETITEMRECT of the first, text only: the handle in, its RECT
    // out, at a low half of 0.
    let rect = structure(&mut m, HEAP + 0x1_0000_0000, 16, &[(0, u64::from(first), 8)]);
    assert_eq!(send(&ctx, &mut m, tree, 0x1104, 1, rect), 1, "TVM_GETITEMRECT");
    let r = ints(&mut m, rect, 4);
    assert!(r[2] > r[0] && r[3] > r[1], "{r:?}");
    // TVM_HITTEST at its middle.
    let hit = structure(&mut m, HEAP + 0x200, 24, &[(0, ((r[0] + r[2]) / 2) as u64, 4), (4, ((r[1] + r[3]) / 2) as u64, 4)]);
    assert_eq!(send(&ctx, &mut m, tree, 0x1111, 0, hit), first, "TVM_HITTEST");
    assert_eq!(m.read_u64_at(hit + 16), Some(u64::from(first)), "hItem at 16");
    assert_ne!(ints(&mut m, hit + 8, 1)[0], 0, "its flags");
    // TVM_SORTCHILDRENCB of the top items.
    m.take_calls();
    let sort = structure(&mut m, HEAP + 0x300, 24, &[(0, 0, 8), (8, COMPARE, 8), (16, SORT, 8)]);
    assert_eq!(send(&ctx, &mut m, tree, 0x1115, 0, sort), 1, "TVM_SORTCHILDRENCB");
    let calls: Vec<Vec<u64>> = m.take_calls().into_iter().filter(|(f, _)| *f == COMPARE).map(|(_, args)| args).collect();
    assert!(!calls.is_empty(), "the function above 4 GiB called");
    for args in &calls {
        assert_eq!(args[2], SORT);
        assert!([DATA, DATA2].contains(&args[0]) && [DATA, DATA2].contains(&args[1]), "{args:x?}");
    }
    // NM_CUSTOMDRAW: the parent asks for each item (CDRF_NOTIFYITEMDRAW
    // to every stage); CDDS_ITEMPREPAINT carries the lParams whole.
    m.low.result = 0x20;
    m.seen.clear();
    super::paint::paint(&ctx, &mut m, tree);
    let items: Vec<(u64, u64)> = m
        .seen
        .iter()
        .filter(|(_, args, b)| args.get(1) == Some(&0x4E) && b.len() >= 80 && i32::from_le_bytes(b[16..20].try_into().unwrap()) == -12 && u32::from_le_bytes(b[24..28].try_into().unwrap()) == 0x1_0001)
        .map(|(_, _, b)| (u64::from_le_bytes(b[56..64].try_into().unwrap()), u64::from_le_bytes(b[72..80].try_into().unwrap())))
        .collect();
    assert!(items.contains(&(u64::from(first), DATA)) && items.contains(&(u64::from(second), DATA2)), "dwItemSpec and lItemlParam: {items:x?}");
    nothing_low(&m);
}
