//! Round 20 of #2028: the common controls' lParam pointers a 64-bit
//! program gives are used whole. The list view's LVM_CREATEDRAGIMAGE
//! POINT and the RECT of LVM_GETCOLUMNDROPDOWNRECT (handed to its header
//! as HDM_GETITEMDROPDOWNRECT), the property sheet's PSM_SETTITLE text,
//! the date picker's WM_STYLECHANGING STYLESTRUCT and the SysLink's
//! WM_GETDLGCODE MSG are read and written where the program has them.
//! Every pointer is at
//! 0x8_0003_0000 and up; at its low half (0x3_0000 and up) is a decoy
//! that must survive, and nothing is written in the low 64 KiB. Each
//! answer is the one the same calls with the pointers below 4 GiB get.
//!
//! x64 layouts relied on: STYLESTRUCT (styleOld 0, styleNew 4), MSG
//! (hwnd 0, message 8, wParam 16, lParam 24), POINT, RECT.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HIGH: u64 = 0x8_0003_0000;
const LOW: u64 = 0x3_0000;
const DECOY: u8 = 0xA5;

type Proc = fn(&ApiContext, &mut dyn GuestMemory, u32, u32, u32, u32) -> u32;

/// A message as a 64-bit program's SendMessage hands it on.
fn send_whole(ctx: &ApiContext, m: &mut High, proc: Proc, hwnd: u32, msg: u32, wparam: u64, lparam: u64) -> u32 {
    crate::win32::x64::with_whole(ctx, &[u64::from(msg), wparam, lparam], || proc(ctx, m, hwnd, msg, wparam as u32, lparam as u32))
}

fn decoys(m: &mut High) {
    m.write_bytes_at(LOW, &[DECOY; 0x400]).unwrap();
}

fn decoys_survive(m: &mut High) {
    assert_eq!(m.read_bytes_at(LOW, 0x400).unwrap(), vec![DECOY; 0x400], "a decoy at a low half changed");
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written in the low 64 KiB: {written:x?}");
}

fn words(m: &mut High, at: u64, n: usize) -> Vec<i32> {
    m.read_bytes_at(at, 4 * n).unwrap().chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap())).collect()
}

/// A 64-bit program's report list, as `program_list` makes one.
fn high_list() -> (ApiContext, High, u32) {
    let ctx = ApiContext {
        builtin: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        procs: std::rc::Rc::new(PROCS.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    ctx.shared.borrow_mut().gui.active_hwnd = PARENT;
    let mut m = High::new();
    let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | LVS_REPORT, parent: PARENT, width: 300, height: 200, ..Default::default() };
    let list = user::create_window(&ctx, &mut m, params);
    assert_ne!(list, 0);
    (ctx, m, list)
}

/// Two columns, the second a split button's (LVCFMT_SPLITBUTTON), and two
/// items: LVM_INSERTCOLUMNW and LVM_INSERTITEMW with OTW's structures
/// below 4 GiB.
fn split_list(ctx: &ApiContext, m: &mut High, list: u32) {
    use crate::win32::nt6::testing::wide;
    for (index, (title, width, fmt)) in [("Name", 100, 0), ("Size", 60, 0x0100_0000u32)].into_iter().enumerate() {
        let text = 0x6_0000 + 0x100 * index as u32;
        m.write_bytes(text, &wide(title)).unwrap();
        let column = 0x5_0000;
        let view = crate::win32::x64::View::new(m, &crate::win32::x64::LVCOLUMN, column);
        for (field, value) in [(0, 0x7), (1, fmt), (2, width), (3, text)] {
            view.set(m, field, value);
        }
        assert_eq!(listview_proc(ctx, m, list, 0x1061, index as u32, column), index as u32);
    }
    for (index, label) in ["One", "Two"].into_iter().enumerate() {
        let text = 0x6_8000 + 0x100 * index as u32;
        m.write_bytes(text, &wide(label)).unwrap();
        let item = 0x5_1000;
        let view = crate::win32::x64::View::new(m, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(0, 1 | 4), (1, index as u32), (5, text)] {
            view.set(m, field, value);
        }
        assert_eq!(listview_proc(ctx, m, list, 0x104D, 0, item), index as u32);
    }
}

/// LVM_CREATEDRAGIMAGE(1, &point) and LVM_GETCOLUMNDROPDOWNRECT(1, &rect)
/// with the outs at `base`: the answers and what was written.
fn list_outs(base: u64) -> (Vec<i32>, High) {
    let (ctx, mut m, list) = high_list();
    if base == HIGH {
        decoys(&mut m);
    }
    split_list(&ctx, &mut m, list);
    listview_proc(&ctx, &mut m, list, 0x000F, 0, 0);
    let (point, rect) = (base + 0x100, base + 0x200);
    m.write_bytes_at(point, &[0; 8]).unwrap();
    m.write_bytes_at(rect, &[0; 16]).unwrap();
    let image = send_whole(&ctx, &mut m, listview_proc, list, 0x1021, 1, point);
    assert_ne!(image, 0, "LVM_CREATEDRAGIMAGE");
    let dropped = send_whole(&ctx, &mut m, listview_proc, list, 0x10A2, 1, rect);
    let answers = [vec![dropped as i32], words(&mut m, point, 2), words(&mut m, rect, 4)].concat();
    (answers, m)
}

#[test]
fn a_lists_drag_image_point_and_drop_down_rectangle_above_4_gib_are_written_whole() {
    let (low, _) = list_outs(LOW);
    assert_eq!(low[0], 1, "the split column's drop-down");
    assert!(low[5] > low[3] && low[6] > low[4], "its rectangle: {low:?}");
    let (high, mut m) = list_outs(HIGH);
    assert_eq!(high, low, "above 4 GiB as below");
    decoys_survive(&mut m);
}

/// PSM_SETTITLEW(0, text), the date picker's WM_STYLECHANGING(GWL_STYLE,
/// STYLESTRUCT{DTS_SHOWNONE, 0}) and the SysLink's WM_GETDLGCODE(0, MSG
/// of a WM_CHAR) at `base`: the title, the style left and the answer.
fn messages(base: u64) -> (String, Vec<i32>, u32, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    if base == HIGH {
        decoys(&mut m);
    }
    for (hwnd, class) in [(0x300, "#32770"), (0x304, "SysDateTimePick32"), (0x308, "SysLink")] {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: class.into(), style: 0x4000_0000, parent: PARENT, width: 120, height: 40, ..Default::default() });
    }
    let title = base + 0x100;
    m.write_bytes_at(title, &crate::win32::nt6::testing::wide("Sheet")).unwrap();
    send_whole(&ctx, &mut m, super::super::propsheet::sheet_proc, 0x300, 0x478, 0, title);
    let title = ctx.shared.borrow().gui.window(0x300).map(|w| w.title.clone()).unwrap_or_default();
    // DTS_SHOWNONE (2) kept as created.
    let style = base + 0x200;
    m.write_bytes_at(style, &[2, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    send_whole(&ctx, &mut m, crate::win32::datetime::date_time_proc, 0x304, 0x007C, -16i64 as u64, style);
    let kept = words(&mut m, style, 2);
    // A WM_CHAR's MSG: DLGC_STATIC | DLGC_WANTTAB (a decoy's message 0
    // would be DLGC_STATIC alone).
    let msg = base + 0x300;
    m.write_bytes_at(msg, &[0; 48]).unwrap();
    m.write_bytes_at(msg, &0x308u64.to_le_bytes()).unwrap();
    m.write_bytes_at(msg + 8, &0x0102u32.to_le_bytes()).unwrap();
    m.write_bytes_at(msg + 16, &u64::from(b'a').to_le_bytes()).unwrap();
    let code = send_whole(&ctx, &mut m, crate::win32::syslink::syslink_proc, 0x308, 0x0087, 0, msg);
    (title, kept, code, m)
}

/// WM_STYLECHANGED(GWL_STYLE, STYLESTRUCT) at `base` to a trackbar
/// (TBS_VERT), an up-down (UDS_HORZ) and a tree view (TVS_CHECKBOXES
/// added), and PSM_ISDIALOGMESSAGE of a MSG for the sheet: the styles the
/// two go by, whether the tree has its check boxes, and the answer.
fn styles(base: u64) -> ([u32; 2], bool, u8, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    if base == HIGH {
        decoys(&mut m);
    }
    for (hwnd, class) in [(0x300, "msctls_trackbar32"), (0x304, "msctls_updown32"), (0x308, "SysTreeView32"), (0x30C, "#32770")] {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: class.into(), style: 0x4000_0000, parent: PARENT, width: 120, height: 40, extra: vec![0; 64], ..Default::default() });
    }
    let procs: [(Proc, u32, u32); 3] = [
        (crate::win32::trackbar::trackbar_proc, 0x300, 0x4000_0002),
        (crate::win32::updown::updown_proc, 0x304, 0x4000_0040),
        (crate::win32::treeview::treeview_proc, 0x308, 0x4000_0100),
    ];
    let at = base + 0x100;
    for (proc, hwnd, style) in procs {
        // (The window has its new style already, as SetWindowLong tells.)
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style = style;
        m.write_bytes_at(at, &[0x4000_0000u32.to_le_bytes(), style.to_le_bytes()].concat()).unwrap();
        send_whole(&ctx, &mut m, proc, hwnd, 0x007D, -16i64 as u64, at);
    }
    let kept = [crate::win32::trackbar::with_trackbar(&ctx, 0x300, |t| t.style), crate::win32::updown::with_updown(&ctx, 0x304, |u| u.style)];
    // TVM_GETIMAGELIST(TVSIL_STATE).
    let boxes = crate::win32::treeview::treeview_proc(&ctx, &mut m, 0x308, 0x1108, 2, 0) != 0;
    let msg = base + 0x200;
    m.write_bytes_at(msg, &[0; 48]).unwrap();
    m.write_bytes_at(msg, &0x30Cu64.to_le_bytes()).unwrap();
    send_whole(&ctx, &mut m, super::super::propsheet::sheet_proc, 0x30C, 0x0475, 0, msg);
    // (DWLP_MSGRESULT, at 0.)
    let answer = ctx.shared.borrow().gui.window(0x30C).map_or(0, |w| w.extra[0]);
    (kept, boxes, answer, m)
}

#[test]
fn style_changes_and_a_sheets_dialog_message_above_4_gib_are_read_whole() {
    let (kept, boxes, answer, _) = styles(LOW);
    assert_eq!((kept, boxes, answer), ([0x4000_0002, 0x4000_0040], true, 1), "below 4 GiB");
    let (high_kept, high_boxes, high_answer, mut m) = styles(HIGH);
    assert_eq!((high_kept, high_boxes, high_answer), (kept, boxes, answer), "above 4 GiB as below");
    decoys_survive(&mut m);
}

#[test]
fn a_sheets_title_a_pickers_style_and_a_links_message_above_4_gib_are_read_whole() {
    let (title, kept, code, _) = messages(LOW);
    assert_eq!((title.as_str(), kept.as_slice(), code), ("Sheet", &[2, 2][..], 0x100 | 0x2), "below 4 GiB");
    let (high_title, high_kept, high_code, mut m) = messages(HIGH);
    assert_eq!((high_title, high_kept, high_code), (title, kept, code), "above 4 GiB as below");
    decoys_survive(&mut m);
}

/// A container's forwarded WM_NOTIFY (`SysPager` with an ANSI parent, #2569)
/// with NMTTDISPINFOW at `base` (including `0x8_0000_0000`, whose low half is
/// 0): the ANSI code the parent saw and the UTF-16 text brought back.
fn forwarded_tip_above_4_gib(base: u64) -> (i32, String, High) {
    use crate::win32::tooltips::{DISPINFO_W, DI_SZTEXT, DI_TEXT, TTN_GETDISPINFOW};
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PARENT, wndproc: PARENT_PROC, width: 400, height: 300, visible: true, class: "Program".into(), ..Default::default() });
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x300, class: "SysPager".into(), style: 0x4000_0000, parent: PARENT, width: 120, height: 40, ..Default::default() });
    let mut m = High::new();
    if base >= 0x1_0000_0000 {
        decoys(&mut m);
    }
    // Format defaults to ANSI (0) since PARENT is ANSI.
    let size = DISPINFO_W.size(true) as usize;
    m.write_bytes_at(base, &vec![0u8; size]).unwrap();
    let wv = crate::win32::x64::View::new_at(&m, &DISPINFO_W, base);
    wv.set(&mut m, 0, 0x9999);
    wv.set(&mut m, 1, 7);
    wv.set(&mut m, 2, TTN_GETDISPINFOW);
    let sz = wv.at_whole(DI_SZTEXT);
    wv.set_wide(&mut m, DI_TEXT, sz);
    m.peeks.push((u64::from(PARENT_PROC), 3, None, 24));
    m.writes.push((u64::from(PARENT_PROC), 3, 32, b"high-tip\0".to_vec()));
    send_whole(&ctx, &mut m, crate::win32::pager::pager_proc, 0x300, 0x004E, 7, base);
    let code = i32::from_le_bytes(m.seen[0].2[16..20].try_into().unwrap());
    let text_va = wv.get(&mut m, DI_TEXT);
    let text = String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(&mut m, text_va));
    (code, text, m)
}

#[test]
fn forwarded_notifications_above_4_gib_and_at_zero_low_half_are_whole() {
    let (low_code, low_text, _) = forwarded_tip_above_4_gib(LOW + 0x100);
    assert_eq!((low_code, low_text.as_str()), (-520, "high-tip"), "below 4 GiB");
    for at in [HIGH + 0x100, 0x8_0000_0000] {
        let (code, text, mut m) = forwarded_tip_above_4_gib(at);
        assert_eq!((code, text.as_str()), (low_code, low_text.as_str()), "at {at:#x}");
        decoys_survive(&mut m);
    }
}
