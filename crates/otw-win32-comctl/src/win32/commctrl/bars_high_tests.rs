//! A 64-bit program's tab control, header, toolbar and rebar (#2082):
//! their items' pointer-sized values are kept whole (TCITEM.lParam,
//! HDITEM.lParam, TBBUTTON.dwData, TBBUTTONINFO.lParam,
//! REBARBANDINFO.lParam) and their RECT, POINT, SIZE, hit-test and
//! layout structures are read and written where the program has them;
//! the header's HDN_ITEMCHANGING/ED carry the program's own HDITEM whole.
//! Every pointer is at 0x8_0000_0000 and up, its low half under 0x10000;
//! nothing is written in the low 64 KiB.
//!
//! x64 layouts relied on: TCITEM (mask 0, pszText 16, cchTextMax 24,
//! lParam 32; 40 bytes), TCHITTESTINFO (pt 0, flags 8), HDITEM (mask 0,
//! cxy 4, pszText 8, cchTextMax 24, lParam 32; 72 bytes), HDLAYOUT (prc
//! 0, pwpos 8), HDHITTESTINFO (pt 0, flags 8, iItem 12), NMHEADER
//! (NMHDR 0..24, iItem 24, pitem 32), TBBUTTON (idCommand 4, fsState 8,
//! dwData 16, iString 24; 32 bytes), TBBUTTONINFO (cbSize 0, dwMask 4,
//! idCommand 8, lParam 24; 48 bytes), REBARBANDINFO (cbSize 0, fMask 4,
//! lpText 24, cch 32, cxMinChild 48, cyMinChild 52, cx 56, lParam 96;
//! 128 bytes), RBHITTESTINFO (pt 0, flags 8, iBand 12), REBARINFO
//! (cbSize 0, fMask 4, himl 8).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

pub(crate) const HEAP: u64 = 0x8_0000_0000;
const PARENT: u32 = 0x100;
const PARENT_PROC: u64 = 0x0040_1000;
const DATA: u64 = 0x1234_5678_9ABC_DEF0;
const DATA2: u64 = 0xFFFF_FFFF_0000_0002;

pub(crate) type Proc = fn(&ApiContext, &mut dyn GuestMemory, u32, u32, u32, u32) -> u32;

/// A message as a 64-bit program's SendMessage hands it on: the 32-bit
/// values, the whole ones relayed beside them.
pub(crate) fn send(ctx: &ApiContext, m: &mut High, proc: Proc, hwnd: u32, msg: u32, wparam: u64, lparam: u64) -> u32 {
    crate::win32::x64::with_whole(ctx, &[u64::from(msg), wparam, lparam], || proc(ctx, m, hwnd, msg, wparam as u32, lparam as u32))
}

/// A zeroed structure of `size` bytes at `at` with these fields:
/// (offset, value, 4 or 8 bytes).
pub(crate) fn structure(m: &mut High, at: u64, size: usize, fields: &[(u64, u64, usize)]) -> u64 {
    m.write_bytes_at(at, &vec![0; size]).unwrap();
    for &(offset, value, width) in fields {
        m.write_bytes_at(at + offset, &value.to_le_bytes()[..width]).unwrap();
    }
    at
}

pub(crate) fn ints(m: &mut High, at: u64, n: usize) -> Vec<i32> {
    m.read_bytes_at(at, 4 * n).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect()
}

pub(crate) fn nothing_low(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// Where `low_and_high` puts a scenario's structures the first time:
/// below 4 GiB, above the low 64 KiB.
pub(crate) const LOW: u64 = 0x2_0000;

/// `scenario` (its structures from the base it is given) run on a fresh
/// `class` control with them at `LOW` and again at `HEAP` (#2028): what
/// it gives back is the same both times, and the second run writes
/// nothing in the low 64 KiB. The answer, for the caller's own checks.
pub(crate) fn low_and_high(class: &str, style: u32, size: (i32, i32), scenario: impl Fn(&ApiContext, &mut High, u32, u64) -> Vec<i64>) -> Vec<i64> {
    let (ctx, mut m, hwnd) = setup(class, style, size);
    let low = scenario(&ctx, &mut m, hwnd, LOW);
    let (ctx, mut m, hwnd) = setup(class, style, size);
    let high = scenario(&ctx, &mut m, hwnd, HEAP);
    assert_eq!(high, low, "above 4 GiB as below");
    nothing_low(&m);
    high
}

/// A 64-bit process with a parent window (its procedure the program's,
/// the WM_NOTIFY structures it gets peeked) and a `class` child.
pub(crate) fn setup(class: &str, style: u32, size: (i32, i32)) -> (ApiContext, High, u32) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, class: "Frame".into(), wndproc: PARENT_PROC as u32, width: 400, height: 300, visible: true, ..Default::default() });
        shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x200, class: class.into(), style, parent: PARENT, id: 5, width: size.0, height: size.1, visible: true, ..Default::default() });
    }
    let mut m = High::new();
    m.peeks.push((PARENT_PROC, 3, None, 64));
    (ctx, m, 0x200)
}

/// The middle of a RECT at `at`.
fn middle(m: &mut High, at: u64) -> (u64, u64) {
    let r = ints(m, at, 4);
    assert!(r[2] > r[0] && r[3] > r[1], "a rectangle: {r:?}");
    (((r[0] + r[2]) / 2) as u64, ((r[1] + r[3]) / 2) as u64)
}

#[test]
fn tab_items_lparam_and_rectangles_above_4_gib_are_whole() {
    let tc: Proc = crate::win32::tabs::tab_proc;
    let (ctx, mut m, tabs) = setup("SysTabControl32", 0x5000_0000, (300, 200));
    let label = HEAP + 0x80;
    m.write_bytes_at(label, b"One\0").unwrap();
    let tab = structure(&mut m, HEAP, 40, &[(0, 0x9, 4), (16, label, 8), (32, DATA, 8)]);
    assert_eq!(send(&ctx, &mut m, tc, tabs, 0x1307, 0, tab), 0, "TCM_INSERTITEMA");
    let get = structure(&mut m, HEAP + 0x100, 40, &[(0, 0x8, 4)]);
    assert_eq!(send(&ctx, &mut m, tc, tabs, 0x1305, 0, get), 1, "TCM_GETITEMA");
    assert_eq!(m.read_u64_at(get + 32), Some(DATA), "lParam whole");
    let set = structure(&mut m, HEAP + 0x200, 40, &[(0, 0x8, 4), (32, DATA2, 8)]);
    assert_eq!(send(&ctx, &mut m, tc, tabs, 0x1306, 0, set), 1, "TCM_SETITEMA");
    let get = structure(&mut m, HEAP + 0x100, 40, &[(0, 0x8, 4)]);
    send(&ctx, &mut m, tc, tabs, 0x1305, 0, get);
    assert_eq!(m.read_u64_at(get + 32), Some(DATA2));
    // TCM_GETITEMRECT, then TCM_HITTEST in its middle.
    let rect = structure(&mut m, HEAP + 0x300, 16, &[]);
    assert_eq!(send(&ctx, &mut m, tc, tabs, 0x130A, 0, rect), 1, "TCM_GETITEMRECT");
    let (x, y) = middle(&mut m, rect);
    let hit = structure(&mut m, HEAP + 0x400, 12, &[(0, x, 4), (4, y, 4)]);
    assert_eq!(send(&ctx, &mut m, tc, tabs, 0x130D, 0, hit), 0, "TCM_HITTEST: tab 0");
    assert_ne!(ints(&mut m, hit + 8, 1), [0], "its flags");
    // TCM_ADJUSTRECT(FALSE): the display area inside the window's.
    let area = structure(&mut m, HEAP + 0x500, 16, &[(8, 300, 4), (12, 200, 4)]);
    send(&ctx, &mut m, tc, tabs, 0x1328, 0, area);
    let inner = ints(&mut m, area, 4);
    assert!(inner[1] > 0 && inner[3] < 200, "{inner:?}");
    nothing_low(&m);
}

#[test]
fn header_items_lparam_rectangles_and_notifications_above_4_gib_are_whole() {
    let hd: Proc = crate::win32::header::header_proc;
    let (ctx, mut m, header) = setup("SysHeader32", 0x5000_0002, (300, 20));
    // HDM_INSERTITEMA: HDI_WIDTH | HDI_LPARAM.
    let item = structure(&mut m, HEAP, 72, &[(0, 0x9, 4), (4, 80, 4), (32, DATA, 8)]);
    assert_eq!(send(&ctx, &mut m, hd, header, 0x1201, 0, item), 0, "HDM_INSERTITEMA");
    let item = structure(&mut m, HEAP, 72, &[(0, 0x9, 4), (4, 60, 4), (32, 7, 8)]);
    assert_eq!(send(&ctx, &mut m, hd, header, 0x1201, 1, item), 1);
    let get = structure(&mut m, HEAP + 0x100, 72, &[(0, 0x8, 4)]);
    assert_eq!(send(&ctx, &mut m, hd, header, 0x1203, 0, get), 1, "HDM_GETITEMA");
    assert_eq!(m.read_u64_at(get + 32), Some(DATA), "lParam whole");
    // HDM_SETITEMA: HDN_ITEMCHANGING and HDN_ITEMCHANGED point at the
    // program's own HDITEM, whole.
    m.seen.clear();
    let set = structure(&mut m, HEAP + 0x1_0000, 72, &[(0, 0x8, 4), (32, DATA2, 8)]);
    assert_eq!(send(&ctx, &mut m, hd, header, 0x1204, 0, set), 1, "HDM_SETITEMA");
    let told: Vec<u64> = m
        .seen
        .iter()
        .filter(|(_, args, b)| args.get(1) == Some(&0x4E) && b.len() >= 40 && [-300, -301, -320, -321].contains(&i32::from_le_bytes(b[16..20].try_into().unwrap())))
        .map(|(_, _, b)| u64::from_le_bytes(b[32..40].try_into().unwrap()))
        .collect();
    assert_eq!(told, [set, set], "HDN_ITEMCHANGING and HDN_ITEMCHANGED's pitem");
    let get = structure(&mut m, HEAP + 0x100, 72, &[(0, 0x8, 4)]);
    send(&ctx, &mut m, hd, header, 0x1203, 0, get);
    assert_eq!(m.read_u64_at(get + 32), Some(DATA2));
    // HDM_GETITEMRECT, HDM_HITTEST in the second item's middle.
    let rect = structure(&mut m, HEAP + 0x200, 16, &[]);
    assert_eq!(send(&ctx, &mut m, hd, header, 0x1207, 1, rect), 1, "HDM_GETITEMRECT");
    assert_eq!(ints(&mut m, rect, 4)[..3], [80, 0, 140]);
    let (x, y) = middle(&mut m, rect);
    let hit = structure(&mut m, HEAP + 0x300, 16, &[(0, x, 4), (4, y, 4), (12, 0xEE, 4)]);
    assert_eq!(send(&ctx, &mut m, hd, header, 0x1206, 0, hit), 1, "HDM_HITTEST");
    assert_eq!(ints(&mut m, hit + 12, 1), [1], "iItem");
    // HDM_LAYOUT: the RECT moved down by the header's height, the
    // WINDOWPOS (x 16, y 20, cx 24, cy 28 on x64) filled.
    let (prc, pos) = (HEAP + 0x500, HEAP + 0x600);
    structure(&mut m, prc, 16, &[(8, 300, 4), (12, 200, 4)]);
    structure(&mut m, pos, 40, &[]);
    let layout = structure(&mut m, HEAP + 0x400, 16, &[(0, prc, 8), (8, pos, 8)]);
    assert_eq!(send(&ctx, &mut m, hd, header, 0x1205, 0, layout), 1, "HDM_LAYOUT");
    let height = ints(&mut m, pos + 28, 1)[0];
    assert!(height > 0, "the header's height");
    assert_eq!(ints(&mut m, prc, 4), [0, height, 300, 200]);
    assert_eq!(ints(&mut m, pos + 24, 1), [300], "cx");
    // HDM_GETORDERARRAY, HDM_SETORDERARRAY.
    let order = structure(&mut m, HEAP + 0x700, 8, &[(0, 0xEE, 4), (4, 0xEE, 4)]);
    assert_eq!(send(&ctx, &mut m, hd, header, 0x1211, 2, order), 1, "HDM_GETORDERARRAY");
    assert_eq!(ints(&mut m, order, 2), [0, 1]);
    structure(&mut m, order, 8, &[(0, 1, 4), (4, 0, 4)]);
    assert_eq!(send(&ctx, &mut m, hd, header, 0x1212, 2, order), 1, "HDM_SETORDERARRAY");
    let back = structure(&mut m, HEAP + 0x800, 8, &[]);
    send(&ctx, &mut m, hd, header, 0x1211, 2, back);
    assert_eq!(ints(&mut m, back, 2), [1, 0]);
    nothing_low(&m);
}

#[test]
fn toolbar_buttons_dwdata_and_rectangles_above_4_gib_are_whole() {
    let tb: Proc = crate::win32::commctrl::toolbar_proc;
    let (ctx, mut m, toolbar) = setup("ToolbarWindow32", 0x5000_0000, (300, 30));
    send(&ctx, &mut m, tb, toolbar, 0x41E, 32, 0);
    // TB_ADDBUTTONSA: two buttons (commands 7 and 8, TBSTATE_ENABLED),
    // their dwData whole.
    let buttons = HEAP;
    structure(&mut m, buttons, 64, &[(4, 7, 4), (8, 0x4, 1), (16, DATA, 8), (24, u64::MAX, 8), (36, 8, 4), (40, 0x4, 1), (48, DATA2, 8), (56, u64::MAX, 8)]);
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x414, 2, buttons), 1, "TB_ADDBUTTONSA");
    // TB_GETBUTTON: the TBBUTTON whole, dwData all of it.
    let got = structure(&mut m, HEAP + 0x100, 32, &[(16, 0xEEEE, 8)]);
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x417, 1, got), 1, "TB_GETBUTTON");
    assert_eq!((ints(&mut m, got + 4, 1)[0], m.read_u64_at(got + 16)), (8, Some(DATA2)));
    // TB_GETBUTTONINFOA, TB_SETBUTTONINFOA: TBIF_LPARAM.
    let info = structure(&mut m, HEAP + 0x200, 48, &[(0, 48, 4), (4, 0x10, 4)]);
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x441, 7, info), 0, "TB_GETBUTTONINFOA: index 0");
    assert_eq!(m.read_u64_at(info + 24), Some(DATA), "lParam whole");
    let info = structure(&mut m, HEAP + 0x200, 48, &[(0, 48, 4), (4, 0x10, 4), (24, u64::MAX, 8)]);
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x442, 7, info), 1, "TB_SETBUTTONINFOA");
    let got = structure(&mut m, HEAP + 0x100, 32, &[]);
    send(&ctx, &mut m, tb, toolbar, 0x417, 0, got);
    assert_eq!(m.read_u64_at(got + 16), Some(u64::MAX), "-1 whole");
    // TB_GETITEMRECT (index 1), TB_GETRECT (command 8): the same; TB_HITTEST
    // in its middle; TB_GETMAXSIZE.
    let rect = structure(&mut m, HEAP + 0x300, 16, &[]);
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x41D, 1, rect), 1, "TB_GETITEMRECT");
    let by_command = structure(&mut m, HEAP + 0x400, 16, &[]);
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x433, 8, by_command), 1, "TB_GETRECT");
    assert_eq!(ints(&mut m, rect, 4), ints(&mut m, by_command, 4));
    let (x, y) = middle(&mut m, rect);
    let point = structure(&mut m, HEAP + 0x500, 8, &[(0, x, 4), (4, y, 4)]);
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x445, 0, point), 1, "TB_HITTEST: button 1");
    let size = structure(&mut m, HEAP + 0x600, 8, &[]);
    assert_eq!(send(&ctx, &mut m, tb, toolbar, 0x453, 0, size), 1, "TB_GETMAXSIZE");
    assert_eq!(ints(&mut m, size, 2), [ints(&mut m, rect + 8, 1)[0], ints(&mut m, rect + 12, 1)[0] - ints(&mut m, rect + 4, 1)[0]], "the last button's right and the row's height (#2236)");
    nothing_low(&m);
}

#[test]
fn rebar_bands_lparam_text_and_rectangles_above_4_gib_are_whole() {
    let rb: Proc = crate::win32::rebar::rebar_proc;
    let (ctx, mut m, bar) = setup("ReBarWindow32", 0x5000_0000, (400, 30));
    // RB_INSERTBANDA: RBBIM_TEXT | RBBIM_CHILDSIZE | RBBIM_SIZE |
    // RBBIM_LPARAM, its lpText and lParam above 4 GiB.
    let label = HEAP + 0x1_0000;
    m.write_bytes_at(label, b"Band\0").unwrap();
    let band = structure(&mut m, HEAP, 128, &[(0, 128, 4), (4, 0x464, 4), (24, label, 8), (48, 50, 4), (52, 20, 4), (56, 200, 4), (96, DATA, 8)]);
    assert_eq!(send(&ctx, &mut m, rb, bar, 0x401, u64::MAX, band), 1, "RB_INSERTBANDA");
    // RB_GETBANDINFOA: the label into a buffer up there, lParam whole.
    let buffer = HEAP + 0x200;
    let info = structure(&mut m, HEAP + 0x100, 128, &[(0, 128, 4), (4, 0x404, 4), (24, buffer, 8), (32, 32, 4)]);
    assert_eq!(send(&ctx, &mut m, rb, bar, 0x41D, 0, info), 1, "RB_GETBANDINFOA");
    assert_eq!(crate::win32::read_cstr_at(&mut m, buffer), b"Band");
    assert_eq!(m.read_u64_at(info + 96), Some(DATA), "lParam whole");
    // RB_SETBANDINFOA: a new lParam, and back.
    let set = structure(&mut m, HEAP + 0x300, 128, &[(0, 128, 4), (4, 0x400, 4), (96, DATA2, 8)]);
    assert_eq!(send(&ctx, &mut m, rb, bar, 0x406, 0, set), 1, "RB_SETBANDINFOA");
    let info = structure(&mut m, HEAP + 0x100, 128, &[(0, 128, 4), (4, 0x400, 4)]);
    send(&ctx, &mut m, rb, bar, 0x41D, 0, info);
    assert_eq!(m.read_u64_at(info + 96), Some(DATA2));
    // RB_GETRECT, RB_HITTEST in its middle, RB_GETBANDBORDERS.
    let rect = structure(&mut m, HEAP + 0x400, 16, &[]);
    assert_eq!(send(&ctx, &mut m, rb, bar, 0x409, 0, rect), 1, "RB_GETRECT");
    let (x, y) = middle(&mut m, rect);
    let hit = structure(&mut m, HEAP + 0x500, 16, &[(0, x, 4), (4, y, 4), (12, 0xEE, 4)]);
    assert_eq!(send(&ctx, &mut m, rb, bar, 0x408, 0, hit), 0, "RB_HITTEST: band 0");
    assert_eq!(ints(&mut m, hit + 12, 1), [0], "iBand");
    let borders = structure(&mut m, HEAP + 0x600, 16, &[(0, 0xEEEE, 4)]);
    assert_eq!(send(&ctx, &mut m, rb, bar, 0x422, 0, borders), 1, "RB_GETBANDBORDERS");
    assert_ne!(ints(&mut m, borders, 1), [0xEEEE]);
    // RB_SIZETORECT reads its RECT up there; RB_GETBARINFO writes himl.
    let to = structure(&mut m, HEAP + 0x700, 16, &[(8, 400, 4), (12, 30, 4)]);
    assert_eq!(send(&ctx, &mut m, rb, bar, 0x417, 0, to), 1, "RB_SIZETORECT");
    let bar_info = structure(&mut m, HEAP + 0x800, 16, &[(0, 16, 4), (4, 1, 4), (8, u64::MAX, 8)]);
    assert_eq!(send(&ctx, &mut m, rb, bar, 0x403, 0, bar_info), 1, "RB_GETBARINFO");
    assert_eq!(m.read_u64_at(bar_info + 8), Some(0), "no image list, all 8 bytes");
    nothing_low(&m);
}
