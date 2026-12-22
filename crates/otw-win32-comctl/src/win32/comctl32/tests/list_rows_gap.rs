//! Where a report list's rows start after LVM_SETEXTENDEDLISTVIEWSTYLE,
//! replayed from Windows (#1276).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The number after `key` in `line`.
fn after(line: &str, key: &str) -> i32 {
    line.split(key).nth(1).unwrap().split([' ', ',']).next().unwrap().parse().unwrap()
}

/// lv1066.c's lv1276 calls: LVM_SETEXTENDEDLISTVIEWSTYLE's (mask,
/// style) pairs, and LVS_NOCOLUMNHEADER.
fn calls(name: &str) -> (Vec<(u32, u32)>, bool) {
    let calls = match name.trim_end_matches(", LVS_NOCOLUMNHEADER") {
        "no call" => vec![],
        "FULLROWSELECT" => vec![(LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT)],
        "GRIDLINES" => vec![(1, 1)],
        "CHECKBOXES" => vec![(LVS_EX_CHECKBOXES, LVS_EX_CHECKBOXES)],
        "SUBITEMIMAGES" => vec![(2, 2)],
        "HEADERDRAGDROP" => vec![(LVS_EX_HEADERDRAGDROP, LVS_EX_HEADERDRAGDROP)],
        "INFOTIP" => vec![(0x400, 0x400)],
        "DOUBLEBUFFER" => vec![(0x1_0000, 0x1_0000)],
        "FULLROWSELECT mask only" => vec![(LVS_EX_FULLROWSELECT, 0)],
        "mask 0 value 0" => vec![(0, 0)],
        "FULLROWSELECT set and cleared" => vec![(LVS_EX_FULLROWSELECT, LVS_EX_FULLROWSELECT), (LVS_EX_FULLROWSELECT, 0)],
        other => panic!("{other}"),
    };
    (calls, name.ends_with("LVS_NOCOLUMNHEADER"))
}

/// #1276: a report list 300 x 200 (a 3D border, two columns of 100,
/// three items) in the system's font, Segoe UI 9, Tahoma 8 and Arial
/// -20, replayed from Windows Server 2025 (Server 2022 the same but for
/// a list view's LVM_GETVIEWRECT, not asked here;
/// `scripts/windows-oracle/lv1066.c` round lv1276, run 50889992281,
/// `testdata/lv1276-windows.txt` and `lv1276v6-windows.txt`):
/// LVM_SETEXTENDEDLISTVIEWSTYLE with each style, a mask that changes
/// nothing, a mask of 0, a style set and cleared, or none, sent right
/// after CreateWindow, after the font, after the columns, after the
/// items, or in icon view before the style is changed to report; then a
/// resize, LVM_UPDATE, LVM_ARRANGE, WM_SETFONT, the call again and the
/// style set again. In version 5 item 0 starts 2 under the header once
/// any call was sent, also with LVS_NOCOLUMNHEADER (from the client's
/// top), and stays there; the header and HDM_LAYOUT keep their height.
/// In version 6 the rows start under the header. OTW's rows start as far
/// under its header as Windows' under theirs in every case; at Windows'
/// own top, and with as many rows a page, where OTW's header (and rows)
/// are as high as Windows'.
#[test]
fn version_5s_rows_start_2_lower_once_an_extended_style_is_sent() {
    let (mut checked, mut exact) = (0, 0);
    for (oracle, v6) in [(include_str!("../../testdata/lv1276-windows.txt"), false), (include_str!("../../testdata/lv1276v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let mut lv = 0;
        for line in oracle.lines() {
            let Some(rest) = line.strip_prefix("lv1276 ") else { continue };
            let (what, found) = rest.split_once(": header ").unwrap();
            let (head, when) = what.split_once(", after ").unwrap();
            let (font, call) = head.split_once(", ").unwrap();
            let (sent, no_header) = calls(call);
            let handle = (font != "none").then(|| {
                let (face, height) = font.rsplit_once(' ').unwrap();
                font_handle(&ctx, face, height.parse().unwrap())
            });
            let send_calls = |program: &mut Program, lv: u32| {
                for &(mask, style) in &sent {
                    listview_proc(&ctx, program, lv, 0x1036, mask, style);
                }
            };
            match when.split_once(", then ") {
                None => {
                    if lv != 0 {
                        ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
                    }
                    let style = 0x40 | if no_header { LVS_NOCOLUMNHEADER } else { 0 };
                    lv = sized_list(&ctx, program, style | if when == "icon view" { LVS_ICON } else { LVS_REPORT }, 300, 200);
                    if when == "made" {
                        send_calls(program, lv);
                    }
                    if let Some(handle) = handle {
                        listview_proc(&ctx, program, lv, user::WM_SETFONT, handle, 1);
                    }
                    if when == "font" {
                        send_calls(program, lv);
                    }
                    fill(&ctx, program, lv, &[("Name", 100), ("Size", 100)], &[]);
                    if when == "columns" {
                        send_calls(program, lv);
                    }
                    fill(&ctx, program, lv, &[], &["One", "Two", "Three"]);
                    if when == "items" || when == "icon view" {
                        send_calls(program, lv);
                    }
                    if when == "icon view" {
                        user::set_style(&ctx, program, lv, -16, 0x5000_0000 | style | LVS_REPORT);
                    }
                }
                Some((_, then)) => match then {
                    // SWP_NOMOVE | SWP_NOZORDER
                    "resized to 300 x 230" => drop(user::set_window_pos(&ctx, program, lv, 0, 0, 0, 300, 230, 0x2 | 0x4)),
                    "LVM_UPDATE" => drop(listview_proc(&ctx, program, lv, 0x102A, 0, 0)),
                    "LVM_ARRANGE" => drop(listview_proc(&ctx, program, lv, 0x1016, 0, 0)),
                    "WM_SETFONT" => {
                        let font = handle.unwrap_or_else(|| listview_proc(&ctx, program, lv, user::WM_GETFONT, 0, 0));
                        listview_proc(&ctx, program, lv, user::WM_SETFONT, font, 1);
                    }
                    "the call again" => send_calls(program, lv),
                    _ => {
                        let style = ctx.shared.borrow().gui.window(lv).unwrap().style;
                        user::set_style(&ctx, program, lv, -16, style);
                        // SWP_NOMOVE | SWP_NOZORDER | SWP_FRAMECHANGED
                        user::set_window_pos(&ctx, program, lv, 0, 0, 0, 300, 200, 0x2 | 0x4 | 0x20);
                    }
                },
            }
            // Windows': the header as high as it lays itself out, item 0
            // that far and the gap under it.
            let (theirs_header, theirs_layout) = (after(found, " x "), after(found, ", layout 1 0,0 296 x "));
            let theirs: Vec<i32> = found.split(", item 0 ").nth(1).unwrap().split(' ').take(4).map(|n| n.trim_end_matches(',').parse().unwrap()).collect();
            assert_eq!(theirs_header, theirs_layout, "{line}");
            let gap = theirs[1] - theirs_header;
            assert_eq!(gap, if !v6 && !sent.is_empty() { 2 } else { 0 }, "{line}");
            // OTW's.
            let header = listview_proc(&ctx, program, lv, 0x101F, 0, 0);
            let ours_header = if no_header { 0 } else { ctx.shared.borrow().gui.window(header).unwrap().height };
            let ours = lv_rect(&ctx, program, lv, 0, 0);
            assert_eq!(ours.1 - ours_header, gap, "version 6 {v6}: OTW's {line}");
            assert_eq!(listview_proc(&ctx, program, lv, 0x1037, 0, 0), u32::from_str_radix(found.rsplit(", ex ").next().unwrap(), 16).unwrap(), "version 6 {v6}: {line}");
            if ours_header == theirs_header {
                assert_eq!(ours.1, theirs[1], "version 6 {v6}: OTW's {line}");
                if ours.3 - ours.1 == theirs[3] - theirs[1] {
                    assert_eq!(listview_proc(&ctx, program, lv, 0x1028, 0, 0) as i32, after(found, " per page "), "version 6 {v6}: OTW's {line}");
                }
                exact += 1;
            }
            checked += 1;
        }
    }
    // (1111 since Tahoma and Arial have Windows' cells, #1377.)
    assert_eq!((checked, exact), (2 * 4 * 13 * 11, 1111), "checked, and at Windows' own top");
}
