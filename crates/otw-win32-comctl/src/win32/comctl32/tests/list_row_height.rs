//! A report and list view's rows from their font and images, replayed
//! from Windows (#1313, #1294).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::list_icons::{image_list_of, lv_rect, sized_list};
use super::*;

const V5: &str = include_str!("../../testdata/lv1313-windows.txt");
const V6: &str = include_str!("../../testdata/lv1313v6-windows.txt");

/// A line of lv1066.c's round lv1313: its section, what was done, and
/// the font's tmHeight, item 0's LVIR_BOUNDS, item 1's top and
/// LVM_GETITEMSPACING(TRUE)'s height.
struct Line<'a> {
    section: &'a str,
    what: &'a str,
    tm: i32,
    row0: (i32, i32, i32, i32),
    row1: i32,
    spacing: i32,
}

fn lines(text: &str) -> Vec<Line<'_>> {
    let number = |line: &str, key: &str, at: usize| -> i32 { line.split(key).nth(1).unwrap().split([' ', ';']).filter(|s| !s.is_empty()).nth(at).unwrap().parse().unwrap() };
    let mut section = "";
    let mut out = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("lv1313 ") else { continue };
        let Some((what, _)) = rest.split_once(": tm ") else {
            section = rest;
            continue;
        };
        let tail = &rest[what.len()..];
        out.push(Line {
            section,
            what,
            tm: number(tail, ": tm ", 0),
            row0: (number(tail, "row0 ", 0), number(tail, "row0 ", 1), number(tail, "row0 ", 2), number(tail, "row0 ", 3)),
            row1: number(tail, "row1 ", 0),
            spacing: number(tail, "spacing ", 1),
        });
    }
    out
}

/// A GDI font of a face, lfHeight and weight.
fn font_of(ctx: &ApiContext, face: &str, height: i32, weight: i32) -> u32 {
    let lf = crate::win32::gdi::LogFont { height, width: 0, escapement: 0, weight, italic: false, underline: false, strike: false, charset: 0, pitch: 0, quality: 0, orientation: 0, out_precision: 0, clip_precision: 0, face: face.as_bytes().to_vec() };
    ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Font(lf))
}

/// "Segoe UI -12 normal", "Segoe UI -24 bold", "Courier New -20".
fn named_font(ctx: &ApiContext, name: &str) -> u32 {
    let (rest, weight) = match name.rsplit_once(' ') {
        Some((rest, "bold")) => (rest, 700),
        Some((rest, "normal")) => (rest, 400),
        _ => (name, 400),
    };
    let (face, height) = rest.rsplit_once(' ').unwrap();
    font_of(ctx, face, height.parse().unwrap(), weight)
}

const STOCK: u32 = crate::win32::gdi::STOCK_BASE;

/// The list of a line, made as lv1066.c made it: 300 x 200 with a 3D
/// border, the font, images and calls the line names, and three items
/// (in report view under a column of 100).
fn make(ctx: &ApiContext, program: &mut Program, line: &Line<'_>) -> (u32, bool, i32) {
    let (case, view_and_rest) = match line.section {
        "default" => {
            let what = line.what.split(" (WM_GETFONT:").next().unwrap();
            let (case, small) = what.rsplit_once(", small ").unwrap();
            let (case, view) = case.rsplit_once(", ").unwrap();
            (case, (view, small, ""))
        }
        _ => {
            let parts: Vec<&str> = line.what.splitn(4, ", ").collect();
            (parts[0], (parts[1], parts[2].strip_prefix("small ").unwrap(), parts.get(3).copied().unwrap_or("")))
        }
    };
    let (view, small, extra) = view_and_rest;
    let report = view == "report";
    let small: i32 = small.parse().unwrap();
    let lv = sized_list(ctx, program, 0x40 | if report { LVS_REPORT } else { LVS_LIST }, 300, 200);
    let explorer = |program: &mut Program| assert_eq!(crate::win32::uxtheme::set_window_theme(ctx, program, lv, Some("Explorer".to_string()), None), 0);
    let set_font = |program: &mut Program, font: u32| {
        listview_proc(ctx, program, lv, user::WM_SETFONT, font, 1);
    };
    let own = |program: &mut Program| listview_proc(ctx, program, lv, user::WM_GETFONT, 0, 0);
    let fill_it = |program: &mut Program| fill(ctx, program, lv, if report { &[("Name", 100)][..] } else { &[] }, &["One", "Two", "Three"]);
    let mut state = 0;
    if line.section == "default" {
        if case.starts_with("no font, items first") {
            fill_it(program);
            let font = own(program);
            set_font(program, font);
        }
        match case {
            "WM_SETFONT of WM_GETFONT's" | "WM_GETFONT's then NULL" => {
                let font = own(program);
                set_font(program, font);
            }
            "WM_SETFONT of 0" => set_font(program, 0),
            "SYSTEM_FONT" => set_font(program, STOCK + 13 * 4),
            "DEFAULT_GUI_FONT" => set_font(program, STOCK + 17 * 4),
            "ANSI_VAR_FONT" => set_font(program, STOCK + 12 * 4),
            "Segoe UI -12 then NULL" | "Segoe UI -12 made" => set_font(program, font_of(ctx, "Segoe UI", -12, 400)),
            "Arial -27 then NULL" => set_font(program, font_of(ctx, "Arial", -27, 400)),
            _ => {}
        }
        if case.ends_with("then NULL") {
            set_font(program, 0);
        }
    } else {
        if extra == "Explorer before the font" {
            explorer(program);
        }
        if extra == "gridlines before the font" {
            listview_proc(ctx, program, lv, 0x1036, 1, 1);
        }
        set_font(program, named_font(ctx, case));
        if extra == "Explorer after the font" {
            explorer(program);
        }
    }
    if small > 0 {
        listview_proc(ctx, program, lv, 0x1003, 1, image_list_of(ctx, 0x00AC_0000 + small as u32, small));
    }
    match extra {
        "gridlines" => drop(listview_proc(ctx, program, lv, 0x1036, 1, 1)),
        "ex style of nothing" => drop(listview_proc(ctx, program, lv, 0x1036, 0, 0)),
        "icon spacing 60 x 60" => drop(listview_proc(ctx, program, lv, 0x1035, 0, 60 | (60 << 16))),
        _ => {}
    }
    if let Some(size) = extra.strip_prefix("state ") {
        state = size.parse().unwrap();
        listview_proc(ctx, program, lv, 0x1003, 2, image_list_of(ctx, 0x00AD_0000 + state as u32, state));
    }
    if !case.starts_with("no font, items first") {
        fill_it(program);
    }
    (lv, report, small.max(state))
}

/// #1313, #1294, as Windows Server 2025 and 2022 (`scripts/windows-oracle/
/// lv1066.c` round lv1313, run 51001382278, the two the same;
/// `testdata/lv1313-windows.txt`, `lv1313v6-windows.txt`): a report or
/// list view's row is the font's tmHeight and 1 (version 6's report: and
/// 4), or the small or state images' height and 1 when that is more, in
/// 1944 lines a version (five faces at -8 to -32, normal and bold;
/// gridlines, the Explorer theme, LVM_SETICONSPACING, the stock fonts;
/// a list given back the font WM_GETFONT answers measures in the system
/// font, 16: rows of 17 and 20). OTW's rows are that of its own
/// tmHeight in every line, and Windows' rows wherever its font is as
/// high as Windows' (Selawik for Segoe UI, the stand-ins for the
/// others: #1301).
#[test]
fn a_rows_height_is_the_fonts_tmheight_and_1_or_4_or_the_images_and_1() {
    let (mut checked, mut exact) = (0, 0);
    for (oracle, v6) in [(V5, false), (V6, true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        for line in lines(oracle) {
            let (lv, report, images) = make(&ctx, program, &line);
            let rule = |tm: i32| (tm + if v6 && report { 4 } else { 1 }).max(if images > 0 { images + 1 } else { 0 });
            let windows = line.row1 - line.row0.1;
            assert_eq!((windows, line.row0.3 - line.row0.1), (rule(line.tm), windows), "Windows, version 6 {v6}: {}", line.what);
            let r0 = lv_rect(&ctx, program, lv, 0, 0);
            let r1 = lv_rect(&ctx, program, lv, 1, 0);
            let cell = ListFont::of(&ctx, lv).cell();
            let row = r1.1 - r0.1;
            assert_eq!((row, r0.3 - r0.1), (rule(cell), row), "version 6 {v6}: {} (OTW's tmHeight {cell}, Windows' {})", line.what, line.tm);
            if cell == line.tm {
                assert_eq!(row, windows, "version 6 {v6}: {}", line.what);
                if report {
                    let spacing = listview_proc(&ctx, program, lv, 0x1033, 1, 0) >> 16;
                    assert_eq!(spacing as i32, line.spacing, "LVM_GETITEMSPACING, version 6 {v6}: {}", line.what);
                }
                exact += 1;
            }
            checked += 1;
            user::destroy_window(&ctx, program, lv);
        }
    }
    eprintln!("lv1313: {exact} of {checked} lines as high as Windows'");
    assert_eq!(checked, 2 * 1944);
    // (Lines whose font OTW has as high as Windows': Segoe UI's, the
    // stock and deleted fonts', since #1377 Tahoma's and Arial's, since
    // #1425 MS Sans Serif's under the cell of 13 (3120 before), since
    // #1432 Courier New's and Times New Roman's (3192 before), since
    // #1269 MS Sans Serif's and the System font's stretched (3648 before).)
    assert_eq!(exact, 3672);
}

/// #1294: a report list given back the handle WM_GETFONT answers
/// deletes its own font and measures in the system font, tmHeight 16:
/// rows of 17 in version 5 and 20 in version 6, against 16 and 19 in its
/// own Segoe UI 9 (lv1313 "no font, items first, then WM_SETFONT of
/// WM_GETFONT's, report, small 0": row0 0 19 100 36 and 0 24 100 44).
#[test]
fn a_list_given_back_its_own_font_has_the_system_fonts_rows() {
    for (v6, before, after) in [(false, 16, 17), (true, 19, 20)] {
        let (ctx, mut program, first) = program_list(4, 0);
        let program = &mut program;
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let lv = sized_list(&ctx, program, 0x40 | LVS_REPORT, 300, 200);
        fill(&ctx, program, lv, &[("Name", 100)], &["One", "Two", "Three"]);
        let height = |program: &mut Program| {
            let rect = lv_rect(&ctx, program, lv, 0, 0);
            (rect.3 - rect.1, lv_rect(&ctx, program, lv, 1, 0).1 - rect.1)
        };
        if ListFont::of(&ctx, lv).cell() != 15 {
            eprintln!("skipping: Segoe UI is not 15 high here");
            return;
        }
        assert_eq!(height(program), (before, before), "version 6 {v6}");
        let own = listview_proc(&ctx, program, lv, user::WM_GETFONT, 0, 0);
        listview_proc(&ctx, program, lv, user::WM_SETFONT, own, 1);
        assert_eq!(height(program), (after, after), "version 6 {v6}");
        // WM_SETFONT of 0 makes it its own font again.
        listview_proc(&ctx, program, lv, user::WM_SETFONT, 0, 1);
        assert_eq!(height(program), (before, before), "version 6 {v6}");
    }
}
