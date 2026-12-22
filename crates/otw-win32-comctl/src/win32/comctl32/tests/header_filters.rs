#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── The header's filter row and checkboxes (#608) ──

pub(super) const N_FILTERCHANGE: i32 = -312;
pub(super) const N_FILTERBTNCLICK: i32 = -313;
pub(super) const N_BEGINFILTEREDIT: i32 = -314;
pub(super) const N_ENDFILTEREDIT: i32 = -315;
pub(super) const N_ITEMSTATEICONCLICK: i32 = -316;

/// A list's header (Name 100, Size 60) made the program's own, in
/// `style` too, as high as it lays itself out.
pub(super) fn styled_header(ptr_size: u32, style: u32) -> (ApiContext, Program, u32, u32) {
    let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
    fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One"]);
    let header = header_to_program(&ctx, list);
    ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style |= style;
    let height = crate::win32::header::layout_height(&ctx, header);
    user::set_window_pos(&ctx, &mut program, header, 0, 0, 0, 300, height, 0x4 | 0x10);
    program.take();
    (ctx, program, list, header)
}

fn hit_header(ctx: &ApiContext, program: &mut Program, header: u32, x: i32, y: i32) -> (u32, i32) {
    let info = 0x7_6000;
    let _ = program.write_u32(info, x as u32);
    let _ = program.write_u32(info + 4, y as u32);
    let item = send(ctx, program, header, 0x1206, 0, info) as i32;
    (program.read_u32(info + 8).unwrap(), item)
}

/// Dark pixels of `hwnd`'s client in a rectangle, as painted.
pub(super) fn dark_pixels(ctx: &ApiContext, hwnd: u32, r: crate::win32::gfx::Rect) -> usize {
    (r.left..r.right).flat_map(|x| (r.top..r.bottom).map(move |y| (x, y))).filter(|&(x, y)| (0..3).all(|i| list_pixel(ctx, hwnd, x, y) >> (8 * i) & 0xFF < 0x80)).count()
}

/// #608: HDS_FILTERBAR: the header lays itself out twice as high
/// (HDM_LAYOUT), its titles over a row of filters; a hit test finds
/// an item's filter and, at its cell's right, its button; a list's
/// rows start under it. The row is drawn: each filter in a field, a
/// funnel on its button. Both layouts.
#[test]
fn a_filter_row_lies_under_the_titles() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_FILTERBAR);
        let h = ListFont::of(&ctx, list).header_height();
        let (layout, pos, rect) = (0x7_3000, 0x7_3100, 0x7_3200);
        let _ = crate::win32::gdi::write_rect(&mut program, rect, crate::win32::gfx::Rect::new(0, 0, 300, 200));
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::CBT_CREATEWND, layout);
        view.set(&mut program, 0, rect);
        view.set(&mut program, 1, pos);
        assert_eq!(send(&ctx, &mut program, header, HDM_LAYOUT, 0, layout), 1);
        let wp = crate::win32::x64::View::new(&program, &crate::win32::x64::WINDOWPOS, pos);
        // Twice as high and a pixel, as Windows' in every font
        // (lv1278-windows.txt, "HDS_FILTERBAR": 39 for titles of 19).
        assert_eq!(wp.get32(&mut program, 5), 2 * h as u32 + 1, "{ptr_size}: twice as high and a pixel");
        for (x, y, expected) in [(50, h + 3, (HHT_ONFILTER, 0)), (95, h + 3, (HHT_ONFILTERBUTTON, 0)), (130, h + 3, (HHT_ONFILTER, 1)), (150, 2 * h - 1, (HHT_ONFILTERBUTTON, 1)), (50, 3, (HHT_ONHEADER, 0)), (98, 3, (HHT_ONDIVIDER, 0)), (200, h + 3, (HHT_NOWHERE, -1))] {
            assert_eq!(hit_header(&ctx, &mut program, header, x, y), expected, "{ptr_size}: ({x}, {y})");
        }
        assert_eq!(header_height(&ctx, list), 2 * h + 1, "the list's rows under it");
        let _ = program.write_u32(0x7_5000, LVIR_BOUNDS);
        listview_proc(&ctx, &mut program, list, 0x100E, 0, 0x7_5000);
        assert_eq!(crate::win32::gdi::read_rect(&mut program, 0x7_5000).unwrap().top, 2 * h + 1);
        // Drawn: a filter's text in its field, the funnel.
        with_header(&ctx, header, |hd| hd.items[0].filter = Filter { kind: HDFT_ISSTRING, text: units("abc"), ..Filter::default() });
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        use crate::win32::gfx::Rect;
        assert!(dark_pixels(&ctx, header, Rect::new(4, h + 4, 84 - 4, 2 * h - 4)) > 5, "the filter's text");
        // An empty one shows only the grey prompt (#1357), fewer dark pixels than the text's black.
        assert!(dark_pixels(&ctx, header, Rect::new(104, h + 4, 160 - 16 - 4, 2 * h - 4)) <= 6, "an empty one");
        assert!(dark_pixels(&ctx, header, Rect::new(84 + 2, h + 2, 100 - 2, 2 * h - 2)) >= 10, "the funnel");
    }
}

/// #608: an item's filter (HDI_FILTER) is set and got as Windows
/// keeps it: its type, and a string through HDTEXTFILTER (cut to
/// cchTextMax), a number; none (HDFT_HASNOVALUE) until set.
/// HDM_CLEARFILTER empties one or all (-1), keeping their types, and
/// tells the parent once (N_FILTERCHANGE); HDM_SETFILTERCHANGETIMEOUT
/// gives the old timeout (1000 ms at first). Both layouts.
#[test]
fn filters_are_set_got_and_cleared() {
    use crate::win32::header::*;
    use crate::win32::nt6::testing::wide;
    let hdtextfilter = crate::win32::x64::Layout::new(&[crate::win32::x64::F::P, crate::win32::x64::F::D]);
    assert_eq!((hdtextfilter.size(false), hdtextfilter.size(true)), (8, 16));
    for ptr_size in [4, 8] {
        let (ctx, mut program, _, header) = styled_header(ptr_size, HDS_FILTERBAR);
        let (item, filter, text) = (0x7_1000, 0x7_1100, 0x7_1200);
        let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
        let text_filter = crate::win32::x64::View::new(&program, &hdtextfilter, filter);
        let get = |program: &mut Program, index: u32, capacity: u32| -> (u32, String, i32) {
            for (field, value) in [(0, HDI_FILTER), (9, 0), (10, filter)] {
                hditem.set(program, field, value);
            }
            text_filter.set(program, 0, text);
            text_filter.set(program, 1, capacity);
            program.write_bytes(text, &[0u8; 64]).unwrap();
            assert_eq!(send(&ctx, program, header, HDM_GETITEMW, index, item), 1);
            let number = program.read_u32(filter).unwrap() as i32;
            (hditem.get32(program, 9), crate::win32::nt6::read_text(program, text, true), number)
        };
        assert_eq!(get(&mut program, 0, 32).0, HDFT_ISSTRING | HDFT_HASNOVALUE, "{ptr_size}: none yet");
        // A string.
        program.write_bytes(0x7_1300, &wide("Report")).unwrap();
        for (field, value) in [(0, HDI_FILTER), (9, HDFT_ISSTRING), (10, filter)] {
            hditem.set(&mut program, field, value);
        }
        text_filter.set(&mut program, 0, 0x7_1300);
        text_filter.set(&mut program, 1, 32);
        assert_eq!(send(&ctx, &mut program, header, HDM_SETITEMW, 0, item), 1);
        let (kind, value, _) = get(&mut program, 0, 32);
        assert_eq!((kind, value.as_str()), (HDFT_ISSTRING, "Report"), "{ptr_size}");
        assert_eq!(get(&mut program, 0, 4).1, "Rep", "cut to cchTextMax");
        // A number.
        let _ = program.write_u32(filter, 42);
        for (field, value) in [(0, HDI_FILTER), (9, HDFT_ISNUMBER), (10, filter)] {
            hditem.set(&mut program, field, value);
        }
        assert_eq!(send(&ctx, &mut program, header, HDM_SETITEMW, 1, item), 1);
        let _ = program.write_u32(filter, 0);
        let (kind, _, number) = get(&mut program, 1, 32);
        assert_eq!((kind, number), (HDFT_ISNUMBER, 42), "{ptr_size}");
        program.take();
        // Cleared: one, then all, the parent told once each.
        assert_eq!(send(&ctx, &mut program, header, HDM_CLEARFILTER, 0, 0), 1);
        assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None)]);
        assert_eq!(get(&mut program, 0, 32).0, HDFT_ISSTRING | HDFT_HASNOVALUE);
        assert_eq!(get(&mut program, 1, 32).0, HDFT_ISNUMBER, "the other kept");
        assert_eq!(send(&ctx, &mut program, header, HDM_CLEARFILTER, u32::MAX, 0), 1);
        assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, -1, -1, None)]);
        assert_eq!(get(&mut program, 1, 32).0, HDFT_ISNUMBER | HDFT_HASNOVALUE, "its type kept");
        assert_eq!(send(&ctx, &mut program, header, HDM_CLEARFILTER, 5, 0), 0, "no such item");
        assert_eq!(send(&ctx, &mut program, header, HDM_SETFILTERCHANGETIMEOUT, 0, 500), 1000);
        assert_eq!(send(&ctx, &mut program, header, HDM_SETFILTERCHANGETIMEOUT, 0, 300), 500);
    }
}

/// #619: HDM_SETFILTERCHANGETIMEOUT and HDM_EDITFILTER answer as
/// Windows does in Wine's tests (dlls/comctl32/tests/header.c,
/// test_hdm_filterMessages, on a header without HDS_FILTERBAR): the
/// old timeout (1000 at first; 0 changes nothing, -100 is kept),
/// not the filter's index MSDN gives; HDM_CLEARFILTER and
/// HDM_EDITFILTER TRUE. Both layouts.
#[test]
fn filter_messages_answer_as_windows_does() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, _, header) = styled_header(ptr_size, 0);
        let set = |program: &mut Program, wparam: u32, timeout: i32| send(&ctx, program, header, HDM_SETFILTERCHANGETIMEOUT, wparam, timeout as u32) as i32;
        assert_eq!(set(&mut program, 0, 0), 1000, "{ptr_size}");
        assert_eq!(set(&mut program, 0, 0), 1000, "0 changes nothing");
        assert_eq!(set(&mut program, 0, -100), 1000);
        assert_eq!(set(&mut program, 1, 100), -100, "a negative one kept");
        assert_eq!(set(&mut program, 1, -100), 100);
        assert_eq!(set(&mut program, 1, 100), -100);
        assert_eq!(send(&ctx, &mut program, header, HDM_CLEARFILTER, 0, 1), 1);
        assert_eq!(send(&ctx, &mut program, header, HDM_EDITFILTER, 1, 0), 1, "{ptr_size}");
        let edit = with_header(&ctx, header, |hd| hd.filter_edit).expect("an edit").hwnd;
        assert_eq!(ctx.shared.borrow().gui.window(edit).map(|w| w.parent), Some(header), "the header's child");
    }
}

pub(super) const N_ITEMKEYDOWN: i32 = -317;
pub(super) const N_DROPDOWN: i32 = -318;
pub(super) const N_OVERFLOWCLICK: i32 = -319;

/// #619: an HDF_SPLITBUTTON item has a drop-down part at its right
/// (HDM_GETITEMDROPDOWNRECT, in the header's parent's coordinates;
/// FALSE for another item); a hit test finds it (HHT_ONDROPDOWN, its
/// divider a few pixels at the right still); a click on it is
/// N_DROPDOWN, no title click; it is drawn while the pointer is over
/// the item, and not once it leaves (WM_MOUSELEAVE). Both layouts.
#[test]
fn a_split_items_drop_down_part_is_clicked() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_BUTTONS);
        let h = ListFont::of(&ctx, list).header_height();
        with_header(&ctx, header, |hd| hd.items[1].fmt |= HDF_SPLITBUTTON);
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().x = 7;
        let rect = 0x7_3300;
        assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMDROPDOWNRECT, 1, rect), 1, "{ptr_size}");
        assert_eq!(crate::win32::gdi::read_rect(&mut program, rect), Some(crate::win32::gfx::Rect::new(144 + 7, 0, 160 + 7, h)));
        assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMDROPDOWNRECT, 0, rect), 0, "not a split one");
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().x = 0;
        assert_eq!(hit_header(&ctx, &mut program, header, 150, 3), (HHT_ONDROPDOWN, 1), "{ptr_size}");
        assert_eq!(hit_header(&ctx, &mut program, header, 158, 3), (HHT_ONDIVIDER, 1), "its divider");
        assert_eq!(hit_header(&ctx, &mut program, header, 120, 3), (HHT_ONHEADER, 1));
        assert_eq!(hit_header(&ctx, &mut program, header, 94, 3), (HHT_ONDIVIDER, 0), "another's divider");
        send(&ctx, &mut program, header, 0x0201, 0, at(150, 3));
        send(&ctx, &mut program, header, 0x0202, 0, at(150, 3));
        assert_eq!(program.take(), vec![Seen(N_DROPDOWN, 1, -1, None)], "{ptr_size}");
        // Drawn while hot.
        use crate::win32::gfx::Rect;
        let arrow = Rect::new(147, 3, 159, h - 3);
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert_eq!(dark_pixels(&ctx, header, arrow), 0, "{ptr_size}: not hot");
        send(&ctx, &mut program, header, 0x0200, 0, at(120, 3));
        assert_eq!(ctx.shared.borrow().gui.mouse_leave, header, "told when the pointer leaves");
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert!(dark_pixels(&ctx, header, arrow) >= 6, "{ptr_size}: the arrow");
        send(&ctx, &mut program, header, 0x02A3, 0, 0);
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert_eq!(dark_pixels(&ctx, header, arrow), 0, "{ptr_size}: gone");
    }
}

/// #619: HDS_OVERFLOW: when the items do not fit, an overflow button
/// at the header's right (HDM_GETOVERFLOWRECT, in screen
/// coordinates; FALSE while they fit); a hit test finds it
/// (HHT_ONOVERFLOW) and a click is N_OVERFLOWCLICK with the first
/// item not shown whole. Drawn with a chevron. Both layouts.
#[test]
fn the_overflow_button_shows_what_does_not_fit() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_OVERFLOW);
        let h = ListFont::of(&ctx, list).header_height();
        let rect = 0x7_3300;
        assert_eq!(send(&ctx, &mut program, header, HDM_GETOVERFLOWRECT, 0, rect), 0, "{ptr_size}: they fit");
        user::set_window_pos(&ctx, &mut program, header, 0, 0, 0, 120, h, 0x4 | 0x10);
        program.take();
        assert_eq!(send(&ctx, &mut program, header, HDM_GETOVERFLOWRECT, 0, rect), 1, "{ptr_size}");
        let (ox, oy) = user::client_screen_origin(&ctx.shared.borrow().gui, header);
        assert_eq!(crate::win32::gdi::read_rect(&mut program, rect), Some(crate::win32::gfx::Rect::new(104 + ox, oy, 120 + ox, h + oy)));
        assert_eq!(hit_header(&ctx, &mut program, header, 110, 3), (HHT_ONOVERFLOW, -1), "{ptr_size}");
        send(&ctx, &mut program, header, 0x0201, 0, at(110, 3));
        assert_eq!(program.take(), vec![Seen(N_OVERFLOWCLICK, 1, -1, None)], "{ptr_size}");
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert!(dark_pixels(&ctx, header, crate::win32::gfx::Rect::new(106, 3, 118, h - 3)) >= 10, "{ptr_size}: the chevron");
        // Without the style: the item there.
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style &= !HDS_OVERFLOW;
        assert_eq!(hit_header(&ctx, &mut program, header, 110, 3).1, 1);
        assert_eq!(send(&ctx, &mut program, header, HDM_GETOVERFLOWRECT, 0, rect), 0);
    }
}

/// #619: the header keeps a keyboard focus: HDM_GETFOCUSEDITEM (0 at
/// first), HDM_SETFOCUSEDITEM (lParam; FALSE past the items), an
/// item's HDIS_FOCUSED (HDI_STATE, got and set). A key with the focus
/// is N_ITEMKEYDOWN (the focused item, the key in iButton); Left and
/// Right move the focus, Space clicks its checkbox
/// (N_ITEMSTATEICONCLICK). A dotted rectangle on the focused item
/// while the header has the focus. Both layouts.
#[test]
fn the_header_keeps_a_keyboard_focus() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_CHECKBOXES);
        let h = ListFont::of(&ctx, list).header_height();
        assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 0, "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, header, HDM_SETFOCUSEDITEM, 0, 1), 1);
        assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 1);
        assert_eq!(send(&ctx, &mut program, header, HDM_SETFOCUSEDITEM, 0, 5), 0, "no such item");
        let item = 0x7_1000;
        let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
        let state = |program: &mut Program, index: u32| {
            hditem.set(program, 0, HDI_STATE);
            hditem.set(program, 11, 0);
            send(&ctx, program, header, HDM_GETITEMW, index, item);
            hditem.get32(program, 11)
        };
        assert_eq!((state(&mut program, 0), state(&mut program, 1)), (0, HDIS_FOCUSED), "{ptr_size}");
        hditem.set(&mut program, 0, HDI_STATE);
        hditem.set(&mut program, 11, HDIS_FOCUSED);
        assert_eq!(send(&ctx, &mut program, header, HDM_SETITEMW, 0, item), 1);
        assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 0, "set by HDIS_FOCUSED");
        program.take();
        // Keys.
        ctx.shared.borrow_mut().gui.focus_hwnd = header;
        send(&ctx, &mut program, header, 0x0100, 0x27, 0);
        assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 1, "{ptr_size}: Right");
        send(&ctx, &mut program, header, 0x0100, 0x25, 0);
        assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 0, "Left");
        send(&ctx, &mut program, header, 0x0100, 0x25, 0);
        assert_eq!(send(&ctx, &mut program, header, HDM_GETFOCUSEDITEM, 0, 0), 0, "the first still");
        assert_eq!(program.take(), vec![Seen(N_ITEMKEYDOWN, 0, 0x27, None), Seen(N_ITEMKEYDOWN, 1, 0x25, None), Seen(N_ITEMKEYDOWN, 0, 0x25, None)], "{ptr_size}");
        send(&ctx, &mut program, header, 0x0100, 0x20, 0);
        assert_eq!(program.take(), vec![Seen(N_ITEMKEYDOWN, 0, 0x20, None)], "no checkbox: nothing more");
        with_header(&ctx, header, |hd| hd.items[0].fmt |= HDF_CHECKBOX);
        send(&ctx, &mut program, header, 0x0100, 0x20, 0);
        assert_eq!(program.take(), vec![Seen(N_ITEMKEYDOWN, 0, 0x20, None), Seen(N_ITEMSTATEICONCLICK, 0, (HDF_STRING | HDF_CHECKBOX) as i32, None)], "{ptr_size}");
        // The focus rectangle, on the second item's left.
        with_header(&ctx, header, |hd| hd.items[0].fmt &= !HDF_CHECKBOX);
        send(&ctx, &mut program, header, HDM_SETFOCUSEDITEM, 0, 1);
        let line = crate::win32::gfx::Rect::new(103, 3, 104, h - 3);
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert!(dark_pixels(&ctx, header, line) >= 3, "{ptr_size}: the focus rectangle");
        ctx.shared.borrow_mut().gui.focus_hwnd = 0;
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert_eq!(dark_pixels(&ctx, header, line), 0, "{ptr_size}: none without the focus");
    }
}

/// #608: a click on a filter edits it in place: an Edit over its cell
/// with its value and the focus (N_BEGINFILTEREDIT). Typing starts
/// the timeout, after which the filter changes (N_FILTERCHANGE);
/// Enter keeps what was typed (N_FILTERCHANGE, N_ENDFILTEREDIT),
/// Escape drops it; HDM_EDITFILTER edits one; a number's edit takes
/// digits. Both layouts.
#[test]
fn a_filter_is_typed_in_place() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_FILTERBAR);
        let h = ListFont::of(&ctx, list).header_height();
        with_header(&ctx, header, |hd| hd.items[0].filter = Filter { kind: HDFT_ISSTRING, text: units("abc"), ..Filter::default() });
        send(&ctx, &mut program, header, 0x0201, 0, at(50, h + 3));
        let edit = with_header(&ctx, header, |hd| hd.filter_edit).expect("an edit").hwnd;
        let window = ctx.shared.borrow().gui.window(edit).cloned().unwrap();
        assert_eq!((window.class.as_str(), window.parent, window.text.as_slice()), ("Edit", header, &b"abc"[..]), "{ptr_size}");
        // (6 in from the cell's sides, its button 17 wide: Windows',
        // hd1288-windows.txt.)
        assert_eq!((window.x, window.y, window.width), (6, h + 2, 83 - 6 - 6), "over the cell, left of the button");
        assert_eq!(ctx.shared.borrow().gui.focus_hwnd, edit);
        assert_eq!(program.take(), vec![Seen(N_BEGINFILTEREDIT, 0, -1, None)]);
        // Typed: the timeout runs; when it is up the filter changes.
        type_into(&ctx, edit, "abcd");
        send(&ctx, &mut program, header, 0x0111, 0x300 << 16, edit);
        let timer = ctx.shared.borrow().gui.timers.iter().find(|t| t.hwnd == header).map(|t| (t.id, t.interval));
        assert_eq!(timer, Some((0x4846, 1000)));
        assert_eq!(program.take(), vec![]);
        header_proc(&ctx, &mut program, header, 0x0113, 0x4846, 0);
        assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None)]);
        assert_eq!(with_header(&ctx, header, |hd| hd.items[0].filter.text.clone()), &units("abcd")[..]);
        assert!(ctx.shared.borrow().gui.timers.iter().all(|t| t.hwnd != header));
        // Enter: what was typed kept.
        type_into(&ctx, edit, "xyz");
        send(&ctx, &mut program, edit, 0x0100, 0x0D, 0);
        assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None), Seen(N_ENDFILTEREDIT, 0, -1, None)], "{ptr_size}");
        assert!(ctx.shared.borrow().gui.window(edit).is_none(), "the edit gone");
        assert_eq!(with_header(&ctx, header, |hd| (hd.items[0].filter.text.clone(), hd.filter_edit)), (units("xyz"), None));
        // HDM_EDITFILTER; Escape drops what was typed.
        assert_eq!(send(&ctx, &mut program, header, HDM_EDITFILTER, 1, 0), 1);
        let edit = with_header(&ctx, header, |hd| hd.filter_edit).unwrap().hwnd;
        type_into(&ctx, edit, "q");
        send(&ctx, &mut program, edit, 0x0100, 0x1B, 0);
        assert_eq!(program.take(), vec![Seen(N_BEGINFILTEREDIT, 1, -1, None), Seen(N_ENDFILTEREDIT, 1, -1, None)]);
        assert_eq!(with_header(&ctx, header, |hd| hd.items[1].filter.has_no_value()), true);
        // A number: digits only, taken as one.
        with_header(&ctx, header, |hd| hd.items[1].filter = Filter { kind: HDFT_ISNUMBER | HDFT_HASNOVALUE, ..Filter::default() });
        send(&ctx, &mut program, header, 0x0201, 0, at(130, h + 3));
        let edit = with_header(&ctx, header, |hd| hd.filter_edit).unwrap().hwnd;
        assert_eq!(ctx.shared.borrow().gui.window(edit).unwrap().style & 0x2000, 0x2000, "ES_NUMBER");
        type_into(&ctx, edit, "12");
        send(&ctx, &mut program, edit, 0x0100, 0x0D, 0);
        assert_eq!(with_header(&ctx, header, |hd| (hd.items[1].filter.kind, hd.items[1].filter.number)), (HDFT_ISNUMBER, 12), "{ptr_size}");
        // Without HDS_FILTERBAR Windows edits it all the same
        // (#619): TRUE.
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style &= !HDS_FILTERBAR;
        program.take();
        assert_eq!(send(&ctx, &mut program, header, HDM_EDITFILTER, 0, 0), 1, "{ptr_size}");
        assert!(with_header(&ctx, header, |hd| hd.filter_edit).is_some());
        assert_eq!(send(&ctx, &mut program, header, HDM_EDITFILTER, 9, 1), 0, "no such item");
    }
}

/// #608: a click on a filter's button is N_FILTERBTNCLICK (the
/// item and the button's rectangle); answered TRUE, the filter
/// changed (N_FILTERCHANGE). Both layouts.
#[test]
fn a_filter_button_click_may_change_the_filter() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_FILTERBAR);
        let h = ListFont::of(&ctx, list).header_height();
        send(&ctx, &mut program, header, 0x0201, 0, at(95, h + 3));
        // (The button down to the header's bottom: twice the titles and
        // a pixel, lv1278-windows.txt; 17 wide, hd1288-windows.txt.)
        assert_eq!(program.take(), vec![Seen(N_FILTERBTNCLICK, 0, 83, Some(format!("83 {h} 100 {}", 2 * h + 1)))], "{ptr_size}");
        program.answers.insert(N_FILTERBTNCLICK, 1);
        send(&ctx, &mut program, header, 0x0201, 0, at(150, h + 3));
        assert_eq!(program.take(), vec![Seen(N_FILTERBTNCLICK, 1, 143, Some(format!("143 {h} 160 {}", 2 * h + 1))), Seen(N_FILTERCHANGE, 1, -1, None)]);
    }
}

/// #608: HDS_CHECKBOXES: an HDF_CHECKBOX item shows a checkbox before
/// its title (ticked with HDF_CHECKED); a hit test finds it
/// (HHT_ONITEMSTATEICON) and a click on it is N_ITEMSTATEICONCLICK
/// with the item's format, no click on the title; the header ticks
/// nothing itself (the parent does, HDM_SETITEM). A list keeps its
/// header's (#636). Both layouts.
#[test]
fn a_header_checkbox_click_tells_the_parent() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list, header) = styled_header(ptr_size, HDS_CHECKBOXES);
        let h = ListFont::of(&ctx, list).header_height();
        with_header(&ctx, header, |hd| hd.items[0].fmt |= HDF_CHECKBOX | HDF_CHECKED);
        let check = checkbox_rect(crate::win32::gfx::Rect::new(0, 0, 100, h));
        let (cx, cy) = (check.left + 6, check.top + 6);
        assert_eq!(hit_header(&ctx, &mut program, header, cx, cy), (HHT_ONITEMSTATEICON, 0), "{ptr_size}");
        assert_eq!(hit_header(&ctx, &mut program, header, 130, cy), (HHT_ONHEADER, 1), "no checkbox there");
        let fmt = with_header(&ctx, header, |hd| hd.items[0].fmt);
        send(&ctx, &mut program, header, 0x0201, 0, at(cx, cy));
        send(&ctx, &mut program, header, 0x0202, 0, at(cx, cy));
        assert_eq!(program.take(), vec![Seen(N_ITEMSTATEICONCLICK, 0, fmt as i32, None)], "{ptr_size}");
        assert_eq!(with_header(&ctx, header, |hd| hd.items[0].fmt), fmt, "the parent ticks it");
        // Drawn: the tick when HDF_CHECKED, none without.
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        let inside = crate::win32::gfx::Rect::new(check.left + 2, check.top + 2, check.right - 2, check.bottom - 2);
        assert!(dark_pixels(&ctx, header, inside) >= 10, "ticked");
        with_header(&ctx, header, |hd| hd.items[0].fmt &= !HDF_CHECKED);
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert_eq!(dark_pixels(&ctx, header, inside), 0, "not ticked");
        // Without HDS_CHECKBOXES: a title.
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style &= !HDS_CHECKBOXES;
        assert_eq!(hit_header(&ctx, &mut program, header, cx, cy), (HHT_ONHEADER, 0));
        // Through a list: kept by the list (#636; it ticks its rows,
        // a_lists_header_checkbox_ticks_every_row).
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &[]);
        let header = header_of(&ctx, list);
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style |= HDS_CHECKBOXES;
        with_header(&ctx, header, |hd| hd.items[0].fmt |= HDF_CHECKBOX);
        program.take();
        send(&ctx, &mut program, header, 0x0201, 0, at(cx, cy));
        assert_eq!(program.take(), vec![], "{ptr_size}");
    }
}

/// #608: what a filter typed is taken as: a string's text (none when
/// empty), a number's value (none when not one); a date stays.
#[test]
fn typed_filters_take_their_type() {
    use crate::win32::header::*;
    let string = Filter::default();
    assert_eq!(string.typed(&units("ab")).text, &units("ab")[..]);
    assert!(string.typed(&units("")).has_no_value());
    let number = Filter { kind: HDFT_ISNUMBER | HDFT_HASNOVALUE, ..Filter::default() };
    assert_eq!((number.typed(&units(" -7")).kind, number.typed(&units(" -7")).number), (HDFT_ISNUMBER, -7));
    assert_eq!(number.typed(&units("x")).kind, HDFT_ISNUMBER | HDFT_HASNOVALUE);
    assert_eq!(number.typed(&units("12")).shown(), &units("12")[..]);
    let date = Filter { kind: HDFT_ISDATE, date: [2026, 12, 4, 17, 0, 0, 0, 0], ..Filter::default() };
    assert_eq!(date.typed(&units("x")), date);
    assert_eq!(date.shown(), &units("2026-12-17")[..]);
    // #626: drawn in the locale's short date, as its picker shows it.
    assert_eq!(date.shown_in(&ApiContext::default()), &units("12/17/2026")[..]);
    assert_eq!(number.typed(&units("12")).shown_in(&ApiContext::default()), &units("12")[..]);
    assert_eq!(date.cleared().kind, HDFT_ISDATE | HDFT_HASNOVALUE);
    // #619: a date typed: a whole one (a Thursday), none when empty,
    // as it was while half typed or not a date.
    assert_eq!(date.typed(&units("2026-12-17")), date);
    assert_eq!(date.typed(&units("2027/1/5")).date, [2027, 1, 2, 5, 0, 0, 0, 0]);
    assert_eq!(date.typed(&units("2024-02-29")).date[2], 4);
    assert_eq!(date.typed(&units("2025-02-29")), date, "not a date");
    assert_eq!(date.typed(&units("2027-1")), date, "half typed");
    assert!(date.typed(&units("")).has_no_value());
}

// ── List view split-button columns and column overflow (#627) ──

const LVN_COLUMNDROPDOWN_: i32 = -164;
const LVN_COLUMNOVERFLOWCLICK_: i32 = -166;

/// Columns Name 100 and Size 60, Size an LVCFMT_SPLITBUTTON one.
fn split_columns(ctx: &ApiContext, program: &mut Program, list: u32) {
    use crate::win32::nt6::testing::wide;
    for (index, (title, width, fmt)) in [("Name", 100, 0), ("Size", 60, 0x0100_0000u32)].into_iter().enumerate() {
        let text = 0x6_0000 + 0x100 * index as u32;
        program.write_bytes(text, &wide(title)).unwrap();
        let column = 0x5_0000;
        let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVCOLUMN, column);
        for (field, value) in [(0, 0x7), (1, fmt), (2, width as u32), (3, text)] {
            view.set(program, field, value);
        }
        assert_eq!(listview_proc(ctx, program, list, 0x1061, index as u32, column), index as u32);
    }
}

/// #627: an LVCFMT_SPLITBUTTON column has the header's drop-down
/// part (LVM_GETCOLUMNDROPDOWNRECT; FALSE for another column); a
/// click on it is the list's LVN_COLUMNDROPDOWN (iItem -1, the
/// column in iSubItem), the header's HDN_DROPDOWN not handed on; the
/// format reads back (LVM_GETCOLUMN). Both layouts.
#[test]
fn a_split_button_columns_drop_down_is_the_lists() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        split_columns(&ctx, &mut program, list);
        let header = header_of(&ctx, list);
        let h = ListFont::of(&ctx, list).header_height();
        let rect = 0x7_3300;
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x10A2, 1, rect), 1, "{ptr_size}");
        assert_eq!(crate::win32::gdi::read_rect(&mut program, rect), Some(crate::win32::gfx::Rect::new(144, 0, 160, h)));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x10A2, 0, rect), 0, "{ptr_size}: not a split one");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x10A2, 1, 0), 0, "no RECT");
        let column = 0x5_0000;
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
        view.set(&mut program, 0, 1);
        view.set(&mut program, 1, 0);
        listview_proc(&ctx, &mut program, list, 0x105F, 1, column);
        assert_eq!(view.get32(&mut program, 1) & 0x0100_0000, 0x0100_0000, "{ptr_size}: LVCFMT_SPLITBUTTON kept");
        program.take();
        send(&ctx, &mut program, header, 0x0201, 0, at(150, 3));
        send(&ctx, &mut program, header, 0x0202, 0, at(150, 3));
        let seen: Vec<Seen> = program.take().into_iter().filter(|s| s.0 != -16).collect();
        assert_eq!(seen, vec![Seen(LVN_COLUMNDROPDOWN_, -1, 1, None)], "{ptr_size}");
    }
}

/// #627: LVM_GETFOCUSEDCOLUMN is the header's focused item while the
/// header has the keyboard focus, else -1; a key there
/// (HDN_ITEMKEYDOWN) stays with the list, as Windows' does (Wine's
/// tests, listview.c test_header_notification2). Both layouts.
#[test]
fn the_focused_column_is_the_headers_and_its_keys_stay() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        split_columns(&ctx, &mut program, list);
        let header = header_of(&ctx, list);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x10BA, 0, 0), u32::MAX, "{ptr_size}: no focus");
        ctx.shared.borrow_mut().gui.focus_hwnd = header;
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x10BA, 0, 0), 0, "{ptr_size}");
        program.take();
        send(&ctx, &mut program, header, 0x0100, 0x27, 0);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x10BA, 0, 0), 1, "{ptr_size}: Right");
        assert_eq!(program.take(), vec![], "{ptr_size}: HDN_ITEMKEYDOWN not handed on");
    }
}

/// #627: LVS_EX_HEADERINALLVIEWS shows the header in the icon views
/// too, the items under it; with LVS_EX_COLUMNOVERFLOW there it has
/// the overflow button (HDS_OVERFLOW), whose click is the list's
/// LVN_COLUMNOVERFLOWCLICK (the first column not shown whole in
/// iSubItem). Report view and the styles cleared: none. Both layouts.
#[test]
fn columns_overflow_in_the_icon_views() {
    use crate::win32::header::HDS_OVERFLOW;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_ICON);
        fill(&ctx, &mut program, list, &[("Name", 200), ("Size", 200)], &["One"]);
        let header = header_of(&ctx, list);
        let shown = |ctx: &ApiContext| ctx.shared.borrow().gui.window(header).map(|w| (w.visible, w.style & HDS_OVERFLOW != 0));
        assert_eq!(shown(&ctx), Some((false, false)), "{ptr_size}: hidden in icon view");
        let first = |ctx: &ApiContext, program: &mut Program| item_rects(ctx, program, list, 0).unwrap().bounds.top;
        let top = first(&ctx, &mut program);
        const STYLES: u32 = LVS_EX_HEADERINALLVIEWS | LVS_EX_COLUMNOVERFLOW;
        listview_proc(&ctx, &mut program, list, 0x1036, STYLES, STYLES);
        assert_eq!(shown(&ctx), Some((true, true)), "{ptr_size}");
        let h = ListFont::of(&ctx, list).header_height();
        assert_eq!(first(&ctx, &mut program), top + h, "{ptr_size}: the items under the header");
        program.take();
        send(&ctx, &mut program, header, 0x0201, 0, at(290, 3));
        send(&ctx, &mut program, header, 0x0202, 0, at(290, 3));
        let seen: Vec<Seen> = program.take().into_iter().filter(|s| s.0 != -16).collect();
        assert_eq!(seen, vec![Seen(LVN_COLUMNOVERFLOWCLICK_, -1, 1, None)], "{ptr_size}");
        // Report view scrolls instead.
        let style = ctx.shared.borrow().gui.window(list).unwrap().style;
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style = style | LVS_REPORT;
        listview_proc(&ctx, &mut program, list, 0x1036, STYLES, STYLES);
        assert_eq!(shown(&ctx), Some((true, false)), "{ptr_size}: report view");
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style = style;
        listview_proc(&ctx, &mut program, list, 0x1036, STYLES, 0);
        assert_eq!(shown(&ctx), Some((false, false)), "{ptr_size}: cleared");
        assert_eq!(first(&ctx, &mut program), top);
    }
}
