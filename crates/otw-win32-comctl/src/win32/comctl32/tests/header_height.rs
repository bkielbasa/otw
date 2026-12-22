//! A header control's height, alone and over a report list's rows,
//! replayed from Windows (#1278).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS_V5: &str = include_str!("../../testdata/lv1278-windows.txt");
const WINDOWS_V6: &str = include_str!("../../testdata/lv1278v6-windows.txt");

/// The number after `key` in `line`.
fn after(line: &str, key: &str) -> i32 {
    line.split(key).nth(1).unwrap().split([' ', ',']).next().unwrap().parse().unwrap()
}

/// A font line's tmHeight: "lv1278 font Segoe UI -12: tmHeight 15 ...".
fn tm_height(oracle: &str, font: &str) -> i32 {
    let line = oracle.lines().find(|l| l.starts_with(&format!("lv1278 font {font}:"))).unwrap();
    after(line, "tmHeight ")
}

/// HDM_LAYOUT's height for a 300 x 200 rectangle.
fn layout(ctx: &ApiContext, program: &mut Program, header: u32) -> i32 {
    let (hdlayout, pos, rect) = (0x7_3000, 0x7_3100, 0x7_3200);
    let _ = crate::win32::gdi::write_rect(program, rect, crate::win32::gfx::Rect::new(0, 0, 300, 200));
    let view = crate::win32::x64::View::new(program, &crate::win32::x64::CBT_CREATEWND, hdlayout);
    view.set(program, 0, rect);
    view.set(program, 1, pos);
    assert_eq!(send(ctx, program, header, crate::win32::header::HDM_LAYOUT, 0, hdlayout), 1);
    crate::win32::x64::View::new(program, &crate::win32::x64::WINDOWPOS, pos).get32(program, 5) as i32
}

/// #1278: every header line of `scripts/windows-oracle/lv1066.c` round
/// lv1278 (run 50886428204, Windows Server 2025 and 2022 the same,
/// `testdata/lv1278-windows.txt` and `lv1278v6-windows.txt`) follows
/// [`crate::win32::header::height_of`] from its font's tmHeight: the
/// font's height and 4 (system font 20, Segoe UI 9 19, Tahoma 8 17,
/// Arial -20 27), in a themed version 6 header at least 24 (24, 24, 24,
/// 27), themed off (SetWindowTheme(L"", L"")) as version 5; a filter row
/// adds the font's height, 4 and a pixel. Image lists of 16 and 32,
/// HDS_BUTTONS, HDS_FLAT and an item change nothing. Then OTW's own
/// header in each case answers HDM_LAYOUT by the same rule from its
/// font, Windows' number where OTW's font is as high as Windows'
/// (Segoe UI 9; and themed in the system font, 24).
#[test]
fn a_header_is_as_high_as_on_windows() {
    use crate::win32::header::*;
    let (mut checked, mut exact) = (0, 0);
    for (oracle, v6) in [(WINDOWS_V5, false), (WINDOWS_V6, true)] {
        let (ctx, mut program, list) = program_list(4, LVS_REPORT);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(list).unwrap().visible = false;
        let program = &mut program;
        for line in oracle.lines() {
            let Some(rest) = line.strip_prefix("lv1278 header, ") else { continue };
            let (what, answer) = rest.split_once(": layout ").unwrap();
            let parts: Vec<&str> = what.split(", ").collect();
            let (font, theme, images, style) = (parts[0], parts[1].strip_prefix("theme ").unwrap(), after(parts[2], "images "), parts[3]);
            let theirs = after(answer, " x ");
            let themed = v6 && theme != "off";
            let filter = style.contains("HDS_FILTERBAR");
            let tm = tm_height(oracle, font);
            assert_eq!(height_of(tm + 4, themed, filter), theirs, "version 6 {v6}: {line}");
            if parts[4] != "empty" {
                continue;
            }
            // OTW's header in the same case.
            let style_bits = style.split('|').fold(0, |bits, s| {
                bits | match s {
                    "HDS_BUTTONS" => HDS_BUTTONS,
                    "HDS_FLAT" => 0x200,
                    "HDS_FILTERBAR" => HDS_FILTERBAR,
                    _ => 0,
                }
            });
            let params = user::CreateParams { class: "SysHeader32".into(), style: 0x5000_0000 | style_bits, parent: PARENT, width: 300, height: 30, ..Default::default() };
            let header = user::create_window(&ctx, program, params);
            if theme == "off" {
                ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(header);
            }
            if font != "none" {
                let (face, height) = font.rsplit_once(' ').unwrap();
                send(&ctx, program, header, 0x0030, font_handle(&ctx, face, height.parse().unwrap()), 1);
            }
            if images != 0 {
                send(&ctx, program, header, 0x1208, 0, image_list_of(&ctx, 0x00AC_0000 + images as u32, images));
            }
            let text = ListFont::of(&ctx, header).header_height();
            let ours = layout(&ctx, program, header);
            assert_eq!(ours, height_of(text, themed, filter), "version 6 {v6}: OTW's {line}");
            if text == tm + 4 || (themed && !filter && text.max(tm + 4) <= THEMED_HEIGHT) {
                assert_eq!(ours, theirs, "version 6 {v6}: OTW's {line}");
                exact += 1;
            }
            ctx.shared.borrow_mut().gui.window_mut(header).unwrap().visible = false;
            checked += 1;
        }
    }
    // (Windows' own number where OTW's font is as high as Windows', or
    // both under a themed header's 24: 288 since Tahoma and Arial have
    // Windows' cells, #1377.)
    assert_eq!((checked, exact), (2 * 4 * 3 * 3 * 5, 288));
}

/// #1278: a report list's header, from the same run's list lines: its
/// window as high as it lays itself out and item 0's top under it, in
/// version 6 always themed (24, or the font's height and 4 when that
/// is more), also when SetWindowTheme(L"", L"") took the list's theme
/// off, before or after the font was set and with small images of 0,
/// 16 and 32; in version 5 the font's height and 4. Windows' numbers
/// where OTW's font is as high as Windows' (Segoe UI 9, the list's own
/// font in version 6 too).
#[test]
fn a_report_lists_rows_start_under_its_header_as_on_windows() {
    use crate::win32::header::*;
    let (mut checked, mut exact) = (0, 0);
    for (oracle, v6) in [(WINDOWS_V5, false), (WINDOWS_V6, true)] {
        let (ctx, mut program, first) = program_list(4, 0);
        ctx.shared.borrow_mut().uxtheme.themed = v6;
        ctx.shared.borrow_mut().gui.window_mut(first).unwrap().visible = false;
        let program = &mut program;
        for line in oracle.lines() {
            let Some(rest) = line.strip_prefix("lv1278 list, ") else { continue };
            let (what, found) = rest.split_once(": header at ").unwrap();
            let parts: Vec<&str> = what.split(", ").collect();
            let (font, theme, images) = (parts[0].trim_end_matches(" late"), parts[1].strip_prefix("theme ").unwrap(), after(parts[2], "images "));
            let late = parts[0].ends_with(" late");
            let (theirs_header, theirs_top) = (after(found, " x "), after(found, "item 0 0 "));
            assert_eq!(theirs_header, theirs_top, "{line}");
            let tm = tm_height(oracle, if font == "none" { "Segoe UI -12" } else { font });
            assert_eq!(height_of(tm + 4, v6, false), theirs_top, "version 6 {v6}: {line}");
            assert!(found.contains(&format!(", theme {}, font", u8::from(v6))), "the header themed in version 6 only: {line}");
            // OTW's list in the same case.
            let lv = sized_list(&ctx, program, LVS_REPORT | 0x40, 300, 200);
            if theme == "off" {
                ctx.shared.borrow_mut().uxtheme.unthemed_windows.insert(lv);
            }
            let handle = (font != "none").then(|| {
                let (face, height) = font.rsplit_once(' ').unwrap();
                font_handle(&ctx, face, height.parse().unwrap())
            });
            let set_font = |program: &mut Program| {
                if let Some(handle) = handle {
                    listview_proc(&ctx, program, lv, user::WM_SETFONT, handle, 1);
                }
            };
            if !late {
                set_font(program);
            }
            if images != 0 {
                listview_proc(&ctx, program, lv, 0x1003, 1, image_list_of(&ctx, 0x00AD_0000 + images as u32, images));
            }
            fill(&ctx, program, lv, &[("Name", 100), ("Size", 100)], &["One", "Two", "Three"]);
            if late {
                set_font(program);
            }
            let header = listview_proc(&ctx, program, lv, 0x101F, 0, 0);
            let text = ListFont::of(&ctx, header).header_height();
            let want = height_of(text, v6, false);
            let height = ctx.shared.borrow().gui.window(header).unwrap().height;
            let top = lv_rect(&ctx, program, lv, 0, 0).1;
            assert_eq!((height, top, layout(&ctx, program, header)), (want, want, want), "version 6 {v6}: OTW's {line}");
            if text == tm + 4 || (v6 && text.max(tm + 4) <= THEMED_HEIGHT) {
                assert_eq!(top, theirs_top, "version 6 {v6}: OTW's {line}");
                exact += 1;
            }
            ctx.shared.borrow_mut().gui.window_mut(lv).unwrap().visible = false;
            checked += 1;
        }
    }
    // (144 since Tahoma and Arial have Windows' cells, #1377.)
    assert_eq!((checked, exact), (2 * 4 * 3 * 3 * 2, 144));
}
