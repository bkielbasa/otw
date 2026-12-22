//! When large icons' bar across comes, for client widths a pixel apart
//! around three cells, and how far it goes, replayed from Windows
//! (#1332).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icon_rows::{compare_state, make};
use super::*;

/// #1332: lv1312's large icons ("Item i" in Segoe UI 9, no images) of 40
/// items (the bar down shown) and of 3 (one row), with and without
/// LVS_AUTOARRANGE, made at client widths 125 to 135 and made 300 wide
/// and sized down to them, replayed from Windows Server 2025 (Server
/// 2022 the same to the byte; `scripts/windows-oracle/lv1066.c` round
/// lv1332, run 51137644400, `testdata/lv1332-windows.txt` and
/// `lv1332v6-windows.txt`): the bars, origin and view as made, after
/// WM_HSCROLL SB_RIGHT and SB_LEFT and after LVM_SCROLL 10 and -20
/// across.
#[test]
fn large_icons_bar_across_comes_and_goes_as_on_windows() {
    let mut wrong = Vec::new();
    let mut lines = 0;
    for (oracle, v6) in [(include_str!("../../testdata/lv1332-windows.txt"), false), (include_str!("../../testdata/lv1332v6-windows.txt"), true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let (mut list, mut name) = (0, "");
        for line in oracle.lines() {
            if let Some(title) = line.strip_prefix("lv1332 ") {
                if list != 0 {
                    ctx.shared.borrow_mut().gui.window_mut(list).unwrap().visible = false;
                }
                name = title;
                let parts: Vec<&str> = title.split(", ").collect();
                let count: u32 = parts[0].split(' ').next().unwrap().parse().unwrap();
                let auto = if title.contains("LVS_AUTOARRANGE") { LVS_AUTOARRANGE } else { 0 };
                let width: i32 = parts.iter().find(|p| p.ends_with(" x 120")).unwrap().split(' ').next().unwrap().parse().unwrap();
                let sized = title.ends_with("sized from 300");
                list = make(&ctx, program, LVS_ICON | auto, (if sized { 300 } else { width }, 120), count);
                if sized {
                    user::set_window_pos(&ctx, program, list, 0, 10, 10, width, 120, 0x14);
                    settle_icons(&ctx, list);
                }
                continue;
            }
            let Some((what, _)) = line.strip_prefix("  ").and_then(|rest| rest.split_once(": ")) else { continue };
            match what {
                "made" => {}
                "SB_RIGHT" => _ = listview_proc(&ctx, program, list, 0x0114, 7, 0),
                "SB_LEFT" => _ = listview_proc(&ctx, program, list, 0x0114, 6, 0),
                _ => {
                    let (dx, answer) = what.strip_prefix("LVM_SCROLL ").unwrap().split_once(" (").unwrap();
                    let got = listview_proc(&ctx, program, list, 0x1014, dx.parse::<i32>().unwrap() as u32, 0) as i32;
                    if got.to_string() != answer.trim_end_matches(')') {
                        wrong.push(format!("version 6 {v6}: {line}\n    OTW answered {got}"));
                    }
                }
            }
            lines += 1;
            let before = wrong.len();
            compare_state(&ctx, program, list, line, &mut wrong);
            for added in &mut wrong[before..] {
                *added = format!("version 6 {v6}, {name}: {added}");
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {lines} lines not Windows':\n{}", wrong.len(), wrong.join("\n"));
    assert_eq!(lines, 2 * 88 * 5, "lines compared");
}
