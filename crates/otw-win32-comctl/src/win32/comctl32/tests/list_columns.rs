#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Column order and dragging (#605), alignment (#606), the header's
// custom and owner drawing (#607) ──

const HDN_BEGINDRAG: i32 = -310;
const HDN_ENDDRAG: i32 = -311;

/// LVM_GETCOLUMNORDERARRAY's answer.
fn column_order_of(ctx: &ApiContext, program: &mut Program, list: u32, count: u32) -> Vec<u32> {
    let array = 0x7_4000;
    assert_eq!(listview_proc(ctx, program, list, 0x103B, count, array), 1, "LVM_GETCOLUMNORDERARRAY");
    (0..count).map(|i| program.read_u32(array + 4 * i).unwrap()).collect()
}

fn subitem_rect(ctx: &ApiContext, program: &mut Program, list: u32, item: u32, sub: u32) -> crate::win32::gfx::Rect {
    let rect = 0x7_5000;
    let _ = program.write_u32(rect, LVIR_BOUNDS);
    let _ = program.write_u32(rect + 4, sub);
    assert_eq!(listview_proc(ctx, program, list, 0x1038, item, rect), 1);
    crate::win32::gdi::read_rect(program, rect).unwrap()
}

/// #605: LVM_SETCOLUMNORDERARRAY puts the columns in the header's
/// order (HDM_GETORDERARRAY, LVM_GETCOLUMNORDERARRAY say it, a wrong
/// array is refused); the cells, the item's label (the first column's,
/// wherever it is) and the hit tests follow it; LVCF_ORDER sets a
/// column's place (LVM_SETCOLUMN, LVM_INSERTCOLUMN) and LVM_GETCOLUMN
/// gives it. In both layouts.
#[test]
fn the_columns_follow_the_headers_order() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60), ("Kind", 80)], &["One", "Two"]);
        assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![0, 1, 2]);
        let array = 0x7_4100;
        for (i, index) in [2u32, 0, 1].into_iter().enumerate() {
            let _ = program.write_u32(array + 4 * i as u32, index);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x103A, 3, array), 1, "LVM_SETCOLUMNORDERARRAY");
        assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![2, 0, 1], "{ptr_size}");
        let header = header_of(&ctx, list);
        let hd_array = 0x7_4200;
        assert_eq!(send(&ctx, &mut program, header, 0x1211, 3, hd_array), 1, "HDM_GETORDERARRAY");
        assert_eq!(program.read_u32(hd_array), Some(2));
        // Kind first (0..80), then Name (80..180), then Size.
        let height = ListFont::of(&ctx, list).header_height();
        let row = ListFont::of(&ctx, list).row_height(None);
        use crate::win32::gfx::Rect;
        assert_eq!(subitem_rect(&ctx, &mut program, list, 0, 2), Rect::new(0, height, 80, height + row));
        assert_eq!(subitem_rect(&ctx, &mut program, list, 0, 1), Rect::new(180, height, 240, height + row));
        let label = 0x7_5100;
        let _ = program.write_u32(label, LVIR_LABEL);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100E, 1, label), 1);
        let label = crate::win32::gdi::read_rect(&mut program, label).unwrap();
        assert_eq!((label.left, label.right), (82, 180), "the label in the first column's cell");
        let y = height + row + row / 2;
        assert_eq!(hit_test(&ctx, &mut program, list, 10, y, true), (1, 2, LVHT_ONITEMLABEL), "Kind is on the left");
        assert_eq!(hit_test(&ctx, &mut program, list, 85, y, false).0, 1, "the label where Name is");
        assert_eq!(hit_test(&ctx, &mut program, list, 200, y, true), (1, 1, LVHT_ONITEMLABEL));
        // The header's titles in that order.
        let rect = 0x7_0000;
        send(&ctx, &mut program, header, 0x1207, 0, rect);
        assert_eq!(crate::win32::gdi::read_rect(&mut program, rect), Some(Rect::new(80, 0, 180, height)));
        // A wrong array (a column twice) changes nothing.
        for (i, index) in [0u32, 0, 1].into_iter().enumerate() {
            let _ = program.write_u32(array + 4 * i as u32, index);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x103A, 3, array), 0);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x103B, 2, 0x7_4000), 0, "too small an array");
        // LVM_GETCOLUMN's iOrder; LVM_SETCOLUMN's LVCF_ORDER.
        let column = 0x5_0000;
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
        view.set(&mut program, 0, LVCF_ORDER);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x105F, 0, column), 1);
        assert_eq!(view.get32(&mut program, 7), 1, "Name is second");
        view.set(&mut program, 7, 2);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1060, 2, column), 1);
        assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![0, 1, 2], "Kind put last");
        // LVM_INSERTCOLUMN with LVCF_ORDER 0: first, the others after.
        program.write_bytes(0x6_F000, &crate::win32::nt6::testing::wide("Date")).unwrap();
        for (field, value) in [(0, 0x7 | LVCF_ORDER), (1, 0), (2, 50), (3, 0x6_F000), (7, 0)] {
            view.set(&mut program, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1061, 3, column), 3);
        assert_eq!(column_order_of(&ctx, &mut program, list, 4), vec![3, 0, 1, 2]);
        assert_eq!(subitem_rect(&ctx, &mut program, list, 0, 1).left, 150);
    }
}

/// #605: with LVS_EX_HEADERDRAGDROP (the header's HDS_DRAGDROP) a
/// title pressed and dragged sideways past SM_CXDRAG is HDN_BEGINDRAG;
/// let go, HDN_ENDDRAG with the order it goes to (a place right of it
/// counted without it), then NM_RELEASEDCAPTURE, no click; the column
/// moves unless HDN_ENDDRAG is answered TRUE. Without the style the
/// list refuses HDN_BEGINDRAG and nothing moves. In both layouts.
#[test]
fn a_title_dragged_sideways_moves_its_column() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60), ("Kind", 80)], &["One"]);
        let header = header_of(&ctx, list);
        let drag_drop = crate::win32::header::HDS_DRAGDROP;
        assert_eq!(ctx.shared.borrow().gui.window(header).unwrap().style & drag_drop, 0);
        listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_HEADERDRAGDROP, LVS_EX_HEADERDRAGDROP);
        assert_eq!(ctx.shared.borrow().gui.window(header).unwrap().style & drag_drop, drag_drop, "LVS_EX_HEADERDRAGDROP is HDS_DRAGDROP");
        program.take();
        // Name dragged into Kind's right half: after it, order 2.
        send(&ctx, &mut program, header, 0x0201, 0, at(30, 5));
        send(&ctx, &mut program, header, 0x0200, 1, at(32, 5));
        assert_eq!(program.take(), vec![], "not yet: under SM_CXDRAG");
        send(&ctx, &mut program, header, 0x0200, 1, at(40, 5));
        assert_eq!(program.take(), vec![Seen(HDN_BEGINDRAG, 0, -1, None)], "{ptr_size}");
        send(&ctx, &mut program, header, 0x0200, 1, at(220, 5));
        send(&ctx, &mut program, header, 0x0202, 0, at(220, 5));
        assert_eq!(program.take(), vec![Seen(HDN_ENDDRAG, 0, 2, None), Seen(-16, 0, 0, None)], "{ptr_size}");
        assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![1, 2, 0]);
        assert_eq!(subitem_rect(&ctx, &mut program, list, 0, 2).left, 60);
        // Kind (60..140) dropped on Size's left half: first.
        send(&ctx, &mut program, header, 0x0201, 0, at(100, 5));
        send(&ctx, &mut program, header, 0x0200, 1, at(10, 5));
        send(&ctx, &mut program, header, 0x0202, 0, at(10, 5));
        assert_eq!(program.take(), vec![Seen(HDN_BEGINDRAG, 2, -1, None), Seen(HDN_ENDDRAG, 2, 0, None), Seen(-16, 0, 0, None)]);
        assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![2, 1, 0]);
        // Refused when dropped: it stays.
        program.answers.insert(HDN_ENDDRAG, 1);
        send(&ctx, &mut program, header, 0x0201, 0, at(10, 5));
        send(&ctx, &mut program, header, 0x0200, 1, at(230, 5));
        send(&ctx, &mut program, header, 0x0202, 0, at(230, 5));
        assert_eq!(program.take(), vec![Seen(HDN_BEGINDRAG, 2, -1, None), Seen(HDN_ENDDRAG, 2, 2, None), Seen(-16, 0, 0, None)]);
        assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![2, 1, 0]);
        program.answers.clear();
        // A press let go where it was is still a click.
        send(&ctx, &mut program, header, 0x0201, 0, at(10, 5));
        send(&ctx, &mut program, header, 0x0202, 0, at(11, 5));
        assert_eq!(program.take(), vec![Seen(LVN_COLUMNCLICK as i32, -1, 2, None), Seen(HDN_ITEMCLICK, 2, -1, None), Seen(-16, 0, 0, None)]);
        // Without LVS_EX_HEADERDRAGDROP the list refuses the drag (a
        // header given HDS_DRAGDROP by hand): nothing moves.
        listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_HEADERDRAGDROP, 0);
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style |= drag_drop;
        send(&ctx, &mut program, header, 0x0201, 0, at(10, 5));
        send(&ctx, &mut program, header, 0x0200, 1, at(230, 5));
        send(&ctx, &mut program, header, 0x0202, 0, at(230, 5));
        assert_eq!(program.take(), vec![Seen(-16, 0, 0, None)]);
        assert_eq!(column_order_of(&ctx, &mut program, list, 3), vec![2, 1, 0]);
    }
}

/// The drop place and order of a title dragged (#605): before an
/// item's middle is before it; the order counts the dragged item out
/// when it goes right.
#[test]
fn a_dropped_title_goes_to_the_nearest_divider() {
    let mut header = crate::win32::header::Header::default();
    for (i, width) in [100, 60, 80].into_iter().enumerate() {
        header.insert(i, crate::win32::header::HeaderItem { width, ..Default::default() }, None);
    }
    assert_eq!([-5, 49, 50, 129, 130, 199, 200, 400].map(|x| header.drop_place(x, 20)), [0, 0, 1, 1, 2, 2, 3, 3]);
    assert_eq!([0, 1, 2, 3].map(|place| header.order_at(0, place)), [0, 0, 1, 2]);
    assert_eq!([0, 1, 2, 3].map(|place| header.order_at(2, place)), [0, 1, 2, 2]);
    header.move_to(0, 2);
    assert_eq!(header.order, vec![1, 2, 0]);
    header.move_to(0, 9);
    assert_eq!(header.order, vec![1, 2, 0]);
}

/// #606: a subitem's text sits by its column's format: 6 in from the
/// cell's left, 6 in from its right (LVCFMT_RIGHT) or in the middle
/// (LVCFMT_CENTER), cut to the room with an ellipsis; the first
/// column is left-aligned whatever its format; a column moved (#605)
/// takes its format along. The bitmap face and a TrueType one.
#[test]
fn report_cells_follow_their_columns_alignment() {
    let ctx = ApiContext::default();
    let columns: Vec<(Vec<u16>, i32)> = vec![(units("Name"), 100), (units("Size"), 80), (units("Kind"), 90)];
    let mut item = ListItem::default();
    item.set_text(0, Some(units("a.txt")));
    item.set_text(1, Some(units("12 KB")));
    item.set_text(2, Some(units("Text")));
    let mut fonts = vec![ListFont { ctx: ctx.clone(), handle: 0, truetype: None, lines: false }];
    if let Some((handle, truetype)) = dejavu(&ctx) {
        fonts.push(ListFont { ctx: ctx.clone(), handle, truetype: Some(truetype), lines: false });
    }
    for font in fonts {
        let mut layout = ReportLayout::in_order(font.header_height(), font.row_height(None), &columns, 400);
        layout.formats = vec![LVCFMT_RIGHT, LVCFMT_RIGHT, LVCFMT_CENTER];
        let texts = report_texts(&layout, &font, std::slice::from_ref(&item), false, false);
        let x: Vec<i32> = texts.iter().map(|t| t.x).collect();
        let (size, kind) = (font.width(&units("12 KB")), font.width(&units("Text")));
        assert_eq!(x, vec![4, 180 - 6 - size, 180 + 6 + (90 - 12 - kind) / 2], "left (the first column), right, centre");
        // Moved: Kind first (0..90), Name, then Size (190..270).
        layout.order = vec![2, 0, 1];
        let texts = report_texts(&layout, &font, std::slice::from_ref(&item), false, false);
        let x: Vec<i32> = texts.iter().map(|t| t.x).collect();
        assert_eq!(x, vec![94, 270 - 6 - size, 6 + (90 - 12 - kind) / 2]);
        // Too narrow: cut to the room, still against the right.
        let narrow: Vec<(Vec<u16>, i32)> = vec![(units("Name"), 100), (units("Size"), 40)];
        let mut layout = ReportLayout::in_order(font.header_height(), font.row_height(None), &narrow, 400);
        layout.formats = vec![0, LVCFMT_RIGHT];
        let (at, shown, clip) = layout.subitem_text(&font, 0, 1, &units("1234567 KB")).unwrap();
        assert!(shown.ends_with(&units("...")) && font.width(&shown) <= 40 - 12, "{:?}", String::from_utf16_lossy(&shown));
        assert_eq!((at + font.width(&shown), clip.left, clip.right), (140 - 6, 100, 138));
    }
}

/// #606: a column inserted LVCFMT_RIGHT or LVCFMT_CENTER keeps that
/// format in its header item (HDF_RIGHT, HDF_CENTER), which the
/// list's layout takes; the first column's is left.
#[test]
fn a_columns_format_is_its_header_items() {
    let (ctx, mut program, list) = program_list(4, LVS_REPORT);
    let column = 0x5_0000;
    for (index, fmt) in [LVCFMT_RIGHT, LVCFMT_RIGHT, LVCFMT_CENTER].into_iter().enumerate() {
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
        for (field, value) in [(0, 0x3), (1, fmt), (2, 60)] {
            view.set(&mut program, field, value);
        }
        listview_proc(&ctx, &mut program, list, 0x1061, index as u32, column);
    }
    let columns = with_list(&ctx, list, |l| l.columns.clone());
    let layout = report_layout(&ctx, list, &columns);
    assert_eq!(layout.formats.iter().map(|f| f & 3).collect::<Vec<_>>(), vec![0, LVCFMT_RIGHT, LVCFMT_CENTER]);
}

/// The header made the parent's own (as a program subclassing the
/// list hears it, WinForms' ListView): its notifications go straight
/// to the program.
pub(super) fn header_to_program(ctx: &ApiContext, list: u32) -> u32 {
    let header = header_of(ctx, list);
    ctx.shared.borrow_mut().gui.window_mut(header).unwrap().parent = PARENT;
    header
}

fn cd(stage: u32, item: i32, rect: (i32, i32, i32, i32), state: u32, lparam: u32) -> Seen {
    Seen(-12, stage as i32, item, Some(format!("{} {} {} {} {state} {lparam:x}", rect.0, rect.1, rect.2, rect.3)))
}

/// #607: painting the header asks its parent NM_CUSTOMDRAW: the
/// whole (CDDS_PREPAINT, the client rectangle); answered
/// CDRF_NOTIFYITEMDRAW, each item left to right (CDDS_ITEMPREPAINT,
/// its rectangle, index and lParam), and CDRF_NOTIFYPOSTPAINT the
/// whole after (CDDS_POSTPAINT) and an item after it; items skipped
/// (CDRF_SKIPDEFAULT) get no post-paint. The list hands none of it on
/// to its own parent. In both layouts.
#[test]
fn the_header_asks_its_parent_to_custom_draw() {
    use crate::win32::header::{CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT};
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One"]);
        let header = header_of(&ctx, list);
        let h = ListFont::of(&ctx, list).header_height();
        program.take();
        program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
        crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert_eq!(program.take(), vec![], "the list keeps its header's custom drawing");
        header_to_program(&ctx, list);
        crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert_eq!(program.take(), vec![cd(CDDS_PREPAINT, 0, (0, 0, 300, h), 0, 0), cd(CDDS_ITEMPREPAINT, 0, (0, 0, 100, h), 0, 0), cd(CDDS_ITEMPREPAINT, 1, (100, 0, 160, h), 0, 0)], "{ptr_size}");
        // Items in the header's order, with their lParam; post-paints.
        let array = 0x7_4100;
        let _ = program.write_u32(array, 1);
        let _ = program.write_u32(array + 4, 0);
        listview_proc(&ctx, &mut program, list, 0x103A, 2, array);
        crate::win32::header::with_header(&ctx, header, |h| h.items[1].lparam = 0xBEEF);
        program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT);
        program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYPOSTPAINT);
        crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert_eq!(
            program.take(),
            vec![
                cd(CDDS_PREPAINT, 0, (0, 0, 300, h), 0, 0),
                cd(CDDS_ITEMPREPAINT, 1, (0, 0, 60, h), 0, 0xBEEF),
                cd(CDDS_ITEMPOSTPAINT, 1, (0, 0, 60, h), 0, 0xBEEF),
                cd(CDDS_ITEMPREPAINT, 0, (60, 0, 160, h), 0, 0),
                cd(CDDS_ITEMPOSTPAINT, 0, (60, 0, 160, h), 0, 0),
                cd(CDDS_POSTPAINT, 0, (0, 0, 300, h), 0, 0)
            ],
            "{ptr_size}"
        );
        program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_SKIPDEFAULT | CDRF_NOTIFYPOSTPAINT);
        crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert_eq!(program.take().iter().filter(|s| s.1 == CDDS_ITEMPOSTPAINT as i32).count(), 0, "skipped: no post-paint");
        // A pressed title is CDIS_SELECTED.
        program.draw_answers.insert(CDDS_ITEMPREPAINT, 0);
        send(&ctx, &mut program, header, 0x0201, 0, at(80, 5));
        crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert!(program.take().contains(&cd(CDDS_ITEMPREPAINT, 0, (60, 0, 160, h), 1, 0)));
        send(&ctx, &mut program, header, 0x0202, 0, at(80, 5));
        // CDRF_SKIPDEFAULT at the start: no items asked.
        program.draw_answers.insert(CDDS_PREPAINT, CDRF_SKIPDEFAULT | CDRF_NOTIFYITEMDRAW);
        program.take();
        crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert_eq!(program.take().len(), 1);
    }
}

/// #607: an HDF_OWNERDRAW item is drawn by the parent (WM_DRAWITEM:
/// ODT_HEADER, the header's id, the item, ODS_SELECTED when pressed,
/// the header, its rectangle and lParam), the others by the header.
#[test]
fn an_owner_drawn_header_item_is_drawn_by_its_parent() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
        let header = header_to_program(&ctx, list);
        let h = ListFont::of(&ctx, list).header_height();
        crate::win32::header::with_header(&ctx, header, |hd| {
            hd.items[1].fmt |= crate::win32::header::HDF_OWNERDRAW;
            hd.items[1].lparam = 0x77;
        });
        crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        let id = ctx.shared.borrow().gui.window(header).unwrap().id;
        assert_eq!(program.drawn, vec![(crate::win32::header::ODT_HEADER, id, 1, 0, header, crate::win32::gfx::Rect::new(100, 0, 160, h), 0x77)], "{ptr_size}");
        program.drawn.clear();
        send(&ctx, &mut program, header, 0x0201, 0, at(130, 5));
        crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert_eq!(program.drawn.iter().map(|d| d.3).collect::<Vec<_>>(), vec![1], "ODS_SELECTED");
    }
}

/// #607: an item whose text is LPSTR_TEXTCALLBACK (or image
/// I_IMAGECALLBACK) is asked of the parent when shown or got
/// (HDN_GETDISPINFO: the item, the mask of what is wanted, a buffer),
/// in its character set, every time unless it answers
/// HDI_DI_SETITEM, which keeps the answer. A list's header asks
/// through the list, which hands it to its parent. Both layouts.
#[test]
fn a_callback_title_is_asked_of_the_parent() {
    use crate::win32::header::{CALLBACK, HDI_DI_SETITEM, HDI_IMAGE, HDI_TEXT, HDITEM};
    for ptr_size in [4, 8] {
        for through_list in [false, true] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
            let header = if through_list { header_of(&ctx, list) } else { header_to_program(&ctx, list) };
            let item = 0x7_1000;
            let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
            for (field, value) in [(0, HDI_TEXT | HDI_IMAGE), (2, CALLBACK), (7, CALLBACK)] {
                hditem.set(&mut program, field, value);
            }
            assert_eq!(send(&ctx, &mut program, header, 0x120C, 1, item), 1);
            program.take();
            program.dispinfo = ("Bytes".into(), 3, 0);
            // HDM_GETITEMW asks.
            for (field, value) in [(0, HDI_TEXT | HDI_IMAGE), (2, 0x7_2000), (4, 32), (7, 0)] {
                hditem.set(&mut program, field, value);
            }
            assert_eq!(send(&ctx, &mut program, header, 0x120B, 1, item), 1);
            // The parent is ANSI: -309 (through the list too, which
            // takes Unicode from its header).
            assert_eq!(program.take(), vec![Seen(-309, 1, (HDI_TEXT | HDI_IMAGE) as i32, None)], "{ptr_size} {through_list}");
            assert_eq!((crate::win32::nt6::read_text(&mut program, 0x7_2000, true).as_str(), hditem.get32(&mut program, 7)), ("Bytes", 3));
            // Painting asks again; HDI_DI_SETITEM keeps the answer.
            program.dispinfo = ("Octets".into(), 2, HDI_DI_SETITEM);
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(program.take().iter().filter(|s| s.0 == -309).count(), 1);
            crate::win32::header::header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            assert_eq!(program.take().iter().filter(|s| s.0 == -309).count(), 0, "kept");
            let kept = crate::win32::header::with_header(&ctx, header, |h| h.items[1].clone());
            assert_eq!((kept.text.as_slice(), kept.image, kept.callback), (&units("Octets")[..], 2, 0));
        }
    }
}

/// #607: NMCUSTOMDRAW and NMHDDISPINFO in Windows' layouts: the stage
/// after a 24-byte NMHDR on 64-bit, the DC, the rectangle, the item;
/// HDN_GETDISPINFO's codes, ANSI and Unicode, and the drag codes one
/// for both.
#[test]
fn custom_draw_and_dispinfo_structures_have_windows_layouts() {
    use crate::win32::header::*;
    assert_eq!((NMCUSTOMDRAW.size(false), NMCUSTOMDRAW.size(true)), (48, 80));
    assert_eq!((NMHDDISPINFO.size(false), NMHDDISPINFO.size(true)), (36, 56));
    for (ptr_size, at) in [(4, [12, 16, 20, 36, 40, 44]), (8, [24, 32, 40, 56, 64, 72])] {
        let memory = crate::win32::nt6::testing::Sparse::new(ptr_size);
        let view = crate::win32::x64::View::new(&memory, &NMCUSTOMDRAW, 0);
        assert_eq!([NMCD_STAGE, NMCD_HDC, NMCD_RECT, NMCD_ITEM, NMCD_STATE, NMCD_LPARAM].map(|f| view.at(f)), at);
    }
    let memory = crate::win32::nt6::testing::Sparse::new(8);
    let view = crate::win32::x64::View::new(&memory, &NMHDDISPINFO, 0);
    assert_eq!([NMHDI_ITEM, NMHDI_MASK, NMHDI_TEXT, NMHDI_CCH, NMHDI_IMAGE, NMHDI_LPARAM].map(|f| view.at(f)), [24, 28, 32, 40, 44, 48]);
    assert_eq!(ansi_code(HDN_GETDISPINFOW), -309i32 as u32);
    assert_eq!(wide_code(-309i32 as u32), HDN_GETDISPINFOW);
    for code in -319..=-310 {
        assert_eq!((ansi_code(code as u32), wide_code(code as u32)), (code as u32, code as u32));
    }
}

/// #607: the DC a parent custom-draws in starts in the header's font
/// and text colour; what it selects and sets (CDRF_NEWFONT) is read
/// back.
#[test]
fn custom_drawing_starts_in_the_headers_font_and_colour() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hdc = crate::win32::gdi::dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("CreateCompatibleDC".into()), &[0]).unwrap().value;
    assert_eq!(crate::win32::header::dc_font_colour(&ctx, hdc, Some((0x1234, 0x102030))), (0x1234, 0x102030));
    ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc).unwrap().attrs.text_color = 0x0000FF; // COLORREF red
    assert_eq!(crate::win32::header::dc_font_colour(&ctx, hdc, None), (0x1234, 0xFF0000));
}

/// The colour of the list's client pixel (x, y), as painted.
pub(super) fn list_pixel(ctx: &ApiContext, list: u32, x: i32, y: i32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let (ox, oy) = user::with_painter(&mut shared, list, true, |p| (p.ox, p.oy)).unwrap();
    shared.gdi.surfaces.get(&PARENT).and_then(|s| s.get(x + ox, y + oy)).unwrap()
}

/// #171: a small-icon list draws each item's image from its small
/// image list (LVM_SETIMAGELIST LVSIL_SMALL, the item's iImage) left
/// of its label, as WinForms' ListView with an ImageList shows its
/// red, lime and blue squares; an item whose image the list lacks has
/// none. Both layouts.
#[test]
fn a_small_icon_list_draws_its_items_images() {
    use crate::win32::{commctrl::{ImageList, ImageLists}, icon::IconImage};
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_SMALLICON);
        let colours = [0xFF0000, 0x00FF00, 0x0000FF];
        let mut images = ImageList::new(16, 16, 0, 4, 4);
        images.push(colours.iter().map(|&c| IconImage { width: 16, height: 16, pixels: vec![Some(c); 256] }).collect());
        let handle = 0x00A1_0001;
        ctx.shared.borrow_mut().ext.get_mut::<ImageLists>().insert(handle, images);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1003, 1, handle), 0, "LVM_SETIMAGELIST");
        fill(&ctx, &mut program, list, &[], &["One", "Two", "Three", "None"]);
        let item = 0x5_1000;
        for (index, image) in [0u32, 1, 2, 7].into_iter().enumerate() {
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
            for (field, value) in [(0, LVIF_IMAGE), (1, index as u32), (2, 0), (7, image)] {
                view.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, list, 0x104C, 0, item), 1, "{ptr_size}: LVM_SETITEMW");
        }
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        let (width, height) = client_size(&ctx, list);
        let count = |colour: u32| (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).filter(|&(x, y)| list_pixel(&ctx, list, x, y) == colour).count();
        for colour in colours {
            assert_eq!(count(colour), 256, "{ptr_size}: the {colour:06x} square, once");
        }
        // Each left of its label, in its item's cell: the first at the
        // list's left, the second beside it.
        assert_eq!(list_pixel(&ctx, list, 8, 8), 0xFF0000, "{ptr_size}: the first item's image");
    }
}

/// #723: DI_GETDRAGIMAGE ("ShellGetDragImage", as the source
/// helper's InitializeFromWindow sends it) fills the SHDRAGIMAGE with
/// a 32-bit bitmap of the selected items' images and labels as the
/// list draws them, translucent, see-through between them, the
/// pointer's place in it; with nothing selected, nothing. Both
/// layouts.
#[test]
fn a_list_answers_the_shells_drag_image_with_its_selected_items() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One", "Two", "Three"]);
        let message = crate::win32::xmsg::format_number(&mut ctx.shared.borrow_mut().gui.atoms, "ShellGetDragImage");
        let info = 0x7_8000;
        assert_eq!(send(&ctx, &mut program, list, message, 0, info), 0, "{ptr_size}: nothing selected");
        with_list(&ctx, list, |l| {
            l.items.set_state(0, LVIS_SELECTED);
            l.items.set_state(2, LVIS_SELECTED);
        });
        invalidate_control(&ctx, list);
        let (first, last) = (item_rects(&ctx, &mut program, list, 0).unwrap().text, item_rects(&ctx, &mut program, list, 2).unwrap().text);
        // The pointer on the first label, two pixels in.
        let (sx, sy) = user::client_screen_origin(&ctx.shared.borrow().gui, list);
        ctx.shared.borrow_mut().gui.cursor = (sx + first.left + 2, sy + first.top + 2);
        assert_eq!(send(&ctx, &mut program, list, message, 0, info), 1, "{ptr_size}");
        let word = |program: &mut Program, at: u32| program.read_u32(info + at).unwrap() as i32;
        let bounds = first.union(&last);
        assert_eq!((word(&mut program, 0), word(&mut program, 4)), (bounds.width(), bounds.height()), "{ptr_size}: the box of both");
        assert_eq!((word(&mut program, 8), word(&mut program, 12)), (first.left + 2 - bounds.left, 2), "{ptr_size}: the pointer's place");
        let bitmap = program.read_ptr(info + 16).unwrap() as u32;
        assert_eq!(program.read_u32(info + 16 + ptr_size).unwrap(), 0xFFFF_FFFF, "no colour key");
        let image = crate::win32::gdi::bitmap_argb(&ctx, &mut program, bitmap).expect("a bitmap");
        assert!(image.alpha && image.bits_per_pixel == 32);
        // Each pixel of a label as the list shows it, translucent.
        for (x, y) in [(first.left + 1, first.top + 1), (last.left + 3, last.bottom - 2)] {
            let drawn = list_pixel(&ctx, list, x, y);
            let got = image.get(x - bounds.left, y - bounds.top).unwrap();
            assert_eq!(got >> 24, DRAG_ALPHA, "{ptr_size}");
            assert_eq!(got & 0xFF_FFFF, premultiply(DRAG_ALPHA << 24 | drawn) & 0xFF_FFFF, "{ptr_size}: ({x}, {y})");
        }
        // The row between (not selected): see-through.
        let middle = item_rects(&ctx, &mut program, list, 1).unwrap().text;
        assert_eq!(image.get(middle.left + 2 - bounds.left, middle.top + 2 - bounds.top), Some(0), "{ptr_size}");
    }
}

/// #723: LVM_CREATEDRAGIMAGE: an image list of one image, the item's
/// label as the list draws it, and its upper left in the list.
#[test]
fn a_list_makes_a_drag_image_of_an_item() {
    let (ctx, mut program, list) = program_list(4, LVS_REPORT);
    fill(&ctx, &mut program, list, &[("Name", 100)], &["One", "Two"]);
    listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
    let text = item_rects(&ctx, &mut program, list, 1).unwrap().text;
    let handle = listview_proc(&ctx, &mut program, list, LVM_CREATEDRAGIMAGE, 1, 0x7_9000);
    assert_ne!(handle, 0);
    assert_eq!((program.read_u32(0x7_9000).unwrap() as i32, program.read_u32(0x7_9004).unwrap() as i32), (text.left, text.top));
    let lists = ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().clone();
    let images = &lists[&handle].images;
    assert_eq!(images.len(), 1);
    assert_eq!((images[0].width, images[0].height), (text.width(), text.height()));
    assert_eq!(images[0].pixels[(images[0].width + 1) as usize], Some(list_pixel(&ctx, list, text.left + 1, text.top + 1)));
    assert_eq!(listview_proc(&ctx, &mut program, list, LVM_CREATEDRAGIMAGE, 9, 0), 0, "no such item");
}

fn lv_cd(stage: u32, item: i32, rect: (i32, i32, i32, i32), state: u32, lparam: u32, sub: Option<u32>) -> Seen {
    let more = format!("{} {} {} {} {state} {lparam:x}", rect.0, rect.1, rect.2, rect.3);
    Seen(-12, stage as i32, item, Some(match sub {
        Some(sub) => format!("{more} sub {sub}"),
        None => more,
    }))
}

/// #890 (Windows, run 50469593390, scripts/windows-oracle/
/// labels890.c, comctl32 version 5, DejaVu Sans 16): a list-mode
/// item's label is TextOut's line, cut with "..." to the width
/// DrawText's kerned line of it would have, so every label a pair of
/// whose letters kerns loses its end, in a column however wide. Each
/// text below is what Windows drew (by its ink: "AVATAR To of..." 122
/// pixels, "A..." 24, "T..." 22, "Tofu To ..." 77, "WAVE...." 66,
/// "LTV VAT ..." 82, "nnAV..." 54, "AVAT..." 55, "AVATAR T..." 91 in
/// a column set to 100). Version 6 draws DrawText's line, whole.
#[test]
fn version_5_cuts_a_list_mode_label_to_the_width_of_draw_texts_line() {
    let ctx = ApiContext::default();
    let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"DejaVu Sans".to_vec() };
    let handle = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
    if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    }
    let font = ListFont::of_handle(&ctx, handle);
    // (OTW's advances of the font are not Windows' to the pixel, so
    // the rule is held to the font's own widths: with Windows' 128
    // and 136 for the first text it gives the strings above.)
    let dots = font.extent_width(&units("..."));
    let cut_to = |text: &str, rect: i32| {
        let all = units(text);
        let label = font.list_mode_label(&all, rect);
        let room = font.line_width(&all).min(rect - 4);
        if font.extent_width(&all) <= room {
            assert_eq!(label, all, "{text:?} in {rect}: whole");
            return all.len();
        }
        let kept = label.len() - 3;
        assert_eq!(label, [&all[..kept], &units("...")[..]].concat(), "{text:?} in {rect}");
        assert!(kept >= 1 && kept < all.len(), "{text:?} in {rect}: one character at least");
        assert!(kept == 1 || font.extent_width(&all[..kept]) + dots <= room, "{text:?} in {rect}: it fits");
        assert!(kept + 1 == all.len() || font.extent_width(&all[..kept + 1]) + dots > room, "{text:?} in {rect}: no more would");
        kept
    };
    // The label rectangle is DrawText's line and 12, 96 at least.
    let rect = |text: &str| (font.line_width(&units(text)) + 12).max(96);
    for text in ["AVATAR To office", "AVATAR To offic", "AVATAR To offi", "AVATAR", "AVA", "AV", "To", "Tofu To you", "WAVE.AVI", "LTV VAT 11", "nnAVnn"] {
        let kerns = font.line_width(&units(text)) < font.extent_width(&units(text));
        assert_eq!(cut_to(text, rect(text)) < text.len(), kerns, "{text:?} is cut when it kerns");
    }
    assert!(cut_to("AVATAR To office", rect("AVATAR To office")) < 16);
    assert!(cut_to("AV", 96) <= 2 && cut_to("To", 96) <= 2);
    assert_eq!(cut_to("nnnnn mm nnnnnn", rect("nnnnn mm nnnnnn")), 15, "no pair kerns: whole");
    assert_eq!(font.list_mode_label(&[], 96), []);
    // LVM_SETCOLUMNWIDTH: as wide as it likes, the same; narrower,
    // cut to the room.
    let fitted = cut_to("AVATAR To office", rect("AVATAR To office"));
    assert_eq!(cut_to("AVATAR To office", 300), fitted);
    assert!(cut_to("AVATAR To office", 100) < fitted);
    assert_eq!(cut_to("nnnnn mm nnnnnn", 300), 15);
    assert!(cut_to("nnnnn mm nnnnnn", 100) < 15);
}

/// #890: the list paints a list-mode label so in version 5 only: the
/// item's text cut (`list_mode_label`) and TextOut's line; themed,
/// DrawText's line of the whole text. A small-icon item's is
/// DrawText's whole line in both (Windows: 127 pixels of ink).
#[test]
fn a_list_mode_items_label_is_cut_in_version_5_and_whole_in_version_6() {
    let ctx = ApiContext::default();
    let lf = crate::win32::gdi::LogFont { height: -16, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: b"DejaVu Sans".to_vec() };
    let handle = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf));
    if !crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle).is_some_and(|f| f.face.win_family == "DejaVu Sans") {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
        return;
    }
    let text = units("AVATAR To office");
    let drawn = |view: u32, themed: bool| {
        let font = ListFont::of_handle(&ctx, handle).drawn();
        let (font, label) = item_label(font, view, themed, &text, 140);
        (font.lines, String::from_utf16(&label).unwrap())
    };
    let cut = String::from_utf16(&ListFont::of_handle(&ctx, handle).list_mode_label(&text, 140)).unwrap();
    assert!(cut.ends_with("...") && cut.starts_with("AVATAR To o"), "{cut:?}");
    assert_eq!(drawn(LVS_LIST, false), (false, cut.clone()));
    assert_eq!(drawn(LVS_LIST, true), (true, "AVATAR To office".to_string()));
    // #921: version 6 cuts it too in a column narrower than it, as
    // DrawText's DT_END_ELLIPSIS does.
    let narrow = String::from_utf16(&item_label(ListFont::of_handle(&ctx, handle).drawn(), LVS_LIST, true, &text, 100).1).unwrap();
    assert!(narrow.starts_with("AVATAR ") && narrow.ends_with("...") && narrow.len() < cut.len(), "{narrow:?}");
    assert_eq!(drawn(LVS_SMALLICON, false), (true, "AVATAR To office".to_string()));
    assert_eq!(drawn(LVS_SMALLICON, true), (true, "AVATAR To office".to_string()));
    assert_eq!(drawn(LVS_ICON, false), (true, "AVATAR To office".to_string()));
}

/// #921 (Windows Server 2022 and 2025, windows-oracle run
/// 50481418143 of scripts/windows-oracle/labels890.c, DejaVu Sans
/// 16; its "narrow" lines kept as testdata/labels921-windows.txt): a
/// list-mode label in a column set narrower than it, 84 to 112
/// pixels, a text with kerning pairs and one without. Version 5
/// draws TextOut's line of the longest start of the text that with
/// "..." is, as GetTextExtentPoint32W measures it, the column less 4
/// at most: "AVATAR ..." (84) in 88 to 96, "AVATAR T..." (93) in 97
/// to 106, "AVATAR To..." (103) from 107. Version 6 draws what
/// DrawText's DT_END_ELLIPSIS makes of the text in the column less
/// 4: the longest start whose own line and the dots' 15 fit
/// ("AVATAR T", 74, from a column of 93, though "AVATAR T..." is a
/// line of 87: the T and the dot kern). The rules are held to the
/// widths Windows printed, whatever OTW's own of the font are.
#[test]
fn a_list_mode_label_in_a_narrow_column_is_cut_as_windows_cuts_it() {
    const ORACLE: &str = include_str!("../../testdata/labels921-windows.txt");
    fn after(line: &str, key: &str) -> i32 {
        line.split_once(key).unwrap().1.split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap()
    }
    let (v5, v6) = ORACLE.split_once("comctl32 version 6:\n").unwrap();
    let line_of = |lines: &'static str, head: String| lines.lines().find(|l| l.starts_with(&head)).unwrap_or_else(|| panic!("{head}"));
    let dots = units("...");
    for text in ["AVATAR To office", "nnnnn mm nnnnnn"] {
        let all = units(text);
        let len = all.len();
        // Each cut ("the first `kept` and the dots"): its
        // GetTextExtentPoint32W width, TextOutW's and DrawTextW's ink.
        let cuts: Vec<(i32, i32, i32)> = (0..=len)
            .map(|kept| {
                let measured = line_of(v5, format!("narrow cut \"{text}\" to {kept}: \""));
                let drawn = line_of(v5, format!("narrow cut \"{text}\" to {kept}: DrawTextW"));
                (after(measured, "GetTextExtentPoint32W "), after(measured, "TextOutW: ink "), after(drawn, "DrawTextW: ink "))
            })
            .collect();
        let dots_width = cuts[0].0;
        assert_eq!(dots_width, 15);
        let line = after(line_of(v5, format!("narrow cut \"{text}\" to {len}: \"")), "DT_CALCRECT ");
        let cut_to = |kept: usize| [&all[..kept], &dots[..]].concat();
        // Version 5: TextOut's widths.
        let extent = |t: &[u16]| if t == &dots[..] { dots_width } else if t.len() == len { cuts[len].0 } else { cuts[t.len()].0 - dots_width };
        for column in 84..=112 {
            let ink = after(line_of(v5, format!("narrow column {column} of \"{text}\": ink ")), ": ink ");
            let kept = (0..len).find(|&kept| cuts[kept].1 == ink).unwrap_or_else(|| panic!("{text:?} in {column}: ink {ink}"));
            assert_eq!(list_mode_cut(&all, line, column, extent), cut_to(kept), "version 5, {text:?} in {column}: Windows kept {kept}");
        }
        // Version 6: the width of each start of the text in DrawText's
        // line is what DrawText's own ellipsis shows it to be, the
        // first width it is kept in less the dots.
        let mut starts: Vec<Option<i32>> = vec![None; len + 1];
        let mut before = None;
        for width in 60..=140 {
            let made = line_of(v5, format!("narrow DrawTextW(DT_END_ELLIPSIS) of \"{text}\" into {width}: \""));
            let made = made.split_once(&format!("into {width}: \"")).unwrap().1.split_once("\": ink").unwrap().0;
            let kept = if made == text { len } else { made.len() - 3 };
            if before.is_some_and(|b| b != kept) {
                starts[kept] = Some(if kept == len { width } else { width - dots_width });
            }
            before = Some(kept);
        }
        // (A text wider than the 140 tried is never whole.)
        if line <= 140 {
            assert_eq!(starts[len], Some(line), "the whole text from DT_CALCRECT's width on");
        }
        starts[len] = Some(line);
        let width = |t: &[u16]| if t == &dots[..] { dots_width } else { starts[t.len()].unwrap_or(i32::MAX / 2) };
        for column in 84..=112 {
            let ink = after(line_of(v6, format!("narrow column {column} of \"{text}\": ink ")), ": ink ");
            let kept = (0..len).find(|&kept| cuts[kept].2 == ink).unwrap_or_else(|| panic!("{text:?} in {column}: ink {ink}"));
            assert_eq!(ellipsize(&all, column - LIST_LABEL_MARGINS, width), cut_to(kept), "version 6, {text:?} in {column}: Windows kept {kept}");
        }
    }
    // What the issue asked: in a column of 100 version 5 drew
    // "AVATAR T..." (93 wide) and not "AVATAR To..." (103).
    assert!(v5.contains("narrow column 100 of \"AVATAR To office\": ink 91 wide") && v5.contains("narrow cut \"AVATAR To office\" to 8: \"AVATAR T...\" GetTextExtentPoint32W 93, DT_CALCRECT 87, TextOutW: ink 91 wide"));
    assert!(v6.contains("narrow column 100 of \"AVATAR To office\": ink 94 wide") && v5.contains("narrow cut \"AVATAR To office\" to 9: DrawTextW: ink 94 wide"));
}

/// #609: painting a list asks its parent NM_CUSTOMDRAW with an
/// NMLVCUSTOMDRAW: the whole (CDDS_PREPAINT, the client); answered
/// CDRF_NOTIFYITEMDRAW, each row shown (CDDS_ITEMPREPAINT: its index,
/// bounds, CDIS_SELECTED, lParam); answered CDRF_NOTIFYSUBITEMDRAW,
/// each of its cells in the header's order (CDDS_SUBITEM, iSubItem,
/// the cell); CDRF_NOTIFYPOSTPAINT after each and the whole; a row
/// skipped (CDRF_SKIPDEFAULT) gets no more; the whole skipped, no
/// rows. Both layouts. Version 5's rectangles (#1318, lv1318 "e1": the
/// item stages what the subitem stages left, a cell's left and right
/// only) and CDIS_SHOWKEYBOARDCUES in each item's state (#1325).
#[test]
fn a_list_asks_its_parent_to_custom_draw_its_rows() {
    use super::super::listview_paint::CDIS_SHOWKEYBOARDCUES as CUES;
    use crate::win32::header::{CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_POSTPAINT, CDDS_PREPAINT, CDIS_SELECTED, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT};
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One", "Two"]);
        program.take_drawn();
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_eq!(program.take_drawn(), vec![lv_cd(CDDS_PREPAINT, 0, (0, 0, 300, 200), 0, 0, None)], "{ptr_size}: asked once, nothing more wanted");
        program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT);
        with_list(&ctx, list, |l| l.items.set_state(1, LVIS_SELECTED));
        // (CDIS_SELECTED is a selected row's while the list has the
        // focus, #2326.)
        ctx.shared.borrow_mut().gui.focus_hwnd = list;
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_eq!(
            program.take_drawn(),
            vec![
                lv_cd(CDDS_PREPAINT, 0, (0, 0, 300, 200), 0, 0, None),
                lv_cd(CDDS_ITEMPREPAINT, 0, (0, 0, 0, 0), CUES, 0x50, None),
                lv_cd(CDDS_ITEMPREPAINT, 1, (0, 0, 0, 0), CUES | CDIS_SELECTED, 0x51, None),
                lv_cd(CDDS_POSTPAINT, 0, (0, 0, 300, 200), 0, 0, None),
            ],
            "{ptr_size}"
        );
        // Each cell, in the header's order: Size first.
        let array = 0x7_4100;
        let _ = program.write_u32(array, 1);
        let _ = program.write_u32(array + 4, 0);
        listview_proc(&ctx, &mut program, list, 0x103A, 2, array);
        program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYSUBITEMDRAW | CDRF_NOTIFYPOSTPAINT);
        program.draw_answers.insert(CDDS_ITEMPREPAINT | CDDS_SUBITEM, CDRF_NOTIFYPOSTPAINT);
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        let sub = CDDS_ITEMPREPAINT | CDDS_SUBITEM;
        let sub_post = CDDS_ITEMPOSTPAINT | CDDS_SUBITEM;
        let seen = program.take_drawn();
        assert_eq!(
            seen[..7].to_vec(),
            vec![
                lv_cd(CDDS_PREPAINT, 0, (0, 0, 300, 200), 0, 0, None),
                lv_cd(CDDS_ITEMPREPAINT, 0, (0, 0, 0, 0), CUES, 0x50, None),
                lv_cd(sub, 0, (0, 0, 60, 0), CUES, 0x50, Some(1)),
                lv_cd(sub_post, 0, (0, 0, 60, 0), CUES, 0x50, Some(1)),
                lv_cd(sub, 0, (60, 0, 160, 0), CUES, 0x50, Some(0)),
                lv_cd(sub_post, 0, (60, 0, 160, 0), CUES, 0x50, Some(0)),
                lv_cd(CDDS_ITEMPOSTPAINT, 0, (60, 0, 160, 0), CUES, 0x50, None),
            ],
            "{ptr_size}"
        );
        assert_eq!(seen.len(), 14, "{seen:?}");
        // A row skipped: nothing more of it; a cell skipped: no
        // post-paint of it.
        program.draw_skips = vec![(CDDS_ITEMPREPAINT, 0, 0), (sub, 1, 1)];
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        let stages: Vec<(i32, i32)> = program.take_drawn().iter().map(|s| (s.1, s.2)).collect();
        let (sub, sub_post, item, item_post) = (sub as i32, sub_post as i32, CDDS_ITEMPREPAINT as i32, CDDS_ITEMPOSTPAINT as i32);
        assert_eq!(stages, vec![(CDDS_PREPAINT as i32, 0), (item, 0), (item, 1), (sub, 1), (sub, 1), (sub_post, 1), (item_post, 1), (CDDS_POSTPAINT as i32, 0)], "{ptr_size}");
        // The whole skipped: no rows.
        program.draw_skips = vec![(CDDS_PREPAINT, 0, 0)];
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_eq!(program.take_drawn().len(), 2, "PREPAINT and POSTPAINT only");
    }
}

/// #609: the cells are drawn in the colours the parent leaves in the
/// NMLVCUSTOMDRAW (clrTextBk filling the cell, clrText the text),
/// which stay for the row's next cells, as on Windows, and are the
/// list's again (LVM_SETTEXTCOLOR) for the next row; a cell skipped
/// (CDRF_SKIPDEFAULT, WinForms' DrawSubItem) is not drawn: what the
/// parent drew there stays. Both layouts.
#[test]
fn custom_drawn_cells_take_the_parents_colours() {
    use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
    let sub = CDDS_ITEMPREPAINT | CDDS_SUBITEM;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        faced(&ctx, list);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60), ("Kind", 60)], &["One", "Two"]);
        for (row, texts) in [["One", "12", "Text"], ["Two", "34", "Image"]].iter().enumerate() {
            with_list(&ctx, list, |l| {
                let mut item = l.items.get(row).unwrap();
                for (index, text) in texts.iter().enumerate() {
                    item.set_text(index, Some(units(text)));
                }
                *l.items.kept_mut(row).unwrap() = item;
            });
        }
        let (h, r) = (ListFont::of(&ctx, list).header_height(), row_height(&ctx, list));
        program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
        program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYSUBITEMDRAW);
        // Row 0's Size cell on yellow (COLORREF 0x00FFFF), its text red.
        program.draw_colours.insert((sub, 1), (0x0000FF, 0x00FFFF));
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        let yellow = 0xFFFF00;
        assert_eq!(list_pixel(&ctx, list, 158, h + 1), yellow, "{ptr_size}: Size's cell");
        assert_eq!(list_pixel(&ctx, list, 218, h + 1), yellow, "Kind's too: the colours stay");
        assert_ne!(list_pixel(&ctx, list, 98, h + 1), yellow, "not Name's, before");
        let red_ink = |x0: i32, x1: i32, y: i32| (x0..x1).any(|x| (y..y + r).any(|y| list_pixel(&ctx, list, x, y) == 0xFF0000));
        assert!(red_ink(100, 160, h), "Size's text red");
        assert!(!red_ink(0, 100, h), "Name's not");
        // No colours given: the list's again.
        program.draw_colours.clear();
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_ne!(list_pixel(&ctx, list, 158, h + 1), yellow, "the list's colours again");
        // A cell the parent draws itself: left as it is.
        with_list(&ctx, list, |l| l.text_colour = Some(0x0000FF));
        program.draw_skips = vec![(sub, 0, 2), (sub, 1, 2)];
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert!(!red_ink(160, 220, h), "the skipped cell has no text");
        assert!(red_ink(100, 160, h + r), "the others in the list's text colour (LVM_SETTEXTCOLOR)");
    }
}

/// #609: LVM_SETTEXTCOLOR, LVM_SETTEXTBKCOLOR and LVM_SETBKCOLOR are
/// kept (LVM_GET*: the text's CLR_DEFAULT until set) and start each
/// row's NMLVCUSTOMDRAW; NMLVCUSTOMDRAW in Windows' layouts.
#[test]
fn a_lists_colours_are_kept_and_given_to_custom_drawing() {
    assert_eq!((NMLVCUSTOMDRAW.size(false), NMLVCUSTOMDRAW.size(true)), (104, 136));
    for (ptr_size, at) in [(4, [48, 52, 56, 84]), (8, [80, 84, 88, 116])] {
        let memory = crate::win32::nt6::testing::Sparse::new(ptr_size);
        let view = crate::win32::x64::View::new(&memory, &NMLVCUSTOMDRAW, 0);
        assert_eq!([NMLV_TEXT, NMLV_TEXTBK, NMLV_SUBITEM, NMLV_RCTEXT].map(|f| view.at(f)), at);
    }
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1023, 0, 0), CLR_DEFAULT);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1025, 0, 0), CLR_DEFAULT);
        for (set, get, value) in [(0x1024, 0x1023, 0x123456), (0x1026, 0x1025, CLR_NONE), (0x1001, 0x1000, 0x00FF00)] {
            assert_eq!(listview_proc(&ctx, &mut program, list, set, 0, value), 1);
            assert_eq!(listview_proc(&ctx, &mut program, list, get, 0, 0), value);
        }
        fill(&ctx, &mut program, list, &[("Name", 100)], &["One"]);
        let draw = ListDraw::begin(&ctx, &mut program, list, 0).unwrap();
        draw.reset(&mut program);
        assert_eq!(draw.colours(&mut program), (0x123456, CLR_NONE));
        draw.end(&ctx);
        // LVM_SETBKCOLOR's green fills the list.
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_eq!(list_pixel(&ctx, list, 250, 150), 0x00FF00, "{ptr_size}");
    }
}

/// #609: an icon view is custom-drawn item by item too (no subitems):
/// version 6 each item's bounds, version 5 an empty rectangle (#1298,
/// lv1298 "Vlist c"); one skipped is not drawn. Each item's state with
/// CDIS_SHOWKEYBOARDCUES (#1325).
#[test]
fn an_icon_view_is_custom_drawn_item_by_item() {
    use super::super::listview_paint::CDIS_SHOWKEYBOARDCUES;
    use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
    for (ptr_size, v6) in [(4, false), (8, false), (4, true)] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_LIST);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        fill(&ctx, &mut program, list, &[], &["One", "Two"]);
        program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
        program.take_drawn();
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        let seen = program.take_drawn();
        let bounds: Vec<crate::win32::gfx::Rect> = (0..2)
            .map(|i| {
                let _ = program.write_u32(0x7_5000, LVIR_BOUNDS);
                assert_eq!(listview_proc(&ctx, &mut program, list, 0x100E, i, 0x7_5000), 1);
                let b = crate::win32::gdi::read_rect(&mut program, 0x7_5000).unwrap();
                if v6 { b } else { crate::win32::gfx::Rect::new(0, 0, 0, 0) }
            })
            .collect();
        let expected: Vec<Seen> = core::iter::once(lv_cd(CDDS_PREPAINT, 0, (0, 0, 300, 200), 0, 0, None))
            .chain((0..2).map(|i| lv_cd(CDDS_ITEMPREPAINT, i, (bounds[i as usize].left, bounds[i as usize].top, bounds[i as usize].right, bounds[i as usize].bottom), CDIS_SHOWKEYBOARDCUES, 0x50 + i as u32, None)))
            .collect();
        assert_eq!(seen, expected, "{ptr_size} version 6 {v6}");
    }
}

/// #620: a selected row is highlighted behind its label; with
/// LVS_EX_FULLROWSELECT across the row, every cell in the highlight
/// and its text in the highlight's text colour (WinForms'
/// FullRowSelect); a parent clearing CDIS_SELECTED at
/// CDDS_ITEMPREPAINT (or a subitem's) gets no highlight, as on
/// Windows. Both layouts.
#[test]
fn a_full_row_select_list_highlights_the_whole_row() {
    use crate::win32::gdi::sys_color;
    use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        faced(&ctx, list);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One", "Two"]);
        with_list(&ctx, list, |l| {
            let mut item = l.items.get(1).unwrap();
            item.set_text(1, Some(units("34")));
            *l.items.kept_mut(1).unwrap() = item;
            l.items.set_state(1, LVIS_SELECTED);
        });
        ctx.shared.borrow_mut().gui.focus_hwnd = list;
        let (h, r) = (ListFont::of(&ctx, list).header_height(), row_height(&ctx, list));
        let row1 = h + r + 1;
        let highlight_ink = |x0: i32, x1: i32, y: i32| (x0..x1).any(|x| (y..y + r - 2).any(|y| list_pixel(&ctx, list, x, y) == sys_color(14)));
        // Without: the label's text only.
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_eq!(list_pixel(&ctx, list, 4, row1), sys_color(13), "{ptr_size}: the label");
        assert_ne!(list_pixel(&ctx, list, 95, row1), sys_color(13), "{ptr_size}: not past its text");
        assert_ne!(list_pixel(&ctx, list, 150, row1), sys_color(13), "nor the next cell");
        // With: the whole row, its texts in the highlight's colour.
        listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT);
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        // (Version 5's rows 2 under the header from then on, #1276.)
        let top = rows_top(&ctx, list);
        assert_eq!(top, h + 2);
        let (row0, row1) = (top + 1, top + r + 1);
        for x in [4, 95, 101, 150, 158] {
            assert_eq!(list_pixel(&ctx, list, x, row1), sys_color(13), "{ptr_size}: ({x}) in the row");
        }
        assert!(highlight_ink(100, 160, top + r), "the subitem's text in the highlight's colour");
        assert_ne!(list_pixel(&ctx, list, 150, row0), sys_color(13), "not the row not selected");
        assert_ne!(list_pixel(&ctx, list, 200, row1), sys_color(13), "not past the columns");
        // Not focused: none, or the row in the button face with
        // LVS_SHOWSELALWAYS (WinForms' HideSelection false).
        ctx.shared.borrow_mut().gui.focus_hwnd = 0;
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_eq!(list_pixel(&ctx, list, 150, row1), sys_color(5), "{ptr_size}: unfocused");
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style |= LVS_SHOWSELALWAYS;
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_eq!(list_pixel(&ctx, list, 150, row1), sys_color(15), "{ptr_size}: LVS_SHOWSELALWAYS");
        ctx.shared.borrow_mut().gui.focus_hwnd = list;
        // Custom-drawn, CDIS_SELECTED cleared: the parent's colours.
        program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
        program.draw_states.insert(CDDS_ITEMPREPAINT, 0);
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        for x in [4, 95, 150] {
            assert_ne!(list_pixel(&ctx, list, x, row1), sys_color(13), "{ptr_size}: ({x}) not highlighted");
        }
        let window_ink = (100..160).any(|x| (h + r..h + 2 * r - 2).any(|y| list_pixel(&ctx, list, x, y) == sys_color(8)));
        assert!(window_ink, "the subitem's text in the window's text colour");
        // Cleared at the subitem stage: that cell and the ones after.
        program.draw_states.clear();
        program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_NOTIFYSUBITEMDRAW);
        program.draw_states.insert(CDDS_ITEMPREPAINT | CDDS_SUBITEM, 0);
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_ne!(list_pixel(&ctx, list, 150, row1), sys_color(13), "{ptr_size}: the subitem");
        // Told the selection still: highlighted as before.
        program.draw_states.clear();
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_eq!(list_pixel(&ctx, list, 150, row1), sys_color(13), "{ptr_size}: CDIS_SELECTED kept");
    }
}

/// #620: an icon view's item whose CDIS_SELECTED the parent clears
/// is drawn unselected. Both layouts.
#[test]
fn an_icon_views_parent_may_clear_the_selection_it_draws() {
    use crate::win32::gdi::sys_color;
    use crate::win32::header::{CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW};
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_LIST);
        fill(&ctx, &mut program, list, &[], &["One"]);
        with_list(&ctx, list, |l| l.items.set_state(0, LVIS_SELECTED));
        ctx.shared.borrow_mut().gui.focus_hwnd = list;
        let _ = program.write_u32(0x7_5000, LVIR_LABEL);
        listview_proc(&ctx, &mut program, list, 0x100E, 0, 0x7_5000);
        let label = crate::win32::gdi::read_rect(&mut program, 0x7_5000).unwrap();
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_eq!(list_pixel(&ctx, list, label.left + 1, label.top + 1), sys_color(13), "{ptr_size}");
        program.draw_answers.insert(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW);
        program.draw_states.insert(CDDS_ITEMPREPAINT, 0);
        listview_proc(&ctx, &mut program, list, 0x000F, 0, 0);
        assert_ne!(list_pixel(&ctx, list, label.left + 1, label.top + 1), sys_color(13), "{ptr_size}");
    }
}
