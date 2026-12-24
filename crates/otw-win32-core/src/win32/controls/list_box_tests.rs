//! Tests of the LISTBOX control.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::tests::*;

/// #985: an LBS_OWNERDRAWFIXED list box asks its parent how high its
/// rows are as it is made (WM_CREATE), as Windows Server 2022 and
/// 2025 do (`scripts/windows-oracle/bars985.c`, run 50504366329:
/// "WM_MEASUREITEM wParam 90: CtlType 2 CtlID 90 itemID 0 itemWidth 0
/// itemHeight 16 itemData 0"), and keeps the answer: the MIRROR
/// guest's "leftovers" list box answered 18 and its item 1's
/// WM_DRAWITEM rcItem was 0 18 148 36 (runs 50496433591 and
/// 50497192720). Left alone it stays 16; a fixed list in a combo box
/// and a list that is not owner-drawn ask nothing.
#[test]
fn an_owner_drawn_fixed_list_box_asks_its_parent_for_its_row_height_as_it_is_made() {
    let made = |style: u32, answer: u32| {
        let ctx = ApiContext::default();
        let mut program = DrawItems { answer, ..Default::default() };
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd: 0x30,
            parent: 0x20,
            id: 90,
            class: "ListBox".into(),
            style: WS_CHILD | 0x40 | style, // LBS_HASSTRINGS
            width: 150,
            height: 60,
            visible: true,
            ..Default::default()
        });
        listbox_proc(&ctx, &mut program, 0x30, WM_CREATE, 0, 0);
        for (address, text) in [(0x1000, &b"one\0"[..]), (0x1010, b"two\0")] {
            program.memory.write_bytes(address, text).unwrap();
            listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, address); // LB_ADDSTRING
        }
        let height = listbox_proc(&ctx, &mut program, 0x30, 0x01A1, 0, 0); // LB_GETITEMHEIGHT
        listbox_proc(&ctx, &mut program, 0x30, 0x0198, 1, 0x2000); // LB_GETITEMRECT
        let rect: Vec<i32> = (0..4).map(|i| program.memory.read_u32(0x2000 + i * 4).unwrap() as i32).collect();
        (program.measured, height, rect)
    };
    let asked = (90, [ODT_LISTBOX, 90, 0, 0, 16, 0]);
    assert_eq!(made(LBS_OWNERDRAWFIXED, 18), (vec![asked], 18, vec![0, 18, 150, 36]));
    assert_eq!(made(LBS_OWNERDRAWFIXED, 0), (vec![asked], 16, vec![0, 16, 150, 32]), "left alone");
    assert_eq!(made(0, 18), (vec![], 16, vec![0, 16, 150, 32]), "not owner-drawn");
    assert_eq!(made(LBS_OWNERDRAWFIXED | LBS_COMBOBOX, 18).0, vec![], "a combo box's list");
    // #1008 (bars985.c, run 50504366329; #997 made it so): an
    // LBS_OWNERDRAWVARIABLE list asks nothing as it is made and asks
    // for each item as it is added (item 0, then 1, height 16; its
    // width and data are whatever the caller had there), keeping each
    // answer: "LB_GETITEMHEIGHT 0: 18; LB_GETITEMRECT 1: 0 18 148 36".
    let (asked, height, rect) = made(LBS_OWNERDRAWVARIABLE, 18);
    assert_eq!(asked.iter().map(|(w, f)| (*w, f[0], f[1], f[2], f[4])).collect::<Vec<_>>(), [(90, ODT_LISTBOX, 90, 0, 16), (90, ODT_LISTBOX, 90, 1, 16)]);
    assert_eq!((height, rect), (18, vec![0, 18, 150, 36]));
}

#[test]
fn an_owner_drawn_list_box_has_its_parent_draw_each_item_that_shows() {
    // WinForms' ListBox with DrawMode.OwnerDrawFixed and ItemHeight 20
    // (LB_SETITEMHEIGHT): a WM_DRAWITEM for each item, in its row, with
    // its state and data; the list draws no text of its own (#171).
    let ctx = ApiContext::default();
    let mut program = DrawItems::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd: 0x30,
        parent: 0x20,
        id: 7,
        class: "ListBox".into(),
        style: WS_CHILD | LBS_OWNERDRAWFIXED | 0x40, // LBS_HASSTRINGS
        width: 100,
        height: 50,
        visible: true,
        ..Default::default()
    });
    listbox_proc(&ctx, &mut program, 0x30, WM_CREATE, 0, 0);
    assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x0188, 0, 0), u32::MAX, "LB_GETCURSEL: a new list has no selection");
    assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x01A1, 0, 0), 16, "no font: the System font's cell (#549)");
    assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x01A0, 0, 20), 0, "LB_SETITEMHEIGHT");
    assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x01A1, 0, 0), 20);
    for (address, text) in [(0x1000, &b"Red\0"[..]), (0x1010, b"Green\0"), (0x1020, b"Blue\0")] {
        program.memory.write_bytes(address, text).unwrap();
        listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, address); // LB_ADDSTRING
    }
    listbox_proc(&ctx, &mut program, 0x30, 0x019A, 1, 0x55); // LB_SETITEMDATA
    listbox_proc(&ctx, &mut program, 0x30, 0x0186, 1, 0); // LB_SETCURSEL
    ctx.shared.borrow_mut().gui.focus_hwnd = 0x30;
    let window = ctx.shared.borrow().gui.window(0x30).cloned().unwrap();
    listbox_paint_owner_drawn(&ctx, &mut program, &window, 0x1234);
    // 50 pixels show the first three rows (the third in part).
    assert_eq!(
        program.drawn,
        [
            ([ODT_LISTBOX, 7, 0, ODA_DRAWENTIRE, 0], (0, 0, 100, 20), 0),
            ([ODT_LISTBOX, 7, 1, ODA_DRAWENTIRE, ODS_SELECTED | ODS_FOCUS], (0, 20, 100, 40), 0x55),
            ([ODT_LISTBOX, 7, 2, ODA_DRAWENTIRE, 0], (0, 40, 100, 60), 0),
        ]
    );
    // A click in the second row of 20 pixels picks the second item.
    listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0, 25 << 16 | 5);
    assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x0188, 0, 0), 1);
}

/// LBS_EXTENDEDSEL (#740: the file dialog's list with
/// OFN_ALLOWMULTISELECT): a click selects one item, Ctrl+click adds
/// or removes one, Shift+click the items from the anchor; LB_SETSEL,
/// LB_GETSEL, LB_GETSELCOUNT, LB_GETSELITEMS and LB_SELITEMRANGE(EX)
/// as Windows has them. LBS_MULTIPLESEL: a click toggles. Items
/// inserted or deleted keep the selection on the same items.
#[test]
fn a_list_box_selects_several_items_with_ctrl_and_shift() {
    let ctx = ApiContext::default();
    let mut program = DrawItems::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd: 0x30,
        parent: 0x20,
        class: "ListBox".into(),
        style: WS_CHILD | LBS_EXTENDEDSEL | 0x40,
        width: 100,
        height: 200,
        visible: true,
        ..Default::default()
    });
    listbox_proc(&ctx, &mut program, 0x30, WM_CREATE, 0, 0);
    listbox_proc(&ctx, &mut program, 0x30, 0x01A0, 0, 20);
    for (i, text) in [&b"a\0"[..], b"b\0", b"c\0", b"d\0", b"e\0"].iter().enumerate() {
        program.memory.write_bytes(0x1000 + i as u32 * 16, text).unwrap();
        listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, 0x1000 + i as u32 * 16);
    }
    let row = |i: u32| (i * 20 + 5) << 16 | 5;
    let selected = |program: &mut DrawItems| {
        let count = listbox_proc(&ctx, program, 0x30, 0x0190, 0, 0);
        let got = listbox_proc(&ctx, program, 0x30, 0x0191, 10, 0x2000);
        assert_eq!(count, got);
        (0..got).map(|i| program.memory.read_u32(0x2000 + i * 4).unwrap()).collect::<Vec<u32>>()
    };
    listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0, row(1));
    assert_eq!(selected(&mut program), [1]);
    listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0x8, row(3)); // MK_CONTROL
    assert_eq!(selected(&mut program), [1, 3]);
    listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0x4, row(4)); // MK_SHIFT: from the anchor (3)
    assert_eq!(selected(&mut program), [3, 4]);
    listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0x8, row(4));
    assert_eq!(selected(&mut program), [3]);
    assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x0187, 3, 0), 1, "LB_GETSEL");
    assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x019F, 0, 0), 4, "LB_GETCARETINDEX: the last clicked");
    listbox_proc(&ctx, &mut program, 0x30, 0x0185, 1, u32::MAX); // LB_SETSEL every item
    assert_eq!(selected(&mut program), [0, 1, 2, 3, 4]);
    listbox_proc(&ctx, &mut program, 0x30, 0x019B, 0, 3 << 16 | 1); // LB_SELITEMRANGE off 1..=3
    assert_eq!(selected(&mut program), [0, 4]);
    listbox_proc(&ctx, &mut program, 0x30, 0x0183, 2, 1); // LB_SELITEMRANGEEX backwards: off
    listbox_proc(&ctx, &mut program, 0x30, 0x0183, 1, 2); // on
    assert_eq!(selected(&mut program), [0, 1, 2, 4]);
    listbox_proc(&ctx, &mut program, 0x30, 0x0182, 1, 0); // LB_DELETESTRING b
    assert_eq!(selected(&mut program), [0, 1, 3], "c and e moved up");
    program.memory.write_bytes(0x1100, b"z\0").unwrap();
    listbox_proc(&ctx, &mut program, 0x30, 0x0181, 0, 0x1100); // LB_INSERTSTRING at 0
    assert_eq!(selected(&mut program), [1, 2, 4]);
    listbox_proc(&ctx, &mut program, 0x30, 0x0184, 0, 0); // LB_RESETCONTENT
    assert_eq!(selected(&mut program), Vec::<u32>::new());

    // LBS_MULTIPLESEL: each click toggles its item.
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(0x30) {
        w.style = WS_CHILD | LBS_MULTIPLESEL | 0x40;
    }
    for (i, text) in [&b"a\0"[..], b"b\0", b"c\0"].iter().enumerate() {
        program.memory.write_bytes(0x1000 + i as u32 * 16, text).unwrap();
        listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, 0x1000 + i as u32 * 16);
    }
    for i in [0, 2, 0] {
        listbox_proc(&ctx, &mut program, 0x30, WM_LBUTTONDOWN, 0, row(i));
    }
    assert_eq!(selected(&mut program), [2]);
    // A list of one selection has none of these.
    if let Some(w) = ctx.shared.borrow_mut().gui.window_mut(0x30) {
        w.style = WS_CHILD | 0x40;
    }
    assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x0191, 10, 0x2000), u32::MAX);
}

#[test]
fn a_list_box_shows_its_scroll_bar_only_while_its_items_do_not_fit() {
    // Windows hides a list box's WS_VSCROLL bar while every item shows
    // (WinForms makes every ListBox with WS_VSCROLL, #171);
    // LBS_DISABLENOSCROLL keeps it.
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, visible: true, width: 500, height: 400, ..Default::default() });
    for (hwnd, style) in [(0x30, 0), (0x31, LBS_DISABLENOSCROLL)] {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
            hwnd,
            parent: 0x20,
            class: "ListBox".into(),
            style: WS_CHILD | user::WS_VSCROLL | 0x40 | style,
            width: 100,
            // Three rows of the System font's 16 pixels (no font, #549).
            height: 3 * 16,
            visible: true,
            ..Default::default()
        });
        listbox_proc(&ctx, &mut memory, hwnd, WM_CREATE, 0, 0);
    }
    let shows = |ctx: &ApiContext, hwnd: u32| ctx.shared.borrow().gui.window(hwnd).unwrap().style & user::WS_VSCROLL != 0;
    assert!(!shows(&ctx, 0x30), "no items: no bar");
    assert!(shows(&ctx, 0x31), "LBS_DISABLENOSCROLL");
    memory.write_bytes(0x1000, b"item\0").unwrap();
    for _ in 0..3 {
        listbox_proc(&ctx, &mut memory, 0x30, 0x0180, 0, 0x1000);
    }
    assert!(!shows(&ctx, 0x30), "three items fit");
    listbox_proc(&ctx, &mut memory, 0x30, 0x0180, 0, 0x1000);
    assert!(shows(&ctx, 0x30), "a fourth does not");
    assert_eq!(ctx.shared.borrow().gui.window(0x30).unwrap().scroll[1].1, 3, "the bar's range: the items");
    listbox_proc(&ctx, &mut memory, 0x30, 0x0184, 0, 0); // LB_RESETCONTENT
    assert!(!shows(&ctx, 0x30));
}

/// #700: a sorted list box (LBS_SORT) puts each LB_ADDSTRING where
/// Windows' does, in CompareStringW(NORM_IGNORECASE)'s order: symbols
/// before letters, "a" before "B", an accented letter beside its
/// letter, hyphens counting last; after the items equal to it.
#[test]
fn a_sorted_list_box_sorts_as_compare_string() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, class: "ListBox".into(), style: WS_CHILD | 0x2 | 0x40, width: 100, height: 100, visible: true, ..Default::default() });
    let added: [&[u8]; 11] = [b"file2", b"B", b"\xC9cole", b"_a", b"co-op", b"a", b"coop", b"file10", b"Ecole", b"egg", b"A"];
    for text in added {
        memory.write_bytes(0x1000, &[text, b"\0"].concat()).unwrap();
        listbox_proc(&ctx, &mut memory, 0x30, 0x0180, 0, 0x1000); // LB_ADDSTRING
    }
    let items: Vec<Vec<u8>> = ctx.shared.borrow().gui.window(0x30).unwrap().control.items.iter().map(|(t, _, _)| t.clone()).collect();
    let expected: [&[u8]; 11] = [b"_a", b"a", b"A", b"B", b"coop", b"co-op", b"Ecole", b"\xC9cole", b"egg", b"file10", b"file2"];
    assert_eq!(items, expected.map(<[u8]>::to_vec));
}

/// #1539: a notch of the wheel over a list box scrolls the lines
/// SPI_GETWHEELSCROLLLINES says (three), a page for WHEEL_PAGESCROLL,
/// none for 0, never more than the rows shown; a combo box's list is
/// left to its combo.
#[test]
fn the_wheel_scrolls_a_list_box_the_lines_the_setting_says() {
    let ctx = ApiContext::default();
    let mut program = DrawItems::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd: 0x30,
        class: "ListBox".into(),
        style: WS_CHILD | 0x40 | 0x0010_0000, // LBS_HASSTRINGS
        width: 150,
        height: 6 * 16 + 2,
        visible: true,
        ..Default::default()
    });
    listbox_proc(&ctx, &mut program, 0x30, WM_CREATE, 0, 0);
    program.memory.write_bytes(0x1000, b"item\0").unwrap();
    for _ in 0..50 {
        listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, 0x1000);
    }
    let shown = ctx.shared.borrow().gui.window(0x30).map(|w| super::list_box::lb_rows_shown(w)).unwrap();
    assert!(shown >= 5, "{shown} rows");
    let set = |value: Option<u32>| ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::user::KeptParameters>().wheel_lines = value;
    let top_after = |program: &mut DrawItems, delta: i16| {
        listbox_proc(&ctx, program, 0x30, 0x0197, 20, 0);
        listbox_proc(&ctx, program, 0x30, 0x020A, u32::from(delta as u16) << 16, 0);
        listbox_proc(&ctx, program, 0x30, 0x018E, 0, 0) as i32
    };
    for (setting, down, up) in [(None, 23, 17), (Some(1), 21, 19), (Some(5), 25, 15), (Some(u32::MAX), 20 + shown, 20 - shown), (Some(1000), 20 + shown, 20 - shown), (Some(0), 20, 20)] {
        set(setting);
        assert_eq!(top_after(&mut program, -120), down, "{setting:?} down");
        assert_eq!(top_after(&mut program, 120), up, "{setting:?} up");
    }
    // Half notches add up.
    set(None);
    listbox_proc(&ctx, &mut program, 0x30, 0x0197, 20, 0);
    for expect in [20, 21, 21, 22] {
        listbox_proc(&ctx, &mut program, 0x30, 0x020A, u32::from((-20i16) as u16) << 16, 0);
        assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x018E, 0, 0), expect);
    }
}

/// A list box of `style` (with WS_CHILD) under a program window, made.
fn list_of(style: u32) -> (ApiContext, DrawItems) {
    let ctx = ApiContext::default();
    let mut program = DrawItems::default();
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd: 0x30,
        parent: 0x20,
        id: 7,
        class: "ListBox".into(),
        style: WS_CHILD | style,
        width: 200,
        height: 100,
        visible: true,
        ..Default::default()
    });
    listbox_proc(&ctx, &mut program, 0x30, WM_CREATE, 0, 0);
    (ctx, program)
}

/// #1943: LB_SETCOUNT as Windows Server 2025 and 2022 answer it
/// (scripts/windows-oracle/lbnodata1943.c, run 51596956624): an
/// LBS_NODATA | LBS_OWNERDRAWFIXED list takes the count ("setcount-single
/// 4 -> 0 count=4"), draws that many items with no data, and loses a
/// selection past a smaller count ("getcursel after 2 -> -1"); every
/// other list answers LB_ERR with ERROR_SETCOUNT_ON_BAD_LB (1433) and
/// keeps what it has. Total Commander's file panels (style 0x2159, with
/// LBS_HASSTRINGS) are such a list: the call fails, and it adds its
/// items one by one ("addstring -> 0 count=1").
#[test]
fn only_a_list_without_data_takes_a_count() {
    let set_count = |ctx: &ApiContext, program: &mut DrawItems, n: u32| listbox_proc(ctx, program, 0x30, 0x01A7, n, 0);
    let count = |ctx: &ApiContext, program: &mut DrawItems| listbox_proc(ctx, program, 0x30, 0x018B, 0, 0);
    // LBS_NODATA | OWNERDRAWFIXED | NOTIFY.
    let (ctx, mut program) = list_of(0x2011);
    assert_eq!((set_count(&ctx, &mut program, 4), count(&ctx, &mut program)), (0, 4));
    assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x0186, 2, 0), 2, "LB_SETCURSEL");
    program.drawn.clear();
    let window = ctx.shared.borrow().gui.window(0x30).cloned().unwrap();
    listbox_paint_owner_drawn(&ctx, &mut program, &window, 0x1234);
    let rows: Vec<_> = program.drawn.iter().map(|(f, rect, data)| (f[2], f[3], f[4], *rect, *data)).collect();
    assert_eq!(
        rows,
        [(0, 1, 0, (0, 0, 200, 16), 0), (1, 1, 0, (0, 16, 200, 32), 0), (2, 1, 1, (0, 32, 200, 48), 0), (3, 1, 0, (0, 48, 200, 64), 0)],
        "draw-single"
    );
    assert_eq!((set_count(&ctx, &mut program, 2), count(&ctx, &mut program)), (0, 2));
    assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x0188, 0, 0), u32::MAX, "the selection went with item 2");
    // Total Commander's style, and the others Windows refuses.
    for style in [0x2159, 0x1, 0x10, 0x50, 0x2000, 0x2012, 0x2020] {
        let (ctx, mut program) = list_of(style);
        ctx.shared.borrow_mut().last_error = 0;
        assert_eq!(set_count(&ctx, &mut program, 3), u32::MAX, "style {style:#x}");
        assert_eq!((count(&ctx, &mut program), ctx.shared.borrow().last_error), (0, 1433), "style {style:#x}");
    }
    let (ctx, mut program) = list_of(0x2159);
    program.memory.write_bytes(0x1000, b"x\0").unwrap();
    assert_eq!(listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, 0x1000), 0, "LB_ADDSTRING");
    assert_eq!(set_count(&ctx, &mut program, 100), u32::MAX);
    assert_eq!(count(&ctx, &mut program), 1, "kept");
}

/// A program whose window procedure notes each WM_DRAWITEM's hDC and
/// rcItem, in the DRAWITEMSTRUCT of its pointer size.
#[derive(Default)]
struct DrawDcs {
    memory: Sparse,
    x64: bool,
    drawn: Vec<(u32, u32, (i32, i32, i32, i32))>,
    /// Each WM_DRAWITEM's itemID, itemAction and itemState.
    states: Vec<(u32, u32, u32)>,
    /// The notification code of each WM_COMMAND.
    notes: Vec<u32>,
}

impl GuestMemory for DrawDcs {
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
        if self.x64 { 8 } else { 4 }
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        assert_eq!(func, PROGRAM_PROC);
        if args[1] == 0x002B {
            let d = self.memory.read_bytes(args[3], 64).unwrap();
            let at = |i: usize| u32::from_le_bytes(d[i..i + 4].try_into().unwrap());
            let (dc, rect) = if self.x64 { (32, 40) } else { (24, 28) };
            self.drawn.push((at(8), at(dc), (at(rect) as i32, at(rect + 4) as i32, at(rect + 8) as i32, at(rect + 12) as i32)));
            self.states.push((at(8), at(12), at(16)));
            return Some(1);
        }
        if args[1] == WM_COMMAND {
            self.notes.push(args[2] >> 16);
        }
        Some(0)
    }
}

/// #1957, as Windows Server 2025 and 2022 (x86 and x64) do
/// (`scripts/windows-oracle/zorder1957.c`, run 51632648176; "paint-item
/// item=0 same-dc=1 clip-kind=2 clip=(0,0,200,20)" in
/// `user/testdata/zorder1957-windows.txt`): an owner-drawn list sent
/// WM_PAINT with a memory DC gives WM_DRAWITEM that very DC, its clip
/// box the clip region selected in it, and leaves its window's update
/// region alone. Total Commander's panels paint so (Lazarus' double
/// buffering) and skip an item outside GetClipBox of the DC they are
/// given: OTW gave them the window's own DC, clipped away, and they drew
/// no row. In a 32-bit and a 64-bit program.
#[test]
fn an_owner_drawn_list_painted_into_a_dc_hands_that_dc_to_its_items() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut program = DrawDcs { x64, ..Default::default() };
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 500, height: 400, ..Default::default() });
        // LBS_OWNERDRAWFIXED | LBS_NOINTEGRALHEIGHT, items with data.
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, parent: 0x20, id: 7, class: "ListBox".into(), style: WS_CHILD | 0x0110, x: 5, y: 10, width: 200, height: 100, visible: true, ..Default::default() });
        listbox_proc(&ctx, &mut program, 0x30, WM_CREATE, 0, 0);
        listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, 1);
        listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, 2);
        let gdi = |program: &mut DrawDcs, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, program, "GDI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), args, 0).unwrap().value;
        for clipped in [false, true] {
            let dc = gdi(&mut program, "CreateCompatibleDC", &[0]);
            let bitmap = gdi(&mut program, "CreateBitmap", &[200, 100, 1, 32, 0]);
            gdi(&mut program, "SelectObject", &[dc, bitmap]);
            if clipped {
                let rgn = gdi(&mut program, "CreateRectRgn", &[0, 0, 200, 20]);
                gdi(&mut program, "SelectClipRgn", &[dc, rgn]);
            }
            let left = crate::win32::gfx::Region::from_rect(crate::win32::gfx::Rect::new(0, 0, 10, 10));
            ctx.shared.borrow_mut().gui.window_mut(0x30).unwrap().update = left.clone();
            program.drawn.clear();
            listbox_proc(&ctx, &mut program, 0x30, WM_PAINT, dc, 0);
            assert_eq!(program.drawn, [(0, dc, (0, 0, 200, 16)), (1, dc, (0, 16, 200, 32))], "x64 {x64} clipped {clipped}: the DC given, same-dc=1");
            gdi(&mut program, "GetClipBox", &[dc, 0x900]);
            let box_ = program.memory.read_bytes(0x900, 16).unwrap();
            let at = |i: usize| i32::from_le_bytes(box_[i * 4..i * 4 + 4].try_into().unwrap());
            assert_eq!((at(0), at(1), at(2), at(3)), if clipped { (0, 0, 200, 20) } else { (0, 0, 200, 100) }, "x64 {x64} clipped {clipped}: clip box");
            assert!(ctx.shared.borrow().gui.window(0x30).unwrap().update == left, "x64 {x64}: the window's update region kept");
        }
    }
}

/// What Windows printed (`scripts/windows-oracle/lbkeys1957.c`, run
/// 51641431406, and with the messages after it, run 51652069868: Server
/// 2025 and 2022, x86 and x64, the same output).
const LBKEYS_WINDOWS: &str = include_str!("testdata/lbkeys1957-windows.txt");

/// The `key-` lines of the list `name` in [`LBKEYS_WINDOWS`] (`msg`: the
/// `key-msg-` ones after the messages, else the others).
fn windows_keys(name: &str, msg: bool) -> Vec<String> {
    let start = format!("list {name} ");
    LBKEYS_WINDOWS
        .lines()
        .skip_while(|l| !l.starts_with(&start))
        .skip(1)
        .take_while(|l| !l.starts_with("list ") && *l != "done")
        .filter(|l| l.starts_with("key-") && l.starts_with("key-msg-") == msg)
        .map(str::to_string)
        .collect()
}

/// #1957, as Windows does (`lbkeys1957.c`, run 51641431406): in an
/// LBS_MULTIPLESEL list the arrows, Home, End and Page Down move the
/// caret alone (LB_GETCURSEL says it), the space toggles the caret's
/// item, each tells the parent LBN_SELCHANGE, and the list scrolls to
/// the caret; repainted, each item is drawn selected or not
/// (ODA_DRAWENTIRE) and then the caret's focus alone (ODA_FOCUS, with
/// ODS_FOCUS) while the list has the focus. Total Commander's file panels
/// (style 0x2159, class LCLListBox made from LISTBOX) are such lists:
/// OTW selected the caret's file as the arrows moved, and the panel drew
/// it as a marked (red) file. In a 32-bit and a 64-bit program.
#[test]
fn the_keys_move_a_multiple_selection_lists_caret_without_selecting() {
    for x64 in [false, true] {
        for (name, style, class) in [("multiple", 0x0119u32, "ListBox"), ("totalcmd", 0x2159, "LCLListBox")] {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            let mut program = DrawDcs { x64, ..Default::default() };
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x20, wndproc: PROGRAM_PROC, visible: true, width: 400, height: 300, ..Default::default() });
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x30, parent: 0x20, id: 5, class: class.into(), style: WS_CHILD | style, x: 10, y: 10, width: 200, height: 60, visible: true, ..Default::default() });
            listbox_proc(&ctx, &mut program, 0x30, WM_CREATE, 0, 0);
            program.memory.write_bytes(0x1000, b"x\0").unwrap();
            for i in 0..5u32 {
                if style & 0x40 != 0 {
                    listbox_proc(&ctx, &mut program, 0x30, 0x0181, i, 0x1000);
                } else {
                    listbox_proc(&ctx, &mut program, 0x30, 0x0180, 0, i + 1);
                }
            }
            ctx.shared.borrow_mut().gui.focus_hwnd = 0x30;
            let state = |program: &mut DrawDcs, what: &str| {
                let lb = |program: &mut DrawDcs, msg: u32, w: u32| listbox_proc(&ctx, program, 0x30, msg, w, 0) as i32;
                let sel: String = (0..5).map(|i| if lb(program, 0x0187, i) > 0 { '1' } else { '0' }).collect();
                let notes: String = program.notes.drain(..).map(|n| format!(" {n}")).collect();
                format!("key-{what} caret={} cursel={} sel={sel} selcount={} top={} notes=[{notes}]", lb(program, 0x019F, 0), lb(program, 0x0188, 0), lb(program, 0x0190, 0), lb(program, 0x018E, 0))
            };
            let mut seen = vec![state(&mut program, "start")];
            let (mut at_once, mut repaints) = (Vec::new(), Vec::new());
            let repaint = |program: &mut DrawDcs| {
                program.states.clear();
                let window = ctx.shared.borrow().gui.window(0x30).cloned().unwrap();
                listbox_paint_owner_drawn(&ctx, program, &window, 0x1234);
                std::mem::take(&mut program.states)
            };
            for (vk, what) in [(0x28, "down"), (0x28, "down2"), (0x20, "space"), (0x28, "down3"), (0x26, "up"), (0x23, "end"), (0x24, "home"), (0x22, "pagedown")] {
                program.states.clear();
                listbox_proc(&ctx, &mut program, 0x30, WM_KEYDOWN, vk, 1);
                at_once.push(std::mem::take(&mut program.states));
                seen.push(state(&mut program, what));
                repaints.push(repaint(&mut program));
            }
            listbox_proc(&ctx, &mut program, 0x30, 0x0185, 0, u32::MAX);
            listbox_proc(&ctx, &mut program, 0x30, 0x019E, 2, 0);
            seen.push(state(&mut program, "setcaret2"));
            assert_eq!(seen, windows_keys(name, false), "{name} x64 {x64}");
            // A move that does not scroll draws the focus off and on at
            // once ("draw item=0 action=0x4 state=0", "draw item=1
            // action=0x4 state=0x10"); Windows then draws the new item's
            // twice more, left out.
            assert_eq!(at_once[0], [(0, 4, 0), (1, 4, 0x10)], "{name} x64 {x64}: Down");
            assert_eq!(at_once[4], [(3, 4, 0), (2, 4, 0x11)], "{name} x64 {x64}: Up onto the selected item");
            // A repaint: the caret's focus off, each item, the focus on;
            // after the space ("draw item=2 action=0x4 state=0x1", "draw
            // item=0 action=0x1 state=0" ... "draw item=2 action=0x4
            // state=0x11"), and after the third Down, scrolled to item 1.
            assert_eq!(repaints[2], [(2, 4, 1), (0, 1, 0), (1, 1, 0), (2, 1, 1), (3, 1, 0), (2, 4, 0x11)], "{name} x64 {x64}");
            assert_eq!(repaints[3], [(3, 4, 0), (1, 1, 0), (2, 1, 1), (3, 1, 0), (4, 1, 0), (3, 4, 0x10)], "{name} x64 {x64}");
            // Total Commander's Insert: LB_SETSEL(TRUE) takes the caret to
            // the item, the focus drawn off where it was ("msgdraw-setsel-2"
            // "draw item=2 action=0x4 state=0", from the caret 2;
            // "msgdraw-setsel-4" "draw item=3 action=0x4 state=0");
            // LB_SETCARETINDEX scrolls to the caret; LB_SETSEL(FALSE)
            // leaves it (run 51652069868).
            let mut msg_seen = Vec::new();
            for (msg, w, l, what, off) in [(0x0185, 1, 2, "setsel-2", Some(2)), (0x019E, 3, 0, "setcaret-3", None), (0x0185, 1, 4, "setsel-4", Some(3)), (0x0185, 0, 2, "unsel-2", None), (0x019E, 0, 0, "setcaret-0", None)] {
                program.states.clear();
                listbox_proc(&ctx, &mut program, 0x30, msg, w, l);
                if let Some(off) = off {
                    assert_eq!(program.states, [(off, 4, 0)], "{name} x64 {x64}: {what}");
                }
                msg_seen.push(state(&mut program, &format!("msg-{what}")));
            }
            assert_eq!(msg_seen, windows_keys(name, true), "{name} x64 {x64}");
            // Without the focus: no focus drawn ("unfocused").
            ctx.shared.borrow_mut().gui.focus_hwnd = 0x20;
            program.states.clear();
            let window = ctx.shared.borrow().gui.window(0x30).cloned().unwrap();
            listbox_paint_owner_drawn(&ctx, &mut program, &window, 0x1234);
            assert!(program.states.iter().all(|&(_, action, state)| action == 1 && state & 0x10 == 0), "{name} x64 {x64}: {:?}", program.states);
        }
    }
}
