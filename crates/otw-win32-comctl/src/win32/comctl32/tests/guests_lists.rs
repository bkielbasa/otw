#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;


::std::thread_local! {
    /// The list a test's PFNLVCOMPARE reaches from inside the sort
    /// (LVSORT's callbacks send it messages), and its calls so far.
    static SORTED_LIST: core::cell::RefCell<Option<(ApiContext, u32)>> = const { core::cell::RefCell::new(None) };
    static SORT_CALLS: core::cell::Cell<i32> = const { core::cell::Cell::new(0) };
}

/// Send the list being sorted a message from inside its sort's
/// callback, with memory of the callback's own.
fn from_the_callback<R>(f: impl FnOnce(&ApiContext, &mut Program, u32) -> R) -> R {
    let (ctx, list) = SORTED_LIST.with(|s| s.borrow().clone()).expect("a list being sorted");
    let ptr_size = if ctx.shared.borrow().x64 { 8 } else { 4 };
    f(&ctx, &mut Program::new(ptr_size), list)
}

/// One more call of the callback; how many so far.
fn sort_call() -> i32 {
    SORT_CALLS.with(|c| {
        c.set(c.get() + 1);
        c.get()
    })
}

/// What LVSORT.EXE and LVSORT32.EXE (lvsort.c until #1048, #712,
/// #725) print of their sorted lists and of callbacks that do not
/// order, line by line as on Windows: where each item of an
/// LVS_SORTASCENDING and an LVS_SORTDESCENDING list went and their
/// order, a callback label refused, a renamed item moved; a sort by
/// "always after" and one by a running counter keeping all 20 items;
/// a sort from inside a sort failing; a sort whose callback deleted
/// an item failing, the item gone; LVM_INSERTITEM's indexes. Both
/// layouts.
#[test]
fn lvsorts_lists_sort_and_survive_their_callbacks_as_on_windows() {
    const FRUIT: [&str; 6] = ["pear", "Apple", "banana", "apple", "0", "cherry"];
    for ptr_size in [4, 8] {
        // "asc 0 0 1 0 0 4: 0 apple Apple banana cherry pear"
        let (ctx, mut program, ascending) = program_list(ptr_size, LVS_LIST | LVS_SORTASCENDING);
        let placed: Vec<u32> = FRUIT.iter().enumerate().map(|(n, label)| insert_item(&ctx, &mut program, ascending, Some(label), 0, n as u32, 0)).collect();
        assert_eq!(placed, [0, 0, 1, 0, 0, 4], "{ptr_size}");
        assert_eq!(labels_of(&ctx, ascending), ["0", "apple", "Apple", "banana", "cherry", "pear"], "{ptr_size}");
        // "desc 0 1 1 3 4 1: pear cherry banana Apple apple 0"
        let (dctx, mut dprogram, descending) = program_list(ptr_size, LVS_LIST | LVS_SORTDESCENDING);
        let placed: Vec<u32> = FRUIT.iter().enumerate().map(|(n, label)| insert_item(&dctx, &mut dprogram, descending, Some(label), 0, n as u32, 0)).collect();
        assert_eq!(placed, [0, 1, 1, 3, 4, 1], "{ptr_size}");
        assert_eq!(labels_of(&dctx, descending), ["pear", "cherry", "banana", "Apple", "apple", "0"], "{ptr_size}");
        // "callback -1 6"
        assert_eq!(insert_item(&ctx, &mut program, ascending, None, 0, 9, 0), u32::MAX, "{ptr_size}");
        assert_eq!(listview_proc(&ctx, &mut program, ascending, 0x1004, 0, 0), 6, "{ptr_size}");
        // "relabel 0 apple Apple cherry pear zucchini"
        set_item_text(&ctx, &mut program, ascending, 3, 0, Some("zucchini"));
        assert_eq!(labels_of(&ctx, ascending), ["0", "apple", "Apple", "cherry", "pear", "zucchini"], "{ptr_size}");
        // "sortedinsert 4: 0 apple Apple cherry kiwi pear zucchini"
        assert_eq!(insert_item(&ctx, &mut program, ascending, Some("kiwi"), u32::MAX, 0, 0), 4, "{ptr_size}");
        assert_eq!(labels_of(&ctx, ascending), ["0", "apple", "Apple", "cherry", "kiwi", "pear", "zucchini"], "{ptr_size}");

        // The hidden list of 20 items, lParams 0..20.
        let (ctx, mut program, chaos) = program_list(ptr_size, LVS_REPORT);
        for i in 0..20 {
            assert_eq!(insert_item(&ctx, &mut program, chaos, Some("x"), i, i, 0), i);
        }
        SORTED_LIST.with(|s| *s.borrow_mut() = Some((ctx.clone(), chaos)));
        let count_and_sum = |ctx: &ApiContext| {
            let rows = rows(ctx, chaos);
            (rows.len(), rows.iter().map(|r| r.1).sum::<u32>())
        };
        // "always 1 20 190"
        program.compare = Some(|_, _, _| 1);
        assert_eq!(listview_proc(&ctx, &mut program, chaos, 0x1030, 0, COMPARE_PROC), 1, "{ptr_size}: always");
        assert_eq!(count_and_sum(&ctx), (20, 190), "{ptr_size}: always");
        // "random 1 20 190": LVM_SORTITEMSEX, by a running counter.
        SORT_CALLS.with(|c| c.set(0));
        program.compare = Some(|_, _, _| sort_call() % 3 - 1);
        assert_eq!(listview_proc(&ctx, &mut program, chaos, 0x1051, 0, COMPARE_PROC), 1, "{ptr_size}: random");
        assert_eq!(count_and_sum(&ctx), (20, 190), "{ptr_size}: random");
        // "nested 1 0 20": the first call sorts the list again.
        SORT_CALLS.with(|c| c.set(-2));
        program.compare = Some(|a, b, _| {
            if SORT_CALLS.with(|c| c.get()) == -2 {
                let inner = from_the_callback(|ctx, memory, list| {
                    memory.compare = Some(|_, _, _| 1);
                    listview_proc(ctx, memory, list, 0x1030, 0, COMPARE_PROC)
                });
                SORT_CALLS.with(|c| c.set(inner as i32));
            }
            a as i32 - b as i32
        });
        assert_eq!(listview_proc(&ctx, &mut program, chaos, 0x1030, 0, COMPARE_PROC), 1, "{ptr_size}: nested");
        assert_eq!(SORT_CALLS.with(|c| c.get()), 0, "{ptr_size}: the sort inside failed");
        assert_eq!(rows(&ctx, chaos).iter().map(|r| r.1).collect::<Vec<_>>(), (0..20).collect::<Vec<_>>(), "{ptr_size}: nested, by lParam");
        // "deleting 0 19": the third call deletes item 0.
        SORT_CALLS.with(|c| c.set(0));
        program.compare = Some(|a, b, _| {
            if sort_call() == 3 {
                from_the_callback(|ctx, memory, list| listview_proc(ctx, memory, list, 0x1008, 0, 0));
            }
            a as i32 - b as i32
        });
        assert_eq!(listview_proc(&ctx, &mut program, chaos, 0x1030, 0, COMPARE_PROC), 0, "{ptr_size}: deleting");
        assert_eq!(listview_proc(&ctx, &mut program, chaos, 0x1004, 0, 0), 19, "{ptr_size}: deleting");
        assert!(!with_list(&ctx, chaos, |l| l.sorting), "{ptr_size}: the sort ended");
        SORTED_LIST.with(|s| *s.borrow_mut() = None);

        // "insert 0 -1 1 -1 1: a mid far"
        let (ctx, mut program, plain) = program_list(ptr_size, LVS_REPORT);
        let mut results = vec![insert_item(&ctx, &mut program, plain, Some("a"), 0, 0, 0), insert_item(&ctx, &mut program, plain, Some("neg"), u32::MAX, 0, 0), insert_item(&ctx, &mut program, plain, Some("far"), 100, 0, 0)];
        let item = 0x5_2000;
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
        for (field, value) in [(0, LVIF_TEXT), (1, 0), (2, 1)] {
            view.set(&mut program, field, value);
        }
        results.push(listview_proc(&ctx, &mut program, plain, 0x104D, 0, item));
        results.push(insert_item(&ctx, &mut program, plain, Some("mid"), 1, 0, 0));
        assert_eq!(results.iter().map(|&r| r as i32).collect::<Vec<_>>(), [0, -1, 1, -1, 1], "{ptr_size}");
        assert_eq!(labels_of(&ctx, plain), ["a", "mid", "far"], "{ptr_size}");
    }
}

/// LVSORT's report list of files (lvsort.c until #1048, #712), its
/// column titles clicked as the real-program test clicked them:
/// "Name" twice (LVM_SORTITEMS: the callback gets the lParams and
/// compares the names without case, up and then down), "Size" once
/// (LVM_SORTITEMSEX: it gets the indexes and reads the sizes back
/// from the list with LVM_GETITEMTEXT, inside the sort). Each click
/// is LVN_COLUMNCLICK of its column; the orders are Windows'; the
/// selection stays on "alpha.exe", whose row alone is highlighted;
/// the column marked with HDF_SORTUP or HDF_SORTDOWN (HDM_GETITEM,
/// HDM_SETITEM, the right-aligned "Size" staying so) has the sort
/// arrow, the other none. Both layouts.
#[test]
fn lvsorts_files_sort_by_the_column_clicked_as_on_windows() {
    use crate::win32::gdi::sys_color;
    use crate::win32::header::*;
    const FILES: [(&str, &str); 5] = [("readme.txt", "1200"), ("Zeta.dll", "40"), ("alpha.exe", "99000"), ("Beta.ini", "5"), ("gamma", "640")];
    for ptr_size in [4, 8] {
        let (ctx, mut program, files) = program_list(ptr_size, LVS_REPORT | 0x8);
        // "Name" (150 wide) and "Size" (100, right-aligned).
        for (index, (title, width, fmt)) in [("Name", 150, 0), ("Size", 100, 1)].into_iter().enumerate() {
            program.write_bytes(0x6_0000, &crate::win32::nt6::testing::wide(title)).unwrap();
            let column = 0x5_0000;
            let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVCOLUMN, column);
            for (field, value) in [(0, 0x7), (1, fmt), (2, width), (3, 0x6_0000)] {
                view.set(&mut program, field, value);
            }
            assert_eq!(listview_proc(&ctx, &mut program, files, 0x1061, index as u32, column), index as u32);
        }
        for (i, (name, size)) in FILES.iter().enumerate() {
            assert_eq!(insert_item(&ctx, &mut program, files, Some(name), i as u32, i as u32, 0), i as u32);
            assert_eq!(set_item_text(&ctx, &mut program, files, i as u32, 1, Some(size)), 1);
        }
        set_item_state(&ctx, &mut program, files, 2, LVIS_SELECTED | LVIS_FOCUSED, LVIS_SELECTED | LVIS_FOCUSED);
        ctx.shared.borrow_mut().gui.focus_hwnd = files;
        let header = header_of(&ctx, files);
        SORTED_LIST.with(|s| *s.borrow_mut() = Some((ctx.clone(), files)));

        // The column whose title is clicked at x, as the parent hears.
        let click = |ctx: &ApiContext, program: &mut Program, x: i32| {
            program.take();
            send(ctx, program, header, 0x0201, 0, at(x, 8));
            send(ctx, program, header, 0x0202, 0, at(x, 8));
            let seen = program.take();
            assert_eq!(seen.first(), Some(&Seen(LVN_COLUMNCLICK as i32, -1, if x < 150 { 0 } else { 1 }, None)), "{ptr_size}: {seen:?}");
            seen[0].2 as u32
        };
        // The guest's mark_column: HDM_GETITEMW, the arrows cleared,
        // this column's set, HDM_SETITEMW.
        let mark = |ctx: &ApiContext, program: &mut Program, column: u32, up: bool| {
            for i in 0..2 {
                let item = 0x7_1000;
                let hditem = crate::win32::x64::View::new(program, &HDITEM, item);
                hditem.set(program, 0, HDI_FORMAT);
                assert_eq!(send(ctx, program, header, 0x120B, i, item), 1, "HDM_GETITEMW");
                let mut fmt = hditem.get32(program, 5) & !(HDF_SORTUP | HDF_SORTDOWN);
                if i == column {
                    fmt |= if up { HDF_SORTUP } else { HDF_SORTDOWN };
                }
                hditem.set(program, 5, fmt);
                assert_eq!(send(ctx, program, header, 0x120C, i, item), 1, "HDM_SETITEMW");
            }
        };
        // What the screenshots showed: the selected row alone
        // highlighted, and the arrow beside the marked title alone.
        let look = |ctx: &ApiContext, program: &mut Program, selected: usize, arrows: [u32; 2]| {
            assert_eq!(selection(ctx, program, files), (vec![selected], Some(selected)), "{ptr_size}: the selection stays on its item");
            assert_eq!(labels_of(ctx, files)[selected], "alpha.exe", "{ptr_size}");
            listview_proc(ctx, program, files, 0x000F, 0, 0);
            header_proc(ctx, program, header, 0x000F, 0, 0);
            let (h, r) = (ListFont::of(ctx, files).header_height(), row_height(ctx, files));
            for row in 0..5 {
                assert_eq!(list_pixel(ctx, files, 4, h + r * row as i32 + 1) == sys_color(13), row == selected, "{ptr_size}: row {row} highlighted");
            }
            let font = ListFont::of(ctx, files);
            for (column, (title, left, right)) in [("Name", 0, 150), ("Size", 150, 250)].into_iter().enumerate() {
                let fmt = with_header(ctx, header, |hd| hd.items[column].fmt);
                assert_eq!(fmt, HDF_STRING | arrows[column] | if column == 1 { HDF_RIGHT } else { 0 }, "{ptr_size}: column {column}'s format");
                // Where the arrow is when there is one.
                let arrow = title_layout(crate::win32::gfx::Rect::new(left, 0, right, h), HDF_SORTUP | (fmt & HDF_JUSTIFYMASK), font.width(&units(title)), None, 6).2.expect("an arrow's place");
                // Its rows about the middle (the header's edges are above and below).
                let middle = arrow.top + arrow.height() / 2;
                let grey = (middle - 3..middle + 3).flat_map(|y| (arrow.left..arrow.right).map(move |x| (x, y))).filter(|&(x, y)| list_pixel(ctx, header, x, y) == sys_color(16)).count();
                assert_eq!(grey > 0, arrows[column] != 0, "{ptr_size}: column {column}'s arrow, {grey} pixels");
            }
        };
        let by_name: fn(u32, u32, u32) -> i32 = |a, b, way| {
            let name = |i: u32| units(FILES[i as usize].0);
            way as i32 * crate::win32::collate::nls::compare(&name(a), &name(b), 1) as i32
        };
        // By index: the sizes read back from the list, mid-sort.
        let by_size: fn(u32, u32, u32) -> i32 = |a, b, _| {
            let size = |index: u32| {
                from_the_callback(|ctx, memory, list| {
                    let (item, buffer) = (0x7_0000, 0x7_1000);
                    let view = crate::win32::x64::View::new(memory, &crate::win32::x64::LVITEM, item);
                    for (field, value) in [(2, 1), (5, buffer), (6, 16)] {
                        view.set(memory, field, value);
                    }
                    listview_proc(ctx, memory, list, 0x1073, index, item);
                    String::from_utf16_lossy(&unicode::read_wstr(memory, buffer)).parse::<i32>().expect("a size")
                })
            };
            (size(a) - size(b)).signum()
        };

        look(&ctx, &mut program, 2, [0, 0]);
        // "sorted 0 1 1: alpha.exe Beta.ini gamma readme.txt Zeta.dll"
        assert_eq!(click(&ctx, &mut program, 60), 0);
        program.compare = Some(by_name);
        assert_eq!(listview_proc(&ctx, &mut program, files, 0x1030, 1, COMPARE_PROC), 1, "{ptr_size}");
        mark(&ctx, &mut program, 0, true);
        assert_eq!(labels_of(&ctx, files), ["alpha.exe", "Beta.ini", "gamma", "readme.txt", "Zeta.dll"], "{ptr_size}");
        look(&ctx, &mut program, 0, [HDF_SORTUP, 0]);
        // "sorted 0 -1 1: Zeta.dll readme.txt gamma Beta.ini alpha.exe"
        assert_eq!(click(&ctx, &mut program, 60), 0);
        assert_eq!(listview_proc(&ctx, &mut program, files, 0x1030, -1i32 as u32, COMPARE_PROC), 1, "{ptr_size}");
        mark(&ctx, &mut program, 0, false);
        assert_eq!(labels_of(&ctx, files), ["Zeta.dll", "readme.txt", "gamma", "Beta.ini", "alpha.exe"], "{ptr_size}");
        look(&ctx, &mut program, 4, [HDF_SORTDOWN, 0]);
        // "sorted 1 1 1: Beta.ini Zeta.dll gamma readme.txt alpha.exe"
        assert_eq!(click(&ctx, &mut program, 200), 1);
        program.compare = Some(by_size);
        program.compares.clear();
        assert_eq!(listview_proc(&ctx, &mut program, files, 0x1051, files, COMPARE_PROC), 1, "{ptr_size}");
        assert!(program.compares.iter().all(|&(a, b, sort)| a < 5 && b < 5 && sort == files), "{ptr_size}: indexes and lParamSort: {:?}", program.compares);
        mark(&ctx, &mut program, 1, true);
        assert_eq!(labels_of(&ctx, files), ["Beta.ini", "Zeta.dll", "gamma", "readme.txt", "alpha.exe"], "{ptr_size}");
        look(&ctx, &mut program, 4, [0, HDF_SORTUP]);
        SORTED_LIST.with(|s| *s.borrow_mut() = None);
    }
}

/// What HEADERS.EXE and HEADERS32.EXE (headers.c until #1048,
/// #608, #619, #626) are told of their header, line by line, driven
/// as the real-program test drove it: a SysHeader32 with HDS_BUTTONS
/// | HDS_FILTERBAR | HDS_CHECKBOXES | HDS_OVERFLOW in a 360 x 220
/// window at (40, 40), "Name" (120, a ticked checkbox, the string
/// filter "abc"), "Size" (100, the number filter 42), "Date" (90, a
/// split button, a date filter) and "More" (80, past the right). The
/// comments quote the guest's lines. Both layouts.
#[test]
fn headers_guests_header_tells_its_parent_what_windows_does() {
    use crate::win32::gfx::Rect;
    use crate::win32::header::*;
    use crate::win32::nt6::testing::wide;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        user::destroy_window(&ctx, &mut program, list);
        {
            let mut shared = ctx.shared.borrow_mut();
            let window = shared.gui.window_mut(PARENT).unwrap();
            (window.x, window.y, window.width, window.height) = (40, 40, 360, 220);
        }
        let params = user::CreateParams { class: "SysHeader32".into(), style: 0x4000_0000 | HDS_BUTTONS | HDS_FILTERBAR | HDS_CHECKBOXES | HDS_OVERFLOW, parent: PARENT, ..Default::default() };
        let header = user::create_window(&ctx, &mut program, params);
        assert_ne!(header, 0);
        // "header 36": HDM_LAYOUT in the window's client.
        let (layout, pos, rect) = (0x7_3000, 0x7_3100, 0x7_3200);
        let _ = crate::win32::gdi::write_rect(&mut program, rect, Rect::new(0, 0, 360, 220));
        let view = crate::win32::x64::View::new(&program, &crate::win32::x64::CBT_CREATEWND, layout);
        view.set(&mut program, 0, rect);
        view.set(&mut program, 1, pos);
        assert_eq!(send(&ctx, &mut program, header, HDM_LAYOUT, 0, layout), 1);
        let wp = crate::win32::x64::View::new(&program, &crate::win32::x64::WINDOWPOS, pos);
        let placed: Vec<i32> = (2..6).map(|field| wp.get32(&mut program, field) as i32).collect();
        // (Twice the titles' 18 and a pixel, as Windows lays out a
        // filter row in every font, lv1278-windows.txt; the guest's
        // window is put at 36 as before.)
        assert_eq!(placed, [0, 0, 360, 37], "{ptr_size}: twice the titles' 18 and a pixel");
        user::set_window_pos(&ctx, &mut program, header, 0, 0, 0, 360, 36, 0x4 | 0x40);
        // The items, as HDM_INSERTITEM takes them with their filters.
        let (item, filter, text, date) = (0x7_1000, 0x7_1100, 0x7_1200, 0x7_1400);
        let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
        let text_filter = crate::win32::x64::View::new(&program, &crate::win32::x64::Layout::new(&[crate::win32::x64::F::P, crate::win32::x64::F::D]), filter);
        let (name, size, more) = (0x7_1500, 0x7_1600, 0x7_1700);
        program.write_bytes(name, &wide("abc")).unwrap();
        let _ = program.write_u32(size, 42);
        put_st(&mut program, date, [2026, 12, 4, 17, 0, 0, 0, 0]);
        for (index, (title, width, fmt, kind, value)) in [
            ("Name", 120, HDF_STRING | HDF_CHECKBOX | HDF_CHECKED, HDFT_ISSTRING, filter),
            ("Size", 100, HDF_STRING | HDF_RIGHT, HDFT_ISNUMBER, size),
            ("Date", 90, HDF_STRING | HDF_SPLITBUTTON, HDFT_ISDATE, date),
            ("More", 80, HDF_STRING, HDFT_ISSTRING | HDFT_HASNOVALUE, 0),
        ]
        .into_iter()
        .enumerate()
        {
            program.write_bytes(more, &wide(title)).unwrap();
            text_filter.set(&mut program, 0, name);
            text_filter.set(&mut program, 1, 64);
            for (field, set) in [(0, HDI_TEXT | HDI_WIDTH | HDI_FORMAT | HDI_FILTER), (1, width), (2, more), (5, fmt), (9, kind), (10, value)] {
                hditem.set(&mut program, field, set);
            }
            assert_eq!(send(&ctx, &mut program, header, HDM_INSERTITEMW, index as u32, item), index as u32, "{ptr_size}");
        }
        // An item's filter and format, as the guest's say_filter reads them.
        let read = |program: &mut Program, index: u32| -> (u32, u32, String) {
            program.write_bytes(text, &[0u8; 128]).unwrap();
            text_filter.set(program, 0, text);
            text_filter.set(program, 1, 64);
            for (field, set) in [(0, HDI_FILTER | HDI_FORMAT), (9, 0), (10, filter)] {
                hditem.set(program, field, set);
            }
            assert_eq!(send(&ctx, program, header, HDM_GETITEMW, index, item), 1);
            let (fmt, kind) = (hditem.get32(program, 5), hditem.get32(program, 9));
            let value = match kind & 0xF {
                HDFT_ISNUMBER => (program.read_u32(filter).unwrap() as i32).to_string(),
                HDFT_ISDATE => {
                    hditem.set(program, 10, text);
                    send(&ctx, program, header, HDM_GETITEMW, index, item);
                    let st = get_st(program, text);
                    format!("{}-{:02}-{:02} {}", st[0], st[1], st[3], st[2])
                }
                _ => crate::win32::nt6::read_text(program, text, true),
            };
            (fmt, kind, value)
        };
        assert_eq!(read(&mut program, 0), (HDF_STRING | HDF_CHECKBOX | HDF_CHECKED, HDFT_ISSTRING, "abc".into()), "{ptr_size}");
        assert_eq!(read(&mut program, 2).2, "2026-12-17 4", "{ptr_size}");
        // "keep 1000", "timeout 1000": 0 changes nothing.
        assert_eq!(send(&ctx, &mut program, header, HDM_SETFILTERCHANGETIMEOUT, 0, 0), 1000, "{ptr_size}: keep");
        assert_eq!(send(&ctx, &mut program, header, HDM_SETFILTERCHANGETIMEOUT, 0, 300), 1000, "{ptr_size}: timeout");
        // "dropdownrect 294 0 310 18", "overflowrect 1 384 40 400" (OTW's
        // guest lines; the titles now end where Windows starts the
        // filter row, 17 of 36, #1288).
        let r = 0x7_3300;
        assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMDROPDOWNRECT, 2, r), 1, "{ptr_size}");
        assert_eq!(crate::win32::gdi::read_rect(&mut program, r), Some(Rect::new(294, 0, 310, 17)), "{ptr_size}: the drop-down part");
        assert_eq!(send(&ctx, &mut program, header, HDM_GETOVERFLOWRECT, 0, r), 1, "{ptr_size}");
        assert_eq!(crate::win32::gdi::read_rect(&mut program, r), Some(Rect::new(384, 40, 400, 57)), "{ptr_size}: the overflow button, on the screen");
        // What the first screenshot showed: the checkbox ticked,
        // "abc" in the first filter, a funnel on the second's button,
        // the date in the third, the chevron; no drop-down arrow.
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert!(dark_pixels(&ctx, header, Rect::new(6, 4, 15, 13)) >= 10, "{ptr_size}: the checkbox ticked at first");
        assert!(dark_pixels(&ctx, header, Rect::new(6, 22, 100, 34)) >= 10, "{ptr_size}: \"abc\" in the first filter");
        assert!(dark_pixels(&ctx, header, Rect::new(206, 22, 218, 34)) >= 10, "{ptr_size}: the funnel on the second's button");
        assert!(dark_pixels(&ctx, header, Rect::new(222, 22, 294, 34)) >= 10, "{ptr_size}: the date in the third filter");
        assert!(dark_pixels(&ctx, header, Rect::new(346, 3, 358, 15)) >= 10, "{ptr_size}: the overflow button's chevron");
        assert_eq!(dark_pixels(&ctx, header, Rect::new(296, 3, 309, 15)), 0, "{ptr_size}: no drop-down arrow");
        program.take();

        // The checkbox clicked: "stateicon 0 16576", no "click"; the
        // program unticks it (HDM_SETITEM).
        // (Not NM_RELEASEDCAPTURE nor NM_CUSTOMDRAW, which the program
        // lets by.)
        let click = |ctx: &ApiContext, program: &mut Program, x: i32, y: i32| {
            send(ctx, program, header, 0x0201, 0, at(x, y));
            send(ctx, program, header, 0x0202, 0, at(x, y));
            program.take().into_iter().filter(|s| s.0 != -16 && s.0 != -12).collect::<Vec<_>>()
        };
        let set_format = |program: &mut Program, fmt: u32| {
            hditem.set(program, 0, HDI_FORMAT);
            hditem.set(program, 5, fmt);
            assert_eq!(send(&ctx, program, header, HDM_SETITEMW, 0, item), 1);
            program.take();
        };
        assert_eq!(click(&ctx, &mut program, 10, 8), vec![Seen(N_ITEMSTATEICONCLICK, 0, 16576, None)], "{ptr_size}");
        set_format(&mut program, HDF_STRING | HDF_CHECKBOX);
        // The first filter typed: "begin 0", "change 0 0 xy", "end 0".
        assert_eq!(click(&ctx, &mut program, 60, 27), vec![Seen(N_BEGINFILTEREDIT, 0, -1, None)], "{ptr_size}");
        let edit = with_header(&ctx, header, |hd| hd.filter_edit).expect("an edit").hwnd;
        type_into(&ctx, edit, "xy");
        send(&ctx, &mut program, edit, 0x0100, 0x0D, 0);
        assert_eq!(program.take(), vec![Seen(N_FILTERCHANGE, 0, -1, None), Seen(N_ENDFILTEREDIT, 0, -1, None)], "{ptr_size}");
        assert_eq!(read(&mut program, 0), (HDF_STRING | HDF_CHECKBOX, HDFT_ISSTRING, "xy".into()), "{ptr_size}: change 0 0 xy");
        // The second's button: "button 1 204 18 220" (OTW's guest line;
        // Windows' is 17 wide from the filter row's 17, #1288), answered TRUE:
        // "change 1 1 42".
        program.answers.insert(N_FILTERBTNCLICK, 1);
        assert_eq!(click(&ctx, &mut program, 212, 27), vec![Seen(N_FILTERBTNCLICK, 1, 203, Some("203 17 220 36".into())), Seen(N_FILTERCHANGE, 1, -1, None)], "{ptr_size}");
        assert_eq!(read(&mut program, 1), (HDF_STRING | HDF_RIGHT, HDFT_ISNUMBER, "42".into()), "{ptr_size}: change 1 1 42");
        // The third's date picker: "01", "05", "2027", Enter:
        // "change 2 2 2027-01-05 2" (a Tuesday).
        assert_eq!(click(&ctx, &mut program, 260, 27), vec![Seen(N_BEGINFILTEREDIT, 2, -1, None)], "{ptr_size}");
        let picker = with_header(&ctx, header, |hd| hd.filter_edit).expect("a picker").hwnd;
        for ch in "01052027".chars() {
            send(&ctx, &mut program, picker, 0x0102, ch as u32, 0);
        }
        send(&ctx, &mut program, picker, 0x0100, 0x0D, 0);
        assert_eq!(program.take().last(), Some(&Seen(N_ENDFILTEREDIT, 2, -1, None)), "{ptr_size}");
        assert_eq!(read(&mut program, 2), (HDF_STRING | HDF_SPLITBUTTON, HDFT_ISDATE, "2027-01-05 2".into()), "{ptr_size}");
        // The pointer on "Date": its drop-down arrow, the checkbox
        // clear, "xy" in the filter (the second screenshot).
        send(&ctx, &mut program, header, 0x0200, 0, at(300, 8));
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert!(dark_pixels(&ctx, header, Rect::new(296, 3, 309, 15)) >= 6, "{ptr_size}: the drop-down arrow");
        assert_eq!(dark_pixels(&ctx, header, Rect::new(6, 4, 15, 13)), 0, "{ptr_size}: the checkbox cleared");
        assert!(dark_pixels(&ctx, header, Rect::new(6, 22, 100, 34)) >= 5, "{ptr_size}: \"xy\" in the first filter");
        // "dropdown 2", "overflow 3" (the program gives that item
        // and the header the focus).
        assert_eq!(click(&ctx, &mut program, 300, 8), vec![Seen(N_DROPDOWN, 2, -1, None)], "{ptr_size}");
        assert_eq!(click(&ctx, &mut program, 352, 8), vec![Seen(N_OVERFLOWCLICK, 3, -1, None)], "{ptr_size}");
        assert_eq!(send(&ctx, &mut program, header, HDM_SETFOCUSEDITEM, 0, 3), 1);
        user::set_focus(&ctx, &mut program, header);
        program.take();
        // "key 3 37", "key 2 37", "key 1 37", then Space on the first:
        // "key 0 32", "stateicon 0 16448" (the program ticks it
        // again), and Escape: "key 0 27".
        for vk in [0x25, 0x25, 0x25, 0x20] {
            send(&ctx, &mut program, header, 0x0100, vk, 0);
        }
        assert_eq!(
            program.take(),
            vec![Seen(N_ITEMKEYDOWN, 3, 37, None), Seen(N_ITEMKEYDOWN, 2, 37, None), Seen(N_ITEMKEYDOWN, 1, 37, None), Seen(N_ITEMKEYDOWN, 0, 32, None), Seen(N_ITEMSTATEICONCLICK, 0, 16448, None)],
            "{ptr_size}"
        );
        set_format(&mut program, HDF_STRING | HDF_CHECKBOX | HDF_CHECKED);
        // The last screenshot: ticked again, the focus rectangle on
        // the first item, left of its checkbox.
        header_proc(&ctx, &mut program, header, 0x000F, 0, 0);
        assert!(dark_pixels(&ctx, header, Rect::new(6, 4, 15, 13)) >= 10, "{ptr_size}: the checkbox ticked by Space");
        assert!(dark_pixels(&ctx, header, Rect::new(3, 3, 4, 15)) >= 3, "{ptr_size}: the focus rectangle");
        program.take();
        send(&ctx, &mut program, header, 0x0100, 0x1B, 0);
        assert_eq!(program.take(), vec![Seen(N_ITEMKEYDOWN, 0, 27, None)], "{ptr_size}");
        // "final 0 16576 xy".
        assert_eq!(read(&mut program, 0), (16576, HDFT_ISSTRING, "xy".into()), "{ptr_size}");
    }
}

/// HEADERS.EXE's list view (headers.c until #1048, #636): a report
/// list with LVS_EX_CHECKBOXES, "File" (150), "one" and "two", whose
/// header has HDS_CHECKBOXES and HDF_CHECKBOX on its title. The
/// title's checkbox clicked: the list keeps the click (no
/// "liststate": HDN_ITEMSTATEICONCLICK is not handed on), ticks both
/// items ("listitem 0", "listitem 1": LVN_ITEMCHANGED to state image
/// 2) and the checkbox ("listheader 16576"); "listchecked 2".
/// "editfilter 1": HDM_EDITFILTER on that header, which has no
/// filter row. Both layouts.
#[test]
fn headers_guests_list_ticks_every_item_from_its_headers_checkbox() {
    use crate::win32::header::*;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT);
        listview_proc(&ctx, &mut program, list, 0x1036, LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES);
        fill(&ctx, &mut program, list, &[("File", 150)], &["one", "two"]);
        let header = listview_proc(&ctx, &mut program, list, 0x101F, 0, 0);
        assert_eq!(header, header_of(&ctx, list));
        ctx.shared.borrow_mut().gui.window_mut(header).unwrap().style |= HDS_CHECKBOXES;
        let item = 0x7_1000;
        let hditem = crate::win32::x64::View::new(&program, &HDITEM, item);
        hditem.set(&mut program, 0, HDI_FORMAT);
        assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMW, 0, item), 1);
        let fmt = hditem.get32(&mut program, 5);
        hditem.set(&mut program, 5, fmt | HDF_CHECKBOX);
        assert_eq!(send(&ctx, &mut program, header, HDM_SETITEMW, 0, item), 1);
        assert_eq!(send(&ctx, &mut program, header, HDM_EDITFILTER, 0, 0), 1, "{ptr_size}: editfilter 1");
        user::set_focus(&ctx, &mut program, PARENT);
        assert_eq!(with_header(&ctx, header, |hd| hd.filter_edit.is_some()), false, "{ptr_size}: the edit goes with the focus");
        // Not ticked at first (the first screenshot).
        let states = |program: &mut Program| (0..2).map(|i| listview_proc(&ctx, program, list, 0x102C, i, LVIS_STATEIMAGEMASK) >> 12).collect::<Vec<_>>();
        assert_eq!(states(&mut program), [1, 1], "{ptr_size}");
        program.seen.clear();
        // The click at the window's (10, 88): the header's (10, 8).
        send(&ctx, &mut program, header, 0x0201, 0, at(10, 8));
        send(&ctx, &mut program, header, 0x0202, 0, at(10, 8));
        let ticked: Vec<i32> = program.seen.iter().filter(|s| s.0 == LVN_ITEMCHANGED as i32).map(|s| s.1).collect();
        assert_eq!(ticked, [0, 1], "{ptr_size}: listitem 0, listitem 1");
        assert!(program.seen.iter().all(|s| s.0 != N_ITEMSTATEICONCLICK), "{ptr_size}: no liststate: {:?}", program.seen);
        assert_eq!(states(&mut program), [2, 2], "{ptr_size}: listchecked 2");
        hditem.set(&mut program, 0, HDI_FORMAT);
        assert_eq!(send(&ctx, &mut program, header, HDM_GETITEMW, 0, item), 1);
        assert_eq!(hditem.get32(&mut program, 5), 16576, "{ptr_size}: listheader 16576");
    }
}

/// LVDRAG.EXE's list (lvdrag.c until #1048): a report view, one
/// column 200 wide, its four files.
fn lvdrag_list(ptr_size: u32, style: u32) -> (ApiContext, Program, u32) {
    let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | 0x8 | style);
    fill(&ctx, &mut program, list, &[("Name", 200)], &["alpha.txt", "beta.txt", "gamma.txt", "delta.txt"]);
    program.take();
    (ctx, program, list)
}

/// A button pressed at the list's (x, y) with `keys` held, the
/// pointer then moved through `moves` and the button let go at the
/// last: what the parent was told (but selection changes and
/// NM_RELEASEDCAPTURE, which LVDRAG.EXE does not print), by code and
/// item.
fn lvdrag_drag(ctx: &ApiContext, program: &mut Program, list: u32, right: bool, (x, y): (i32, i32), moves: &[(i32, i32)], keys: u32) -> Vec<(i32, i32)> {
    use crate::win32::RawInput;
    program.host = true;
    {
        let mut shared = ctx.shared.borrow_mut();
        let (sx, sy) = user::client_screen_origin(&shared.gui, list);
        shared.gui.keys[1 + usize::from(right)] = 0x80;
        shared.gui.keys[0x11] = if keys & MK_CONTROL != 0 { 0x80 } else { 0 };
        for &(mx, my) in moves {
            shared.gui.push_input(RawInput::Move { x: sx + mx, y: sy + my });
        }
        let last = moves.last().copied().unwrap_or((x, y));
        shared.gui.push_input(RawInput::Button { x: sx + last.0, y: sy + last.1, button: u8::from(right), down: false });
    }
    send(ctx, program, list, if right { 0x0204 } else { 0x0201 }, if right { 2 } else { 1 } | keys, at(x, y));
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.input.clear();
    shared.gui.keys[1 + usize::from(right)] = 0;
    shared.gui.keys[0x11] = 0;
    drop(shared);
    // (Not the focus's NM_SETFOCUS, which the program did not print,
    // #2222.)
    program.take().into_iter().filter(|s| !matches!(s.0, -16 | -7 | -8)).map(|s| (s.0, s.1)).collect()
}

/// What `LVDRAG.EXE begindrag` (lvdrag.c until #1048, #741, #743)
/// tells of its list, driven as the real-program test drove it; the
/// comments quote its lines. An item clicked, one added with Ctrl, a
/// range with Shift, one more with Ctrl; a press on a selected item
/// dragged is LVN_BEGINDRAG there with all three kept and no click; a
/// click on another selects it alone; the right button dragged is
/// LVN_BEGINRDRAG, let go at once NM_RCLICK. Both layouts.
#[test]
fn lvdrags_clicks_and_drags_are_told_as_on_windows() {
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = lvdrag_list(ptr_size, 0);
        let middle = |program: &mut Program, index: usize| {
            let bounds = item_rects(&ctx, program, list, index).unwrap().bounds;
            (40, (bounds.top + bounds.bottom) / 2)
        };
        let click = |program: &mut Program, index: usize, keys: u32| {
            let point = middle(program, index);
            let told = lvdrag_drag(&ctx, program, list, false, point, &[], keys);
            (told, selection(&ctx, program, list).0)
        };
        let click_of = |index: i32| vec![(NM_CLICK as i32, index)];
        // "click item 0 selected 0", "click item 2 selected 0,2",
        // "click item 3 selected 2,3", "click item 0 selected 0,2,3".
        assert_eq!(click(&mut program, 0, 0), (click_of(0), vec![0]), "{ptr_size}");
        assert_eq!(click(&mut program, 2, MK_CONTROL), (click_of(2), vec![0, 2]), "{ptr_size}");
        assert_eq!(click(&mut program, 3, MK_SHIFT), (click_of(3), vec![2, 3]), "{ptr_size}");
        assert_eq!(click(&mut program, 0, MK_CONTROL), (click_of(0), vec![0, 2, 3]), "{ptr_size}");
        // "begindrag item 2 at 40,Y selected 0,2,3": pressed on the
        // selected item 2 and dragged 30 pixels; no click after it.
        let (x, y) = middle(&mut program, 2);
        program.host = true;
        {
            use crate::win32::RawInput;
            let mut shared = ctx.shared.borrow_mut();
            let (sx, sy) = user::client_screen_origin(&shared.gui, list);
            shared.gui.keys[1] = 0x80;
            for (mx, my) in [(50, y), (70, y + 10)] {
                shared.gui.push_input(RawInput::Move { x: sx + mx, y: sy + my });
            }
            shared.gui.push_input(RawInput::Button { x: sx + 70, y: sy + y + 10, button: 0, down: false });
        }
        send(&ctx, &mut program, list, 0x0201, 1, at(x, y));
        assert_eq!(program.take(), vec![Seen(-16, 0, 0, None), Seen(LVN_BEGINDRAG as i32, 2, 0, Some(format!("{x} {y}")))], "{ptr_size}: ptAction where it was pressed");
        assert_eq!(selection(&ctx, &mut program, list).0, vec![0, 2, 3], "{ptr_size}: every selected item kept");
        ctx.shared.borrow_mut().gui.input.clear();
        ctx.shared.borrow_mut().gui.keys[1] = 0;
        // "click item 1 selected 1".
        assert_eq!(click(&mut program, 1, 0), (click_of(1), vec![1]), "{ptr_size}");
        // "beginrdrag item 3 at 40,Y selected 3".
        let point = middle(&mut program, 3);
        assert_eq!(lvdrag_drag(&ctx, &mut program, list, true, point, &[(60, point.1)], 0), vec![(LVN_BEGINRDRAG as i32, 3)], "{ptr_size}");
        assert_eq!(selection(&ctx, &mut program, list).0, vec![3], "{ptr_size}");
        // "rclick item 0 selected 0".
        let point = middle(&mut program, 0);
        assert_eq!(lvdrag_drag(&ctx, &mut program, list, true, point, &[], 0), vec![(crate::win32::header::NM_RCLICK as i32, 0)], "{ptr_size}");
        assert_eq!(selection(&ctx, &mut program, list).0, vec![0], "{ptr_size}");
        assert_eq!(program.waits, 0, "{ptr_size}: never waited");
    }
}

/// `LVDRAG.EXE begindrag`'s marquee and paging keys (#764) and the
/// press right of a label (#776), as the real-program tests drove
/// them; the comments quote the guest's lines. Both layouts.
#[test]
fn lvdrags_marquee_and_page_keys_select_as_on_windows() {
    const MARQUEEBEGIN: i32 = -156;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = lvdrag_list(ptr_size, 0);
        let middle = |program: &mut Program, index: usize| {
            let bounds = item_rects(&ctx, program, list, index).unwrap().bounds;
            (bounds.top + bounds.bottom) / 2
        };
        let rows: Vec<i32> = (0..4).map(|i| middle(&mut program, i)).collect();
        // Under the four rows: no item.
        let below = 150;
        assert_eq!(lvdrag_drag(&ctx, &mut program, list, false, (40, rows[0]), &[], 0), vec![(NM_CLICK as i32, 0)], "{ptr_size}: click item 0");
        // "marquee", "count 3 selected 1,2,3 focused 0": pressed
        // under the rows, dragged up into row 1 (over the middle of the
        // labels, #1541); NM_CLICK after it, as Windows' (lv1541).
        let told = lvdrag_drag(&ctx, &mut program, list, false, (20, below), &[(25, below - 10), (30, 120), (40, rows[1])], 0);
        assert_eq!(told.iter().map(|t| t.0).collect::<Vec<_>>(), [MARQUEEBEGIN, NM_CLICK as i32], "{ptr_size}: a marquee, then NM_CLICK");
        assert_eq!(selection(&ctx, &mut program, list), (vec![1, 2, 3], Some(0)), "{ptr_size}");
        // "marquee", "count 1 selected 1 focused 0": with Ctrl, up
        // into row 2: 2 and 3 toggle.
        let told = lvdrag_drag(&ctx, &mut program, list, false, (20, below), &[(25, below - 10), (40, rows[2])], MK_CONTROL);
        assert_eq!(told.iter().map(|t| t.0).collect::<Vec<_>>(), [MARQUEEBEGIN, NM_CLICK as i32], "{ptr_size}");
        assert_eq!(selection(&ctx, &mut program, list), (vec![1], Some(0)), "{ptr_size}");
        // Home, PgDn: "count 1 selected 3 focused 3"; Shift+PgUp:
        // "count 4 selected 0,1,2,3 focused 0".
        program.host = false;
        key(&ctx, &mut program, list, 0x24, false, false);
        key(&ctx, &mut program, list, 0x22, false, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![3], Some(3)), "{ptr_size}");
        key(&ctx, &mut program, list, 0x21, true, false);
        assert_eq!(selection(&ctx, &mut program, list), (vec![0, 1, 2, 3], Some(0)), "{ptr_size}");

        // #776: "click item 1 selected 1"; right of "alpha.txt", in
        // its column: "click item -1 selected", "count 0 selected".
        let (ctx, mut program, list) = lvdrag_list(ptr_size, 0);
        assert_eq!(lvdrag_drag(&ctx, &mut program, list, false, (40, rows[1]), &[], 0), vec![(NM_CLICK as i32, 1)], "{ptr_size}");
        assert_eq!(selection(&ctx, &mut program, list).0, vec![1], "{ptr_size}");
        assert_eq!(lvdrag_drag(&ctx, &mut program, list, false, (150, rows[0]), &[], 0), vec![(NM_CLICK as i32, -1)], "{ptr_size}");
        assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new(), "{ptr_size}");
        // Pressed there and dragged down into row 2: a marquee, no drag
        // of an item; right of the labels' middles it takes no row, as
        // Windows' (#1541; lv1541b "99-60": none).
        let told = lvdrag_drag(&ctx, &mut program, list, false, (150, rows[0]), &[(152, rows[0] + 6), (155, rows[1]), (160, rows[2])], 0);
        assert_eq!(told.iter().map(|t| t.0).collect::<Vec<_>>(), [MARQUEEBEGIN, NM_CLICK as i32], "{ptr_size}: no LVN_BEGINDRAG");
        assert_eq!(selection(&ctx, &mut program, list).0, Vec::<usize>::new(), "{ptr_size}");
        // Back over the labels: rows 0 to 2.
        lvdrag_drag(&ctx, &mut program, list, false, (150, rows[0]), &[(152, rows[0] + 6), (20, rows[2])], 0);
        assert_eq!(selection(&ctx, &mut program, list).0, vec![0, 1, 2], "{ptr_size}");
        assert_eq!(program.waits, 0, "{ptr_size}: never waited");
    }
}

/// `LVDRAG.EXE virtual` (lvdrag.c until #1048, #765): a virtual
/// list of 100 million rows, as the real-program test drove it; the
/// comments quote the guest's lines ("all": LVN_ITEMCHANGED of row
/// -1, "od": LVN_ODSTATECHANGED, each with uNewState and uOldState).
/// Both layouts.
#[test]
fn lvdrags_virtual_list_selects_ranges_and_all_rows_as_on_windows() {
    const ROWS: u32 = 100_000_000;
    for ptr_size in [4, 8] {
        let (ctx, mut program, list) = program_list(ptr_size, LVS_REPORT | 0x8 | LVS_OWNERDATA);
        fill(&ctx, &mut program, list, &[("Name", 200)], &[]);
        listview_proc(&ctx, &mut program, list, 0x102F, ROWS, 0);
        let changes = |program: &mut Program| core::mem::take(&mut program.seen).into_iter().filter(|s| (s.0 == -101 && s.1 == -1) || s.0 == -115).collect::<Vec<_>>();
        let all = |new: u32, old: u32| Seen(-101, -1, 0, Some(format!("{new} {old}")));
        let od = |from: i32, to: i32| Seen(-115, from, to, Some("2 0".into()));
        // "click item 2 selected 2".
        press(&ctx, &mut program, list, 2, 0);
        assert_eq!(selected_ranges(&ctx, list), [(2, 3)], "{ptr_size}");
        program.seen.clear();
        // Shift+End: "all new 0 old 2", "od 2..99999999 new 2 old 0",
        // "count 99999998 selected 2,3,... focused 99999999".
        key(&ctx, &mut program, list, 0x23, true, false);
        assert_eq!(changes(&mut program), [all(0, 2), od(2, 99_999_999)], "{ptr_size}");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 99_999_998, "{ptr_size}");
        assert_eq!(selected_ranges(&ctx, list), [(2, ROWS as usize)], "{ptr_size}");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), 99_999_999, "{ptr_size}: focused");
        // Ctrl+A (the program's LVM_SETITEMSTATE(-1)): "all new 2 old
        // 0", "count 100000000 selected 0,1,... focused 99999999".
        assert_eq!(set_item_state(&ctx, &mut program, list, u32::MAX, LVIS_SELECTED, LVIS_SELECTED), 1);
        assert_eq!(changes(&mut program), [all(2, 0)], "{ptr_size}");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), ROWS, "{ptr_size}");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), 99_999_999, "{ptr_size}: focused still");
        // Home, then Shift+click on row 3: "all new 0 old 2", "od
        // 0..3 new 2 old 0", "count 4 selected 0,1,2,3 focused 3".
        key(&ctx, &mut program, list, 0x24, false, false);
        program.seen.clear();
        press(&ctx, &mut program, list, 3, MK_SHIFT);
        assert_eq!(changes(&mut program), [all(0, 2), od(0, 3)], "{ptr_size}");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x1032, 0, 0), 4, "{ptr_size}");
        assert_eq!(selected_ranges(&ctx, list), [(0, 4)], "{ptr_size}");
        assert_eq!(listview_proc(&ctx, &mut program, list, 0x100C, u32::MAX, 1), 3, "{ptr_size}: focused");
    }
}
