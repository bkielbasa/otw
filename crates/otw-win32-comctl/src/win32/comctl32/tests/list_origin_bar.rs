//! Where version 6's small icons' origin goes across when an item put
//! brings the bar across, replayed from Windows (#1358).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icon_arrange::{set_position32, windows_labels};
use super::list_icons::{image_list_of, lv_position, lv_rect, sized_list};
use super::list_scroll::list_bar;
use super::list_sort::insert_item;
use super::list_view_rect::{signed, state};
use super::*;

/// lv1066.c's list of round lv1358 (lv1125's): 150 x 120, LVS_AUTOARRANGE,
/// `count` items "Item i" of images 0..2 whose bounds are as wide as
/// Windows' system font makes them (53, from "Item 10" 59), then the view's images
/// (of 16, 32 for large icons) and LVS_AUTOARRANGE taken away.
fn make(ctx: &ApiContext, program: &mut Program, view: u32, count: u32) -> u32 {
    let list = sized_list(ctx, program, view | LVS_AUTOARRANGE | 0x40, 150, 120);
    for index in 0..count {
        insert_item(ctx, program, list, Some(&format!("Item {index}")), index, 0, 0);
    }
    with_list(ctx, list, |list| list.items.kept.iter_mut().enumerate().for_each(|(i, item)| item.image = i as i32 % 3));
    let widths: Vec<i32> = (0..count).map(|index| if index < 10 { 33 } else { 39 }).collect();
    let (which, size) = if view == LVS_ICON { (0, 32) } else { (1, 16) };
    listview_proc(ctx, program, list, 0x1003, which, image_list_of(ctx, 0x00AD_0000 + size as u32, size));
    let style = ctx.shared.borrow().gui.window(list).unwrap().style;
    user::set_style(ctx, program, list, -16, style & !LVS_AUTOARRANGE);
    windows_labels(ctx, program, list, &widths);
    settle_icons(ctx, list);
    list
}

/// A state line of lv1085's (the client area, the bars, LVM_GETORIGIN,
/// LVM_GETVIEWRECT, the items' bounds together) or an item line of
/// lv1358's (item 0's point and bounds) against the list; within a pixel
/// at the right of SB_HORZ's last, the view, the items' and item 0's
/// bounds (OTW's small icons' label is 1 short of Windows', #1353).
fn compare(ctx: &ApiContext, program: &mut Program, list: u32, line: &str) -> Option<String> {
    let (theirs, ours) = match line.split_once(": item 0 ") {
        Some((_, rest)) => {
            let (_, (x, y)) = lv_position(ctx, program, list, 0);
            let b = lv_rect(ctx, program, list, 0, 0);
            (signed(rest), vec![x, y, b.0, b.1, b.2, b.3])
        }
        None => {
            let mut theirs = signed(line.split_once(" client ").unwrap().1.split_once(';').unwrap().0);
            for bar in ["; H ", "; V "] {
                theirs.extend_from_slice(&signed(line.split_once(bar).unwrap().1.split_once(';').unwrap().0)[1..]);
            }
            theirs.extend(signed(line.split_once("; origin ").unwrap().1));
            let client = client_size(ctx, list);
            let mut ours = vec![client.0, client.1];
            for bar in [0, 1] {
                let (min, max, pos, page) = list_bar(ctx, list, bar);
                ours.extend([min, max, page as i32, pos]);
            }
            ours.extend(state(ctx, program, list));
            (theirs, ours)
        }
    };
    let loose: &[usize] = if theirs.len() == 6 { &[4] } else { &[3, 16, 21] };
    let same = ours.len() == theirs.len() && ours.iter().zip(&theirs).enumerate().all(|(at, (o, t))| o == t || loose.contains(&at) && (o - t).abs() <= 1);
    (!same).then(|| format!("{line}\n    OTW: {ours:?}"))
}

/// #1358: version 6's small icons whose bounds start 2 right of their
/// points (LVM_GETORIGIN's x -2: the small images given after the items)
/// have the origin across go to 0, the view's left, when item 0 put
/// elsewhere brings the bar across, and keep it there when the bar goes
/// again (item 0 put back at 2,2); the bar down alone, or none, leaves it
/// at -2. Replayed from Windows Server 2025 (Server 2022 the same to the
/// byte; `scripts/windows-oracle/lv1066.c` round lv1358, run 51045597708,
/// `testdata/lv1358v6-windows.txt`): 30 items (the bar down shown) and 3,
/// item 0 at 0..150 across and 2, 50 and 420 down; large icons for
/// contrast. Each put is followed by what lv1125's line asks (SB_TOP,
/// SB_LINEDOWN, SB_TOP) and item 0 put back at 2,2.
#[test]
fn small_icons_origin_goes_to_the_views_left_when_the_bar_across_comes_as_on_windows() {
    let (ctx, mut program, first) = program_list(4, 0);
    let program = &mut program;
    ctx.shared.borrow_mut().uxtheme.themed = true;
    ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
    let (mut wrong, mut lines, mut list) = (Vec::new(), 0, 0);
    for line in include_str!("../../testdata/lv1358v6-windows.txt").lines() {
        if let Some(title) = line.strip_prefix("lv1358 ") {
            if list != 0 {
                ctx.shared.borrow_mut().gui.window_mut(list).unwrap().visible = false;
            }
            let parts: Vec<&str> = title.split(", ").collect();
            let view = if parts[0] == "LVS_ICON" { LVS_ICON } else { LVS_SMALLICON };
            list = make(&ctx, program, view, parts[1].split(' ').next().unwrap().parse().unwrap());
            let point = signed(parts[2].strip_prefix("item 0 at ").unwrap());
            set_position32(&ctx, program, list, 0, (point[0], point[1]));
            continue;
        }
        let Some((what, _)) = line.strip_prefix("  ").and_then(|rest| rest.split_once(": ")) else { continue };
        if what == "made" {
            continue;
        }
        if !line.contains(": item 0 ") {
            match what {
                "top" => {
                    for code in [6, 1, 6] {
                        listview_proc(&ctx, program, list, 0x0115, code, 0);
                    }
                }
                "back" => set_position32(&ctx, program, list, 0, (2, 2)),
                _ => {}
            }
        }
        lines += 1;
        wrong.extend(compare(&ctx, program, list, line));
    }
    assert_eq!(lines, 648, "lines compared");
    assert!(wrong.is_empty(), "{} of {lines} lines not Windows':\n{}", wrong.len(), wrong.join("\n"));
}
