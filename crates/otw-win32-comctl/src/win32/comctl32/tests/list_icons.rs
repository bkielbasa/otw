#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// LVM_GETITEMRECT's `part` (LVIR_*) of item `index`.
pub(super) fn lv_rect(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, part: u32) -> (i32, i32, i32, i32) {
    program.write_u32(0x7_0000, part).unwrap();
    assert_eq!(listview_proc(ctx, program, list, 0x100E, index, 0x7_0000), 1, "item {index}");
    let mut at = |offset: u32| program.read_u32(0x7_0000 + offset).unwrap() as i32;
    (at(0), at(4), at(8), at(12))
}

/// A list view of a size, with WS_EX_CLIENTEDGE.
pub(super) fn sized_list(ctx: &ApiContext, program: &mut Program, style: u32, width: i32, height: i32) -> u32 {
    let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | style, ex_style: user::WS_EX_CLIENTEDGE, parent: PARENT, x: 10, y: 10, width, height, ..Default::default() };
    user::create_window(ctx, program, params)
}

/// LVM_GETITEMPOSITION, and what it answered.
pub(super) fn lv_position(ctx: &ApiContext, program: &mut Program, list: u32, index: u32) -> (u32, (i32, i32)) {
    let got = listview_proc(ctx, program, list, 0x1010, index, 0x7_0000);
    (got, (program.read_u32(0x7_0000).unwrap() as i32, program.read_u32(0x7_0004).unwrap() as i32))
}

/// LVM_SETITEMPOSITION's answer.
pub(super) fn set_position(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, (x, y): (i32, i32)) -> u32 {
    listview_proc(ctx, program, list, 0x100F, index, (x as u16 as u32) | (y as u16 as u32) << 16)
}

/// LVM_GETORIGIN.
pub(super) fn lv_origin(ctx: &ApiContext, program: &mut Program, list: u32) -> (i32, i32) {
    assert_eq!(listview_proc(ctx, program, list, 0x1029, 0, 0x7_0000), 1);
    (program.read_u32(0x7_0000).unwrap() as i32, program.read_u32(0x7_0004).unwrap() as i32)
}

/// #918 (Windows Server 2022 and 2025, windows-oracle run
/// 50481418143 of scripts/windows-oracle/lvicon927.c, kept as
/// testdata/lvicon927-windows.txt; the MIRROR guest's "a list view,
/// LVS_LIST, six items, columns 70 wide", run 50472016596): a list
/// view's items are their whole cells, a column by a row, with no
/// image where there is no image list; its columns are 96 wide for
/// narrow labels and as wide as LVM_SETCOLUMNWIDTH says (column 0,
/// a width over 0; anything else answers 0 and changes nothing).
/// 190 x 50 with six items, the horizontal bar takes the second
/// row's room: one row of six columns. With LVS_NOSCROLL each
/// column has one item (#927).
#[test]
fn a_list_views_columns_are_as_wide_as_lvm_setcolumnwidth_says() {
    const ORACLE: &str = include_str!("../../testdata/lvicon927-windows.txt");
    for line in [
        "  190 x 50, six items \"Item N\": style 5010000b, client 186 x 29; SB_HORZ 1: 0..5 page 1 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
        "  190 x 50, six items \"Item N\": count 6, per page 1, top index 0, column width 96,",
        "  190 x 50, six items \"Item N\": item 1: bounds 96 0 192 16 icon 96 0 96 16 label 96 0 192 16 select 96 0 192 16\n",
        "  LVM_SETCOLUMNWIDTH 0, 70 answers 1\n",
        "  columns 70: style 5010000b, client 186 x 29; SB_HORZ 1: 0..5 page 2 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
        "  columns 70: item 0: bounds 0 0 70 16 icon 0 0 0 16 label 0 0 70 16 select 0 0 70 16\n",
        "  columns 70: item 5: bounds 350 0 420 16 icon 350 0 350 16 label 350 0 420 16 select 350 0 420 16\n",
        "   WM_HSCROLL SB_LINERIGHT: origin 0: 0,0, top index 1, SB_HORZ pos 1, SB_VERT pos 0; item 0 bounds -70 0 0 16\n",
        "  columns 20: style 5000000b, client 186 x 46; SB_HORZ 1: 0..5 page 6 pos 0; SB_VERT 1: 0..0 page 0 pos 0\n",
        "  columns 20: item 5: bounds 100 0 120 16 icon 100 0 100 16 label 100 0 120 16 select 100 0 120 16\n",
        "  LVM_SETCOLUMNWIDTH 0, LVSCW_AUTOSIZE answers 0\n",
        "  LVM_SETCOLUMNWIDTH 0, 0 answers 0\n",
        "  LVM_SETCOLUMNWIDTH 1, 50 answers 0\n",
        "  LVS_LIST | LVS_NOSCROLL 150 x 100, 30 items: style 50002003, client 146 x 96; SB_HORZ 0: 0..0 page 0 pos 0; SB_VERT 0: 0..0 page 0 pos 0\n",
        "  LVS_LIST | LVS_NOSCROLL 150 x 100, 30 items: item 1: bounds 96 0 192 16 icon 96 0 96 16 label 96 0 192 16 select 96 0 192 16\n",
        "  LVS_LIST | LVS_NOSCROLL 150 x 100, 30 items: item 29: bounds 2784 0 2880 16 icon 2784 0 2784 16 label 2784 0 2880 16 select 2784 0 2880 16\n",
        "  LVS_NOSCROLL, columns 40: item 29: bounds 1160 0 1200 16 icon 1160 0 1160 16 label 1160 0 1200 16 select 1160 0 1200 16\n",
        "  LVS_SMALLICON: LVM_SETCOLUMNWIDTH 0, 70 answers 0\n",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let (ctx, mut program, _) = program_list(4, LVS_LIST);
    let list = sized_list(&ctx, &mut program, LVS_LIST | 0x8, 190, 50);
    for index in 0..6 {
        insert_item(&ctx, &mut program, list, Some(&format!("Item {index}")), index, 0, 0);
    }
    assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 0)), (user::WS_HSCROLL, (186, 29), (0, 5, 0, 1)));
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 96, "LVM_GETCOLUMNWIDTH");
    let all = |program: &mut Program, list: u32, index: u32| [0, 1, 2, 3].map(|part| lv_rect(&ctx, program, list, index, part));
    assert_eq!(all(&mut program, list, 0), [(0, 0, 96, 16), (0, 0, 0, 16), (0, 0, 96, 16), (0, 0, 96, 16)]);
    assert_eq!(all(&mut program, list, 1), [(96, 0, 192, 16), (96, 0, 96, 16), (96, 0, 192, 16), (96, 0, 192, 16)]);
    assert_eq!(lv_rect(&ctx, &mut program, list, 5, 0), (480, 0, 576, 16));
    // Columns of 70: one row of six, two of them on show.
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x101E, 0, 70), 1, "LVM_SETCOLUMNWIDTH");
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 70);
    assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 0)), (user::WS_HSCROLL, (186, 29), (0, 5, 0, 2)));
    for index in 0..6 {
        let left = 70 * index as i32;
        assert_eq!(all(&mut program, list, index), [(left, 0, left + 70, 16), (left, 0, left, 16), (left, 0, left + 70, 16), (left, 0, left + 70, 16)], "item {index}");
    }
    listview_proc(&ctx, &mut program, list, 0x0114, 1, 0);
    assert_eq!((list_bar(&ctx, list, 0).2, lv_rect(&ctx, &mut program, list, 0, 0), listview_proc(&ctx, &mut program, list, 0x1027, 0, 0)), (1, (-70, 0, 0, 16), 1), "SB_LINERIGHT");
    listview_proc(&ctx, &mut program, list, 0x0114, 6, 0);
    // Columns of 20: all six fit, in the one row above where the
    // bar would be.
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x101E, 0, 20), 1);
    assert_eq!((list_bars(&ctx, list), client_size(&ctx, list)), (0, (186, 46)));
    assert_eq!(all(&mut program, list, 5), [(100, 0, 120, 16), (100, 0, 100, 16), (100, 0, 120, 16), (100, 0, 120, 16)]);
    // What is refused: LVSCW_AUTOSIZE, no width, another column.
    for (column, width) in [(0, 0xFFFF), (0, 0), (1, 50)] {
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x101E, column, width), 0, "column {column}, width {width}");
    }
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x101D, 0, 0), 20);
    // Set before the items: the same.
    let first = sized_list(&ctx, &mut program, LVS_LIST, 190, 50);
    assert_eq!(listview_proc(&ctx, &mut program, first, 0x101E, 0, 70), 1);
    for index in 0..6 {
        insert_item(&ctx, &mut program, first, Some(&format!("Item {index}")), index, 0, 0);
    }
    assert_eq!((lv_rect(&ctx, &mut program, first, 5, 0), list_bar(&ctx, first, 0)), ((350, 0, 420, 16), (0, 5, 0, 2)));
    // LVS_NOSCROLL: one item in each column, no bar.
    let plain = sized_list(&ctx, &mut program, LVS_LIST | LVS_NOSCROLL, 150, 100);
    for index in 0..30 {
        insert_item(&ctx, &mut program, plain, Some(&format!("item {index}")), index, 0, 0);
    }
    assert_eq!((list_bars(&ctx, plain), client_size(&ctx, plain)), (0, (146, 96)));
    assert_eq!((lv_rect(&ctx, &mut program, plain, 1, 0), lv_rect(&ctx, &mut program, plain, 29, 0)), ((96, 0, 192, 16), (2784, 0, 2880, 16)));
    assert_eq!(listview_proc(&ctx, &mut program, plain, 0x101E, 0, 40), 1);
    assert_eq!(lv_rect(&ctx, &mut program, plain, 29, 0), (1160, 0, 1200, 16));
    // Small icons have no column to set.
    let small = sized_list(&ctx, &mut program, LVS_SMALLICON, 190, 50);
    insert_item(&ctx, &mut program, small, Some("Item 0"), 0, 0, 0);
    assert_eq!((listview_proc(&ctx, &mut program, small, 0x101E, 0, 70), listview_proc(&ctx, &mut program, small, 0x101D, 0, 0)), (0, 0));
}

/// An image list of `size` by `size` (no images in it).
pub(super) fn image_list_of(ctx: &ApiContext, handle: u32, size: i32) -> u32 {
    // (ILC_COLOR32, as the probes' lists are: lv1066.c's
    // ImageList_Create(size, size, ILC_COLOR32, 3, 1). How a list view
    // blends an image goes by it, #2378.)
    ctx.shared.borrow_mut().ext.get_mut::<crate::win32::commctrl::ImageLists>().insert(handle, crate::win32::commctrl::ImageList { width: size, height: size, flags: 0x20, ..Default::default() });
    handle
}

/// #918 (the same runs; the MIRROR guest's "a list view, LVS_ICON,
/// icon spacing 60 x 40, four items"): large icons are their image
/// list's images and 43 apart (43 with no image list, 75 with images
/// of 32), or as far as LVM_SETICONSPACING says, which answers the
/// spacing before. An item's icon rectangle is the image and 8
/// either side, 2 above and below, in the middle of its cell's top;
/// its label its text and 4, 2 under that, a row and a pixel high,
/// in the middle too. 190 x 50 with a spacing of 60 x 40, four items
/// "It N" (20 wide on Windows) are at 20,0..40,23, 80,0..100,23,
/// 140,0..160,23 and 20,40..40,63: three to a row, of the client
/// area without its vertical bar. A line of either bar is half the
/// spacing (#927).
#[test]
fn large_icons_are_as_far_apart_as_their_images_or_lvm_seticonspacing_say() {
    const ORACLE: &str = include_str!("../../testdata/lvicon927-windows.txt");
    for line in [
        "  LVM_SETICONSPACING 60 x 40 answers 43 x 43\n",
        "  four items: style 50200108, client 169 x 46; SB_HORZ 1: 0..100 page 0 pos 0; SB_VERT 1: 0..64 page 46 pos 0\n",
        "  four items: count 4, per page 4, top index 0, column width 0, spacing 60 x 40 (small 96 x 16),",
        "  four items: item 0: bounds 20 0 40 23 icon 22 0 38 4 label 20 6 40 23 select 20 0 40 23\n",
        "  four items: item 1: bounds 80 0 100 23 icon 82 0 98 4 label 80 6 100 23 select 80 0 100 23\n",
        "  four items: item 2: bounds 140 0 160 23 icon 142 0 158 4 label 140 6 160 23 select 140 0 160 23\n",
        "  four items: item 3: bounds 20 40 40 63 icon 22 40 38 44 label 20 46 40 63 select 20 40 40 63\n",
        "   WM_VSCROLL SB_LINEDOWN: origin 1: 0,19, top index 0, SB_HORZ pos 0, SB_VERT pos 19; item 0 bounds 20 -19 40 4\n",
        "  empty: count 0, per page 0, top index 0, column width 0, spacing 43 x 43 (small 96 x 16),",
        "  empty: count 0, per page 0, top index 0, column width 0, spacing 59 x 59 (small 96 x 16),",
        "  empty: count 0, per page 0, top index 0, column width 0, spacing 75 x 75 (small 96 x 16),",
        "  empty: count 0, per page 0, top index 0, column width 0, spacing 91 x 91 (small 96 x 16),",
        "  12 items: item 0: bounds 3 0 40 23 icon 13 0 29 4 label 3 6 40 23 select 3 0 40 23\n",
        "  12 items: item 0: bounds 11 0 48 39 icon 13 0 45 20 label 11 22 48 39 select 11 0 48 39\n",
        "  12 items: item 0: bounds 13 0 61 55 icon 13 0 61 36 label 19 38 56 55 select 13 0 61 55\n",
        "  12 items: item 0: bounds 13 0 77 71 icon 13 0 77 52 label 27 54 64 71 select 13 0 77 71\n",
        "   WM_VSCROLL SB_LINEDOWN: origin 1: 0,21, top index 0, SB_HORZ pos 0, SB_VERT pos 21; item 0 bounds 3 -21 40 2\n",
        "   WM_VSCROLL SB_LINEDOWN: origin 1: 0,29, top index 0, SB_HORZ pos 0, SB_VERT pos 29; item 0 bounds 11 -29 48 10\n",
        "   WM_VSCROLL SB_LINEDOWN: origin 1: 0,37, top index 0, SB_HORZ pos 0, SB_VERT pos 37; item 0 bounds 13 -37 61 18\n",
        "   WM_VSCROLL SB_LINEDOWN: origin 1: 0,45, top index 0, SB_HORZ pos 0, SB_VERT pos 45; item 0 bounds 13 -45 77 26\n",
        "  LVM_SETICONSPACING 60 x 40 answers 75 x 75\n",
        "  LVM_SETICONSPACING 0 x 0 answers 1 x 1\n  after 0 x 0: style 50300000, client 169 x 79; SB_HORZ 1: 0..173 page 169 pos 0; SB_VERT 1: 0..110 page 79 pos 0\n  after 0 x 0: count 12, per page 12, top index 0, column width 0, spacing 1 x 1 ",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let (ctx, mut program, _) = program_list(4, 0);
    let pair = |x: i32, y: i32| (x as u32) | (y as u32) << 16;
    // The label of `text` in a cell at (x, y) `spacing` wide, under
    // an icon rectangle `icon` high.
    let label_of = |list: u32, text: &str, (x, y): (i32, i32), spacing: i32, icon: i32| {
        let width = ListFont::of(&ctx, list).line_width(&units(text)) + 4;
        assert!(width < spacing, "{text:?} is {width} wide");
        // (In the middle of the image: Windows' "item 10", 43 wide,
        // is at 9 of a spacing of 60, lv977.c.)
        let left = x + spacing / 2 - width / 2;
        (left, y + icon + 2, left + width, y + icon + 2 + 17)
    };
    let list = sized_list(&ctx, &mut program, LVS_ICON | LVS_AUTOARRANGE | 0x8, 190, 50);
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 0, 0), pair(43, 43), "LVM_GETITEMSPACING");
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, pair(60, 40)), pair(43, 43), "LVM_SETICONSPACING");
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 0, 0), pair(60, 40));
    for index in 0..4 {
        insert_item(&ctx, &mut program, list, Some(&format!("It {index}")), index, 0, 0);
    }
    assert_eq!((list_bars(&ctx, list), client_size(&ctx, list), list_bar(&ctx, list, 1), list_bar(&ctx, list, 0)), (user::WS_VSCROLL, (169, 46), (0, 64, 0, 46), (0, 100, 0, 0)));
    for (index, (x, y)) in [(0, 0), (60, 0), (120, 0), (0, 40)].into_iter().enumerate() {
        let label = label_of(list, &format!("It {index}"), (x, y), 60, 4);
        let icon = (x + 22, y, x + 38, y + 4);
        let bounds = (icon.0.min(label.0), y, icon.2.max(label.2), y + 23);
        assert_eq!([0, 1, 2, 3].map(|part| lv_rect(&ctx, &mut program, list, index as u32, part)), [bounds, icon, label, bounds], "item {index}");
    }
    listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
    assert_eq!((list_bar(&ctx, list, 1).2, lv_origin(&ctx, &mut program, list)), (19, (0, 19)), "a line of 20, to the end");
    // 0 x 0 changes nothing; -1 (in a 32-bit program) is the image
    // list's spacing again, 43 x 43 with none; a half of -1 is kept and
    // answered as 65535 (#977, #1187: lv1066.c round lv1187, "Vicon P
    // R", "Vicon K", "Vicon P K R").
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, 0), pair(60, 40));
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, pair(-1, -1) | 0xFFFF), pair(60, 40));
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 0, 0), pair(43, 43));
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, pair(60, -1) | 0xFFFF_0000), pair(43, 43));
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 0, 0), pair(60, 0xFFFF));
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, 0xFFFF_FFFF), pair(60, 0xFFFF));
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 0, 0), pair(43, 43));
    // By the image list: the spacing, an item's parts, a line.
    for (n, (size, spacing, icon)) in [(0, 43, (13, 0, 29, 4)), (16, 59, (13, 0, 45, 20)), (32, 75, (13, 0, 61, 36)), (48, 91, (13, 0, 77, 52))].into_iter().enumerate() {
        let list = sized_list(&ctx, &mut program, LVS_ICON, 150, 100);
        if size != 0 {
            let images = image_list_of(&ctx, 0x00A1_0010 + n as u32, size);
            listview_proc(&ctx, &mut program, list, 0x1003, 0, images);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1033, 0, 0), pair(spacing, spacing), "images of {size}");
        for index in 0..12 {
            insert_item(&ctx, &mut program, list, Some("item"), index, 0, 0);
        }
        let label = label_of(list, "item", (0, 0), spacing, icon.3);
        let bounds = (icon.0.min(label.0), 0, icon.2.max(label.2), label.3);
        assert_eq!([0, 1, 2, 3].map(|part| lv_rect(&ctx, &mut program, list, 0, part)), [bounds, icon, label, bounds], "images of {size}");
        assert_eq!(label.3, size + 4 + 2 + 17);
        let across = 146 / spacing;
        assert_eq!(lv_rect(&ctx, &mut program, list, across as u32, 1), (icon.0, spacing, icon.2, spacing + icon.3), "images of {size}: {across} to a row");
        listview_proc(&ctx, &mut program, list, 0x0115, 1, 0);
        assert_eq!((list_bar(&ctx, list, 1).2, lv_origin(&ctx, &mut program, list)), (spacing / 2, (0, spacing / 2)), "images of {size}: SB_LINEDOWN");
    }
    // LVM_SETICONSPACING with an image list answers its spacing.
    let list = sized_list(&ctx, &mut program, LVS_ICON, 190, 100);
    listview_proc(&ctx, &mut program, list, 0x1003, 0, image_list_of(&ctx, 0x00A1_0020, 32));
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x1035, 0, pair(60, 40)), pair(75, 75));
}

/// #977 (Windows Server 2025, windows-oracle run 50496805347 of
/// scripts/windows-oracle/lv977.c, kept as testdata/lv977-windows.txt):
/// items added take their places when the list is next asked where
/// they are, in the room the view had when the first of them came,
/// each in the first free cell from the one after the last taken.
/// Twelve in a view 190 x 100 (four cells of 43 to a row, three
/// beside the vertical bar): added all at once, or with
/// LVM_GETITEMCOUNT between, four to a row; asked for each one's
/// rectangle as it comes, the ninth on (in the third row, under the
/// bar) three to a row, from the cell after the last.
#[test]
fn icons_added_take_their_places_when_asked_where_they_are() {
    const ORACLE: &str = include_str!("../../testdata/lv977-windows.txt");
    for line in [
        "  all, then spin: item 3: position 1: 150,2;",
        "  all, then spin: item 7: position 1: 150,45;",
        "  all, then spin: item 11: position 1: 150,88;",
        "  one at a time, LVM_GETITEMRECT of each: item 7: position 1: 150,45;",
        "  one at a time, LVM_GETITEMRECT of each: item 11: position 1: 107,131;",
        "  one at a time, spin after each: item 11: position 1: 107,131;",
        "  one at a time, LVM_GETITEMCOUNT after each: item 11: position 1: 150,88;",
        "  one at a time, LVM_GETVIEWRECT after each: item 11: position 1: 150,88;",
        "  one at a time, LVM_GETORIGIN after each: item 11: position 1: 150,88;",
    ] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let (ctx, mut program, _) = program_list(4, 0);
    for asked in [None, Some(0x100E), Some(0x1004), Some(0x1029), Some(0x1022)] {
        let list = sized_list(&ctx, &mut program, LVS_ICON, 190, 100);
        for index in 0..12 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
            if let Some(msg) = asked {
                program.write_u32(0x7_0000, 0).unwrap();
                listview_proc(&ctx, &mut program, list, msg, index, 0x7_0000);
            }
        }
        let rows = if asked == Some(0x100E) { [(150, 2), (150, 45), (107, 131)] } else { [(150, 2), (150, 45), (150, 88)] };
        assert_eq!([3, 7, 11].map(|index| lv_position(&ctx, &mut program, list, index)), rows.map(|point| (1, point)), "asked {asked:?}");
        // An image's corner, in the middle of its cell, 2 down.
        assert_eq!(lv_rect(&ctx, &mut program, list, 11, 1).1, rows[2].1 - 2);
    }
}

/// #977 (the same run): LVM_GETITEMPOSITION is a large icon's
/// image's corner, in the middle of its cell 2 under its top; a small
/// icon's and a list-mode item's cell's corner; a report row's
/// image's, 2 in. Four items in a view 150 x 100, with no image list
/// and with images of 16 and 32.
#[test]
fn lvm_getitemposition_is_an_items_point_in_each_view() {
    const ORACLE: &str = include_str!("../../testdata/lv977-windows.txt");
    let cases: [(u32, i32, [(i32, i32); 2]); 9] = [
        (LVS_ICON, 0, [(64, 2), (21, 45)]),
        (LVS_ICON, 16, [(80, 2), (80, 61)]),
        (LVS_ICON, 32, [(21, 77), (21, 227)]),
        (LVS_SMALLICON, 0, [(0, 16), (0, 48)]),
        (LVS_SMALLICON, 16, [(0, 17), (0, 51)]),
        (LVS_SMALLICON, 32, [(0, 33), (0, 99)]),
        (LVS_LIST, 32, [(0, 33), (128, 33)]),
        (LVS_REPORT, 0, [(2, 16), (2, 48)]),
        (LVS_REPORT, 16, [(2, 17), (2, 51)]),
    ];
    let names = |view: u32| ["LVS_ICON", "LVS_REPORT", "LVS_SMALLICON", "LVS_LIST"][view as usize];
    for (view, size, [one, three]) in cases {
        for (index, (x, y)) in [(1, one), (3, three)] {
            let line = format!("  {}, images {size}: item {index}: position 1: {x},{y};", names(view));
            assert!(ORACLE.contains(&line), "{line}");
        }
    }
    let (ctx, mut program, _) = program_list(4, 0);
    for (view, size, [one, three]) in cases {
        let list = sized_list(&ctx, &mut program, view | LVS_NOCOLUMNHEADER, 150, 100);
        if size > 0 {
            let images = image_list_of(&ctx, 0x00A9_0000 + size as u32, size);
            listview_proc(&ctx, &mut program, list, 0x1003, 0, images);
            listview_proc(&ctx, &mut program, list, 0x1003, 1, images);
        }
        if view == LVS_REPORT {
            fill(&ctx, &mut program, list, &[("", 80)], &[]);
        }
        for index in 0..4 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        assert_eq!([1, 3].map(|index| lv_position(&ctx, &mut program, list, index)), [(1, one), (1, three)], "view {view}, images {size}");
        assert_eq!(lv_position(&ctx, &mut program, list, 4).0, 0, "no such item");
    }
}

/// #1058 (Windows, lv1058.c, run 50529942212): WinForms' ListView in
/// View.SmallIcon (LVS_SMALLICON | LVS_AUTOARRANGE |
/// LVS_SHAREIMAGELISTS, a 3D border) with a 16 x 16 ImageList and
/// three items lays them in cells of 112, one to a row until two fit
/// across: down in 140 x 80 and 200 x 80, two to a row from 230, three
/// in 360. Version 5's rows are 17 apart; version 6's are 19 in Segoe
/// UI 9, the text and 4 (#1066; here too, #1083).
#[test]
fn a_winforms_small_icon_list_lays_its_items_out_as_windows_does() {
    const V5: &str = include_str!("../../testdata/lv1058-windows.txt");
    const V6: &str = include_str!("../../testdata/lv1058v6-windows.txt");
    // "item i at x,y" of a line of the run.
    let places = |oracle: &str, prefix: &str| -> Vec<(i32, i32)> {
        let line = oracle.lines().find(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"));
        line.split("; item ")
            .skip(1)
            .map(|item| {
                let at = item.split(" at ").nth(1).unwrap().split(' ').next().unwrap();
                let (x, y) = at.split_once(',').unwrap();
                (x.parse().unwrap(), y.parse().unwrap())
            })
            .collect()
    };
    let (ctx, mut program, _) = program_list(4, 0);
    let images = image_list_of(&ctx, 0x00AA_1058, 16);
    for width in [140, 200, 230, 240, 260, 300, 360] {
        let list = sized_list(&ctx, &mut program, LVS_SMALLICON | LVS_AUTOARRANGE | 0x40, width, 80);
        listview_proc(&ctx, &mut program, list, 0x1003, 1, images);
        for (index, label) in ["One", "Two", "Three"].into_iter().enumerate() {
            insert_item(&ctx, &mut program, list, Some(label), index as u32, 0, 0);
        }
        let got: Vec<(i32, i32)> = (0..3).map(|index| lv_position(&ctx, &mut program, list, index).1).collect();
        assert_eq!(got, places(V5, &format!("system font, {width} x 80, 3 items:")), "version 5, {width} wide");
    }
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let segoe = font_handle(&ctx, "Segoe UI", -12);
    for width in [140, 200, 230, 240, 260, 300, 360] {
        let list = sized_list(&ctx, &mut program, LVS_SMALLICON | LVS_AUTOARRANGE | 0x40, width, 80);
        listview_proc(&ctx, &mut program, list, user::WM_SETFONT, segoe, 1);
        listview_proc(&ctx, &mut program, list, 0x1003, 1, images);
        for (index, label) in ["One", "Two", "Three"].into_iter().enumerate() {
            insert_item(&ctx, &mut program, list, Some(label), index as u32, 0, 0);
        }
        let got: Vec<(i32, i32)> = (0..3).map(|index| lv_position(&ctx, &mut program, list, index).1).collect();
        // (Rows of the text and 4: Segoe UI 9's cell is 15 there and
        // here, #1083.)
        assert_eq!(small_icon_rows_v6(ListFont::of(&ctx, list).text_height(), 16, false).1, 19);
        assert_eq!(got, places(V6, &format!("Segoe UI 9, {width} x 80, 3 items:")), "version 6, {width} wide");
    }
}

/// #1066: version 6's small icons, replayed from Windows Server 2025
/// (`scripts/windows-oracle/lv1066.c`, runs 50547136013 and
/// 50548981909, kept as `testdata/lv1066v6-windows.txt`; Server 2022
/// the same but for text widths). The rows' rule
/// (`small_icon_rows_v6`) against round 2's fonts of 12 to 32 and
/// images of 0 to 48. Then, with the system font and Segoe UI 9, with
/// and without the Explorer theme, with no images and images of 16
/// and 32: LVM_GETITEMSPACING, each item's LVM_GETITEMPOSITION and its
/// rectangles' edges (a label is its text and 4); what LVM_HITTEST
/// finds left of the labels' ends; a list too low for its items (its
/// SB_VERT range, LVM_GETORIGIN, LVM_SCROLL, LVM_ENSUREVISIBLE);
/// LVM_SETITEMPOSITION. The system font's cell is not OTW's face's
/// (14 here; Segoe UI 9's is 15 in both, #1083), so the rows are
/// taken as the rule makes them from each font's cell: where Windows'
/// item is k rows of its pitch down, ours is k rows of ours, its
/// bounds 2 under that and as high as the rule says. The Explorer
/// theme without images in the list's own font has the rows measured
/// before the theme (#1087, `small_icon_rows_now`: rows of 19 and
/// bounds 18 high, where WM_SETFONT of the same Segoe UI 9 makes 20
/// and 19). A line down is 21 pixels, half the large icons' spacing of
/// 43 that version 6 keeps in this view (#1084).
#[test]
fn version_6s_small_icons_sit_2_down_in_rows_of_the_text_and_4_as_on_windows() {
    const ORACLE: &str = include_str!("../../testdata/lv1066v6-windows.txt");
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
    // The rule, against every case of round 2.
    let mut rules = 0;
    for line in ORACLE.lines().skip_while(|l| *l != "1066 round 2").skip(1).take_while(|l| l.starts_with("  ")) {
        let (case, rest) = line.trim().split_once(": tmHeight ").unwrap();
        let image = numbers(case.rsplit_once("images ").unwrap().1)[0];
        let explorer = case.contains("Explorer");
        // (The rows measured with the theme: the list was given it,
        // then a font or images; in its own font without images,
        // measured as made, before it.)
        let measured = explorer && !(case.starts_with("default") && image == 0);
        let n = numbers(rest);
        let (text, pitch, bounds) = (n[0], n[1], n[3] - n[2]);
        assert_eq!(n[2], 2, "{line}");
        assert_eq!(small_icon_rows_now(text, image, measured, explorer), (bounds, pitch), "{line}");
        rules += 1;
    }
    assert_eq!(rules, 8 * 18);
    let (ctx, mut program, _) = program_list(4, 0);
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let segoe = font_handle(&ctx, "Segoe UI", -12);
    let images = [0, image_list_of(&ctx, 0x00AA_1066, 16), image_list_of(&ctx, 0x00AA_1067, 32)];
    let names = ["One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight"];
    let make = |ctx: &ApiContext, program: &mut Program, style: u32, (w, h): (i32, i32), segoe_font: bool, explorer: bool, count: usize, list: u32| {
        let lv = sized_list(ctx, program, style | 0x40, w, h);
        if explorer {
            ctx.shared.borrow_mut().uxtheme.window_names.insert(lv, (Some("Explorer".into()), None));
        }
        if segoe_font {
            listview_proc(ctx, program, lv, user::WM_SETFONT, segoe, 1);
        }
        if list != 0 {
            listview_proc(ctx, program, lv, 0x1003, 1, list);
            listview_proc(ctx, program, lv, 0x1003, 0, list);
        }
        for (index, label) in names.iter().take(count).enumerate() {
            insert_item(ctx, program, lv, Some(label), index as u32, 0, 0);
        }
        lv
    };
    // Windows' rows and bounds (pitch, height) and ours.
    type Rows = ((i32, i32), (i32, i32));
    let rows_of = |ctx: &ApiContext, lv: u32, image: i32, measured: bool, explorer: bool| -> Rows {
        let (bounds, pitch) = small_icon_rows_now(15, image, measured, explorer);
        let (ours_bounds, ours_pitch) = small_icon_rows_now(ListFont::of(ctx, lv).text_height(), image, measured, explorer);
        ((pitch, bounds), (ours_pitch, ours_bounds))
    };
    // A y of Windows' k rows (and 0 or 2 more) down, ours.
    let down = |y: i32, ((pitch, _), (ours, _)): Rows| y.div_euclid(pitch) * ours + y.rem_euclid(pitch);
    // Each item line against ours.
    let compare = |ctx: &ApiContext, program: &mut Program, lv: u32, case: &str, line: &str, rows: Rows| {
        let (head, rects) = line.trim().split_once(": ").unwrap();
        let n = numbers(head);
        let index = n[0] as u32;
        let (got, point) = lv_position(ctx, program, lv, index);
        assert_eq!((got, point), (1, (n[1], down(n[2], rows))), "{case}: item {index}");
        let want = numbers(rects);
        let width = ListFont::of(ctx, lv).line_width(&names[index as usize].encode_utf16().collect::<Vec<u16>>());
        let label = lv_rect(ctx, program, lv, index, LVIR_LABEL);
        assert_eq!(label.2 - label.0, width + 4, "{case}: item {index} label");
        for (k, part) in [LVIR_BOUNDS, LVIR_ICON, LVIR_LABEL, LVIR_SELECTBOUNDS].into_iter().enumerate() {
            let w = &want[4 * k..4 * k + 4];
            assert_eq!((w[1] - n[2], w[3] - w[1]), (2, rows.0 .1), "{case}: item {index} part {part}: Windows' by the rule");
            let ours = lv_rect(ctx, program, lv, index, part);
            let right = if part == LVIR_ICON { w[2] } else { label.2 };
            assert_eq!(ours, (w[0], point.1 + 2, right, point.1 + 2 + rows.1 .1), "{case}: item {index} part {part}");
        }
    };
    let mut checked = 0;
    let lines: Vec<&str> = ORACLE.lines().collect();
    for (at, line) in lines.iter().enumerate() {
        let Some(case) = line.strip_prefix("1066 ").filter(|c| c.contains("items: client")) else { continue };
        let (name, rest) = case.split_once(": client").unwrap();
        if name.starts_with("LVS_") || name.starts_with("no LVS_AUTOARRANGE") {
            continue;
        }
        let explorer = name.contains("Explorer");
        let segoe_font = name.starts_with("Segoe");
        let image = numbers(name.split_once("images ").unwrap().1)[0];
        let size = numbers(name.split_once(", images").unwrap().1);
        let (w, h, count) = (size[1], size[2], size[3] as usize);
        let lv = make(&ctx, &mut program, LVS_SMALLICON | LVS_AUTOARRANGE, (w, h), segoe_font, explorer, count, images[[0, 16, 32].iter().position(|&s| s == image).unwrap()]);
        // (Measured with the theme when a font or images came after it.)
        let rows = rows_of(&ctx, lv, image, explorer && (segoe_font || image != 0), explorer);
        let spacing = numbers(rest.split_once("small spacing ").unwrap().1);
        assert_eq!(spacing[1], rows.0 .0, "{name}: Windows' rows by the rule");
        let ours = listview_proc(&ctx, &mut program, lv, 0x1033, 1, 0);
        assert_eq!((ours & 0xFFFF, ours >> 16), (spacing[0] as u32, rows.1 .0 as u32), "{name}: LVM_GETITEMSPACING");
        let mut next = at + 1;
        while let Some(item) = lines.get(next).filter(|l| l.starts_with("  item ")) {
            compare(&ctx, &mut program, lv, name, item, rows);
            checked += 1;
            next += 1;
        }
        // What LVM_HITTEST finds, left of where the labels end: down
        // a column the rows' edges, across one the parts.
        while let Some(hits) = lines.get(next).and_then(|l| l.strip_prefix("  hits at ")) {
            next += 1;
            let (axis, rest) = hits.split_once(": ").unwrap();
            let fixed = numbers(axis)[0];
            let column = axis.starts_with('x');
            if column && fixed > 40 {
                continue;
            }
            let mut ours = Vec::new();
            let mut last = None;
            for along in 0..=if column { 50 } else { 40 } {
                let (x, y) = if column { (fixed, along) } else { (along, fixed) };
                for (offset, value) in [(0, x as u32), (4, y as u32), (8, 0), (12, 0)] {
                    program.write_u32(0x7_1000 + offset, value).unwrap();
                }
                let item = listview_proc(&ctx, &mut program, lv, 0x1012, 0, 0x7_1000) as i32;
                let flags = program.read_u32(0x7_1008).unwrap();
                if last != Some((item, flags)) {
                    ours.push(format!("{along}:{item}/{flags:x}"));
                }
                last = Some((item, flags));
            }
            let want: Vec<String> = rest
                .split(' ')
                .filter_map(|p| {
                    let (at, what) = p.split_once(':').unwrap();
                    let at: i32 = at.parse().unwrap();
                    match column {
                        true => Some(format!("{}:{what}", if at < 2 { at } else { 2 + down(at - 2, rows) })),
                        false => (at <= 40).then(|| p.to_string()),
                    }
                })
                .collect();
            assert_eq!(ours, want, "{name}: hits at {axis}");
            checked += 1;
        }
        // A list too low for its items: the view 4 past the last
        // item's bounds; LVM_GETORIGIN 2 above the bar's position.
        if count == 8 {
            let bars = |at: usize| numbers(lines[at].split_once("SB_VERT ").unwrap().1);
            let (made, ensured) = (bars(next), bars(next + 3));
            let last = |(pitch, bounds): (i32, i32)| 7 * pitch + 2 + bounds;
            assert_eq!((made[1], ensured[3]), (last(rows.0) + 3, last(rows.0) - 66), "{name}: Windows' by the rule");
            assert_eq!(list_bar(&ctx, lv, 1), (0, last(rows.1) + 3, 0, 66), "{name}: SB_VERT");
            assert_eq!(lv_origin(&ctx, &mut program, lv), (0, -2), "{name}: LVM_GETORIGIN as made");
            assert!(lines[next + 1].contains("pos 21 origin 0,19") && lines[next + 2].contains("pos 51 origin 0,49"), "{name}");
            listview_proc(&ctx, &mut program, lv, 0x0115, 1, 0);
            assert_eq!((list_bar(&ctx, lv, 1).2, lv_origin(&ctx, &mut program, lv)), (21, (0, 19)), "{name}: SB_LINEDOWN");
            listview_proc(&ctx, &mut program, lv, 0x1014, 0, 30);
            assert_eq!((list_bar(&ctx, lv, 1).2, lv_origin(&ctx, &mut program, lv)), (51, (0, 49)), "{name}: LVM_SCROLL 0,30");
            listview_proc(&ctx, &mut program, lv, 0x1013, 7, 0);
            let pos = last(rows.1) - 66;
            assert_eq!((list_bar(&ctx, lv, 1).2, lv_origin(&ctx, &mut program, lv)), (pos, (0, pos - 2)), "{name}: LVM_ENSUREVISIBLE 7");
            checked += 1;
        }
    }
    // LVM_SETITEMPOSITION: the bounds 2 under the point too.
    let lv = make(&ctx, &mut program, LVS_SMALLICON, (300, 120), true, false, 6, images[1]);
    assert_eq!(set_position(&ctx, &mut program, lv, 1, (40, 50)), 1);
    let rows = rows_of(&ctx, lv, 16, false, false);
    let moved = lines.iter().skip_while(|l| !l.starts_with("1066 then item 1 put at 40,50")).nth(2).unwrap();
    assert!(moved.starts_with("  item 1 at 40,50: bounds 40 52 82 71 icon 40 52 56 71"), "{moved}");
    assert_eq!(lv_position(&ctx, &mut program, lv, 1), (1, (40, 50)));
    assert_eq!(lv_rect(&ctx, &mut program, lv, 1, LVIR_ICON), (40, 52, 56, 52 + rows.1 .1));
    assert!(checked >= 12 * 4 + 8 + 2 + 7 + 2, "{checked}");
}

/// #1087: version 6's small icons' rows are measured when the list is
/// made, at WM_SETFONT and at a few other changes, with the theme the
/// list has then, and their bounds follow the theme at once
/// (`small_icon_rows_now`, `measure_small_rows`). Replayed from Windows
/// Server 2025 (`scripts/windows-oracle/lv1066.c` rounds lv1087,
/// lv1087b and lv1087c, run 50596666966, kept as
/// `testdata/lv1087v6-windows.txt`; Server 2022 the same but for text
/// widths): small-icon lists with no images and images of 16, with
/// and without the Explorer theme, after each of a run of WM_SETFONTs
/// (the list's own font, the icon title font Segoe UI 9, and fonts with
/// cells of 13 to 23); lists whose theme came after their rows were
/// measured, before and after each of 34 messages. Windows' rows'
/// pitch (LVM_GETITEMSPACING) and item 0's bounds' height say whether
/// the list has the theme (the bounds a pixel less than the rows) and
/// whether the rows were measured with it; ours, after the same steps,
/// are the rule's for the same with our font's cell (Segoe UI 9's is 15
/// there and here, #1083, and the list's own font is the same; the
/// system font, which WM_SETFONT of the handle
/// WM_GETFONT gave for the list's own font leaves, 16 there and OTW's
/// face 14 here: #1123).
#[test]
fn small_icon_rows_are_measured_again_where_windows_measures_them() {
    use crate::win32::nt6::testing::wide;
    const ORACLE: &str = include_str!("../../testdata/lv1087v6-windows.txt");
    let numbers = |text: &str| -> Vec<i32> { text.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|n| !n.is_empty() && *n != "-").map(|n| n.parse().unwrap()).collect() };
    // A state line's rows' pitch and item 0's bounds' height.
    let windows = |line: &str| -> (i32, i32) {
        let spacing = numbers(line.split_once("spacing ").unwrap().1);
        let bounds = numbers(line.split_once("bounds ").unwrap().1);
        (spacing[1], bounds[3] - bounds[1])
    };
    let (ctx, mut program, _) = program_list(4, 0);
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let segoe = font_handle(&ctx, "Segoe UI", -12);
    let (same, other, big) = (image_list_of(&ctx, 0x00AA_1087, 16), image_list_of(&ctx, 0x00AA_1088, 16), image_list_of(&ctx, 0x00AA_1089, 32));
    let theme = |ctx: &ApiContext, program: &mut Program, lv: u32, explorer: bool| {
        let app = explorer.then(|| "Explorer".to_string());
        assert_eq!(crate::win32::uxtheme::set_window_theme(ctx, program, lv, app, None), 0);
    };
    // lv1066.c's make: the theme, then the images, then four items.
    let make = |ctx: &ApiContext, program: &mut Program, explorer: bool, images: bool| {
        let lv = sized_list(ctx, program, LVS_SMALLICON | LVS_AUTOARRANGE | 0x40, 300, 200);
        if explorer {
            theme(ctx, program, lv, true);
        }
        if images {
            listview_proc(ctx, program, lv, 0x1003, 1, same);
            listview_proc(ctx, program, lv, 0x1003, 0, same);
        }
        for (index, label) in ["One", "Two", "Three", "Four"].into_iter().enumerate() {
            insert_item(ctx, program, lv, Some(label), index as u32, 0, 0);
        }
        lv
    };
    let style = |ctx: &ApiContext, program: &mut Program, lv: u32, view: u32| {
        let old = ctx.shared.borrow().gui.window(lv).unwrap().style;
        user::set_style(ctx, program, lv, -16, (old & !3) | view);
    };
    // One of lv1066.c's actions.
    let act = |ctx: &ApiContext, program: &mut Program, lv: u32, action: &str, explorer: bool| {
        let mut lv_send = |msg: u32, wparam: u32, lparam: u32| {
            send(ctx, program, lv, msg, wparam, lparam);
        };
        match action {
            "nothing" => {}
            "WM_SETFONT 0" => lv_send(user::WM_SETFONT, 0, 1),
            "WM_SETFONT Segoe UI -12" => lv_send(user::WM_SETFONT, segoe, 1),
            "LVM_SETIMAGELIST small the same" => lv_send(0x1003, 1, same),
            "LVM_SETIMAGELIST small another of 16" => lv_send(0x1003, 1, other),
            "LVM_SETIMAGELIST small 0" => lv_send(0x1003, 1, 0),
            "LVM_SETIMAGELIST small of 32" => lv_send(0x1003, 1, big),
            "LVM_SETIMAGELIST normal" => lv_send(0x1003, 0, other),
            "LVM_SETIMAGELIST state" => lv_send(0x1003, 2, other),
            "LVM_SETIMAGELIST state 0" => lv_send(0x1003, 2, 0),
            "LVM_SETVIEW list and back" => {
                lv_send(0x108E, LVS_LIST, 0);
                lv_send(0x108E, LVS_SMALLICON, 0);
            }
            "LVM_SETVIEW list" => lv_send(0x108E, LVS_LIST, 0),
            "LVM_SETVIEW small icon" => lv_send(0x108E, LVS_SMALLICON, 0),
            "LVS_EX_CHECKBOXES" => lv_send(0x1036, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES),
            "LVS_EX_CHECKBOXES off" => lv_send(0x1036, LVS_EX_CHECKBOXES, 0),
            "LVS_EX_FULLROWSELECT" => lv_send(0x1036, 0x20, 0x20),
            "LVS_EX_DOUBLEBUFFER" => lv_send(0x1036, 0x1_0000, 0x1_0000),
            "WM_THEMECHANGED" => lv_send(0x031A, 0, 0),
            "WM_SETTINGCHANGE" => lv_send(0x001A, 0, 0),
            "WM_SETTINGCHANGE SPI_SETICONTITLELOGFONT" => lv_send(0x001A, 0x22, 0),
            "WM_SETTINGCHANGE SPI_SETDESKWALLPAPER" => lv_send(0x001A, 0x14, 0),
            "WM_SETTINGCHANGE ImmersiveColorSet" => {
                program.write_bytes(0x7_2200, &wide("ImmersiveColorSet")).unwrap();
                send(ctx, program, lv, 0x001A, 0, 0x7_2200);
            }
            "WM_SYSCOLORCHANGE" => lv_send(0x0015, 0, 0),
            "RedrawWindow" => lv_send(0x000F, 0, 0),
            "WM_SETREDRAW" => {
                lv_send(0x000B, 0, 0);
                lv_send(0x000B, 1, 0);
            }
            "LVM_ARRANGE" => lv_send(0x1016, 0, 0),
            "LVM_SETICONSPACING 80 x 80" => lv_send(0x1035, 0, 80 | 80 << 16),
            "SetWindowPos 280 x 180" => {
                user::set_window_pos(ctx, program, lv, 0, 0, 0, 280, 180, 0x16);
            }
            "LVM_INSERTITEM" => {
                insert_item(ctx, program, lv, Some("More"), 9, 0, 0);
            }
            "LVM_SETITEMTEXT" => {
                program.write_bytes(0x7_2100, &wide("Changed")).unwrap();
                for (offset, value) in [(0, 0), (4, 0), (8, 0), (12, 0), (16, 0), (20, 0x7_2100), (24, 0)] {
                    program.write_u32(0x7_2000 + offset, value).unwrap();
                }
                send(ctx, program, lv, 0x1074, 0, 0x7_2000);
            }
            "SetWindowTheme the same again" => theme(ctx, program, lv, explorer),
            "style LVS_LIST and back" => {
                style(ctx, program, lv, LVS_LIST);
                style(ctx, program, lv, LVS_SMALLICON);
            }
            "style LVS_LIST" => style(ctx, program, lv, LVS_LIST),
            "style LVS_SMALLICON" | "style the same" => style(ctx, program, lv, LVS_SMALLICON),
            _ => panic!("{action}"),
        }
    };
    // Windows' line for a list with (`explorer`) or without the theme
    // and font cells of `cell` there, against ours: the rows measured
    // with the theme or without it (whichever gives Windows' pitch),
    // and the bounds as the theme is now.
    let mut checked = 0;
    let mut compare = |ctx: &ApiContext, program: &mut Program, lv: u32, line: &str, cell: i32, explorer: bool| {
        let (pitch, bounds) = windows(line);
        let image = with_list(ctx, lv, |list| list.image_rooms[1].1);
        assert_eq!(pitch - bounds, i32::from(explorer), "{line}: Windows' bounds by the theme now");
        let measured: Vec<bool> = [false, true].into_iter().filter(|&m| small_icon_rows_now(cell, image, m, explorer) == (bounds, pitch)).collect();
        assert!(!measured.is_empty(), "{line}: Windows' rows by the rule");
        let ours_cell = ListFont::of(ctx, lv).cell();
        let spacing = listview_proc(ctx, program, lv, 0x1033, 1, 0) >> 16;
        let rect = lv_rect(ctx, program, lv, 0, LVIR_BOUNDS);
        let ours = (rect.3 - rect.1, spacing as i32);
        let want: Vec<(i32, i32)> = measured.iter().map(|&m| small_icon_rows_now(ours_cell, image, m, explorer)).collect();
        assert!(want.contains(&ours), "{line}: ours {ours:?}, want one of {want:?}");
        checked += 1;
    };
    let lines: Vec<&str> = ORACLE.lines().collect();
    // Round lv1087: WM_SETFONT after WM_SETFONT; each font's cell
    // there from the rows of the list without theme or images.
    const ITS_OWN: u32 = u32::MAX;
    let fonts = [("as made", None), ("WM_SETFONT of WM_GETFONT's", Some(ITS_OWN)), ("WM_SETFONT icon title font", Some(segoe)), ("WM_SETFONT 0", Some(0)), ("WM_SETFONT DEFAULT_GUI_FONT", Some(font_handle(&ctx, "MS Shell Dlg", -11))), ("WM_SETFONT message font", Some(segoe)), ("WM_SETFONT Tahoma -11", Some(font_handle(&ctx, "Tahoma", -11))), ("WM_SETFONT Arial -13", Some(font_handle(&ctx, "Arial", -13))), ("WM_SETFONT Arial -20", Some(font_handle(&ctx, "Arial", -20))), ("WM_SETFONT Segoe UI -12", Some(segoe)), ("WM_SETFONT 0 again", Some(0))];
    let block = |head: &str| -> Vec<&str> { lines.iter().skip_while(|l| **l != head).skip(1).take_while(|l| l.starts_with("    ")).copied().collect() };
    let plain = block("lv1087 LVS_SMALLICON, images 0");
    let cell_of = |step: &str| windows(plain.iter().find(|l| l.trim_start().starts_with(&format!("{step}:"))).unwrap()).0 - 4;
    for explorer in [false, true] {
        for images in [false, true] {
            let head = format!("lv1087 LVS_SMALLICON{}, images {}", if explorer { ", Explorer" } else { "" }, if images { 16 } else { 0 });
            let steps = block(&head);
            assert_eq!(steps.len(), 11, "{head}");
            let lv = make(&ctx, &mut program, explorer, images);
            for (step, font) in fonts {
                let line = steps.iter().find(|l| l.trim_start().starts_with(&format!("{step}:"))).unwrap();
                if let Some(font) = font {
                    let font = if font == ITS_OWN { send(&ctx, &mut program, lv, user::WM_GETFONT, 0, 0) } else { font };
                    send(&ctx, &mut program, lv, user::WM_SETFONT, font, 1);
                }
                compare(&ctx, &mut program, lv, line, cell_of(step), explorer);
            }
        }
    }
    // Rounds lv1087b and lv1087c: the theme given after the rows were
    // measured ("up") or taken away ("down"), in the list's own font.
    for (at, head) in lines.iter().enumerate() {
        let (round, case) = match head.split_once(' ') {
            Some(("lv1087b", case)) => (2, case),
            Some(("lv1087c", case)) => (3, case),
            _ => continue,
        };
        let up = case.starts_with("up");
        let images = case.contains("images 16");
        let parts: Vec<&str> = case.splitn(3, ", ").collect();
        let lv = make(&ctx, &mut program, !up, images);
        if !up {
            send(&ctx, &mut program, lv, user::WM_SETFONT, 0, 1);
        }
        let list_view = |first: &str| matches!(first, "LVM_SETVIEW list" | "style LVS_LIST");
        if round == 2 {
            theme(&ctx, &mut program, lv, up);
            compare(&ctx, &mut program, lv, lines[at + 1], 15, up);
            act(&ctx, &mut program, lv, parts[2], up);
            compare(&ctx, &mut program, lv, lines[at + 2], 15, up);
        } else {
            let (first, then) = parts[2].split_once(", theme, ").unwrap();
            act(&ctx, &mut program, lv, first, !up);
            if !list_view(first) {
                compare(&ctx, &mut program, lv, lines[at + 1], 15, !up);
            }
            theme(&ctx, &mut program, lv, up);
            if !list_view(first) {
                compare(&ctx, &mut program, lv, lines[at + 2], 15, up);
            }
            act(&ctx, &mut program, lv, then, up);
            compare(&ctx, &mut program, lv, lines[at + 3], 15, up);
        }
    }
    // (Four lists of eleven steps; 140 cases before and after; 52 before
    // the theme, after it and after the message, but where the first
    // step leaves a list view.)
    assert_eq!(checked, 4 * 11 + 140 * 2 + 52 * 3 - 8 * 2);
}

/// #1123: a list with no font set makes itself one, the icon title
/// font, and WM_GETFONT answers its handle; WM_SETFONT of 0 goes back to
/// it; the list deletes it as it takes another, so WM_SETFONT of the
/// handle WM_GETFONT gave leaves a handle that names no font, and the
/// system font. Replayed from the same run's round lv1087: after each
/// step, GetObject of WM_GETFONT's handle (the face and height, '' 0
/// where it fails) and LVM_GETSTRINGWIDTH, which there is the extent of
/// the same text in the icon title font (91) or the system font (115)
/// and here that of ours in Segoe UI -12 or OTW's face.
#[test]
fn a_list_with_no_font_set_has_the_icon_title_font_of_its_own() {
    const ORACLE: &str = include_str!("../../testdata/lv1087v6-windows.txt");
    let lines: Vec<&str> = ORACLE.lines().collect();
    let extent = |font: &str| -> i32 {
        let line = lines.iter().find(|l| l.starts_with(&format!("  font {font}:"))).unwrap();
        line.split_once("extent ").unwrap().1.split(',').next().unwrap().parse().unwrap()
    };
    assert!(lines.iter().any(|l| l.starts_with("  font SPI_GETICONTITLELOGFONT: handle set, logfont 92 'Segoe UI' -12,")));
    let (title, system) = (extent("SPI_GETICONTITLELOGFONT"), extent("SYSTEM_FONT"));
    assert_eq!((title, system), (91, 115));
    // Windows' answer in a step's line: the font's face and height, and
    // the string's width.
    let windows = |line: &str| -> (String, i32, i32) {
        let font = line.split_once(": font ").unwrap().1;
        let mut quoted = font.split('\'');
        let face = quoted.nth(1).unwrap().to_string();
        let rest = quoted.next().unwrap();
        let (height, rest) = rest.trim_start().split_once(", string ").unwrap();
        (face, height.parse().unwrap(), rest.split(',').next().unwrap().parse().unwrap())
    };
    let (ctx, mut program, _) = program_list(4, 0);
    ctx.shared.borrow_mut().uxtheme.themed = true;
    let text = 0x7_3000;
    program.write_bytes(text, b"Mmm list\0").unwrap();
    let segoe = font_handle(&ctx, "Segoe UI", -12);
    let object = |ctx: &ApiContext, handle: u32| -> Option<(String, i32)> {
        match ctx.shared.borrow().gdi.objects.get(&handle) {
            Some(crate::win32::gdi::GdiObject::Font(lf)) => Some((String::from_utf8_lossy(&lf.face).into_owned(), lf.height)),
            _ => None,
        }
    };
    // The same text's width in Segoe UI -12 and in OTW's face.
    let (in_title, in_system) = {
        let lv = sized_list(&ctx, &mut program, LVS_SMALLICON, 300, 200);
        send(&ctx, &mut program, lv, user::WM_SETFONT, segoe, 1);
        let title = listview_proc(&ctx, &mut program, lv, 0x1011, 0, text) as i32;
        let system = listview_proc(&ctx, &mut program, faced(&ctx, lv), 0x1011, 0, text) as i32;
        (title, system)
    };
    assert_eq!(in_system, user::text_width(b"Mmm list"));
    assert_ne!(in_title, in_system);
    const ITS_OWN: u32 = u32::MAX;
    let steps = [("as made", None), ("WM_SETFONT of WM_GETFONT's", Some(ITS_OWN)), ("WM_SETFONT icon title font", Some(segoe)), ("WM_SETFONT 0", Some(0)), ("WM_SETFONT DEFAULT_GUI_FONT", Some(font_handle(&ctx, "MS Shell Dlg", -11))), ("WM_SETFONT message font", Some(segoe)), ("WM_SETFONT Tahoma -11", Some(font_handle(&ctx, "Tahoma", -11))), ("WM_SETFONT Arial -13", Some(font_handle(&ctx, "Arial", -13))), ("WM_SETFONT Arial -20", Some(font_handle(&ctx, "Arial", -20))), ("WM_SETFONT Segoe UI -12", Some(segoe)), ("WM_SETFONT 0 again", Some(0))];
    let mut checked = 0;
    for head in ["lv1087 LVS_SMALLICON, images 0", "lv1087 LVS_SMALLICON, images 16", "lv1087 LVS_SMALLICON, Explorer, images 0", "lv1087 LVS_SMALLICON, Explorer, images 16"] {
        let block: Vec<&str> = lines.iter().skip_while(|l| **l != head).skip(1).take_while(|l| l.starts_with("    ")).copied().collect();
        assert_eq!(block.len(), steps.len(), "{head}");
        let lv = sized_list(&ctx, &mut program, LVS_SMALLICON | LVS_AUTOARRANGE | 0x40, 300, 200);
        for ((step, font), line) in steps.iter().zip(&block) {
            assert!(line.trim_start().starts_with(&format!("{step}:")), "{line}");
            let before = send(&ctx, &mut program, lv, user::WM_GETFONT, 0, 0);
            let own = with_list(&ctx, lv, |list| list.own_font);
            if let Some(font) = *font {
                let font = if font == ITS_OWN { before } else { font };
                send(&ctx, &mut program, lv, user::WM_SETFONT, font, 1);
                // The list's own font is deleted as it takes another (or
                // makes its own again); a program's font is left alone.
                if own != 0 {
                    assert_eq!((before, object(&ctx, own)), (own, None), "{line}: its own font deleted");
                } else {
                    assert!(object(&ctx, before).is_some() || *step == "WM_SETFONT icon title font", "{line}: the program's font kept");
                }
            }
            let handle = send(&ctx, &mut program, lv, user::WM_GETFONT, 0, 0);
            assert_ne!(handle, 0, "{line}: Windows' 'font set'");
            let ours = object(&ctx, handle).unwrap_or_default();
            let (face, height, string) = windows(line);
            assert_eq!(ours, (face.clone(), height), "{line}");
            let width = listview_proc(&ctx, &mut program, lv, 0x1011, 0, text) as i32;
            let truetype = ListFont::of(&ctx, lv).truetype.is_some();
            if face.is_empty() {
                // The handle names no font: the system font.
                assert_eq!((string, width, truetype), (system, in_system, false), "{line}");
            } else if face == "Segoe UI" {
                assert_eq!((string, width, truetype), (title, in_title, true), "{line}");
                // Its own font when none was set, else the program's.
                let own = with_list(&ctx, lv, |list| list.own_font);
                assert_eq!(own, if matches!(*font, None | Some(0)) { handle } else { 0 }, "{line}");
                assert_eq!(handle == segoe, matches!(*font, Some(f) if f == segoe), "{line}");
            }
            checked += 1;
        }
        // Destroyed with its own font, the list deletes it.
        let own = with_list(&ctx, lv, |list| list.own_font);
        assert!(object(&ctx, own).is_some());
        user::destroy_window(&ctx, &mut program, lv);
        assert_eq!(object(&ctx, own), None);
        assert!(object(&ctx, segoe).is_some());
    }
    assert_eq!(checked, 4 * 11);
    // A report view's header is made in the list's own font and follows
    // it; a label's edit too.
    let (ctx, mut program, list) = program_list(4, LVS_REPORT);
    let own = send(&ctx, &mut program, list, user::WM_GETFONT, 0, 0);
    let header = header_of(&ctx, list);
    assert_eq!((object(&ctx, own), ctx.shared.borrow().gui.window(header).unwrap().font), (Some(("Segoe UI".to_string(), -12)), own));
    send(&ctx, &mut program, list, user::WM_SETFONT, 0, 1);
    let again = send(&ctx, &mut program, list, user::WM_GETFONT, 0, 0);
    assert_eq!((object(&ctx, again), ctx.shared.borrow().gui.window(header).unwrap().font), (Some(("Segoe UI".to_string(), -12)), again));
    // WM_SETTINGCHANGE of the icon title font measures the small icons'
    // rows again only while the list has its own font (#1087).
    let lv = sized_list(&ctx, &mut program, LVS_SMALLICON | 0x40, 300, 200);
    for (font, measured) in [(0, true), (font_handle(&ctx, "Segoe UI", -12), false), (0, true)] {
        send(&ctx, &mut program, lv, user::WM_SETFONT, font, 1);
        with_list(&ctx, lv, |list| list.small_rows = true);
        send(&ctx, &mut program, lv, 0x001A, 0x22, 0);
        assert_eq!(with_list(&ctx, lv, |list| list.small_rows), !measured, "font {font:#x}");
    }
}

/// #1058 (the same run): Shift with an arrow, End, Home or a click
/// selects, from the selection mark, the rectangle of the grid's cells
/// in version 5's icon views, every item between in version 6's.
/// WinForms' small icons, six items in rows of two (260 x 120) and
/// five and six in rows of three (380 x 120).
#[test]
fn shift_selects_a_rectangle_in_version_5s_icon_views_and_a_range_in_version_6s() {
    const V5: &str = include_str!("../../testdata/lv1058-windows.txt");
    const V6: &str = include_str!("../../testdata/lv1058v6-windows.txt");
    // "N selected: a b c; focus F" of a line of the run.
    let selected = |oracle: &str, prefix: &str| -> (Vec<usize>, Option<usize>) {
        let line = oracle.lines().find(|line| line.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}"));
        let (items, rest) = line[prefix.len()..].split_once(" selected:").unwrap().1.split_once("; focus ").unwrap();
        (items.split_whitespace().map(|i| i.parse().unwrap()).collect(), rest.split(',').next().unwrap().parse().ok())
    };
    let (ctx, mut program, _) = program_list(4, 0);
    let images = image_list_of(&ctx, 0x00AA_1059, 16);
    let list_styled = |ctx: &ApiContext, program: &mut Program, style: u32, width: i32, count: usize| {
        let list = sized_list(ctx, program, style, width, 120);
        listview_proc(ctx, program, list, 0x1003, 1, images);
        for (index, label) in ["One", "Two", "Three", "Four", "Five", "Six"].into_iter().take(count).enumerate() {
            insert_item(ctx, program, list, Some(label), index as u32, 0, 0);
        }
        list
    };
    let list_of = |ctx: &ApiContext, program: &mut Program, width: i32, count: usize| {
        list_styled(ctx, program, LVS_SMALLICON | LVS_AUTOARRANGE | 0x40, width, count)
    };
    // The mark and the focus on one item, it alone selected.
    let pick = |ctx: &ApiContext, program: &mut Program, list: u32, index: u32| {
        set_item_state(ctx, program, list, u32::MAX, 0, LVIS_SELECTED | LVIS_FOCUSED);
        set_item_state(ctx, program, list, index, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
        listview_proc(ctx, program, list, 0x1043, 0, index);
    };
    let click = |ctx: &ApiContext, program: &mut Program, list: u32, index: usize, keys: u32| {
        let rect = item_rects(ctx, program, list, index).unwrap().icon;
        let point = at((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
        send(ctx, program, list, 0x0201, 1 | keys, point);
        send(ctx, program, list, 0x0202, keys, point);
    };
    for (version, oracle) in [(5, V5), (6, V6)] {
        ctx.shared.borrow_mut().uxtheme.themed = version == 6;
        for (width, count) in [(260, 5), (260, 6), (380, 5), (380, 6)] {
            for mark in 0..3 {
                let list = list_of(&ctx, &mut program, width, count);
                pick(&ctx, &mut program, list, mark);
                key(&ctx, &mut program, list, 0x23, true, false);
                let prefix = format!("Segoe UI 9, {width} x 120, {count} items, mark {mark}, Shift+End: ");
                assert_eq!(selection(&ctx, &mut program, list), selected(oracle, &prefix), "version {version}: {prefix}");
            }
        }
        let list = list_styled(&ctx, &mut program, LVS_SMALLICON | 0x40, 260, 6);
        pick(&ctx, &mut program, list, 1);
        key(&ctx, &mut program, list, 0x23, true, false);
        assert_eq!(selection(&ctx, &mut program, list), selected(oracle, "no LVS_AUTOARRANGE, 260 x 120, 6 items, mark 1, Shift+End: "), "version {version}");
        pick(&ctx, &mut program, list, 4);
        key(&ctx, &mut program, list, 0x24, true, false);
        assert_eq!(selection(&ctx, &mut program, list), selected(oracle, "no LVS_AUTOARRANGE, 260 x 120, 6 items, mark 4, Shift+Home: "), "version {version}: Shift+Home");
        let list = list_of(&ctx, &mut program, 260, 6);
        pick(&ctx, &mut program, list, 0);
        key(&ctx, &mut program, list, 0x28, true, false);
        assert_eq!(selection(&ctx, &mut program, list), selected(oracle, "round 2, mark 0, Shift+Down: "), "version {version}: Shift+Down");
        key(&ctx, &mut program, list, 0x27, true, false);
        assert_eq!(selection(&ctx, &mut program, list), selected(oracle, "round 2, then Shift+Right: "), "version {version}: Shift+Right");
        for (first, second) in [(1, 4), (1, 5), (0, 3), (5, 0)] {
            click(&ctx, &mut program, list, first, 0);
            assert_eq!(selection(&ctx, &mut program, list), selected(oracle, &format!("round 2, click {first}: ")), "version {version}");
            click(&ctx, &mut program, list, second, MK_SHIFT);
            let prefix = format!("round 2, click {first}, Shift+click {second}: ");
            assert_eq!(selection(&ctx, &mut program, list), selected(oracle, &prefix), "version {version}: {prefix}");
        }
    }
    // WinForms' own list (140 x 80, one to a row): Shift+End from the
    // first selects all three in both.
    for (version, oracle) in [(5, V5), (6, V6)] {
        ctx.shared.borrow_mut().uxtheme.themed = version == 6;
        let list = sized_list(&ctx, &mut program, LVS_SMALLICON | LVS_AUTOARRANGE | 0x40, 140, 80);
        listview_proc(&ctx, &mut program, list, 0x1003, 1, images);
        for (index, label) in ["One", "Two", "Three"].into_iter().enumerate() {
            insert_item(&ctx, &mut program, list, Some(label), index as u32, 0, 0);
        }
        pick(&ctx, &mut program, list, 0);
        key(&ctx, &mut program, list, 0x23, true, false);
        assert_eq!(selection(&ctx, &mut program, list), selected(oracle, "WinForms' list, mark 0, Shift+End: "), "version {version}");
    }
}

/// #977 (the same run): LVM_SETITEMPOSITION and LVM_SETITEMPOSITION32
/// move an item to a point (-1,-1 too), TRUE in large and small icons
/// and in report view (where nothing moves), FALSE in a list and for
/// no such item. Items added after go to the first free cells;
/// LVM_ARRANGE and LVS_AUTOARRANGE take the items by their points' rows
/// (y over the cells' height, toward 0), then x; LVS_ALIGNLEFT by
/// columns, then y. Six items "item N" in a view 190 x 150, images of
/// 32 in large icons.
#[test]
fn lvm_setitemposition_moves_an_item_and_arranging_goes_by_the_points() {
    const ORACLE: &str = include_str!("../../testdata/lv977-windows.txt");
    // The points after the moves and the two added, then each item's
    // after LVM_ARRANGE, as Windows had them (`None`: not compared).
    let cases: [(u32, [(i32, i32); 8], [Option<(i32, i32)>; 8]); 4] = [
        (
            LVS_ICON,
            [(21, 2), (100, 50), (3, 4), (-20, 300), (-1, -1), (96, 152), (21, 77), (21, 152)],
            // One to a row: the origin at -27 after the item at -20
            // makes each skip the cell beside the one before (#989).
            [Some((21, 152)), Some((21, 227)), Some((21, 77)), Some((21, 527)), Some((21, 2)), Some((21, 452)), Some((21, 302)), Some((21, 377))],
        ),
        (
            LVS_ICON | LVS_AUTOARRANGE,
            [(21, 77), (96, 77), (96, 2), (96, 152), (21, 2), (21, 152), (21, 227), (96, 227)],
            [Some((21, 77)), Some((96, 77)), Some((96, 2)), Some((96, 152)), Some((21, 2)), Some((21, 152)), Some((21, 227)), Some((96, 227))],
        ),
        (
            LVS_SMALLICON,
            [(0, 0), (100, 50), (3, 4), (-20, 300), (-1, -1), (0, 80), (0, 32), (0, 48)],
            [Some((0, 16)), Some((0, 80)), Some((0, 32)), Some((0, 112)), Some((0, 0)), Some((0, 96)), Some((0, 48)), Some((0, 64))],
        ),
        (
            LVS_ICON | LVS_ALIGNLEFT,
            [(21, 2), (100, 50), (3, 4), (-20, 300), (-1, -1), (396, 2), (171, 2), (246, 2)],
            [Some((96, 2)), Some((321, 2)), Some((171, 2)), Some((246, 2)), Some((21, 2)), Some((546, 2)), Some((396, 2)), Some((471, 2))],
        ),
    ];
    let name = |style: u32| match style {
        LVS_ICON => "LVS_ICON",
        LVS_SMALLICON => "LVS_SMALLICON",
        s if s & LVS_AUTOARRANGE != 0 => "LVS_ICON | LVS_AUTOARRANGE",
        _ => "LVS_ICON | LVS_ALIGNLEFT",
    };
    for (style, added, arranged) in cases {
        let start = ORACLE.find(&format!("\n {}:\n", name(style))).unwrap();
        let part = &ORACLE[start + 2..];
        let part = &part[..part.find("\n LVS_").unwrap_or(part.len())];
        for (index, (x, y)) in added.iter().enumerate() {
            let line = format!("  two items added: item {index}: position 1: {x},{y};");
            assert!(part.contains(&line), "{line}");
        }
        for (index, point) in arranged.iter().enumerate() {
            if let Some((x, y)) = point {
                let line = format!("  after LVM_ARRANGE: item {index}: position 1: {x},{y};");
                assert!(part.contains(&line), "{line}");
            }
        }
    }
    for line in ["  after LVM_ARRANGE: item 4: position 1: 21,2;", "  after LVM_ARRANGE: item 2: position 1: 21,77;", "  after LVM_ARRANGE: item 3: position 1: 21,527;"] {
        assert!(ORACLE.contains(line), "{line}");
    }
    let (ctx, mut program, _) = program_list(4, 0);
    for (style, added, arranged) in cases {
        let list = sized_list(&ctx, &mut program, style | LVS_NOCOLUMNHEADER, 190, 150);
        if style & LVS_SMALLICON == 0 {
            listview_proc(&ctx, &mut program, list, 0x1003, 0, image_list_of(&ctx, 0x00A9_0020, 32));
        }
        for index in 0..6 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        lv_position(&ctx, &mut program, list, 0);
        assert_eq!(set_position(&ctx, &mut program, list, 1, (100, 50)), 1);
        program.write_u32(0x7_0100, 3).unwrap();
        program.write_u32(0x7_0104, 4).unwrap();
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1031, 2, 0x7_0100), 1, "LVM_SETITEMPOSITION32");
        lv_position(&ctx, &mut program, list, 0);
        assert_eq!(set_position(&ctx, &mut program, list, 3, (-20, 300)), 1);
        lv_position(&ctx, &mut program, list, 0);
        assert_eq!(set_position(&ctx, &mut program, list, 4, (-1, -1)), 1);
        lv_position(&ctx, &mut program, list, 0);
        assert_eq!(set_position(&ctx, &mut program, list, 9, (0, 0)), 0, "no such item");
        for index in 6..8 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        assert_eq!(core::array::from_fn::<_, 8, _>(|index| lv_position(&ctx, &mut program, list, index as u32).1), added, "{}", name(style));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1016, 0, 0), 1, "LVM_ARRANGE");
        let after: [(i32, i32); 8] = core::array::from_fn(|index| lv_position(&ctx, &mut program, list, index as u32).1);
        assert_eq!(after.map(Some), arranged, "{}", name(style));
    }
    // A list moves nothing; report view answers TRUE and moves
    // nothing; LVM_ARRANGE answers FALSE in both.
    for (view, answer) in [(LVS_LIST, 0), (LVS_REPORT, 1)] {
        let list = sized_list(&ctx, &mut program, view | LVS_NOCOLUMNHEADER, 190, 150);
        if view == LVS_REPORT {
            fill(&ctx, &mut program, list, &[("", 80)], &[]);
        }
        for index in 0..6 {
            insert_item(&ctx, &mut program, list, Some(&format!("item {index}")), index, 0, 0);
        }
        assert_eq!(set_position(&ctx, &mut program, list, 1, (100, 50)), answer, "view {view}");
        assert_eq!(lv_position(&ctx, &mut program, list, 1).1, if view == LVS_LIST { (0, 16) } else { (2, 16) });
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1016, 0, 0), 0, "LVM_ARRANGE, view {view}");
    }
}
