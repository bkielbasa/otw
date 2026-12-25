//! #2252: 7-Zip File Manager's list had a dark horizontal scroll bar in
//! its light window. A list view's bars are its window's own, and a
//! program's are light whatever the shell's look is; dark only for a
//! list given `SetWindowTheme(list, L"DarkMode_Explorer", NULL)`. As
//! Windows Server 2025 draws them (`scripts/windows-oracle/scroll2252.c`,
//! run 51857731710: the "bar listview-*" lines of
//! `otw-win32-core/src/win32/testdata/scroll2252-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_scroll::list_bars;
use super::*;
use crate::win32::theme::{self, Palette, DARK, LIGHT};

const KEPT: &str = include_str!("../../../../../otw-win32-core/src/win32/testdata/scroll2252-windows.txt");

/// The list's bars painted: (track, thumb) of each it has, the
/// horizontal one first.
fn painted(ctx: &ApiContext, list: u32) -> Vec<(u32, u32)> {
    user::paint_nc(&mut ctx.shared.borrow_mut(), list);
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(list).unwrap();
    let (top, ox, oy, _) = user::dc_geometry(&shared.gui, list, false).unwrap();
    let surface = shared.gdi.surfaces.get(&top).unwrap();
    let (vertical, horizontal, _) = user::rtl::scroll_bar_rects(window, window.style);
    let arrow = window.metrics.scroll_arrow();
    [(horizontal, false), (vertical, true)]
        .into_iter()
        .filter_map(|(rect, down)| {
            let rect = rect?;
            let (min, max, pos, page) = window.scroll[usize::from(down)];
            let length = if down { rect.height() } else { rect.width() };
            let (start, size) = user::scroll_thumb(length, arrow, min, max, pos, page).unwrap();
            let across = if down { rect.width() } else { rect.height() } / 2;
            let at = |along: i32| {
                let (x, y) = if down { (rect.left + across, rect.top + along) } else { (rect.left + along, rect.top + across) };
                surface.get(ox + x, oy + y).unwrap()
            };
            Some((at(length - arrow - 2), at(start + size / 2)))
        })
        .collect()
}

fn colours(look: &Palette) -> (u32, u32) {
    (look.scroll_track, look.scroll_thumb)
}

#[test]
fn a_light_programs_lists_bars_are_light_and_a_dark_mode_lists_dark() {
    for line in [
        "bar listview-wide horizontal: state=0 length=148 thick=17 button=17 thumb=17..60\n  screen track ffffff f0f0f0 ",
        "bar listview-long vertical: state=0 length=88 thick=17 button=17 thumb=17..25\n  screen track ffffff f0f0f0 ",
        "bar listview-wide-long horizontal: state=0 length=131 thick=17 button=17 thumb=17..49\n  screen track ffffff f0f0f0 ",
        "bar listview-wide-long vertical: state=0 length=71 thick=17 button=17 thumb=17..25\n  screen track ffffff f0f0f0 ",
        "bar listview-Explorer horizontal: state=0 length=131 thick=17 button=17 thumb=17..49\n  screen track ffffff f0f0f0 ",
        "bar listview-DarkMode_Explorer horizontal: state=0 length=131 thick=17 button=17 thumb=17..49\n  screen track 171717 171717 ",
    ] {
        assert!(KEPT.contains(line), "{line}");
    }
    // The shell's look is dark, as OTW starts.
    assert_eq!(theme::mode(), theme::Mode::Dark);
    let (ctx, mut program, _) = program_list(4, LVS_REPORT);
    // (Room for three lists side by side.)
    ctx.shared.borrow_mut().gui.window_mut(PARENT).unwrap().width = 600;
    let both = user::WS_HSCROLL | user::WS_VSCROLL;
    // 7-Zip's list: columns wider than the window and a few rows (only
    // a horizontal bar); then many rows (only a vertical one), and both.
    for (at, (column, rows, bars)) in [(300, 2, user::WS_HSCROLL), (100, 30, user::WS_VSCROLL), (300, 30, both)].into_iter().enumerate() {
        let params = user::CreateParams { class: "SysListView32".into(), style: 0x5000_0000 | LVS_REPORT, ex_style: user::WS_EX_CLIENTEDGE, parent: PARENT, x: 10 + 160 * at as i32, y: 10, width: 150, height: 100, ..Default::default() };
        let list = user::create_window(&ctx, &mut program, params);
        fill(&ctx, &mut program, list, &[("name", column)], &[]);
        for index in 0..rows {
            insert_item(&ctx, &mut program, list, Some("row"), index, 0, 0);
        }
        assert_eq!(list_bars(&ctx, list), bars, "column {column}, {rows} rows");
        let count = bars.count_ones() as usize;
        assert_eq!(painted(&ctx, list), vec![colours(&LIGHT); count], "column {column}, {rows} rows");
        // SetWindowTheme(list, L"Explorer", NULL), as programs give
        // their lists: light still.
        assert_eq!(crate::win32::uxtheme::set_window_theme(&ctx, &mut program, list, Some("Explorer".into()), None), 0);
        assert_eq!(painted(&ctx, list), vec![colours(&LIGHT); count]);
        // A list that asked for dark mode keeps dark bars.
        assert_eq!(crate::win32::uxtheme::set_window_theme(&ctx, &mut program, list, Some("DarkMode_Explorer".into()), None), 0);
        assert_eq!(list_bars(&ctx, list), bars);
        assert_eq!(painted(&ctx, list), vec![colours(&DARK); count], "column {column}, {rows} rows, dark mode");
    }
}
