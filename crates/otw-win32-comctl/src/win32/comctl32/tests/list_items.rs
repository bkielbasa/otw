#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;


#[test]
fn small_icons_lay_out_left_to_right_and_lists_top_to_bottom() {
    // WinForms' ListView, View.SmallIcon with a 16x16 ImageList (#171).
    // (#976; Windows, lvicon927.c, run 50481418143: small icons are 96
    // and their image apart, whatever their labels, and the image and
    // a pixel high: 112 x 17, 128 x 33, and 96 x 16 with no image
    // list.)
    let none = (None, None);
    let cell = icon_cell_size(LVS_SMALLICON, Some((16, 16)), 30, ROW_HEIGHT, none, None);
    assert_eq!(cell, (112, 17));
    assert_eq!(icon_cell_size(LVS_SMALLICON, Some((32, 32)), 300, ROW_HEIGHT, none, None), (128, 33));
    assert_eq!(icon_cell_size(LVS_SMALLICON, None, 300, ROW_HEIGHT, none, None), (96, 16));
    // A list view's column as measured on leaving large icons.
    assert_eq!(icon_cell_size(LVS_SMALLICON, Some((16, 16)), 300, ROW_HEIGHT, none, Some(67)), (67, 17));
    assert_eq!(icon_cell(0, 2, false, cell), crate::win32::gfx::Rect::sized(0, 0, cell.0, cell.1));
    assert_eq!(icon_cell(1, 2, false, cell).left, cell.0, "beside the first");
    assert_eq!(icon_cell(2, 2, false, cell).top, cell.1, "two to a row");
    assert_eq!(icon_cell(1, 2, true, cell).top, cell.1, "a list goes down");
    assert_eq!(icon_cell(2, 2, true, cell).left, cell.0, "then right");
    // Large icons: SM_CXICONSPACING, or what LVM_SETICONSPACING said.
    assert_eq!(icon_cell_size(LVS_ICON, Some((32, 32)), 30, ROW_HEIGHT, none, None), (75, 75));
    assert_eq!(icon_cell_size(LVS_ICON, None, 30, ROW_HEIGHT, (Some(60), None), None), (60, 43));
    // A list view's column: the widest label and 12, 96 at least,
    // and its image; or what LVM_SETCOLUMNWIDTH said.
    assert_eq!(icon_cell_size(LVS_LIST, None, 30, 16, none, None), (96, 16));
    assert_eq!(icon_cell_size(LVS_LIST, Some((16, 16)), 30, 16, none, None), (112, 17));
    assert_eq!(icon_cell_size(LVS_LIST, None, 283, 16, none, None), (295, 16));
    assert_eq!(icon_cell_size(LVS_LIST, None, 283, 16, none, Some(70)), (70, 16));
    // A taller row of text (a TrueType font's) makes the cells taller.
    assert_eq!(icon_cell_size(LVS_SMALLICON, Some((16, 16)), 30, 21, none, None).1, 21);
}

#[test]
fn a_list_keeps_its_image_lists_view_and_item_images() {
    // LVM_SETIMAGELIST(LVSIL_SMALL), items with LVIF_IMAGE; a list in
    // an icon view has no column header, and a click picks the item
    // whose cell it is in.
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = list(&ctx, LVS_SMALLICON);
    let images = 0x00A1_0001;
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(images, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1003, 1, images), 0, "no list before");
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1002, 1, 0), images);
    let item = 0x1000;
    for (index, label) in [b"One\0", b"Two\0"].iter().enumerate() {
        memory.write_bytes(0x1100 + index as u32 * 16, &label[..]).unwrap();
        let lvitem = crate::win32::x64::View::new(&mut memory, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(0, 1 | LVIF_IMAGE), (1, index as u32), (5, 0x1100 + index as u32 * 16), (7, index as u32 + 1)] {
            lvitem.set(&mut memory, field, value);
        }
        listview_proc(&ctx, &mut memory, hwnd, 0x1007, 0, item);
    }
    let lvitem = crate::win32::x64::View::new(&mut memory, &crate::win32::x64::LVITEM, item);
    for (field, value) in [(0, LVIF_IMAGE), (1, 1), (7, 0)] {
        lvitem.set(&mut memory, field, value);
    }
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1005, 0, item), 1);
    assert_eq!(lvi(&mut memory, item, 7), 2, "LVM_GETITEM: the second item's image");
    assert_eq!(header_height(&ctx, hwnd), 0, "no header in small icon view");
    // (Version 5 has no LVM_GETVIEW and no LVM_SETVIEW: 0, #2433.)
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x108F, 0, 0), 0);
    assert_eq!(view_of(&ctx, hwnd), LVS_SMALLICON);
    // A click in the second item's cell (right of the first) is on it.
    let cell = icon_cell_size(LVS_SMALLICON, Some((16, 16)), user::text_width(b"Two").max(user::text_width(b"One")), ROW_HEIGHT, (None, None), None);
    let second = icon_cell(1, client_size(&ctx, hwnd).0 / cell.0, false, cell);
    assert_eq!(second.top, 0, "beside the first");
    assert_eq!(icon_item_at(&ctx, &mut memory, hwnd, LVS_SMALLICON, second.left + 3, second.top + 3), Some(1));
    assert_eq!(icon_item_at(&ctx, &mut memory, hwnd, LVS_SMALLICON, 3, 3), Some(0));
    assert_eq!(icon_item_at(&ctx, &mut memory, hwnd, LVS_SMALLICON, 5, 150), None);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x108E, LVS_REPORT, 0), 0, "LVM_SETVIEW");
    assert_eq!(header_height(&ctx, hwnd), 0);
    set_list_view(&ctx, &mut memory, hwnd, LVS_REPORT);
    assert_eq!(header_height(&ctx, hwnd), HEADER_HEIGHT);
}

#[test]
fn callback_texts_are_kept_apart() {
    let mut item = ListItem::default();
    item.set_text(0, None);
    item.set_text(2, Some(units("size")));
    assert!(item.is_callback(0));
    assert!(!item.is_callback(2));
    assert_eq!(item.texts[2], &units("size")[..]);
    item.set_text(0, Some(units("name")));
    assert!(!item.is_callback(0));
    // A subitem never given a text is asked for, as on Windows.
    assert!(item.is_callback(1));
    assert!(!ListItem::default().is_callback(0));
}

#[test]
fn items_inserted_with_text_callbacks() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = list(&ctx, 0x1); // LVS_REPORT
    // LVM_INSERTITEMW: mask LVIF_TEXT, item 0, pszText LPSTR_TEXTCALLBACK.
    let item = 0x2_0000;
    for (offset, value) in [(0, 1), (4, 0), (20, LPSTR_TEXTCALLBACK)] {
        memory.write_u32(item + offset, value);
    }
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x104D, 0, item), 0);
    let kept = with_list(&ctx, hwnd, |list| list.items.get(0).unwrap());
    assert!(kept.is_callback(0));
    // A plain text is kept and given back as it is.
    let text = 0x2_0100;
    memory.write_bytes(text, b"7-Zip\0");
    for (offset, value) in [(0, 1), (4, 1), (20, text)] {
        memory.write_u32(item + offset, value);
    }
    listview_proc(&ctx, &mut memory, hwnd, 0x1007, 0, item);
    assert_eq!(display_text(&ctx, &mut memory, hwnd, 1, 0), &units("7-Zip")[..]);
}

#[test]
fn owner_data_lists_have_the_count_they_are_given() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = list(&ctx, 0x1 | LVS_OWNERDATA);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102F, 4, 0), 1); // LVM_SETITEMCOUNT
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 4); // LVM_GETITEMCOUNT
    assert!(with_list(&ctx, hwnd, |list| (0..4).all(|i| list.items.get(i).is_some_and(|i| i.is_callback(0) && i.is_callback(3)))));
    assert!(with_list(&ctx, hwnd, |list| list.items.get(4).is_none()));
    // The count is an int: a negative one is FALSE, and the list
    // keeps its count.
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102F, u32::MAX, 0), 0);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 4);
    // A virtual list keeps no text (LVM_SETITEMTEXT, LVM_SETITEM with
    // LVIF_TEXT): FALSE, as on Windows.
    let item = 0x2_0000;
    let text = 0x2_0100;
    memory.write_bytes(text, b"x\0");
    for (offset, value) in [(0, 1), (4, 0), (8, 0x7FFF_FFFF), (20, text)] {
        memory.write_u32(item + offset, value);
    }
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102E, 0, item), 0); // LVM_SETITEMTEXTA
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1006, 0, item), 0); // LVM_SETITEMA
    assert!(with_list(&ctx, hwnd, |list| list.items.get(0).is_some_and(|i| i.texts.is_empty())));
    // A list that keeps its items only makes room.
    let ctx = ApiContext::default();
    let hwnd = list(&ctx, 0x1);
    listview_proc(&ctx, &mut memory, hwnd, 0x102F, 4, 0);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 0);
}

/// LVITEM with only LVIF_STATE: `state` under `mask`.
fn state_item(memory: &mut Sparse, state: u32, mask: u32) -> u32 {
    let item = 0x3_0000;
    for (offset, value) in [(0, 8), (12, state), (16, mask)] {
        memory.write_u32(item + offset, value);
    }
    item
}

/// A virtual list's selected ranges (#765).
pub(super) fn selected_ranges(ctx: &ApiContext, hwnd: u32) -> Vec<(usize, usize)> {
    with_list(ctx, hwnd, |list| list.items.virtual_rows.as_ref().map(|rows| rows.selected.iter().collect()).unwrap_or_default())
}

#[test]
fn a_virtual_list_of_100_million_rows_keeps_only_its_count_and_states() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = list(&ctx, 0x1 | LVS_OWNERDATA);
    // #356: a hundred million rows, and nothing kept a row.
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102F, 100_000_000, 0), 1);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 100_000_000);
    assert!(with_list(&ctx, hwnd, |list| list.items.kept.capacity() == 0 && list.items.states().is_empty()));
    // Selecting a row far down keeps its state, and only its.
    let item = state_item(&mut memory, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102B, 99_999_998, item), 1); // LVM_SETITEMSTATE
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102C, 99_999_998, LVIS_SELECTED), LVIS_SELECTED); // LVM_GETITEMSTATE
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1032, 0, 0), 1); // LVM_GETSELECTEDCOUNT
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x100C, u32::MAX, 2), 99_999_998); // LVM_GETNEXTITEM(LVNI_SELECTED)
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x100C, 5, 0), 6); // LVNI_ALL
    // Selecting and focusing another adds it to the selection and
    // takes the focus (#744).
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102B, 7, item), 1);
    assert_eq!(with_list(&ctx, hwnd, |list| list.items.states()), vec![(7, LVIS_SELECTED | LVIS_FOCUSED)], "the focus kept a row");
    assert_eq!(selected_ranges(&ctx, hwnd), [(7, 8), (99_999_998, 99_999_999)], "the selection in ranges (#765)");
    // A row deleted above them moves them up; one inserted at row 0 is
    // counted, answered as at 0 (lv1066.c round lv1524 b, "rW c6 i2" 2,
    // #1524).
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1008, 3, 0), 1); // LVM_DELETEITEM
    assert_eq!(with_list(&ctx, hwnd, |list| list.items.states()), vec![(6, LVIS_SELECTED | LVIS_FOCUSED)]);
    assert_eq!(selected_ranges(&ctx, hwnd), [(6, 7), (99_999_997, 99_999_998)]);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 99_999_999);
    let blank = state_item(&mut memory, 0, 0);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1007, 0, blank), 0); // LVM_INSERTITEMA
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1004, 0, 0), 100_000_000);
    // Every row (-1) selected: one range of them all (#765); the
    // focus on every row is FALSE; clearing is done to the rows that
    // have a state.
    let all = state_item(&mut memory, LVIS_SELECTED, LVIS_SELECTED);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102B, u32::MAX, all), 1);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1032, 0, 0), 100_000_000);
    assert_eq!(selected_ranges(&ctx, hwnd), [(0, 100_000_000)]);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x100C, 41, 2), 42, "LVNI_SELECTED from 41");
    let focus = state_item(&mut memory, LVIS_FOCUSED, LVIS_FOCUSED);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102B, u32::MAX, focus), 0);
    let none = state_item(&mut memory, 0, LVIS_SELECTED);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102B, u32::MAX, none), 1);
    assert_eq!(with_list(&ctx, hwnd, |list| list.items.states()), vec![(6, LVIS_FOCUSED)]);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1032, 0, 0), 0);
    // A smaller count drops the states past it.
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102F, 5, 0), 1);
    assert!(with_list(&ctx, hwnd, |list| list.items.states().is_empty()));
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x102C, 6, u32::MAX), 0);
}
/// A GDI font of this face and height (a LOGFONT's lfHeight).
pub(super) fn font_handle(ctx: &ApiContext, face: &str, height: i32) -> u32 {
    let lf = crate::win32::gdi::LogFont { height, width: 0, escapement: 0, weight: 400, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() };
    ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf))
}

/// DejaVu Sans at 16 pixels, as a GDI font and as the TrueType font
/// it is; None (the test skips) without it in the fonts folder.
pub(super) fn dejavu(ctx: &ApiContext) -> Option<(u32, crate::win32::ttfont::Font)> {
    let handle = font_handle(ctx, "DejaVu Sans", -16);
    let font = crate::win32::ttfont::handle_font(&ctx.shared.borrow(), handle).filter(|f| f.face.win_family == "DejaVu Sans");
    if font.is_none() {
        eprintln!("skipping: DejaVu Sans is not in the fonts folder");
    }
    Some((handle, font?))
}

/// Put a NUL-terminated string at `va` (a text's address is above
/// 64K); its address.
fn put(memory: &mut Sparse, va: u32, text: &[u8]) -> u32 {
    memory.write_bytes(va, &[text, b"\0"].concat());
    va
}

/// A report view in `font` with columns (title, width) and rows of
/// texts (the item's, then its subitems').
fn report(ctx: &ApiContext, memory: &mut Sparse, font: u32, columns: &[(&[u8], i32)], rows: &[&[&[u8]]]) -> u32 {
    let hwnd = list(ctx, LVS_REPORT);
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().font = font;
    let (column, item) = (0x4000, 0x4100);
    for (index, (title, width)) in columns.iter().enumerate() {
        let text = put(memory, 0x5_0000 + 0x40 * index as u32, title);
        let view = crate::win32::x64::View::new(memory, &crate::win32::x64::LVCOLUMN, column);
        for (field, value) in [(0, 0x2 | 0x4), (2, *width as u32), (3, text)] {
            view.set(memory, field, value);
        }
        listview_proc(ctx, memory, hwnd, 0x101B, index as u32, column);
    }
    for (index, texts) in rows.iter().enumerate() {
        for (sub, value) in texts.iter().enumerate() {
            let text = put(memory, 0x6_0000 + 0x40 * (index * 8 + sub) as u32, value);
            for (field, value) in [(0, 1), (1, index as u32), (2, sub as u32), (5, text)] {
                crate::win32::x64::View::new(memory, &crate::win32::x64::LVITEM, item).set(memory, field, value);
            }
            listview_proc(ctx, memory, hwnd, if sub == 0 { 0x1007 } else { 0x102E }, index as u32, item);
        }
    }
    hwnd
}

/// LVM_GETITEMRECT (or LVM_GETSUBITEMRECT for `sub`) of `part`.
fn item_rect(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32, index: u32, sub: Option<u32>, part: u32) -> Option<crate::win32::gfx::Rect> {
    let rect = 0x7000;
    for (offset, value) in [(0, part), (4, sub.unwrap_or(0)), (8, 0), (12, 0)] {
        memory.write_u32(rect + offset, value);
    }
    let ok = listview_proc(ctx, memory, hwnd, if sub.is_some() { 0x1038 } else { 0x100E }, index, rect);
    let at = |memory: &mut Sparse, offset: u32| memory.read_u32(rect + offset).unwrap() as i32;
    (ok != 0).then(|| crate::win32::gfx::Rect::new(at(memory, 0), at(memory, 4), at(memory, 8), at(memory, 12)))
}

/// LVM_HITTEST (LVM_SUBITEMHITTEST with `subitems`) at (x, y): the
/// item, the subitem and the flags.
fn hit(ctx: &ApiContext, memory: &mut Sparse, hwnd: u32, x: i32, y: i32, subitems: bool) -> (i32, i32, u32) {
    let info = 0x7100;
    for (offset, value) in [(0, x as u32), (4, y as u32), (8, 0), (12, 0), (16, 0x55)] {
        memory.write_u32(info + offset, value);
    }
    let item = listview_proc(ctx, memory, hwnd, if subitems { 0x1039 } else { 0x1012 }, 0, info) as i32;
    assert_eq!(memory.read_u32(info + 12).unwrap() as i32, item);
    (item, memory.read_u32(info + 16).unwrap() as i32, memory.read_u32(info + 8).unwrap())
}

#[test]
fn ellipsize_keeps_what_fits_before_the_dots() {
    // Every character 5 wide: "..." is 15.
    let width = |t: &[u16]| 5 * t.len() as i32;
    assert_eq!(ellipsize(&units("abcdef"), 30, width), &units("abcdef")[..], "it fits");
    assert_eq!(ellipsize(&units("abcdef"), 29, width), &units("ab...")[..], "two and the dots in 29");
    assert_eq!(ellipsize(&units("abcdef"), 10, width), &units("...")[..], "nothing fits before the dots");
    assert_eq!(ellipsize(&units(""), 0, width), &units("")[..]);
}

/// #525: a report view given a TrueType font (WinForms' Segoe UI)
/// measures with it: its rows are the font's height and a pixel (the
/// small icon's 16 at least), its header the font's and a border;
/// LVM_GETSTRINGWIDTH is GetTextExtentPoint32's width; an item's
/// label (LVM_GETITEMRECT) runs to its column's end and its selection
/// is its text's width and 8 (#1249: lv1249's "Item 0", 33 wide in
/// Segoe UI 9, select 2 19 43 35); hit tests find the label's text, a
/// subitem's cell, the whole row with LVS_EX_FULLROWSELECT; autosized
/// columns are the widest text and Windows' padding. A raster font
/// keeps the bitmap face's measures.
#[test]
fn a_report_view_in_a_truetype_font_measures_rows_items_and_strings() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let Some((handle, font)) = dejavu(&ctx) else { return };
    let hwnd = report(&ctx, &mut memory, handle, &[(b"Name", 100), (b"Size", 60)], &[&[b"il", b"Mmm"], &[b"Wide name", b"12 KB"]]);
    let height = font.text_metrics().height;
    let (row, header) = (height.max(16) + 1, height + 4);
    assert_eq!((row_height(&ctx, hwnd), header_height(&ctx, hwnd)), (row, header));
    assert_eq!(visible_rows(&ctx, hwnd), ((200 - header) / row) as usize);
    let text = put(&mut memory, 0x7_2000, b"Mmm");
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1011, 0, text) as i32, font.ansi_width(b"Mmm"), "LVM_GETSTRINGWIDTHA");
    assert_eq!(font.ansi_width(b"Mmm"), 13 + 2 * 15, "DejaVu Sans at 16, as Windows hints it (#888): M 13, m 15");
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1011, 0, 0), 0);
    let il = font.ansi_width(b"il");
    use crate::win32::gfx::Rect;
    assert_eq!(item_rect(&ctx, &mut memory, hwnd, 0, None, LVIR_SELECTBOUNDS), Some(Rect::new(2, header, 2 + il + 8, header + row)));
    assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1, None, LVIR_LABEL), Some(Rect::new(2, header + row, 100, header + 2 * row)));
    assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1, None, LVIR_BOUNDS), Some(Rect::new(0, header + row, 160, header + 2 * row)));
    assert_eq!(item_rect(&ctx, &mut memory, hwnd, 2, None, LVIR_BOUNDS), None, "past the items");
    assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1, Some(1), LVIR_BOUNDS), Some(Rect::new(100, header + row, 160, header + 2 * row)), "LVM_GETSUBITEMRECT");
    assert_eq!(item_rect(&ctx, &mut memory, hwnd, 1, Some(0), LVIR_BOUNDS), Some(Rect::new(0, header + row, 160, header + 2 * row)), "subitem 0: the row");
    // Hit tests, the second row's last pixel row included.
    assert_eq!(hit(&ctx, &mut memory, hwnd, 4, header + 2 * row - 1, false), (1, 0x55, LVHT_ONITEMLABEL));
    assert_eq!(hit(&ctx, &mut memory, hwnd, 2 + il + 8, header + 2, false), (-1, 0x55, LVHT_NOWHERE), "past the label's text");
    assert_eq!(hit(&ctx, &mut memory, hwnd, 120, header + 2, false).0, -1, "a subitem is not the item");
    assert_eq!(hit(&ctx, &mut memory, hwnd, 120, header + 2, true), (0, 1, LVHT_ONITEMLABEL), "LVM_SUBITEMHITTEST");
    assert_eq!(hit(&ctx, &mut memory, hwnd, 4, header + 2 * row + 1, false).2, LVHT_NOWHERE, "below the items");
    assert_eq!(hit(&ctx, &mut memory, hwnd, -1, 5, false), (-1, 0x55, LVHT_TOLEFT));
    listview_proc(&ctx, &mut memory, hwnd, 0x1036, LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT);
    // (Version 5: LVHT_ONITEM off the item's parts, #1249.)
    assert_eq!(hit(&ctx, &mut memory, hwnd, 120, header + 2, false), (0, 0x55, 0xE), "the whole row");
    // Autosized columns: the widest text and 12 (the first column's
    // and 8); with the header, the header's text and 12 when wider;
    // the last column the rest.
    let widest = font.ansi_width(b"Mmm").max(font.ansi_width(b"12 KB"));
    listview_proc(&ctx, &mut memory, hwnd, 0x101E, 1, LVSCW_AUTOSIZE as u32);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x101D, 1, 0) as i32, widest + TRAILING_LABEL_PADDING);
    listview_proc(&ctx, &mut memory, hwnd, 0x101E, 0, LVSCW_AUTOSIZE_USEHEADER as u32);
    let first = (font.ansi_width(b"Wide name") + TRAILING_ITEM_PADDING).max(font.ansi_width(b"Name") + TRAILING_HEADER_PADDING);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x101D, 0, 0) as i32, first);
    listview_proc(&ctx, &mut memory, hwnd, 0x101E, 1, LVSCW_AUTOSIZE_USEHEADER as u32);
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x101D, 1, 0) as i32, 300 - first);
    // A raster font keeps the bitmap face's header; its rows are its
    // tmHeight and 1 (#1313; lv1313 "ANSI_VAR_FONT, report, small 0":
    // MS Sans Serif's tm 13, row0 0 17 100 31).
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().font = font_handle(&ctx, "MS Sans Serif", -11);
    assert_eq!((row_height(&ctx, hwnd), header_height(&ctx, hwnd)), (14, HEADER_HEIGHT));
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1011, 0, text) as i32, user::text_width(b"Mmm"));
}

/// #886, as Windows (LABELS and LABELS6 guests, run 50394543470 and
/// the one after it, DejaVu Sans 16, "nnnnn mm nnnnnn" 150 wide and
/// "AVATAR To office" 136 by GetTextExtentPoint32W): a column fitted
/// to its items is the widest and 8 (158), a subitem column the
/// widest and 12 (12 for none); fitted to its header the header's
/// text and 12 (162; 148 for the kerned one, in both versions); the
/// last column takes the rest of the list's window (its border
/// included), no less than its header needs. Version 6's fitted
/// column is no narrower than 25. A list-mode item's label is its
/// text and 12 wide, a small-icon one's its text and 4.
#[test]
fn fitted_columns_and_an_items_label_have_the_room_windows_gives_them() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let Some((handle, font)) = dejavu(&ctx) else { return };
    let plain: &[u8] = b"nnnnn mm nnnnnn";
    assert_eq!((font.ansi_width(plain), font.ansi_width(b"AVATAR To office"), font.ansi_width(b"x")), (150, 136, 10), "as on Windows");
    let hwnd = report(&ctx, &mut memory, handle, &[(plain, 30), (b"AVATAR To office", 30)], &[&[plain, b""], &[b"x", b""]]);
    let fitted = |memory: &mut Sparse, hwnd: u32, column: u32, mode: i32| {
        listview_proc(&ctx, memory, hwnd, 0x101E, column, mode as u32);
        listview_proc(&ctx, memory, hwnd, 0x101D, column, 0) as i32
    };
    let window = ctx.shared.borrow().gui.window(hwnd).unwrap().width;
    for themed in [false, true] {
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        assert_eq!(fitted(&mut memory, hwnd, 0, LVSCW_AUTOSIZE), 158, "version 6: {themed}");
        assert_eq!(fitted(&mut memory, hwnd, 1, LVSCW_AUTOSIZE), if themed { 25 } else { 12 }, "an empty subitem");
        assert_eq!(fitted(&mut memory, hwnd, 0, LVSCW_AUTOSIZE_USEHEADER), 162);
        assert_eq!(fitted(&mut memory, hwnd, 1, LVSCW_AUTOSIZE_USEHEADER), (window - 162).max(148), "the last: the rest, or its header");
        listview_proc(&ctx, &mut memory, hwnd, 0x101E, 0, 40);
        assert_eq!(fitted(&mut memory, hwnd, 1, LVSCW_AUTOSIZE_USEHEADER), window - 40);
    }
    // The window's width, whatever its border leaves.
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().style |= 0x0080_0000;
    assert_eq!(fitted(&mut memory, hwnd, 1, LVSCW_AUTOSIZE_USEHEADER), window - 40);
    // A narrow text (a list of its own).
    let ctx = ApiContext::default();
    let Some((handle, _)) = dejavu(&ctx) else { return };
    let narrow = report(&ctx, &mut memory, handle, &[(b"A", 30), (b"B", 30)], &[&[b"x"]]);
    ctx.shared.borrow_mut().uxtheme.themed = true;
    assert_eq!(listview_proc(&ctx, &mut memory, narrow, 0x101E, 0, LVSCW_AUTOSIZE as u32), 1);
    assert_eq!(listview_proc(&ctx, &mut memory, narrow, 0x101D, 0, 0), 25, "version 6");
    ctx.shared.borrow_mut().uxtheme.themed = false;
    listview_proc(&ctx, &mut memory, narrow, 0x101E, 0, LVSCW_AUTOSIZE as u32);
    assert_eq!(listview_proc(&ctx, &mut memory, narrow, 0x101D, 0, 0), 18, "version 5");
    // The labels of a list-mode and of a small-icon item.
    let ctx = ApiContext::default();
    let Some((handle, _)) = dejavu(&ctx) else { return };
    let icons = report(&ctx, &mut memory, handle, &[], &[&[plain]]);
    let kerned = crate::win32::gdi::font_draw_text_width(&ctx, handle, &units("AVATAR To office")).unwrap();
    assert_eq!(kerned, 128, "DT_CALCRECT's, as on Windows");
    for (view, room) in [(LVS_LIST, 12), (LVS_SMALLICON, 4)] {
        set_list_view(&ctx, &mut memory, icons, view);
        let label = item_rect(&ctx, &mut memory, icons, 0, None, LVIR_LABEL).unwrap();
        assert_eq!(label.width(), 150 + room, "view {view}");
        // (A small icon's label goes past its cell of 96: #976.)
        let cell = IconLayout::of(&ctx, icons, view, &ListFont::of(&ctx, icons), &[150]).cell_of(0);
        assert!(view == LVS_SMALLICON || label.right <= cell.right, "the label inside its cell: {label:?} in {cell:?}");
    }
}

/// #525: LVM_FINDITEM finds an item by its lParam (WinForms asks it
/// for an item's index, then that item's rectangle and hit tests),
/// or by its text, whole or its start, after `start`, around with
/// LVFI_WRAP; -1 for none. LVM_SETCOLUMNWIDTH takes its width from
/// the low word, as WinForms' MAKELPARAM(LVSCW_AUTOSIZE, 0) gives it.
#[test]
fn find_item_by_param_or_text_and_column_widths_in_the_low_word() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let hwnd = report(&ctx, &mut memory, 0, &[(b"Name", 100), (b"Size", 60)], &[&[b"One", b"1"], &[b"Two", b"22"], &[b"Three", b"333"]]);
    for index in 0..3 {
        let item = state_item(&mut memory, 0, 0);
        for (field, value) in [(0, 4), (1, index), (8, 100 + index)] {
            crate::win32::x64::View::new(&mut memory, &crate::win32::x64::LVITEM, item).set(&mut memory, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1006, 0, item), 1, "LVM_SETITEMA lParam");
    }
    let info = 0x7_3000;
    let find = |memory: &mut Sparse, flags: u32, text: &[u8], param: u32, start: u32| {
        let va = put(memory, 0x7_4000, text);
        for (offset, value) in [(0, flags), (4, va), (8, param)] {
            memory.write_u32(info + offset, value);
        }
        listview_proc(&ctx, memory, hwnd, 0x100D, start, info) as i32
    };
    assert_eq!(find(&mut memory, LVFI_PARAM, b"", 102, u32::MAX), 2);
    assert_eq!(find(&mut memory, LVFI_PARAM, b"", 107, u32::MAX), -1);
    assert_eq!(find(&mut memory, LVFI_STRING, b"two", 0, u32::MAX), 1, "no case");
    assert_eq!(find(&mut memory, LVFI_PARTIAL | LVFI_STRING, b"T", 0, 1), 2, "after the start");
    assert_eq!(find(&mut memory, LVFI_PARTIAL | LVFI_STRING, b"T", 0, 2), -1);
    assert_eq!(find(&mut memory, LVFI_PARTIAL | LVFI_STRING | LVFI_WRAP, b"T", 0, 2), 1, "around");
    listview_proc(&ctx, &mut memory, hwnd, 0x101E, 1, 0xFFFF);
    let widest = ["1", "22", "333"].iter().map(|t| user::text_width(t.as_bytes())).max().unwrap();
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x101D, 1, 0) as i32, widest + TRAILING_LABEL_PADDING, "0xFFFF is LVSCW_AUTOSIZE");
}

/// #866: which of a list's texts are DrawText's lines (kerned, with
/// the font's ligatures) and which TextOut's, as Windows has them
/// (LABELS and LABELS6 guests, run 50367668728, "AVATAR To office" in
/// DejaVu Sans 16, DT_CALCRECT 128 and GetTextExtentPoint32W 136): a
/// list view's and a header's in comctl32 version 6 only, an icon
/// view's labels in both, a tree view's in neither; and
/// LVM_GETSTRINGWIDTH's and LVSCW_AUTOSIZE's width is
/// GetTextExtentPoint32W's whichever.
#[test]
fn a_lists_text_is_draw_texts_line_where_windows_draws_it_so() {
    let ctx = ApiContext::default();
    let Some((handle, _)) = dejavu(&ctx) else { return };
    let text = units("AVATAR To office");
    let extent = crate::win32::ttfont::font_text_width(&ctx, handle, &text);
    let drawn = crate::win32::gdi::font_draw_text_width(&ctx, handle, &text).unwrap();
    assert!(drawn < extent, "the line is kerned: {drawn} for {extent}");
    for (k, class) in ["SysListView32", "SysHeader32", "SysTreeView32", "syslistview32"].into_iter().enumerate() {
        let hwnd = 0x500 + k as u32 * 4;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, class: class.into(), font: handle, ..Default::default() });
        let lines = class != "SysTreeView32";
        for themed in [false, true] {
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            let font = ListFont::of(&ctx, hwnd);
            assert_eq!(font.lines, themed && lines, "{class}, version 6: {themed}");
            assert_eq!(font.width(&text), if themed && lines { drawn } else { extent }, "{class}, version 6: {themed}");
            assert_eq!(font.extent_width(&text), extent);
            assert_eq!(font.line_width(&text), drawn);
            // An icon view's label, and a custom draw's font in the
            // same list.
            assert_eq!(ListFont::of(&ctx, hwnd).drawn().width(&text), drawn);
            assert_eq!(ListFont::of_handle(&ctx, handle).like(&font).lines, font.lines);
            // A cut text is measured as it is drawn.
            let room = drawn + 2;
            assert_eq!(font.fit(&text, room) == text, themed && lines || extent <= room, "{class}, version 6: {themed}");
        }
    }
    ctx.shared.borrow_mut().uxtheme.themed = false;
    // The bitmap face has one line.
    let face = ListFont::of_handle(&ctx, 0).drawn();
    assert_eq!(face.line_width(&text), face.extent_width(&text));
}

/// #525: a report view's texts are cut with an ellipsis to their
/// column (DT_END_ELLIPSIS), in the TrueType font's widths or the
/// bitmap face's, and clipped to it; texts that fit are whole. The
/// header's titles too.
#[test]
fn column_texts_are_cut_with_an_ellipsis_to_their_column() {
    let ctx = ApiContext::default();
    let Some((handle, truetype)) = dejavu(&ctx) else { return };
    let columns: Vec<(Vec<u16>, i32)> = vec![(units("A very long title"), 70), (units("Size"), 60)];
    let mut item = ListItem::default();
    item.set_text(0, Some(units("Wide name that does not fit")));
    item.set_text(1, Some(units("Mmmmmmmmm")));
    let mut short = ListItem::default();
    short.set_text(0, Some(units("il")));
    short.set_text(1, Some(units("12")));
    for font in [ListFont { ctx: ctx.clone(), handle, truetype: Some(truetype.clone()), lines: false }, ListFont { ctx: ctx.clone(), handle: 0, truetype: None, lines: false }] {
        let layout = ReportLayout::in_order(font.header_height(), font.row_height(None), &columns, 300);
        let texts = report_texts(&layout, &font, &[item.clone(), short.clone()], false, true);
        let shown: Vec<&[u16]> = texts.iter().map(|t| &t.text[..]).collect();
        assert_eq!(texts.len(), 2 + 2 + 2, "two titles, two rows of two");
        for text in &texts {
            assert!(font.width(&text.text) <= text.clip.right - text.x || text.text == units("..."), "{:?} fits its column", String::from_utf16_lossy(&text.text));
        }
        for cut in [0, 2, 3] {
            assert!(shown[cut].ends_with(&units("...")) && shown[cut].len() > 3, "{:?} is cut", String::from_utf16_lossy(shown[cut]));
        }
        assert_eq!(&shown[1..2], [&units("Size")[..]]);
        assert_eq!(&shown[4..], [&units("il")[..], &units("12")[..]]);
        // Each text in its own column, its rows a row apart (version 5's
        // label clipped to the column's end, lv1259, #1259).
        assert_eq!((texts[2].clip.left, texts[2].clip.right, texts[3].clip.left, texts[3].clip.right), (2, 70, 70, 128));
        assert_eq!(texts[4].clip.top - texts[2].clip.top, layout.row_height);
        assert_eq!(texts[2].clip.top, layout.header);
    }
}

/// #525: a list's text in a TrueType font is drawn with its face
/// (as ExtTextOut draws it: as wide as it measures) and cut at its
/// cell.
#[test]
fn list_texts_in_a_truetype_font_are_drawn_with_it_and_clipped() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let Some((handle, font)) = dejavu(&ctx) else { return };
    let list_font = ListFont { ctx: ctx.clone(), handle, truetype: Some(font.clone()), lines: false };
    let target = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Bitmap(crate::win32::gdi::Bitmap { surface: crate::win32::gfx::Surface::new(120, 40, 24), dib: None }));
    let call = |memory: &mut Sparse, name: &str, args: &[u32]| crate::win32::gdi::dispatch(&ctx, memory, &crate::kernel::pe::ImportName::ByName(name.into()), args).unwrap().value;
    let hdc = call(&mut memory, "CreateCompatibleDC", &[0]);
    call(&mut memory, "SelectObject", &[hdc, target]);
    call(&mut memory, "PatBlt", &[hdc, 0, 0, 120, 40, 0x00FF_0062]); // WHITENESS
    use crate::win32::gfx::Rect;
    let texts = [
        ListText { x: 2, y: 2, text: units("Mmm"), clip: Rect::new(0, 0, 120, 20), color: 0 },
        ListText { x: 2, y: 21, text: units("Mmm"), clip: Rect::new(0, 20, 20, 40), color: 0 },
    ];
    draw_list_texts(&ctx, &mut memory, hdc, &list_font, &texts);
    let shared = ctx.shared.borrow();
    let s = shared.gdi.bitmap_surface(target).unwrap();
    let ink = |rows: core::ops::Range<i32>| -> Vec<i32> { (0..120).filter(|&x| rows.clone().any(|y| s.get(x, y).is_some_and(|p| p & 0xFF < 0x80))).collect() };
    let whole = ink(0..20);
    let width = font.ansi_width(b"Mmm");
    assert!(whole.first().is_some_and(|&x| x >= 2) && whole.last().is_some_and(|&x| x < 2 + width && x >= 2 + width - 4), "Mmm drawn {whole:?}, {width} wide");
    let cut = ink(20..40);
    assert!(!cut.is_empty() && cut.iter().all(|&x| x < 20), "the cut one stops at its cell: {cut:?}");
}

/// #525: an icon view in a TrueType font makes its labels
/// (LVM_GETITEMRECT) as wide as their text and 4, and its rows as
/// high as the font's; a hit test finds the image and the label.
/// (#976: the image is at the cell's left, the label right of it.
/// #1205: a list made in report view measures its column as it comes
/// to small icons, the images, the widest label and 12.)
#[test]
fn an_icon_view_in_a_truetype_font_measures_its_labels() {
    let ctx = ApiContext::default();
    let mut memory = Sparse::default();
    let Some((handle, font)) = dejavu(&ctx) else { return };
    let hwnd = report(&ctx, &mut memory, handle, &[], &[&[b"One"], &[b"Mmm"], &[b"il"]]);
    let images = 0x00A1_0002;
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(images, crate::win32::commctrl::ImageList { width: 16, height: 16, ..Default::default() });
    listview_proc(&ctx, &mut memory, hwnd, 0x1003, 1, images);
    set_list_view(&ctx, &mut memory, hwnd, LVS_SMALLICON);
    let cell = 16 + font.ansi_width(b"Mmm") + 12;
    assert_eq!(listview_proc(&ctx, &mut memory, hwnd, 0x1033, 1, 0) as i32 & 0xFFFF, cell);
    let row = font.text_metrics().height.max(16) + 1;
    use crate::win32::gfx::Rect;
    let second = item_rect(&ctx, &mut memory, hwnd, 1, None, LVIR_LABEL).unwrap();
    assert_eq!(second, Rect::new(cell + 16, 0, cell + 16 + font.ansi_width(b"Mmm") + 4, row));
    assert_eq!(item_rect(&ctx, &mut memory, hwnd, 2, None, LVIR_ICON), Some(Rect::new(2 * cell, 0, 2 * cell + 16, row)));
    assert_eq!(hit(&ctx, &mut memory, hwnd, second.left + 3, 5, false).0, 1);
    assert_eq!(hit(&ctx, &mut memory, hwnd, cell + 4, 5, false), (1, 0x55, LVHT_ONITEMICON));
    assert_eq!(hit(&ctx, &mut memory, hwnd, second.right + 1, 5, false).2, LVHT_NOWHERE, "past the label, in the cell");
    assert_eq!(icon_item_at(&ctx, &mut memory, hwnd, LVS_SMALLICON, second.right + 1, 5), Some(1), "a click in the cell picks it");
}
