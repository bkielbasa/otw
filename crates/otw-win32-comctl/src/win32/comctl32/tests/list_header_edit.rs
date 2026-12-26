#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;


/// #534: a report view makes a SysHeader32 child at its top
/// (LVM_GETHEADER), its columns the header's items (HDM_GETITEMCOUNT,
/// HDM_GETITEMRECT, HDM_GETITEM, HDM_LAYOUT, HDM_HITTEST), in both
/// layouts.
#[test]
fn a_report_view_has_a_header_control_with_its_columns() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        let header = listview_proc(&ctx, &mut program, list, 0x101F, 0, 0);
        assert_ne!(header, 0, "LVM_GETHEADER");
        let window = ctx.shared.borrow().gui.window(header).cloned().unwrap();
        assert_eq!((window.class.as_str(), window.parent), ("SysHeader32", list));
        assert_eq!(window.style & crate::win32::header::HDS_BUTTONS, crate::win32::header::HDS_BUTTONS);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One", "Two"]);
        assert_eq!(send(&ctx, &mut program, header, 0x1200, 0, 0), 2, "HDM_GETITEMCOUNT");
        let height = ListFont::of(&ctx, list).header_height();
        let rect = 0x7_0000;
        assert_eq!(send(&ctx, &mut program, header, 0x1207, 1, rect), 1);
        assert_eq!(crate::win32::gdi::read_rect(&mut program, rect), Some(crate::win32::gfx::Rect::new(100, 0, 160, height)), "HDM_GETITEMRECT");
        // HDM_GETITEMW: the title and width.
        let item = 0x7_1000;
        let hditem = crate::win32::x64::View::new(&program, &crate::win32::header::HDITEM, item);
        for (field, value) in [(0, 0x3), (2, 0x7_2000), (4, 32)] {
            hditem.set(&mut program, field, value);
        }
        assert_eq!(send(&ctx, &mut program, header, 0x120B, 1, item), 1);
        assert_eq!((crate::win32::nt6::read_text(&mut program, 0x7_2000, true).as_str(), hditem.get32(&mut program, 1)), ("Size", 60));
        // HDM_LAYOUT: the header at the rectangle's top, as high as
        // its font's; the rectangle under it.
        let (layout, pos) = (0x7_3000, 0x7_3100);
        let _ = crate::win32::gdi::write_rect(&mut program, rect, crate::win32::gfx::Rect::new(0, 0, 300, 200));
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::CBT_CREATEWND, layout);
        view.set(&mut program, 0, rect);
        view.set(&mut program, 1, pos);
        assert_eq!(send(&ctx, &mut program, header, 0x1205, 0, layout), 1);
        let wp = crate::win32::x64::View::new(&program, &crate::win32::x64::WINDOWPOS, pos);
        assert_eq!((wp.get32(&mut program, 0), wp.get32(&mut program, 4), wp.get32(&mut program, 5)), (header, 300, height as u32));
        assert_eq!(crate::win32::gdi::read_rect(&mut program, rect).map(|r| r.top), Some(height));
        // HDM_HITTEST: on the second title, on the first's divider.
        for (x, flags, item) in [(130, crate::win32::header::HHT_ONHEADER, 1), (98, crate::win32::header::HHT_ONDIVIDER, 0)] {
            let _ = program.write_u32(rect, x);
            let _ = program.write_u32(rect + 4, 5);
            assert_eq!(send(&ctx, &mut program, header, 0x1206, 0, rect), item, "HDM_HITTEST at {x}");
            assert_eq!(program.read_u32(rect + 8), Some(flags));
        }
        // The header covers the list's top: as wide as the list, its
        // font's height, shown.
        let w = ctx.shared.borrow().gui.window(header).cloned().unwrap();
        assert_eq!((w.x, w.y, w.width, w.height, w.visible), (0, 0, 300, height, true));
        // LVM_GETCOLUMNWIDTH from the header's.
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 1, 0), 60);
    }
}

/// #534: a click on a column's title is LVN_COLUMNCLICK (iItem -1,
/// iSubItem the column), then the header's HDN_ITEMCLICK handed on,
/// in the parent's character set (ANSI here), in both layouts; a
/// press let go elsewhere clicks nothing; the mouse let go is
/// NM_RELEASEDCAPTURE; LVS_NOSORTHEADER titles are no buttons.
#[test]
fn a_click_on_a_title_is_a_column_click() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One"]);
        let header = header_of(&ctx, list);
        program.take();
        send(&ctx, &mut program, header, 0x0201, 0, at(130, 5));
        assert_eq!(ctx.shared.borrow().gui.capture, header, "the header captures the mouse");
        send(&ctx, &mut program, header, 0x0202, 0, at(131, 6));
        assert_eq!(program.take(), vec![Seen(LVN_COLUMNCLICK as i32, -1, 1, None), Seen(HDN_ITEMCLICK, 1, -1, None), Seen(-16, 0, 0, None)], "{ptr_size}");
        assert_eq!(ctx.shared.borrow().gui.capture, 0);
        send(&ctx, &mut program, header, 0x0201, 0, at(130, 5));
        send(&ctx, &mut program, header, 0x0202, 0, at(30, 5));
        assert_eq!(program.take(), vec![Seen(-16, 0, 0, None)], "let go on another title");
        // The header's own parent (the list) hears, after
        // HDN_ITEMCLICK, NM_RELEASEDCAPTURE: WinForms raises
        // ColumnClick there. (Its character set stays the one it
        // was made with: Unicode for a list.)
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().parent = PARENT;
        send(&ctx, &mut program, header, 0x0201, 0, at(130, 5));
        send(&ctx, &mut program, header, 0x0202, 0, at(130, 5));
        assert_eq!(program.take(), vec![Seen(HDN_ITEMCLICK, 1, -1, None), Seen(-16, 0, 0, None)], "{ptr_size}");
    }
    let (ctx, mut program, list) = program_list(4, LVS_REPORT | LVS_NOSORTHEADER);
    fill(&ctx, &mut program, list, &[("Name", 100)], &[]);
    let header = header_of(&ctx, list);
    program.take();
    send(&ctx, &mut program, header, 0x0201, 0, at(30, 5));
    send(&ctx, &mut program, header, 0x0202, 0, at(30, 5));
    assert_eq!(program.take(), vec![]);
}

/// #534: dragging a divider resizes its column as it goes
/// (HDS_FULLDRAG): HDN_BEGINTRACK, then each move HDN_TRACK,
/// HDN_ITEMCHANGING and HDN_ITEMCHANGED with the new width, and when
/// let go HDN_ENDTRACK and the width set again (what WinForms takes);
/// the list's column follows. HDN_TRACK answered TRUE ends the drag. A parent refusing the change
/// (HDN_ITEMCHANGING TRUE) keeps the width; refusing HDN_BEGINTRACK
/// keeps the divider still. LVM_SETCOLUMNWIDTH goes through the
/// header too, and a double click on a divider autosizes the column.
/// The list keeps HDN_BEGINTRACK to itself (#636): its parent hears
/// the rest.
#[test]
fn dragging_a_divider_resizes_its_column() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        faced(&ctx, list);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One"]);
        let header = header_of(&ctx, list);
        program.take();
        send(&ctx, &mut program, header, 0x0201, 0, at(98, 5));
        send(&ctx, &mut program, header, 0x0200, 1, at(128, 5));
        send(&ctx, &mut program, header, 0x0202, 0, at(128, 5));
        assert_eq!(
            program.take(),
            vec![
                Seen(HDN_TRACK, 0, 130, None),
                Seen(HDN_ITEMCHANGING, 0, 130, None),
                Seen(HDN_ITEMCHANGED, 0, 130, None),
                Seen(HDN_ENDTRACK, 0, 130, None),
                Seen(HDN_ITEMCHANGING, 0, 130, None),
                Seen(HDN_ITEMCHANGED, 0, 130, None),
                Seen(-16, 0, 0, None)
            ],
            "{ptr_size}"
        );
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 130, "the list's column");
        // HDN_TRACK answered TRUE ends the drag there: no change.
        program.answers.insert(HDN_TRACK, 1);
        send(&ctx, &mut program, header, 0x0201, 0, at(128, 5));
        send(&ctx, &mut program, header, 0x0200, 1, at(140, 5));
        assert_eq!(ctx.shared.borrow().gui.capture, 0, "the drag ended");
        send(&ctx, &mut program, header, 0x0202, 0, at(140, 5));
        assert_eq!(program.take(), vec![Seen(HDN_TRACK, 0, 142, None), Seen(HDN_ENDTRACK, 0, 142, None)]);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 130);
        program.answers.clear();
        let rect = 0x7_0000;
        send(&ctx, &mut program, header, 0x1207, 1, rect);
        assert_eq!(program.read_u32(rect), Some(130), "the next title moved");
        // Refused: the width stays.
        program.answers.insert(HDN_ITEMCHANGING, 1);
        send(&ctx, &mut program, header, 0x0201, 0, at(128, 5));
        send(&ctx, &mut program, header, 0x0200, 1, at(150, 5));
        send(&ctx, &mut program, header, 0x0202, 0, at(150, 5));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 130);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101E, 1, 70), 0, "LVM_SETCOLUMNWIDTH refused too");
        program.answers.clear();
        program.take();
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101E, 1, 70), 1);
        assert_eq!(program.take(), vec![Seen(HDN_ITEMCHANGING, 1, 70, None), Seen(HDN_ITEMCHANGED, 1, 70, None)], "LVM_SETCOLUMNWIDTH");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 1, 0), 70);
        // No tracking when HDN_BEGINTRACK is refused: the header's
        // own parent's (a list's parent is not asked, #636).
        program.answers.insert(HDN_BEGINTRACK, 1);
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().parent = PARENT;
        send(&ctx, &mut program, header, 0x0201, 0, at(128, 5));
        send(&ctx, &mut program, header, 0x0200, 1, at(160, 5));
        send(&ctx, &mut program, header, 0x0202, 0, at(160, 5));
        assert_eq!(program.take(), vec![Seen(HDN_BEGINTRACK, 0, 130, None)]);
        assert_eq!(crate::win32::header::with_header(&ctx, header, |hd| hd.items[0].width), 130);
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().parent = list;
        // A double click on the divider: the column fits its texts.
        program.answers.clear();
        send(&ctx, &mut program, header, 0x0203, 0, at(128, 5));
        let fitted = user::text_width(b"One") + TRAILING_ITEM_PADDING;
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0) as i32, fitted);
        assert_eq!(program.take(), vec![Seen(HDN_ITEMCHANGING, 0, fitted, None), Seen(HDN_ITEMCHANGED, 0, fitted, None), Seen(HDN_DIVIDERDBLCLICK, 0, -1, None)]);
    }
}

/// #534: a program changing a title through the header
/// (HDM_SETITEM, as sort arrows are set) changes the list's column;
/// LVM_SETCOLUMN and LVM_DELETECOLUMN change the header's; the
/// columns' widths are the header's.
#[test]
fn the_header_and_the_columns_stay_one() {
    use crate::win32::nt6::testing::wide;
    let (ctx, mut program, list) = program_list(4, LVS_REPORT);
    fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
    let header = header_of(&ctx, list);
    let item = 0x7_1000;
    program.write_bytes(0x7_2000, &wide("Bytes")).unwrap();
    let hditem = crate::win32::x64::View::new(&program, &crate::win32::header::HDITEM, item);
    for (field, value) in [(0, 0x2 | 0x4), (2, 0x7_2000), (5, crate::win32::header::HDF_STRING | crate::win32::header::HDF_SORTUP)] {
        hditem.set(&mut program, field, value);
    }
    assert_eq!(send(&ctx, &mut program, header, 0x120C, 1, item), 1, "HDM_SETITEMW");
    assert_eq!(with_list(&ctx, list, |l| l.columns[1].0.clone()), &units("Bytes")[..]);
    assert_eq!(crate::win32::header::with_header(&ctx, header, |h| h.items[1].fmt) & crate::win32::header::HDF_SORTUP, crate::win32::header::HDF_SORTUP);
    // LVM_SETCOLUMNW: the header's title.
    program.write_bytes(0x7_2100, &wide("Größe")).unwrap();
    let column = 0x5_0000;
    let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
    for (field, value) in [(0, 0x4), (3, 0x7_2100)] {
        view.set(&mut program, field, value);
    }
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1060, 1, column), 1);
    assert_eq!(crate::win32::header::with_header(&ctx, header, |h| h.items[1].text.clone()), with_list(&ctx, list, |l| l.columns[1].0.clone()));
    // LVM_GETCOLUMNWIDTH asks the header, as Windows does: a width the
    // header has before the list hears of it (WinForms reads it while
    // HDN_ITEMCHANGED is on its way to the list).
    crate::win32::header::with_header(&ctx, header, |h| h.items[0].width = 77);
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 77);
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x101C, 0, 0), 1, "LVM_DELETECOLUMN");
    assert_eq!(send(&ctx, &mut program, header, 0x1200, 0, 0), 1);
}

/// A list in an icon view makes no header until it is asked for one
/// in report view; LVS_NOCOLUMNHEADER keeps it hidden.
#[test]
fn a_header_only_shows_in_report_view() {
    let (ctx, mut program, list) = program_list(4, LVS_ICON);
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x101F, 0, 0), 0);
    listview_proc(&ctx, &mut program, list, 0x108E, LVS_REPORT, 0);
    let header = header_of(&ctx, list);
    assert_ne!(header, 0, "LVM_SETVIEW to report view makes it");
    assert!(ctx.shared.borrow().gui.window(header).unwrap().visible);
    listview_proc(&ctx, &mut program, list, 0x108E, LVS_LIST, 0);
    assert!(!ctx.shared.borrow().gui.window(header).unwrap().visible, "hidden in list view");
    let (ctx, mut program, list) = program_list(4, LVS_REPORT | LVS_NOCOLUMNHEADER);
    let header = listview_proc(&ctx, &mut program, list, 0x101F, 0, 0);
    assert!(header != 0 && !ctx.shared.borrow().gui.window(header).unwrap().visible);
}

/// The text an item's label has now.
pub(super) fn label(ctx: &ApiContext, program: &mut Program, list: u32, index: usize) -> String {
    String::from_utf16(&display_text(ctx, program, list, index, 0)).unwrap()
}

pub(super) fn type_into(ctx: &ApiContext, edit: u32, text: &str) {
    ctx.shared.borrow_mut().gui.window_mut(edit).unwrap().text = text.as_bytes().to_vec();
}

const BEGIN: i32 = -105;
const END: i32 = -106;

/// #532: LVM_EDITLABEL opens an Edit control over the item's label
/// with its text, in the list's font, and tells the parent
/// (LVN_BEGINLABELEDIT: the item, its lParam and text); LVM_GETEDITCONTROL
/// gives it. Enter ends it: LVN_ENDLABELEDIT with the typed text, which
/// the item takes only when the parent answers TRUE; the edit goes and
/// the list has the focus again. In both layouts.
#[test]
fn enter_ends_a_label_edit_with_its_text() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_EDITLABELS);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["One", "Two"]);
        program.take();
        let edit = listview_proc(&ctx, &mut program, list, 0x1076, 1, 0);
        assert_ne!(edit, 0, "LVM_EDITLABELW");
        assert_eq!(program.take(), vec![Seen(BEGIN, 1, 0x51, Some("Two".into()))], "{ptr_size}");
        let window = ctx.shared.borrow().gui.window(edit).cloned().unwrap();
        assert_eq!((window.class.as_str(), window.parent, window.text.as_slice(), window.visible), ("Edit", list, &b"Two"[..], true));
        assert_eq!(window.wndproc, 0x7000_030C, "comctl32's label edit procedure");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1018, 0, 0), edit, "LVM_GETEDITCONTROL");
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, edit);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x102C, 1, LVIS_SELECTED | LVIS_FOCUSED), LVIS_SELECTED | LVIS_FOCUSED, "the item is selected");
        let label = item_rects(&ctx, &mut program, list, 1).unwrap().label;
        assert_eq!((window.x, window.y), (label.left, label.top - 1), "over its label");
        assert_eq!(send(&ctx, &mut program, edit, 0x0087, VK_RETURN, 0), 0x5, "it wants Enter and Escape");
        type_into(&ctx, edit, "Zwei");
        send(&ctx, &mut program, edit, 0x0100, VK_RETURN, 0);
        // (And NM_SETFOCUS, the focus back on the list, #2222.)
        assert_eq!(program.take().into_iter().filter(|s| s.0 != -7).collect::<Vec<_>>(), vec![Seen(END, 1, 0x51, Some("Zwei".into()))]);
        assert!(ctx.shared.borrow().gui.window(edit).is_none(), "the edit is gone");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1018, 0, 0), 0);
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, list);
        assert_eq!(super::tests::label(&ctx, &mut program, list, 1), "Two", "the parent answered FALSE");
        program.answers.insert(END, 1);
        let edit = listview_proc(&ctx, &mut program, list, 0x1076, 1, 0);
        type_into(&ctx, edit, "Zwei");
        send(&ctx, &mut program, edit, 0x0100, VK_RETURN, 0);
        assert_eq!(super::tests::label(&ctx, &mut program, list, 1), "Zwei", "TRUE: the item takes it");
    }
}

/// #532: Escape, LVM_CANCELEDITLABEL and an unchanged text end an edit
/// with no text (a NULL pszText), the item keeping its own; losing
/// the focus ends it with its text; a parent refusing
/// LVN_BEGINLABELEDIT (TRUE) leaves no edit; LVM_EDITLABEL past the
/// items opens none.
#[test]
fn escape_and_the_focus_end_a_label_edit() {
    let (ctx, mut program, list) = program_list(4, LVS_REPORT | LVS_EDITLABELS);
    fill(&ctx, &mut program, list, &[("Name", 100)], &["One", "Two"]);
    program.answers.insert(END, 1);
    program.take();
    let edit = listview_proc(&ctx, &mut program, list, 0x1076, 0, 0);
    type_into(&ctx, edit, "Uno");
    send(&ctx, &mut program, edit, 0x0100, VK_ESCAPE, 0);
    // (And NM_SETFOCUS, the focus back on the list, #2222.)
    assert_eq!(program.take().into_iter().filter(|s| s.0 != -7).collect::<Vec<_>>(), vec![Seen(BEGIN, 0, 0x50, Some("One".into())), Seen(END, 0, 0x50, None)]);
    assert_eq!(super::tests::label(&ctx, &mut program, list, 0), "One");
    let edit = listview_proc(&ctx, &mut program, list, 0x1076, 0, 0);
    type_into(&ctx, edit, "Uno");
    // (Without the list's NM_SETFOCUS and NM_KILLFOCUS, #2222.)
    let take = |program: &mut Program| program.take().into_iter().filter(|s| !matches!(s.0, -7 | -8)).collect::<Vec<_>>();
    listview_proc(&ctx, &mut program, list, 0x10B3, 0, 0);
    assert_eq!(take(&mut program)[1], Seen(END, 0, 0x50, None), "LVM_CANCELEDITLABEL");
    assert!(ctx.shared.borrow().gui.window(edit).is_none());
    let edit = listview_proc(&ctx, &mut program, list, 0x1076, 0, 0);
    send(&ctx, &mut program, edit, 0x0100, VK_RETURN, 0);
    assert_eq!(take(&mut program)[1], Seen(END, 0, 0x50, None), "the same text");
    // The focus elsewhere (the program's window): its text is kept.
    let edit = listview_proc(&ctx, &mut program, list, 0x1076, 0, 0);
    type_into(&ctx, edit, "Uno");
    user::set_focus(&ctx, &mut program, PARENT);
    assert_eq!(take(&mut program)[1], Seen(END, 0, 0x50, Some("Uno".into())));
    assert!(ctx.shared.borrow().gui.window(edit).is_none());
    assert_eq!(ctx.shared.borrow().gui.focus_hwnd, PARENT, "the focus stays where it went");
    assert_eq!(super::tests::label(&ctx, &mut program, list, 0), "Uno");
    // In a dialog's message loop (IsDialogMessage) Escape is the
    // edit's (DLGC_WANTALLKEYS), not the window's IDCANCEL.
    let edit = listview_proc(&ctx, &mut program, list, 0x1076, 1, 0);
    program.take();
    program.commands.clear();
    let msg = 0x7_8000;
    let view = crate::win32::x64::View::new(&program, &crate::win32::x64::MSG, msg);
    for (field, value) in [(0, edit), (1, 0x0100), (2, VK_ESCAPE), (3, 0x0001_0001)] {
        view.set(&mut program, field, value);
    }
    let import = crate::kernel::pe::ImportName::ByName("IsDialogMessageA".into());
    let handled = crate::win32::dispatch_with_memory(&ctx, &mut program, "USER32.dll", &import, &[PARENT, msg], 0).map(|o| o.value);
    assert_eq!(handled, Some(1));
    assert!(program.commands.is_empty(), "no IDCANCEL: {:?}", program.commands);
    assert_eq!(take(&mut program), vec![Seen(END, 1, 0x51, None)]);
    assert!(ctx.shared.borrow().gui.window(edit).is_none());
    // Refused.
    program.answers.insert(BEGIN, 1);
    let before = ctx.shared.borrow().gui.windows.len();
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1076, 1, 0), 0);
    assert_eq!(ctx.shared.borrow().gui.windows.len(), before, "no edit left");
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1018, 0, 0), 0);
    program.answers.clear();
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1076, 7, 0), 0, "no such item");
}

/// #532: in an LVS_EDITLABELS list with the focus, F2 edits the
/// focused item, and a second click on a selected item's label edits
/// it once the double-click time has passed (WM_TIMER) unless a double
/// click came or the button was let go off the label; without
/// LVS_EDITLABELS neither does.
#[test]
fn f2_and_a_slow_second_click_edit_a_label() {
    for style in [LVS_REPORT | LVS_EDITLABELS, LVS_REPORT] {
        let editable = style & LVS_EDITLABELS != 0;
        let (ctx, mut program, list) = program_list(4, style);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["One", "Two"]);
        let second = item_rects(&ctx, &mut program, list, 1).unwrap().text;
        let on_label = at(second.left + 3, second.top + 3);
        // The first click selects and focuses; nothing to edit yet.
        send(&ctx, &mut program, list, 0x0201, 1, on_label);
        send(&ctx, &mut program, list, 0x0202, 0, on_label);
        let timer = |ctx: &ApiContext| ctx.shared.borrow().gui.timers.iter().any(|t| t.hwnd == list && t.id == u64::from(EDIT_TIMER));
        assert!(!timer(&ctx));
        // The second: the timer, then the edit.
        send(&ctx, &mut program, list, 0x0201, 1, on_label);
        send(&ctx, &mut program, list, 0x0202, 0, on_label);
        // (Without LVS_EDITLABELS too: it selects the item again, #2398.)
        assert!(timer(&ctx));
        send(&ctx, &mut program, list, 0x0113, EDIT_TIMER, 0);
        assert!(!timer(&ctx));
        let edit = listview_proc(&ctx, &mut program, list, 0x1018, 0, 0);
        assert_eq!(edit != 0, editable, "{style:#x}");
        if editable {
            send(&ctx, &mut program, edit, 0x0100, VK_ESCAPE, 0);
        }
        // A double click edits nothing.
        send(&ctx, &mut program, list, 0x0201, 1, on_label);
        send(&ctx, &mut program, list, 0x0202, 0, on_label);
        send(&ctx, &mut program, list, 0x0203, 1, on_label);
        send(&ctx, &mut program, list, 0x0202, 0, on_label);
        assert!(!timer(&ctx), "the double click stopped it");
        send(&ctx, &mut program, list, 0x0113, EDIT_TIMER, 0);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1018, 0, 0), 0);
        // Let go off the label: no edit.
        send(&ctx, &mut program, list, 0x0201, 1, on_label);
        assert!(timer(&ctx));
        send(&ctx, &mut program, list, 0x0202, 0, at(second.right + 20, second.top + 3));
        // (A list without LVS_EDITLABELS selects the item again all the
        // same: lv2398.c "up-off", #2398.)
        assert_eq!(timer(&ctx), !editable);
        // WinForms keeps WM_LBUTTONUP from the list (Windows' list
        // takes it in WM_LBUTTONDOWN's loop): the press alone is the
        // second click.
        send(&ctx, &mut program, list, 0x0201, 1, on_label);
        send(&ctx, &mut program, list, 0x0113, EDIT_TIMER, 0);
        let edit = listview_proc(&ctx, &mut program, list, 0x1018, 0, 0);
        assert_eq!(edit != 0, editable);
        if editable {
            send(&ctx, &mut program, edit, 0x0100, VK_ESCAPE, 0);
        }
        // F2.
        send(&ctx, &mut program, list, 0x0100, VK_F2, 0);
        let edit = listview_proc(&ctx, &mut program, list, 0x1018, 0, 0);
        assert_eq!(edit != 0, editable);
        if editable {
            assert_eq!(ctx.shared.borrow().gui.window(edit).unwrap().text, b"Two");
        }
    }
}
