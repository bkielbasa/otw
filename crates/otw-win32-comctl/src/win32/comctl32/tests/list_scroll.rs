#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── The list view's header notifications (#636) ──

/// #636: the header's notifications a list hands on to its parent
/// and those it keeps, as Windows' list does (Wine's listview test
/// test_header_notification2): HDN_ITEMCHANGING, ITEMCHANGED,
/// ITEMCLICK, TRACK, ENDTRACK, ENDDRAG, FILTERCHANGE go on;
/// BEGINTRACK, ITEMDBLCLICK, BEGINFILTEREDIT, ENDFILTEREDIT,
/// ITEMKEYDOWN and ITEMSTATEICONCLICK do not; BEGINDRAG is refused
/// (1) without LVS_EX_HEADERDRAGDROP. Both layouts.
#[test]
fn a_list_hands_on_some_header_notifications() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["One"]);
        let header = header_of(&ctx, list);
        program.take();
        let block = 0x7_7E00;
        let notify = |program: &mut Program, code: u32| {
            program.write_bytes(block, &vec![0; 64]).unwrap();
            let view = crate::win32::x64::View::new(program, &NMHEADER, block);
            view.set(program, 0, header);
            view.set(program, 2, code);
            header_notification(&ctx, program, list, u64::from(block))
        };
        for code in [HDN_ITEMCHANGINGW, HDN_ITEMCHANGEDW, HDN_TRACKW, HDN_ENDTRACKW, HDN_ENDDRAG, HDN_FILTERCHANGE] {
            notify(&mut program, code);
            let seen: Vec<i32> = program.take().iter().map(|s| s.0).collect();
            assert_eq!(seen, vec![ansi_code(code) as i32], "{ptr_size}: {}", code as i32);
        }
        notify(&mut program, HDN_ITEMCLICKW);
        assert_eq!(program.take().iter().map(|s| s.0).collect::<Vec<_>>(), vec![-108, -302], "{ptr_size}: LVN_COLUMNCLICK, then it");
        for code in [HDN_BEGINTRACKW, HDN_ITEMDBLCLICKW, HDN_BEGINFILTEREDIT, HDN_ENDFILTEREDIT, HDN_ITEMKEYDOWN, HDN_ITEMSTATEICONCLICK] {
            assert_eq!(notify(&mut program, code), 0);
            assert_eq!(program.take(), vec![], "{ptr_size}: {} kept", code as i32);
        }
        assert_eq!(notify(&mut program, HDN_BEGINDRAG), 1, "{ptr_size}");
        assert_eq!(program.take(), vec![]);
    }
}

/// #636: with LVS_EX_CHECKBOXES a click on the first column's header
/// checkbox (HDF_CHECKBOX) ticks every row (LVN_ITEMCHANGED each) and
/// the checkbox (HDF_CHECKED, its HDN_ITEMCHANGING and ITEMCHANGED
/// handed on); again, unticks them all. Without LVS_EX_CHECKBOXES
/// nothing changes. Both layouts.
#[test]
fn a_lists_header_checkbox_ticks_every_row() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["One", "Two"]);
        let header = header_of(&ctx, list);
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style |= HDS_CHECKBOXES;
        with_header(&ctx, header, |hd| hd.items[0].fmt |= HDF_CHECKBOX);
        let h = ListFont::of(&ctx, list).header_height();
        let check = checkbox_rect(crate::win32::gfx::Rect::new(0, 0, 100, h));
        let (cx, cy) = (check.left + 6, check.top + 6);
        let states = |program: &mut Program| (0..2).map(|i| listview_proc(&ctx, program, list, 0x102C, i, LVIS_STATEIMAGEMASK)).collect::<Vec<_>>();
        program.take();
        send(&ctx, &mut program, header, 0x0201, 0, at(cx, cy));
        assert_eq!(with_header(&ctx, header, |hd| hd.items[0].fmt) & HDF_CHECKED, 0, "{ptr_size}: no LVS_EX_CHECKBOXES");
        assert_eq!(program.take(), vec![]);
        listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES);
        program.seen.clear();
        send(&ctx, &mut program, header, 0x0201, 0, at(cx, cy));
        assert_eq!(states(&mut program), vec![0x2000, 0x2000], "{ptr_size}: ticked");
        assert_eq!(with_header(&ctx, header, |hd| hd.items[0].fmt) & HDF_CHECKED, HDF_CHECKED);
        let changed: Vec<i32> = program.seen.iter().filter(|s| s.0 == LVN_ITEMCHANGED as i32).map(|s| s.1).collect();
        assert_eq!(changed, vec![0, 1], "{ptr_size}");
        let fmt = (HDF_STRING | HDF_CHECKBOX | HDF_CHECKED) as i32;
        assert_eq!(program.take(), vec![Seen(-300, 0, fmt, None), Seen(-301, 0, fmt, None)], "{ptr_size}");
        send(&ctx, &mut program, header, 0x0201, 0, at(cx, cy));
        assert_eq!(states(&mut program), vec![0x1000, 0x1000], "{ptr_size}: unticked");
        assert_eq!(with_header(&ctx, header, |hd| hd.items[0].fmt) & HDF_CHECKED, 0);
    }
}

/// #881 (Windows Server 2022 and 2025, windows-oracle run 50393678413
/// of scripts/windows-oracle/frame883.c): a report list view's scroll
/// bars are its window's own. 150 x 100 with WS_EX_CLIENTEDGE and a
/// column 100 wide, Windows fits 4 rows of 16 under a header of 19:
/// with 4 rows the style is 50000001 and the client 146 x 96, with 5
/// 50200001 and 129 x 96, SB_VERT 0..4 page 4; a column 300 wide adds
/// WS_HSCROLL (client 129 x 79, SB_HORZ 0..299 page 129, a line 6
/// pixels, a page 129), 130 wide too and 129 wide not; no rows, no
/// bar; LVS_NOSCROLL, never; WS_VSCROLL | WS_HSCROLL it was made with
/// go while nothing needs them.
#[test]
fn a_report_lists_scroll_bars_are_its_windows_own() {
    const ORACLE: &str = include_str!("../../../../../otw-win32-core/src/win32/testdata/frame883-windows.txt");
    for line in [
        "  4 rows: style 50000001, client 146 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..3 page 4 pos 0, bar 0 x 0 thumb 0..0 state 8000\n",
        "  5 rows: style 50200001, client 129 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..4 page 4 pos 0, bar 17 x 96 thumb 17..67 state 0\n",
        "  after SB_LINEDOWN: style 50200001, client 129 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 4 pos 1,",
        "  after SB_PAGEDOWN: style 50200001, client 129 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 4 pos 5,",
        "  after SB_BOTTOM: style 50200001, client 129 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..29 page 4 pos 26,",
        "  column 300 wide: style 50300001, client 129 x 79 at 2,2; SB_HORZ 1: 0..299 page 129 pos 0, bar 129 x 17 thumb 17..58 state 0; SB_VERT 1: 0..29 page 3 pos 0,",
        "  after SB_LINERIGHT: style 50300001, client 129 x 79 at 2,2; SB_HORZ 1: 0..299 page 129 pos 6,",
        "  after SB_PAGERIGHT: style 50300001, client 129 x 79 at 2,2; SB_HORZ 1: 0..299 page 129 pos 135,",
        "  column 129 wide: style 50200001, client 129 x 96 at 2,2; SB_HORZ 1: 0..128 page 129 pos 0, bar 0 x 0",
        "  column 130 wide: style 50300001, client 129 x 79 at 2,2; SB_HORZ 1: 0..129 page 129 pos 0, bar 129 x 17",
        "  no rows: style 50000001, client 146 x 96 at 2,2; SB_HORZ 1: 0..99 page 100 pos 0, bar 0 x 0 thumb 0..0 state 8000; SB_VERT 1: 0..0 page 1 pos 0, bar 0 x 0",
        "  LVS_NOSCROLL, 30 rows: style 50002001, client 146 x 96 at 2,2; SB_HORZ 0:",
        "  made with WS_VSCROLL | WS_HSCROLL, empty: style 50000001, client 146 x 96 at 2,2;",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let (ctx, mut program, _) = program_list(4, LVS_REPORT);
    let list_of = |program: &mut Program, style: u32| {
        let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | LVS_REPORT | style, ex_style: user::WS_EX_CLIENTEDGE, parent: PARENT, x: 10, y: 10, width: 150, height: 100, ..Default::default() };
        user::create_window(&ctx, program, params)
    };
    let list = list_of(&mut program, 0);
    let bars = |list: u32| ctx.shared.borrow().gui.window(list).unwrap().style & (user::WS_VSCROLL | user::WS_HSCROLL);
    let scroll = |list: u32, bar: usize| ctx.shared.borrow().gui.window(list).unwrap().scroll[bar];
    let rows = |program: &mut Program, list: u32, from: u32, to: u32| {
        for index in from..to {
            insert_item(&ctx, program, list, Some("row"), index, 0, 0);
        }
    };
    fill(&ctx, &mut program, list, &[("name", 100)], &[]);
    let (header, row) = (header_height(&ctx, list), row_height(&ctx, list));
    let fit = (96 - header) / row;
    assert_eq!((bars(list), client_size(&ctx, list)), (0, (146, 96)), "empty");
    assert_eq!((scroll(list, 1), scroll(list, 0)), ((0, 0, 0, 1), (0, 99, 0, 100)));
    // As many rows as fit: no bar. One more: the bar, outside the
    // client area, at once.
    rows(&mut program, list, 0, fit as u32);
    assert_eq!((bars(list), client_size(&ctx, list), scroll(list, 1)), (0, (146, 96), (0, fit - 1, 0, fit as u32)));
    rows(&mut program, list, fit as u32, fit as u32 + 1);
    assert_eq!((bars(list), client_size(&ctx, list), scroll(list, 1)), (user::WS_VSCROLL, (129, 96), (0, fit, 0, fit as u32)));
    rows(&mut program, list, fit as u32 + 1, 30);
    assert_eq!(scroll(list, 1), (0, 29, 0, fit as u32));
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1028, 0, 0), fit as u32, "LVM_GETCOUNTPERPAGE");
    // The bar is the window's: the hit test's, GetScrollBarInfo's,
    // and the header is as wide as the client area beside it.
    {
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(list).unwrap();
        assert_eq!(user::nc_hit_test(window, 150 - 2 - 8, 50), user::HTVSCROLL);
        assert_eq!(user::nc_hit_test(window, 2 + 128, 50), user::HTCLIENT);
        let header = shared.gui.window(header_of(&ctx, list)).unwrap();
        assert_eq!((header.x, header.width), (0, 129));
    }
    let info = 0x7_0000;
    program.write_u32(info, 60).unwrap();
    assert_eq!(crate::win32::dispatch_with_memory(&ctx, &mut program, "USER32.dll", &crate::kernel::pe::ImportName::ByName("GetScrollBarInfo".into()), &[list, 0xFFFF_FFFB, info], 0).unwrap().value, 1);
    let field = |program: &mut Program, at: u32| program.read_u32(info + at).unwrap() as i32;
    assert_eq!((field(&mut program, 12) - field(&mut program, 4), field(&mut program, 16) - field(&mut program, 8), field(&mut program, 20), field(&mut program, 32)), (17, 96, 17, 0), "17 x 96, its line button 17, there");
    // WM_VSCROLL scrolls by rows and pages; the position is the top row.
    let top = |program: &mut Program| listview_proc(&ctx, program, list, 0x1027, 0, 0) as i32;
    listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
    assert_eq!((top(&mut program), scroll(list, 1).2), (1, 1), "SB_LINEDOWN");
    listview_proc(&ctx, &mut program, list, 0x0115, 3, 0);
    assert_eq!((top(&mut program), scroll(list, 1).2), (1 + fit, 1 + fit), "SB_PAGEDOWN");
    listview_proc(&ctx, &mut program, list, 0x0115, 7, 0);
    assert_eq!((top(&mut program), scroll(list, 1).2), (30 - fit, 30 - fit), "SB_BOTTOM");
    listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
    assert_eq!(top(&mut program), 0, "SB_TOP");
    // A column wider than the client area: the horizontal bar, which
    // takes 17 pixels of the rows' room.
    listview_proc(&ctx, &mut program, list, 0x101E, 0, 300);
    assert_eq!((bars(list), client_size(&ctx, list)), (user::WS_VSCROLL | user::WS_HSCROLL, (129, 79)));
    assert_eq!((scroll(list, 0), scroll(list, 1)), ((0, 299, 0, 129), (0, 29, 0, ((79 - header) / row) as u32)));
    listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
    assert_eq!(scroll(list, 0).2, 6, "SB_LINERIGHT");
    listview_proc(&ctx, &mut program, list, 0x0114, 3, 0);
    assert_eq!(scroll(list, 0).2, 135, "SB_PAGERIGHT");
    // The rows and the header are that far to the left.
    let rect = 0x7_0100;
    program.write_u32(rect, 0).unwrap();
    listview_proc(&ctx, &mut program, list, 0x100E, 0, rect);
    assert_eq!((program.read_u32(rect).unwrap() as i32, program.read_u32(rect + 8).unwrap() as i32), (-135, 300 - 135), "LVM_GETITEMRECT");
    {
        let shared = ctx.shared.borrow();
        let header = shared.gui.window(header_of(&ctx, list)).unwrap();
        assert_eq!((header.x, header.width), (-135, 129 + 135));
    }
    listview_proc(&ctx, &mut program, list, 0x0114, 7, 0);
    assert_eq!(scroll(list, 0).2, 300 - 129, "SB_RIGHT: the last page");
    listview_proc(&ctx, &mut program, list, 0x101E, 0, 129);
    assert_eq!((bars(list), scroll(list, 0)), (user::WS_VSCROLL, (0, 128, 0, 129)), "as wide as the client: no bar, back at the left");
    listview_proc(&ctx, &mut program, list, 0x101E, 0, 130);
    assert_eq!((bars(list), scroll(list, 0)), (user::WS_VSCROLL | user::WS_HSCROLL, (0, 129, 0, 129)));
    listview_proc(&ctx, &mut program, list, 0x101E, 0, 100);
    // A taller window fits them all; no rows need no bar.
    user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 150, 4 + header + 30 * row, 0x14);
    assert_eq!((bars(list), client_size(&ctx, list).0), (0, 146), "made tall enough");
    user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 150, 100, 0x14);
    assert_eq!(bars(list), user::WS_VSCROLL);
    listview_proc(&ctx, &mut program, list, 0x1009, 0, 0);
    assert_eq!((bars(list), client_size(&ctx, list), scroll(list, 1)), (0, (146, 96), (0, 0, 0, 1)), "LVM_DELETEALLITEMS");
    // LVS_NOSCROLL: never a bar.
    let plain = list_of(&mut program, 0x2000);
    fill(&ctx, &mut program, plain, &[("name", 300)], &[]);
    rows(&mut program, plain, 0, 30);
    assert_eq!((bars(plain), client_size(&ctx, plain)), (0, (146, 96)));
    // The bars it was made with go while nothing needs them.
    let made = list_of(&mut program, user::WS_VSCROLL | user::WS_HSCROLL);
    assert_eq!((bars(made), client_size(&ctx, made)), (0, (146, 96)));
}

/// A list view 150 x 100 with WS_EX_CLIENTEDGE, as the Windows
/// measurements of #881 and #898 make them.
pub(super) fn small_list(ctx: &ApiContext, program: &mut Program, style: u32) -> u32 {
    let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | style, ex_style: user::WS_EX_CLIENTEDGE, parent: PARENT, x: 10, y: 10, width: 150, height: 100, ..Default::default() };
    user::create_window(ctx, program, params)
}

/// Its window's scroll bar styles, and a bar (0 across, 1 down).
pub(super) fn list_bars(ctx: &ApiContext, list: u32) -> u32 {
    ctx.shared.borrow().gui.window(list).unwrap().style & (user::WS_VSCROLL | user::WS_HSCROLL)
}

pub(super) fn list_bar(ctx: &ApiContext, list: u32, bar: usize) -> (i32, i32, i32, u32) {
    ctx.shared.borrow().gui.window(list).unwrap().scroll[bar]
}

/// How a list, small-icon or large-icon view lays its items out now.
fn icons_of(ctx: &ApiContext, list: u32) -> IconLayout {
    let view = view_of(ctx, list);
    let font = ListFont::of(ctx, list);
    let widest = [icon_widest(ctx, list, view, &font)];
    IconLayout::of(ctx, list, view, &font, &widest)
}

/// A notch of the wheel, down (-1) or up (1).
pub(super) fn wheel(ctx: &ApiContext, program: &mut Program, list: u32, notches: i16) {
    listview_proc(ctx, program, list, 0x020A, u32::from((notches * 120) as u16) << 16, 0);
}

/// The thumb of a list's bar dragged to `to`: what the tracker does
/// (`user::scroll_track`), the bar's track position set while it
/// sends SB_THUMBTRACK with it.
pub(super) fn drag_thumb(ctx: &ApiContext, program: &mut Program, list: u32, vertical: bool, to: i32) {
    ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll_track[vertical as usize] = Some(to);
    listview_proc(ctx, program, list, if vertical { 0x0115 } else { 0x0114 }, 5 | (to as u32) << 16, 0);
    ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll_track[vertical as usize] = None;
}

/// #898 (Windows Server 2022 and 2025, windows-oracle run
/// 50468784227 of scripts/windows-oracle/wrap897.c): a list view
/// (LVS_LIST) scrolls across, by columns, and its bar is its
/// window's. 150 x 100 with WS_EX_CLIENTEDGE and labels 96 wide,
/// Windows fits 4 rows of 16 above where the bar goes (so with 4
/// items too, which have no bar): 5 items make a second column and
/// the style 50100003, the client 146 x 79, SB_HORZ 0..1 page 1; 30
/// items 0..7. A line is a column, a page the columns that fit
/// whole; the thumb goes where the bar's track position says, not
/// the message; WM_VSCROLL goes as WM_HSCROLL; a notch of the wheel is a
/// column; LVM_ENSUREVISIBLE scrolls the least; LVM_SCROLL takes a
/// part of a column for a whole one; after the program's own
/// SetScrollInfo the list moves by what the bar does (its pos 3,
/// then SB_LINERIGHT: pos 4 and the second column first, then
/// SB_LEFT: pos 0); LVS_NOSCROLL has no bar.
#[test]
fn a_list_views_columns_scroll_under_its_windows_own_bar() {
    const ORACLE: &str = include_str!("../../../../../otw-win32-core/src/win32/testdata/wrap897-windows.txt");
    for line in [
        "  4 items: style 50000003, client 146 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
        "  5 items: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..1 page 1 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
        "  5 items: count 5, per page 4, top index 0, spacing 43 x 43 (small 96 x 16), origin 0: 0,0, view rect 1: 2147483647 0 0 0; item 0: bounds 0 0 96 16 icon 0 0 0 16 label 0 0 96 16; item 1: bounds 0 16 96 32; item 4: bounds 96 0 192 16\n",
        "  30 items: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
        "   WM_HSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 1, track pos 1, top index 4, origin 0,0\n",
        "   WM_HSCROLL code 3, the message's position 0; the bar's pos 1, track pos 1; after it pos 2, track pos 2, top index 8, origin 0,0\n",
        "   WM_HSCROLL code 5, the message's position 5; the bar's pos 2, track pos 2; after it pos 2, track pos 2, top index 8, origin 0,0\n",
        "   WM_HSCROLL code 4, the message's position 5; the bar's pos 2, track pos 2; after it pos 2, track pos 2, top index 8, origin 0,0\n",
        "   WM_HSCROLL code 7, the message's position 0; the bar's pos 2, track pos 2; after it pos 7, track pos 7, top index 28, origin 0,0\n",
        "   WM_HSCROLL code 2, the message's position 0; the bar's pos 7, track pos 7; after it pos 6, track pos 6, top index 24, origin 0,0\n",
        "   WM_VSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 0, track pos 0, top index 4, origin 0,0\n",
        "  after LVM_ENSUREVISIBLE 29: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 7;",
        "  after LVM_ENSUREVISIBLE 13: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 3;",
        "  after LVM_SCROLL 100,0: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 2;",
        "  after LVM_SCROLL 1,0: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 3;",
        "  after a wheel notch down: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 1;",
        "  after SetScrollInfo(SB_HORZ, pos 3) by the program: count 30, per page 4, top index 0,",
        "  then SB_LINERIGHT: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 4;",
        "  then SB_LINERIGHT: count 30, per page 4, top index 4,",
        "  then SB_LEFT: style 50100003, client 146 x 79 at 2,2; SB_HORZ 1: 0..7 page 1 pos 0;",
        "   WM_HSCROLL code 5, the message's position 3; the bar's pos 1, track pos 3; after it pos 3, track pos 3,",
        "  300 x 100: style 50100003, client 296 x 79 at 2,2; SB_HORZ 1: 0..7 page 3 pos 0;",
        "  150 x 200: style 50100003, client 146 x 179 at 2,2; SB_HORZ 1: 0..2 page 1 pos 0;",
        "  LVS_NOSCROLL, 30 items: style 50002003, client 146 x 96 at 2,2; SB_HORZ 0:",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let (ctx, mut program, _) = program_list(4, LVS_LIST);
    let list = small_list(&ctx, &mut program, LVS_LIST);
    assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 96)), "empty");
    insert_item(&ctx, &mut program, list, Some("item"), 0, 0, 0);
    let cell = icons_of(&ctx, list).cell;
    // The rows of a column: what fits above the bar's place, though
    // the bar is not there. The columns that fit whole: a page.
    let rows = 79 / cell.1;
    let page = 146 / cell.0;
    let step = page.max(1);
    assert!(rows > 1 && rows < 96 / cell.1 + 1 && rows * step < 20, "{cell:?}");
    // As many as its columns hold: no bar. One more: the bar.
    for index in 1..rows * step {
        insert_item(&ctx, &mut program, list, Some("item"), index as u32, 0, 0);
    }
    assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 96)));
    let place = |index: usize| {
        let cell = icons_of(&ctx, list).cell_of(index);
        (cell.left, cell.top)
    };
    assert_eq!(place(rows as usize - 1), (0, (rows - 1) * cell.1), "the last of the first column");
    if step == 1 {
        insert_item(&ctx, &mut program, list, Some("item"), rows as u32, 0, 0);
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 0)), (user::WS_HSCROLL, (146, 79), (0, 1, 0, page as u32)));
        assert_eq!(place(rows as usize), (cell.0, 0), "the first of the second column");
    }
    let count = listview_proc(&ctx, &mut program, list, 0x1004, 0, 0);
    for index in count..30 {
        insert_item(&ctx, &mut program, list, Some("item"), index, 0, 0);
    }
    let columns = (30 + rows - 1) / rows;
    let last = columns - step;
    assert!(last >= 4, "{columns} columns, {page} to a page");
    assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (user::WS_HSCROLL, (146, 79)));
    assert_eq!((list_bar(&ctx, list, 0), list_bar(&ctx, list, 1)), ((0, columns - 1, 0, page as u32), (0, 0, 0, 0)));
    // The bar's arrows and track: a column, a page.
    let pos = || list_bar(&ctx, list, 0).2;
    let top = |program: &mut Program| listview_proc(&ctx, program, list, 0x1027, 0, 0) as i32;
    listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
    assert_eq!((pos(), top(&mut program), place(0)), (1, rows, (-cell.0, 0)), "SB_LINERIGHT");
    listview_proc(&ctx, &mut program, list, 0x0114, 3, 0);
    assert_eq!((pos(), top(&mut program)), (1 + step, (1 + step) * rows), "SB_PAGERIGHT");
    // (The thumb, with nobody dragging it: the bar's track position
    // is its position, whatever the message says.)
    listview_proc(&ctx, &mut program, list, 0x0114, 5 | 5 << 16, 0);
    listview_proc(&ctx, &mut program, list, 0x0114, 4 | 5 << 16, 0);
    assert_eq!(pos(), 1 + step, "SB_THUMBTRACK and SB_THUMBPOSITION 5 of nobody's drag");
    listview_proc(&ctx, &mut program, list, 0x0114, 7, 0);
    assert_eq!((pos(), top(&mut program), place(29).0), (last, last * rows, (columns - 1 - last) * cell.0), "SB_RIGHT");
    listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
    assert_eq!(pos(), last, "at the end");
    listview_proc(&ctx, &mut program, list, 0x0114, 2, 0);
    assert_eq!(pos(), last - step, "SB_PAGELEFT");
    listview_proc(&ctx, &mut program, list, 0x0114, 0, 0);
    assert_eq!(pos(), last - step - 1, "SB_LINELEFT");
    listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
    assert_eq!((pos(), top(&mut program), place(0)), (0, 0, (0, 0)), "SB_LEFT");
    listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
    // (WM_VSCROLL goes a column too: "after it pos 0, track pos 0, top
    // index 4" are the vertical bar's and the list's, #2411.)
    assert_eq!((pos(), top(&mut program), list_bar(&ctx, list, 1)), (1, rows, (0, 0, 0, 0)), "WM_VSCROLL");
    // The thumb dragged: to the bar's track position.
    drag_thumb(&ctx, &mut program, list, false, 3);
    assert_eq!((pos(), top(&mut program)), (3, 3 * rows));
    // LVM_ENSUREVISIBLE: by the least that shows the item's column.
    listview_proc(&ctx, &mut program, list, 0x1013, 29, 0);
    assert_eq!(pos(), last, "the last item");
    listview_proc(&ctx, &mut program, list, 0x1013, 13, 0);
    assert_eq!(pos(), (13 / rows).min(last), "one before: its column first");
    listview_proc(&ctx, &mut program, list, 0x1013, 0, 0);
    assert_eq!(pos(), 0);
    // LVM_SCROLL: pixels, a part of a column a whole one.
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1014, cell.0 as u32 + 4, 0), 1);
    assert_eq!(pos(), 2);
    listview_proc(&ctx, &mut program, list, 0x1014, 1, 0);
    assert_eq!(pos(), 3);
    // (Back a column's pixels is 2 columns in version 5, which goes 2
    // pixels further back: lv1066.c round lv1275, run 50893481373,
    // "from -96,0" 5 to 3 in columns of 96, #1275.)
    listview_proc(&ctx, &mut program, list, 0x1014, -cell.0 as u32, 0);
    assert_eq!(pos(), 1);
    listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
    // The wheel: a column a notch.
    wheel(&ctx, &mut program, list, -1);
    assert_eq!((pos(), top(&mut program)), (1, rows));
    wheel(&ctx, &mut program, list, 1);
    assert_eq!((pos(), top(&mut program)), (0, 0));
    // The program's own SetScrollInfo stays, and the list where it
    // was; then both move by a line from where each is.
    ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll[0].2 = 3;
    listview_proc(&ctx, &mut program, list, 0x1004, 0, 0);
    user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 150, 100, 0x14);
    assert_eq!((pos(), top(&mut program)), (3, 0), "not put back");
    listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
    assert_eq!((pos(), top(&mut program)), (4, rows), "SB_LINERIGHT");
    listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
    assert_eq!((pos(), top(&mut program)), (0, 0), "SB_LEFT");
    // Wider: more columns to a page. Higher: more rows to a column.
    user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 300, 100, 0x14);
    assert_eq!((client_size(&ctx, list), list_bar(&ctx, list, 0)), ((296, 79), (0, columns - 1, 0, (296 / cell.0) as u32)));
    user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 150, 200, 0x14);
    let rows = 179 / cell.1;
    assert_eq!((client_size(&ctx, list), list_bar(&ctx, list, 0)), ((146, 179), (0, (30 + rows - 1) / rows - 1, 0, page as u32)));
    // No items: no bar. LVS_NOSCROLL: never one.
    listview_proc(&ctx, &mut program, list, 0x1009, 0, 0);
    assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 196)));
    let plain = small_list(&ctx, &mut program, LVS_LIST | LVS_NOSCROLL);
    for index in 0..30 {
        insert_item(&ctx, &mut program, plain, Some("item"), index, 0, 0);
    }
    assert_eq!((list_bars(&ctx, plain), client_size(&ctx, plain)), (0, (146, 96)));
}

/// #898 (the same run): large and small icons scroll down, by
/// pixels, and their bar is their window's. 150 x 100 with
/// WS_EX_CLIENTEDGE on Windows, 6 large icons (three to a row of 43)
/// have no bar and 7 the style 50200000, the client 129 x 96 and
/// SB_VERT 0..110 page 96: to a pixel past the last item's bottom,
/// which is 2 under its label's; 5 small icons 16 high none and 6
/// 0..97. A line is 21 pixels (half the large icons' spacing, in
/// both views), a page the client's height; the thumb goes where
/// the bar's track position says; a notch of the wheel is 3 lines,
/// fewer where a page has not that many (42 with a page of 79);
/// LVM_ENSUREVISIBLE puts the last item's bottom on the client's and
/// one above it at the top; LVM_SCROLL is pixels; LVM_GETORIGIN says
/// how far down; after the program's own SetScrollInfo (pos 50) a
/// line down gives 71 with the view 21 down.
#[test]
fn small_icons_scroll_under_their_windows_own_bar() {
    const ORACLE: &str = include_str!("../../../../../otw-win32-core/src/win32/testdata/wrap897-windows.txt");
    for line in [
        "  6 items: style 50000000, client 146 x 96 at 2,2; SB_HORZ 0: 0..0 page 0 pos 0; SB_VERT 0: 0..0 page 0 pos 0\n",
        "  7 items: style 50200000, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..110 page 96 pos 0\n",
        "   WM_VSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 21, track pos 21, top index 0, origin 0,21\n",
        "   WM_VSCROLL code 3, the message's position 0; the bar's pos 21, track pos 21; after it pos 100, track pos 100, top index 0, origin 0,100\n",
        "   WM_VSCROLL code 5, the message's position 200; the bar's pos 100, track pos 100; after it pos 100, track pos 100, top index 0, origin 0,100\n",
        "   WM_VSCROLL code 7, the message's position 0; the bar's pos 100, track pos 100; after it pos 333, track pos 333, top index 0, origin 0,333\n",
        "   WM_VSCROLL code 0, the message's position 0; the bar's pos 333, track pos 333; after it pos 312, track pos 312, top index 0, origin 0,312\n",
        "   WM_VSCROLL code 2, the message's position 0; the bar's pos 312, track pos 312; after it pos 233, track pos 233, top index 0, origin 0,233\n",
        "  after LVM_ENSUREVISIBLE 29: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 331\n",
        "  after LVM_ENSUREVISIBLE 13: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 172\n",
        "  after LVM_SCROLL 0,40: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 40\n",
        "  after a wheel notch down: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 42\n",
        "  after SetScrollInfo(SB_VERT, pos 50) by the program: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 50\n",
        "  then SB_LINEDOWN: style 50300000, client 129 x 79 at 2,2; SB_HORZ 1: 0..130 page 129 pos 2; SB_VERT 1: 0..411 page 79 pos 71\n",
        "   WM_VSCROLL code 5, the message's position 178; the bar's pos 0, track pos 178; after it pos 178, track pos 178,",
        "  no items: style 50000000, client 146 x 96 at 2,2; SB_HORZ 0:",
        "  LVS_NOSCROLL, 30 items: style 50002000, client 146 x 96 at 2,2; SB_HORZ 0:",
        "  5 items: style 50000002, client 146 x 96 at 2,2; SB_HORZ 0: 0..0 page 0 pos 0; SB_VERT 0: 0..0 page 0 pos 0\n",
        "  6 items: style 50200002, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..97 page 96 pos 0\n",
        "  30 items: style 50200002, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..481 page 96 pos 0\n",
        "   WM_VSCROLL code 1, the message's position 0; the bar's pos 0, track pos 0; after it pos 21, track pos 21, top index 0, origin 0,21\n",
        "  after a wheel notch down: style 50200002, client 129 x 96 at 2,2; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..481 page 96 pos 63\n",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    // (Large icons: `large_icons_scroll_both_ways_and_keep_their_places`.)
    for view in [LVS_SMALLICON] {
        let (ctx, mut program, _) = program_list(4, view);
        let list = small_list(&ctx, &mut program, view);
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 96)), "empty");
        insert_item(&ctx, &mut program, list, Some("item"), 0, 0, 0);
        let cell = icons_of(&ctx, list).cell;
        // An item's height, and the items of a row without the bar
        // and beside it.
        let item = cell.1;
        let (wide, narrow) = ((146 / cell.0).max(1), (129 / cell.0).max(1));
        let height = |count: i32, across: i32| ((count + across - 1) / across - 1) * cell.1 + item + 2;
        // While they end inside the client area: no bar.
        let mut count = 1;
        while height(count + 1, wide) <= 96 {
            insert_item(&ctx, &mut program, list, Some("item"), count as u32, 0, 0);
            count += 1;
            assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (146, 96)), "view {view}, {count} items");
        }
        insert_item(&ctx, &mut program, list, Some("item"), count as u32, 0, 0);
        count += 1;
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (user::WS_VSCROLL, (129, 96)), "view {view}, {count} items");
        // (The horizontal bar, never shown: 0..100, no page, #978.)
        assert_eq!((list_bar(&ctx, list, 1), list_bar(&ctx, list, 0)), ((0, height(count, narrow) - 1, 0, 96), (0, 100, 0, 0)), "view {view}");
        for index in count..30 {
            insert_item(&ctx, &mut program, list, Some("item"), index as u32, 0, 0);
        }
        let content = height(30, narrow);
        let last = content - 96;
        assert!(last > 160, "view {view}: {content}");
        assert_eq!(list_bar(&ctx, list, 1), (0, content - 1, 0, 96), "view {view}");
        let pos = || list_bar(&ctx, list, 1).2;
        // LVM_GETORIGIN, and where the first item is.
        let origin = |program: &mut Program| {
            assert_eq!(listview_proc(&ctx, program, list, 0x1029, 0, 0x7_0000), 1);
            (program.read_u32(0x7_0000).unwrap() as i32, program.read_u32(0x7_0004).unwrap() as i32, icons_of(&ctx, list).cell_of(0).top)
        };
        let down = |by: i32| (0, by, -by);
        const ICON_LINE: i32 = 21;
        assert_eq!(icon_line(&ctx, list), (ICON_LINE, ICON_LINE), "half the spacing of large icons");
        listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
        assert_eq!((pos(), origin(&mut program)), (ICON_LINE, down(ICON_LINE)), "SB_LINEDOWN, view {view}");
        listview_proc(&ctx, &mut program, list, 0x0115, 3, 0);
        assert_eq!((pos(), origin(&mut program)), (ICON_LINE + 96, down(ICON_LINE + 96)), "SB_PAGEDOWN");
        listview_proc(&ctx, &mut program, list, 0x0115, 5 | 200 << 16, 0);
        listview_proc(&ctx, &mut program, list, 0x0115, 4 | 200 << 16, 0);
        assert_eq!(pos(), ICON_LINE + 96, "SB_THUMBTRACK and SB_THUMBPOSITION 200 of nobody's drag");
        listview_proc(&ctx, &mut program, list, 0x0115, 7, 0);
        assert_eq!((pos(), origin(&mut program)), (last, down(last)), "SB_BOTTOM");
        listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
        assert_eq!(pos(), last, "at the end");
        listview_proc(&ctx, &mut program, list, 0x0115, 0, 0);
        assert_eq!(pos(), last - ICON_LINE, "SB_LINEUP");
        listview_proc(&ctx, &mut program, list, 0x0115, 2, 0);
        assert_eq!(pos(), last - ICON_LINE - 96, "SB_PAGEUP");
        listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
        assert_eq!((pos(), origin(&mut program)), (0, down(0)), "SB_TOP");
        // The horizontal bar, never shown, scrolls by its range of
        // 0..100 (#978), and back.
        listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
        assert_eq!((pos(), origin(&mut program), list_bar(&ctx, list, 0)), (0, (ICON_LINE, 0, 0), (0, 100, ICON_LINE, 0)), "WM_HSCROLL");
        listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
        assert_eq!((origin(&mut program), list_bar(&ctx, list, 0)), (down(0), (0, 100, 0, 0)), "SB_LEFT");
        // The thumb dragged: to the bar's track position.
        drag_thumb(&ctx, &mut program, list, true, 150);
        assert_eq!((pos(), origin(&mut program)), (150, down(150)));
        // LVM_ENSUREVISIBLE: the last item's bottom on the client's,
        // one above's top on its top.
        let row_of = |index: i32| index / narrow * cell.1;
        listview_proc(&ctx, &mut program, list, 0x1013, 29, 0);
        assert_eq!(pos(), row_of(29) + item - 96, "view {view}");
        assert_eq!(pos(), last - 2);
        listview_proc(&ctx, &mut program, list, 0x1013, 3, 0);
        assert_eq!(pos(), row_of(3), "view {view}");
        listview_proc(&ctx, &mut program, list, 0x1013, 0, 0);
        assert_eq!(pos(), 0);
        // LVM_SCROLL: pixels.
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1014, 0, 40), 1);
        assert_eq!((pos(), origin(&mut program)), (40, down(40)));
        listview_proc(&ctx, &mut program, list, 0x1014, 0, -40i32 as u32);
        // The wheel: three lines a notch.
        wheel(&ctx, &mut program, list, -1);
        assert_eq!(pos(), (96 / ICON_LINE - 1).clamp(1, 3) * ICON_LINE);
        wheel(&ctx, &mut program, list, 1);
        assert_eq!(pos(), 0);
        // The program's own SetScrollInfo stays, and the view where
        // it was; a line down moves both from where each is.
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll[1].2 = 50;
        listview_proc(&ctx, &mut program, list, 0x1004, 0, 0);
        user::set_window_pos(&ctx, &mut program, list, 0, 10, 10, 150, 100, 0x14);
        assert_eq!((pos(), origin(&mut program)), (50, down(0)), "not put back");
        listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
        assert_eq!((pos(), origin(&mut program)), (50 + ICON_LINE, down(ICON_LINE)), "SB_LINEDOWN");
        listview_proc(&ctx, &mut program, list, 0x0115, 6, 0);
        assert_eq!((pos(), origin(&mut program)), (0, down(-50)), "SB_TOP: the view 50 above its items (#927)");
        listview_proc(&ctx, &mut program, list, 0x1014, 0, 50);
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().scroll[1].2 = 0;
        listview_proc(&ctx, &mut program, list, 0x1004, 0, 0);
        assert_eq!((pos(), origin(&mut program)), (0, down(0)));
        // The items drawn are the ones scrolled to: the first is
        // above the client area, and found where it is.
        listview_proc(&ctx, &mut program, list, 0x0115, 7, 0);
        assert!(icons_of(&ctx, list).cell_of(0).bottom < 0);
        assert_eq!(icon_item_at(&ctx, &mut program, list, view, 5, 96 - 2 - item / 2), Some(29 / narrow as usize * narrow as usize), "view {view}");
        // No items: no bar. LVS_NOSCROLL: never one.
        listview_proc(&ctx, &mut program, list, 0x1009, 0, 0);
        assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 1).2), (0, (146, 96), 0));
        let plain = small_list(&ctx, &mut program, view | LVS_NOSCROLL);
        for index in 0..30 {
            insert_item(&ctx, &mut program, plain, Some("item"), index, 0, 0);
        }
        assert_eq!((list_bars(&ctx, plain), client_size(&ctx, plain)), (0, (146, 96)));
    }
}

/// #1539: a notch of the wheel over a report list scrolls the rows
/// SPI_GETWHEELSCROLLLINES says (three), a page for WHEEL_PAGESCROLL,
/// none for 0, never more than a page; parts of a notch add up, and
/// scroll when they make a whole one (#2411: Windows, lv2410.c "scroll",
/// run 51939081007, "WM_MOUSEWHEEL -40" three times: the top row 9, 9,
/// then 12).
#[test]
fn the_wheel_scrolls_a_report_list_the_rows_the_setting_says() {
    let (ctx, mut program, list) = program_list(4, LVS_REPORT);
    let names: Vec<String> = (0..100).map(|i| format!("Item {i}")).collect();
    let names: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
    fill(&ctx, &mut program, list, &[("Name", 100)], &names);
    let rows = visible_rows(&ctx, list) as i32;
    assert!(rows > 3);
    let set = |value: Option<u32>| ctx.shared.borrow_mut().gui.ext.get_mut::<user::KeptParameters>().wheel_lines = value;
    let top = |program: &mut Program| listview_proc(&ctx, program, list, 0x1027, 0, 0) as i32;
    let at = |program: &mut Program, row: usize| {
        with_list(&ctx, list, |l| l.top = row);
        let _ = program;
    };
    for (setting, down, up) in [(None, 3, 3), (Some(1), 1, 1), (Some(5), 5, 5), (Some(u32::MAX), rows, rows), (Some(1000), rows, rows), (Some(0), 0, 0)] {
        set(setting);
        at(&mut program, 40);
        wheel(&ctx, &mut program, list, -1);
        assert_eq!(top(&mut program), 40 + down, "{setting:?} down");
        at(&mut program, 40);
        wheel(&ctx, &mut program, list, 1);
        assert_eq!(top(&mut program), 40 - up, "{setting:?} up");
    }
    set(None);
    at(&mut program, 40);
    for expect in [40, 40, 43, 43, 43, 46] {
        listview_proc(&ctx, &mut program, list, 0x020A, u32::from((-40i16) as u16) << 16, 0);
        assert_eq!(top(&mut program), expect);
    }
}
