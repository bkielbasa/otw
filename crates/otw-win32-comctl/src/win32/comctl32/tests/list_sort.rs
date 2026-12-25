#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// LVM_INSERTITEMW of `label` (None: LPSTR_TEXTCALLBACK) at `index`
/// with an lParam and a state (#712); where it went.
pub(super) fn insert_item(ctx: &ApiContext, program: &mut Program, list: u32, label: Option<&str>, index: u32, lparam: u32, state: u32) -> u32 {
    use crate::win32::nt6::testing::wide;
    let text = 0x6_C000 + 0x100 * (index % 16);
    let va = match label {
        Some(label) => {
            program.write_bytes(text, &wide(label)).unwrap();
            text
        }
        None => LPSTR_TEXTCALLBACK,
    };
    let item = 0x5_2000;
    let _ = program.write_bytes(item, &[0; 0x60]);
    let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
    for (field, value) in [(0, LVIF_TEXT | LVIF_PARAM | LVIF_STATE), (1, index), (3, state), (4, state), (5, va), (8, lparam)] {
        view.set(program, field, value);
    }
    listview_proc(ctx, program, list, 0x104D, 0, item)
}

/// LVM_SETITEMTEXTW of item `index`'s subitem `sub` (#712).
pub(super) fn set_item_text(ctx: &ApiContext, program: &mut Program, list: u32, index: u32, sub: u32, label: Option<&str>) -> u32 {
    use crate::win32::nt6::testing::wide;
    let va = match label {
        Some(label) => {
            program.write_bytes(0x6_D000, &wide(label)).unwrap();
            0x6_D000
        }
        None => LPSTR_TEXTCALLBACK,
    };
    let item = 0x5_2100;
    let view = crate::win32::x64::View::new(program, &crate::win32::x64::LVITEM, item);
    for (field, value) in [(0, LVIF_TEXT), (2, sub), (5, va)] {
        view.set(program, field, value);
    }
    listview_proc(ctx, program, list, 0x1074, index, item)
}

/// The items' labels and lParams, in their order.
pub(super) fn rows(ctx: &ApiContext, list: u32) -> Vec<(String, u32)> {
    with_list(ctx, list, |l| l.items.kept.iter().map(|i| (String::from_utf16_lossy(i.texts.first().map_or(&[][..], |t| &t[..])), i.lparam as u32)).collect())
}

pub(super) fn labels_of(ctx: &ApiContext, list: u32) -> Vec<String> {
    rows(ctx, list).into_iter().map(|r| r.0).collect()
}

/// #712: LVS_SORTASCENDING puts each inserted item where lstrcmpW
/// orders its label (Windows' order: "apple" before "Apple" before
/// "banana", digits first), whatever iItem says, and answers where;
/// LVS_SORTDESCENDING the other way. Both layouts.
#[test]
fn a_sorted_list_inserts_in_its_labels_order() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING);
        let mut placed = Vec::new();
        for (n, label) in ["pear", "Apple", "banana", "apple", "0", "cherry"].into_iter().enumerate() {
            placed.push(insert_item(&ctx, &mut program, list, Some(label), 0, n as u32, 0));
        }
        assert_eq!(placed, vec![0, 0, 1, 0, 0, 4], "{ptr_size}");
        assert_eq!(labels_of(&ctx, list), ["0", "apple", "Apple", "banana", "cherry", "pear"], "{ptr_size}");
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTDESCENDING);
        for (n, label) in ["pear", "Apple", "banana", "apple", "0", "cherry"].into_iter().enumerate() {
            insert_item(&ctx, &mut program, list, Some(label), n as u32, n as u32, 0);
        }
        assert_eq!(labels_of(&ctx, list), ["pear", "cherry", "banana", "Apple", "apple", "0"], "{ptr_size}");
        // Both: descending.
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING | LVS_SORTDESCENDING);
        for label in ["a", "c", "b"] {
            insert_item(&ctx, &mut program, list, Some(label), 0, 0, 0);
        }
        assert_eq!(labels_of(&ctx, list), ["c", "b", "a"], "{ptr_size}");
    }
}

/// #712, Wine's test_sorting (passes on Windows): a list made sorted
/// after its items "B", "C", "A" keeps their order; "D" goes after
/// them all (each is below it), "0" first (before "B", the first not
/// below it). A virtual list and an LVS_OWNERDRAWFIXED one are not
/// sorted.
#[test]
fn a_list_sorted_later_scans_for_the_first_label_not_below() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        for (n, label) in ["B", "C", "A"].into_iter().enumerate() {
            assert_eq!(insert_item(&ctx, &mut program, list, Some(label), n as u32, 0, 0), n as u32);
        }
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style |= LVS_SORTASCENDING;
        assert_eq!(labels_of(&ctx, list), ["B", "C", "A"], "{ptr_size}: not sorted by the style");
        assert_eq!(insert_item(&ctx, &mut program, list, Some("D"), 0, 0, 0), 3, "{ptr_size}");
        assert_eq!(insert_item(&ctx, &mut program, list, Some("0"), 4, 0, 0), 0, "{ptr_size}");
        assert_eq!(labels_of(&ctx, list), ["0", "B", "C", "A", "D"], "{ptr_size}");
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING | LVS_OWNERDRAWFIXED);
        for (n, label) in ["b", "a"].into_iter().enumerate() {
            assert_eq!(insert_item(&ctx, &mut program, list, Some(label), n as u32, 0, 0), n as u32, "{ptr_size}: owner-drawn");
        }
    }
}

/// #712: a sorted list takes no label from its parent
/// (LPSTR_TEXTCALLBACK): LVM_INSERTITEM is -1, LVM_SETITEMTEXT and
/// LVM_SETITEM of the label FALSE; a subitem's may be. An unsorted list
/// takes it.
#[test]
fn a_sorted_list_refuses_a_callback_label() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
        assert_eq!(insert_item(&ctx, &mut program, list, None, 0, 0, 0), u32::MAX, "{ptr_size}");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1004, 0, 0), 0);
        assert_eq!(insert_item(&ctx, &mut program, list, Some("x"), 0, 0, 0), 0);
        assert_eq!(set_item_text(&ctx, &mut program, list, 0, 0, None), 0, "{ptr_size}");
        let item = 0x5_2100;
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(0, LVIF_TEXT), (1, 0), (2, 0), (5, LPSTR_TEXTCALLBACK)] {
            view.set(&mut program, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x104C, 0, item), 0, "{ptr_size}: LVM_SETITEMW");
        assert_eq!(labels_of(&ctx, list), ["x"]);
        assert_eq!(set_item_text(&ctx, &mut program, list, 0, 1, None), 1, "{ptr_size}: a subitem");
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        assert_eq!(insert_item(&ctx, &mut program, list, None, 0, 0, 0), 0, "{ptr_size}: unsorted");
    }
}

/// #712: a sorted list kept sorted: an item whose label changes
/// (LVM_SETITEMTEXT, LVM_SETITEM) moves to where its label sorts, its
/// selection and focus with it; a subitem's text moves nothing.
#[test]
fn a_relabelled_item_moves_with_its_state() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING);
        fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &[]);
        for (n, label) in ["a", "b", "c", "d"].into_iter().enumerate() {
            insert_item(&ctx, &mut program, list, Some(label), n as u32, n as u32, if label == "b" { LVIS_SELECTED | LVIS_FOCUSED } else { 0 });
        }
        assert_eq!(set_item_text(&ctx, &mut program, list, 1, 0, Some("z")), 1);
        assert_eq!(labels_of(&ctx, list), ["a", "c", "d", "z"], "{ptr_size}");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 2), 3, "{ptr_size}: the selection followed");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), 3, "{ptr_size}: the focus followed");
        assert_eq!(set_item_text(&ctx, &mut program, list, 0, 1, Some("zzz")), 1);
        assert_eq!(labels_of(&ctx, list), ["a", "c", "d", "z"], "{ptr_size}: a subitem");
        // LVM_SETITEMW of the label: "0" first.
        program.write_bytes(0x6_D100, &crate::win32::nt6::testing::wide("0")).unwrap();
        let item = 0x5_2100;
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(0, LVIF_TEXT), (1, 3), (2, 0), (5, 0x6_D100)] {
            view.set(&mut program, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x104C, 0, item), 1);
        assert_eq!(rows(&ctx, list), [("0".to_string(), 1), ("a".to_string(), 0), ("c".to_string(), 2), ("d".to_string(), 3)], "{ptr_size}");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 2), 0, "{ptr_size}");
        // Unsorted: the label changes in place.
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b"]);
        set_item_text(&ctx, &mut program, list, 0, 0, Some("z"));
        assert_eq!(labels_of(&ctx, list), ["z", "b"], "{ptr_size}");
    }
}

/// #712: LVM_SORTITEMS calls the program's function with the items'
/// lParams and lParamSort, and orders them by its answers, stably
/// (equal ones keep their order); the selection and focus go with
/// their items. Both layouts.
#[test]
fn sortitems_orders_by_the_programs_function_on_lparams() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        for (n, (label, lparam)) in [("w", 30), ("x", 10), ("y", 20), ("z", 10)].into_iter().enumerate() {
            insert_item(&ctx, &mut program, list, Some(label), n as u32, lparam, if label == "y" { LVIS_SELECTED | LVIS_FOCUSED } else { 0 });
        }
        program.take();
        program.compare = Some(|a, b, _| a as i32 - b as i32);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0x77, COMPARE_PROC), 1, "{ptr_size}");
        assert_eq!(labels_of(&ctx, list), ["x", "z", "y", "w"], "{ptr_size}");
        assert!(!program.compares.is_empty());
        assert!(program.compares.iter().all(|&(a, b, sort)| [10, 20, 30].contains(&a) && [10, 20, 30].contains(&b) && sort == 0x77), "{ptr_size}: {:?}", program.compares);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 2), 2, "{ptr_size}: selected");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), 2, "{ptr_size}: focused");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 1);
        assert!(program.take().is_empty(), "no notifications");
        // Descending, by the same function turned round.
        program.compare = Some(|a, b, _| b as i32 - a as i32);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 1);
        assert_eq!(labels_of(&ctx, list), ["w", "y", "x", "z"], "{ptr_size}");
    }
}

/// #712: LVM_SORTITEMSEX gives the program the items' indexes as they
/// were before the sort (the items stay there until it ends, so the
/// program may read them by those), not their lParams.
#[test]
fn sortitemsex_gives_the_function_indexes() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["d", "b", "a", "c"]);
        // By the label's index into "dbac": index 0 is "d", ...
        program.compare = Some(|a, b, _| {
            let key = |i: u32| b"dbac"[i as usize] as i32;
            key(a) - key(b)
        });
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1051, 5, COMPARE_PROC), 1, "{ptr_size}");
        assert_eq!(labels_of(&ctx, list), ["a", "b", "c", "d"], "{ptr_size}");
        assert!(program.compares.iter().all(|&(a, b, sort)| a < 4 && b < 4 && a != b && sort == 5), "{ptr_size}: {:?}", program.compares);
    }
}

/// #712: a sort survives the program's function: one that answers
/// "after" whatever it is asked ends after a bounded number of calls
/// with every item once; one whose call fails leaves the order and is
/// FALSE. No function, a virtual list and a sort during a sort are
/// FALSE; one item is sorted without a call.
#[test]
fn a_sort_survives_the_programs_function() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        let labels: Vec<String> = (0..50).map(|i| format!("{i:02}")).collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        fill(&ctx, &mut program, list, &[("Name", 100)], &refs);
        program.compare = Some(|_, _, _| 1);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 1);
        assert!(program.compares.len() <= 50 * 6, "{ptr_size}: {} calls", program.compares.len());
        let mut after = labels_of(&ctx, list);
        after.sort();
        assert_eq!(after, labels, "{ptr_size}: each item once");
        let before = labels_of(&ctx, list);
        program.compares.clear();
        program.compare = Some(|a, b, _| a as i32 - b as i32);
        program.compare_fails_at = 3;
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 0, "{ptr_size}: a call failed");
        assert_eq!(labels_of(&ctx, list), before, "{ptr_size}: kept");
        program.compare_fails_at = usize::MAX;
        assert!(!with_list(&ctx, list, |l| l.sorting), "the sort ended");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, 0), 0, "{ptr_size}: no function");
        with_list(&ctx, list, |l| l.sorting = true);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 0, "{ptr_size}: during a sort");
        with_list(&ctx, list, |l| l.sorting = false);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 1);
        assert_eq!(labels_of(&ctx, list), labels, "{ptr_size}: sorted again");
        // One item: TRUE, nothing asked.
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["one"]);
        program.compare = Some(|_, _, _| panic!("not asked"));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 1);
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_OWNERDATA);
        listview_proc(&ctx, &mut program, list, 0x102F, 10, 0);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1030, 0, COMPARE_PROC), 0, "{ptr_size}: virtual");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1051, 0, COMPARE_PROC), 0, "{ptr_size}: virtual");
    }
}

/// #725: LVM_INSERTITEM's index, as Wine's LISTVIEW_InsertItemT and
/// its tests: a negative iItem fails (-1) in an unsorted list and
/// changes nothing; in a sorted one the label decides; past the end
/// is the end; a subitem (iSubItem 1, Wine's test_create, Windows'
/// too) and no LVITEM fail; a virtual list takes any index, last.
#[test]
fn insertitem_refuses_a_negative_index_in_an_unsorted_list() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[("Name", 100)], &["a", "b"]);
        for index in [u32::MAX, -5i32 as u32, i32::MIN as u32] {
            assert_eq!(insert_item(&ctx, &mut program, list, Some("neg"), index, 0, 0), u32::MAX, "{ptr_size}: {index}");
        }
        assert_eq!(labels_of(&ctx, list), ["a", "b"], "{ptr_size}: nothing added");
        assert_eq!(insert_item(&ctx, &mut program, list, Some("far"), 100, 0, 0), 2, "{ptr_size}: past the end, last");
        assert_eq!(insert_item(&ctx, &mut program, list, Some("mid"), 1, 0, 0), 1);
        assert_eq!(labels_of(&ctx, list), ["a", "mid", "b", "far"], "{ptr_size}");
        // iSubItem 1: -1.
        let item = 0x5_2000;
        crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item).set(&mut program, 2, 1);
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, item), u32::MAX, "{ptr_size}: a subitem");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x104D, 0, 0), u32::MAX, "{ptr_size}: no LVITEM");
        assert_eq!(labels_of(&ctx, list).len(), 4);
        // Sorted: the label places it, iItem -1 included.
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_SORTASCENDING);
        fill(&ctx, &mut program, list, &[("Name", 100)], &[]);
        assert_eq!(insert_item(&ctx, &mut program, list, Some("m"), u32::MAX, 0, 0), 0, "{ptr_size}");
        assert_eq!(insert_item(&ctx, &mut program, list, Some("a"), u32::MAX, 0, 0), 0, "{ptr_size}");
        assert_eq!(insert_item(&ctx, &mut program, list, Some("z"), -7i32 as u32, 0, 0), 2, "{ptr_size}");
        assert_eq!(labels_of(&ctx, list), ["a", "m", "z"], "{ptr_size}");
        // Virtual: any index, counted last.
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | LVS_OWNERDATA);
        listview_proc(&ctx, &mut program, list, 0x102F, 3, 0);
        assert_eq!(insert_item(&ctx, &mut program, list, Some("v"), u32::MAX, 0, 0), 3, "{ptr_size}: virtual");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1004, 0, 0), 4);
    }
    assert!(insert_index_valid(false, false, 0x1000, 0, 0));
    assert!(!insert_index_valid(false, false, 0x1000, -1, 0));
    assert!(insert_index_valid(false, true, 0x1000, -1, 0));
    assert!(!insert_index_valid(false, true, 0x1000, -1, 2));
    assert!(insert_index_valid(true, false, 0, -1, 1));
}

/// #712: rows that move take along the label being edited and the
/// item clicked again; a row's place after one moved.
#[test]
fn edits_follow_moved_rows() {
    assert_eq!((0..5).map(|i| moved(i, 1, 3)).collect::<Vec<_>>(), [0, 3, 1, 2, 4]);
    assert_eq!((0..5).map(|i| moved(i, 3, 1)).collect::<Vec<_>>(), [0, 2, 3, 1, 4]);
    assert_eq!((0..3).map(|i| moved(i, 1, 1)).collect::<Vec<_>>(), [0, 1, 2]);
    let mut list = ListView { edit: Some(LabelEdit { hwnd: 9, item: 2, ending: false }), slow_click: Some((0, true)), ..ListView::default() };
    list.remap(|i| 3 - i);
    assert_eq!((list.edit.unwrap().item, list.slow_click.unwrap().0), (1, 3));
}

/// #712: a program sorting on LVN_COLUMNCLICK marks the column with
/// HDF_SORTUP or HDF_SORTDOWN (HDM_SETITEM): the header draws the
/// arrow beside the title, its point up (rows widening downwards) or
/// down.
#[test]
fn the_header_draws_the_sort_arrow_its_way() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        for (fmt, up) in [(HDF_SORTUP, true), (HDF_SORTDOWN, false)] {
            let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
            fill(&ctx, &mut program, list, &[("Name", 100), ("Size", 60)], &["One"]);
            let header = header_of(&ctx, list);
            let item = 0x7_1000;
            let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
            for (field, value) in [(0, HDI_FORMAT), (5, HDF_STRING | fmt)] {
                hditem.set(&mut program, field, value);
            }
            assert_eq!(send(&ctx, &mut program, header, 0x120C, 0, item), 1, "HDM_SETITEMW");
            header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
            let h = ListFont::of(&ctx, list).header_height();
            let font = ListFont::of(&ctx, list);
            let arrow = title_layout(crate::win32::gfx::Rect::new(0, 0, 100, h), fmt, font.width(&"Name".encode_utf16().collect::<Vec<_>>()), None, 6).2.expect("an arrow");
            let shadow = crate::win32::gdi::sys_color(16);
            let middle = arrow.top + arrow.height() / 2;
            // Its four rows about the middle (the header's edges above and below).
            let widths: Vec<usize> = (middle - 3..middle + 3).map(|y| (arrow.left..arrow.right).filter(|&x| list_pixel(&ctx, header, x, y) == shadow).count()).filter(|&n| n > 0).collect();
            assert_eq!(widths.len(), 4, "{ptr_size} {fmt:x}: {widths:?}");
            let widening = widths.windows(2).all(|w| w[0] < w[1]);
            let narrowing = widths.windows(2).all(|w| w[0] > w[1]);
            assert!(if up { widening } else { narrowing }, "{ptr_size} {fmt:x}: {widths:?}");
            // The list's column 1 has none.
            assert_eq!(with_header(&ctx, header, |hd| hd.items[1].fmt) & (HDF_SORTUP | HDF_SORTDOWN), 0);
        }
    }
}

/// #717: a W program's names past the code page ("Żółw ąę 😀 漢字",
/// WinForms' ListView and ColumnHeader) come back whole from the W
/// messages (LVM_GETITEMTEXTW, LVM_GETCOLUMNW, the header's
/// HDM_GETITEMW) and in the code page's form from the A ones; a
/// label is as wide as GetTextExtentPoint32W measures it
/// (LVM_GETSTRINGWIDTHW) and is drawn with its own glyphs, not the
/// code page's '?'. Both layouts, the bitmap face and a TrueType font.
#[test]
fn a_lists_names_and_titles_past_the_code_page_come_back_whole_and_are_drawn() {
    use crate::win32::nt6::testing::wide;
    let (name, title) = ("Żółw ąę 😀 漢字.txt", "Zażółć 😀 漢字");
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        fill(&ctx, &mut program, list, &[(title, 150), ("Size", 60)], &[name]);
        let (item, buffer) = (0x7_0000, 0x7_1000);
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(2, 0), (5, buffer), (6, 64)] {
            view.set(&mut program, field, value);
        }
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1073, 0, item), units(name).len() as u32, "{ptr_size}: LVM_GETITEMTEXTW");
        assert_eq!(unicode::read_wstr(&mut program, buffer), units(name));
        let ansi = unicode::wide_to_ansi(&units(name));
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x102D, 0, item), ansi.len() as u32, "LVM_GETITEMTEXTA");
        assert_eq!(crate::win32::read_cstr(&mut program, buffer), ansi);
        // The column's title, and the header's.
        let column = 0x7_2000;
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
        for (field, value) in [(0, 4), (3, buffer), (4, 64)] {
            view.set(&mut program, field, value);
        }
        listview_proc(&ctx, &mut program, list, 0x105F, 0, column);
        assert_eq!(unicode::read_wstr(&mut program, buffer), units(title), "{ptr_size}: LVM_GETCOLUMNW");
        listview_proc(&ctx, &mut program, list, 0x1019, 0, column);
        assert_eq!(crate::win32::read_cstr(&mut program, buffer), unicode::wide_to_ansi(&units(title)), "LVM_GETCOLUMNA");
        let header = header_of(&ctx, list);
        // HDITEM: mask, cxy, pszText, hbm, cchTextMax.
        let hd = 0x7_3000;
        let (text_at, cch_at) = if ptr_size == 8 { (8, 24) } else { (8, 16) };
        for (offset, value) in [(0, 2), (text_at, buffer), (cch_at, 64)] {
            let _ = program.write_u32(hd + offset, value);
        }
        crate::win32::header::header_proc(&ctx, &mut program, header, 0x120B, 0, hd);
        assert_eq!(unicode::read_wstr(&mut program, buffer), units(title), "{ptr_size}: HDM_GETITEMW");
        crate::win32::header::header_proc(&ctx, &mut program, header, 0x1203, 0, hd);
        assert_eq!(crate::win32::read_cstr(&mut program, buffer), unicode::wide_to_ansi(&units(title)), "HDM_GETITEMA");
        // Measured as drawn.
        program.write_bytes(0x7_4000, &wide(name)).unwrap();
        let measured = listview_proc(&ctx, &mut program, list, 0x1057, 0, 0x7_4000) as i32;
        assert_eq!(measured, ListFont::of(&ctx, list).width(&units(name)), "LVM_GETSTRINGWIDTHW");
        // Drawn with its glyphs (the bitmap face, what it lacks
        // linked): unlike the code page's '?'s.
        let Some((dejavu, truetype)) = dejavu(&ctx) else { return };
        {
            let font = 0;
            let (h, r) = (ListFont::of(&ctx, list).header_height(), row_height(&ctx, list));
            let shot = |ctx: &ApiContext, program: &mut Program| {
                listview_proc(ctx, program, list, 0x000F, 0, 0);
                (0..r).flat_map(|y| (0..150).map(move |x| (x, h + y))).map(|(x, y)| list_pixel(ctx, list, x, y)).collect::<Vec<u32>>()
            };
            let whole = shot(&ctx, &mut program);
            with_list(&ctx, list, |l| l.items.kept_mut(0).unwrap().set_text(0, Some(unicode::ansi_to_wide(&ansi))));
            let code_page = shot(&ctx, &mut program);
            with_list(&ctx, list, |l| l.items.kept_mut(0).unwrap().set_text(0, Some(units(name))));
            assert_ne!(whole, code_page, "{ptr_size}, font {font:#x}: the label drawn whole");
            assert!(whole.iter().filter(|&&p| p & 0xFF < 0x80).count() > 20, "it has ink");
        }
        // In a TrueType font: measured with the fonts linked to it,
        // its own advances where it has the characters.
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().font = dejavu;
        let measured = listview_proc(&ctx, &mut program, list, 0x1057, 0, 0x7_4000) as i32;
        assert_eq!(measured, crate::win32::ttfont::font_text_width(&ctx, dejavu, &units(name)), "{ptr_size}: in DejaVu Sans");
        let polish = units("Zażółć");
        assert_eq!(ListFont::of(&ctx, list).width(&polish), polish.iter().map(|&u| truetype.char_advance(u32::from(u))).sum::<i32>());
    }
}
