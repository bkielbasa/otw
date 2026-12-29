//! #2845: a report with LVS_OWNERDRAWFIXED, against what Windows sent
//! (`scripts/windows-oracle/lvod2845.c`, run 52583334740): a list of 200
//! x 150 with columns of 60 and 50 and four items, the second selected
//! with the focus.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{image_list_of, lv_rect};
use super::*;
use crate::win32::gfx::Rect;
use crate::win32::header::{CDDS_ITEMPOSTPAINT, CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW, CDRF_NOTIFYPOSTPAINT, CDRF_SKIPDEFAULT};

const ODT_LISTVIEW: u32 = 102;
const ID: u32 = 77;

/// The list, in a program of `ptr_size`, of version 6 (`v6`) or 5, whose
/// parent makes the rows `height` high.
fn made(ptr_size: u32, v6: bool, style: u32, height: Option<u32>) -> (ApiContext, Program, u32) {
    let (ctx, mut program, _) = program_list(ptr_size, LVS_REPORT);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    program.measure_to = height;
    let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | style, parent: PARENT, menu: ID, width: 200, height: 150, ..Default::default() };
    let list = user::create_window(&ctx, &mut program, params);
    fill(&ctx, &mut program, list, &[("One", 60), ("Two", 50)], &["a", "b", "c", "d"]);
    let item = 0x5_1000;
    let view = crate::win32::x64::View::new(&program, &crate::win32::x64::LVITEM, item);
    for (field, value) in [(0, 8), (3, 3), (4, 3)] {
        view.set(&mut program, field, value);
    }
    assert_eq!(listview_proc(&ctx, &mut program, list, 0x102B, 1, item), 1);
    (ctx, program, list)
}

fn paint(ctx: &ApiContext, program: &mut Program, list: u32) {
    program.drawn.clear();
    program.take();
    listview_proc(ctx, program, list, 0x000F, 0, 0);
}

/// Item 0's top and height.
fn row(ctx: &ApiContext, program: &mut Program, list: u32) -> (i32, i32) {
    let (_, top, _, bottom) = lv_rect(ctx, program, list, 0, 0);
    (top, bottom - top)
}

/// The list's style as SetWindowLong changes it.
fn restyle(ctx: &ApiContext, program: &mut Program, list: u32, view: u32) {
    let old = ctx.shared.borrow().gui.window(list).unwrap().style;
    let new = old & !3 | view;
    ctx.shared.borrow_mut().gui.window_mut(list).unwrap().style = new;
    program.write_u32(0x5_3000, old).unwrap();
    program.write_u32(0x5_3004, new).unwrap();
    listview_proc(ctx, program, list, 0x007D, -16i32 as u32, 0x5_3000);
}

#[test]
fn the_parent_is_asked_for_the_rows_height() {
    for ptr_size in [8, 4] {
        for (v6, own) in [(true, 19), (false, 16)] {
            for (given, rows) in [(None, own), (Some(30), 30), (Some(5), 5)] {
                let what = format!("{ptr_size} v6 {v6} {given:?}");
                let (ctx, mut program, list) = made(ptr_size, v6, LVS_REPORT | LVS_OWNERDRAWFIXED, given);
                assert_eq!(program.measured, [(ODT_LISTVIEW, ID, own as u32)], "{what}: once");
                assert_eq!(row(&ctx, &mut program, list).1, rows, "{what}");
                // Images higher than the rows.
                image_list_of(&ctx, 0x9000, 40);
                listview_proc(&ctx, &mut program, list, 0x1003, 1, 0x9000);
                assert_eq!(row(&ctx, &mut program, list).1, 41, "{what}: images");
                // Asked again, images or not: to icons and back, and at
                // a new size.
                program.measured.clear();
                restyle(&ctx, &mut program, list, LVS_ICON);
                assert_eq!(program.measured, [], "{what}: icons");
                restyle(&ctx, &mut program, list, LVS_REPORT);
                assert_eq!(program.measured, [(ODT_LISTVIEW, ID, own as u32)], "{what}: a report again");
                assert_eq!(row(&ctx, &mut program, list).1, rows, "{what}: a report again");
                ctx.shared.borrow_mut().gui.window_mut(list).unwrap().width = 180;
                listview_proc(&ctx, &mut program, list, 0x0005, 0, 0);
                assert_eq!(program.measured.len(), 2, "{what}: WM_SIZE");
            }
        }
    }
}

#[test]
fn the_parent_draws_each_row() {
    for ptr_size in [8, 4] {
        for v6 in [true, false] {
            let (ctx, mut program, list) = made(ptr_size, v6, LVS_REPORT | LVS_OWNERDRAWFIXED, None);
            let (top, height) = row(&ctx, &mut program, list);
            let rows: Vec<_> = (0..4u32)
                .map(|i| {
                    let y = top + i as i32 * height;
                    // (Selected and with the focus, though the list has none.)
                    (ODT_LISTVIEW, ID, i, if i == 1 { 0x11 } else { 0 }, list, Rect::new(0, y, 110, y + height), 0x50 + i)
                })
                .collect();
            paint(&ctx, &mut program, list);
            assert_eq!(program.drawn, rows, "{ptr_size} v6 {v6}");
            // The items' stages go around it, none for the subitems.
            program.draw_answers = [(CDDS_PREPAINT, CDRF_NOTIFYITEMDRAW), (CDDS_ITEMPREPAINT, CDRF_NOTIFYPOSTPAINT | 0x20)].into_iter().collect();
            paint(&ctx, &mut program, list);
            assert_eq!(program.drawn, rows, "{ptr_size} v6 {v6}");
            let stages: Vec<(u32, i32)> = program.take_drawn().iter().map(|s| (s.1 as u32, s.2)).collect();
            let mut expected = vec![(CDDS_PREPAINT, 0)];
            for i in 0..4 {
                expected.extend([(CDDS_ITEMPREPAINT, i), (CDDS_ITEMPOSTPAINT, i)]);
            }
            assert_eq!(stages, expected, "{ptr_size} v6 {v6}");
            // A row the parent drew at its stage is not drawn again.
            program.draw_answers.insert(CDDS_ITEMPREPAINT, CDRF_SKIPDEFAULT);
            paint(&ctx, &mut program, list);
            assert_eq!(program.drawn, []);
        }
    }
}

/// The list draws nothing of the rows itself; other views draw as ever
/// and ask the parent nothing.
#[test]
fn only_a_report_leaves_its_rows_to_the_parent() {
    for ptr_size in [8, 4] {
        for view in [LVS_REPORT, LVS_ICON, LVS_SMALLICON, LVS_LIST] {
            let (ctx, mut program, list) = made(ptr_size, true, view | LVS_OWNERDRAWFIXED | LVS_SHOWSELALWAYS, None);
            paint(&ctx, &mut program, list);
            let sent = (program.measured.len(), program.drawn.len());
            assert_eq!(sent, if view == LVS_REPORT { (1, 4) } else { (0, 0) }, "{ptr_size} view {view}");
        }
    }
}
