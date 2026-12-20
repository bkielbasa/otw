//! Tests of task dialogs too high for the work area: what scrolls, and by how much.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{program, round959_measure, units};

/// #991: no dialog is higher than the work area lets it be
/// (`taskdlg.c` round 991, runs 50504412777 and 50505114731, dialogs 9912 to 9918:
/// on Windows Server 2025's work area of 720 a client area of 681, on
/// Server 2022's of 728, 689), as wide as its whole height asks; the
/// content alone scrolls when it is higher than what is too much, the
/// whole client area otherwise.
#[test]
fn a_task_dialog_too_high_for_the_work_area_scrolls_as_on_windows() {
    let measure = |text: &[u16], main: bool, room: i32| -> (i32, i32) {
        // ("Cancel" 36 wide, as the dialogs' buttons said.)
        if !main && String::from_utf16_lossy(text) == "Cancel" { (36, 15) } else { round959_measure(text, main, room) }
    };
    let lines = |n: usize| -> Vec<u16> { units(&(0..n).map(|k| if k == 0 { "first" } else if k == n - 1 { "last" } else { "n" }).collect::<Vec<_>>().join("\n")) };
    let radios = |n: u32| -> Vec<(u32, Vec<u16>)> { (0..n).map(|k| (200 + k, units(&format!("R{k}")))).collect() };
    let main = Config { main: units("The main instruction"), ..Config::default() };
    let at = |r: Rect| (r.left, r.top, r.right, r.bottom);
    let scroll = |plan: &Layout| plan.scroll.map(|s| (at(s.bar), s.total, s.page, s.content));
    // 9912: content of 60 lines: it scrolls in a panel 579 high, its
    // text 17 narrower, the scroll bar right of it; 763 wide (1002).
    let tall = Config { content: lines(60), ..main.clone() };
    let plan = layout_within(&tall, Shown::default(), &measure, 681);
    assert_eq!((plan.client, plan.content.map(at), scroll(&plan)), ((763, 681), Some((10, 46, 736, 946)), Some(((736, 46, 753, 625), 900, 579, true))));
    assert_eq!(plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), [(685, 649, 753, 672)]);
    // On Server 2022 (689): the panel and the button 8 lower.
    let plan = layout_within(&tall, Shown::default(), &measure, 689);
    assert_eq!((plan.client, scroll(&plan), plan.buttons[0].top), ((763, 689), Some(((736, 46, 753, 633), 900, 587, true)), 657));
    // 9918: with an icon, the same beside it.
    let plan = layout_within(&tall, Shown { icon: true, ..Shown::default() }, &measure, 681);
    assert_eq!((plan.client, plan.main.map(|r| (r.left, r.top)), plan.content.map(at), scroll(&plan)), ((763, 681), Some((52, 10)), Some((52, 46, 736, 946)), Some(((736, 46, 753, 625), 900, 579, true))));
    // 9913: 34 radio buttons and no content: the whole client area
    // scrolls, laid out 17 narrower, 860 high in all.
    let plan = layout_within(&Config { radios: radios(34), ..main.clone() }, Shown::default(), &measure, 681);
    assert_eq!((plan.client, scroll(&plan)), ((706, 681), Some(((689, 0, 706, 681), 860, 681, false))));
    assert_eq!((at(plan.radios[0]), at(plan.radios[33]), at(plan.buttons[0])), ((20, 61, 669, 78), (20, 787, 669, 804), (611, 828, 679, 851)));
    // 9917: a line of content is less than what is too much: the
    // whole client area scrolls.
    let plan = layout_within(&Config { content: units("first"), radios: radios(34), ..main.clone() }, Shown::default(), &measure, 681);
    assert_eq!((plan.client, scroll(&plan), plan.content.map(at)), ((713, 681), Some(((696, 0, 713, 681), 875, 681, false)), Some((10, 46, 686, 61))));
    assert_eq!((at(plan.radios[0]), at(plan.buttons[0])), ((20, 76, 676, 93), (618, 843, 686, 866)));
    // 9915: content of 30 lines and 20 radio buttons: the content's
    // panel 129 high, the radio buttons (full width) below it.
    let plan = layout_within(&Config { content: lines(30), radios: radios(20), ..main.clone() }, Shown::default(), &measure, 681);
    assert_eq!((plan.client, scroll(&plan), plan.content.map(at)), ((763, 681), Some(((736, 46, 753, 175), 450, 129, true)), Some((10, 46, 736, 496))));
    assert_eq!((at(plan.radios[0]), at(plan.radios[19]), at(plan.buttons[0])), ((20, 190, 743, 207), (20, 608, 743, 625), (685, 649, 753, 672)));
    // 9916: content of 50 lines, a verification box, OK and Cancel
    // and a footer: all below the panel moved up.
    let config = Config { content: lines(50), footer: units("The footer"), verification: units("Verify"), common: 0x1 | TDCBF_CANCEL_BUTTON, ..main.clone() };
    let plan = layout_within(&config, Shown::default(), &measure, 681);
    assert_eq!((plan.client, scroll(&plan), plan.content.map(at)), ((718, 681), Some(((691, 46, 708, 590), 750, 544, true)), Some((10, 46, 691, 796))));
    assert_eq!((plan.buttons.iter().map(|r| at(*r)).collect::<Vec<_>>(), plan.footer.map(at)), (vec![(558, 614, 630, 637), (636, 614, 708, 637)], Some((10, 657, 708, 672))));
    // Low enough: nothing scrolls.
    assert_eq!(layout_within(&Config { content: lines(30), ..main.clone() }, Shown::default(), &measure, 681).scroll, None);
    // Round 991's heights (`r992 h`) Windows made 681 high: as wide
    // as the height they would have had asks.
    let mut capped = 0;
    for line in include_str!("../testdata/taskdialog-widths-windows.txt").lines() {
        let Some(rest) = line.strip_prefix("r992 h main ") else { continue };
        let numbers: Vec<i32> = rest.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap()).collect();
        let [main, content, radios, w, h] = numbers[..] else { panic!("{line}") };
        if h < 681 {
            continue;
        }
        let lines = |n: i32| -> Vec<u16> { units(&vec!["n"; n as usize].join("\n")) };
        let config = Config { main: lines(main), content: lines(content), radios: (0..radios).map(|k| (200 + k as u32, units(&format!("R{k}")))).collect(), ..Config::default() };
        assert_eq!(layout_within(&config, Shown::default(), &measure, 681).client, (w, h), "{line}");
        capped += 1;
    }
    assert_eq!(capped, 80, "the dialogs replayed");
}

/// #991: what the scroll bar's arrows, pages and ends do (run
/// 50505114731: SB_LINEDOWN 10; SB_PAGEDOWN and SB_BOTTOM to 321 of
/// max 899 page 579, 179 of 859 by 681, 194 of 874 by 681).
/// #1010: what scrolls in a panel of its own (`taskdlg.c` round 1010,
/// runs 50509448493 and 50509623542, testdata/taskdialog1010-windows.txt, Windows
/// Server 2025's work area): expanded information shown in the
/// content's area scrolls with the content (dialogs 10102 and 10104,
/// without content the content's place kept 10 above it); in the
/// footer's area the whole client area scrolls (10103); and a panel
/// lower than 40 is none: the whole client area scrolls (the series).
#[test]
fn what_scrolls_in_a_too_high_task_dialogs_panel_is_as_on_windows() {
    let measure = |text: &[u16], main: bool, room: i32| -> (i32, i32) { round959_measure(text, main, room) };
    let lines = |n: usize, first: &str, other: &str, last: &str| -> Vec<u16> { units(&(0..n).map(|k| if k == 0 { first } else if k == n - 1 { last } else { other }).collect::<Vec<_>>().join("\n")) };
    let at = |r: Rect| (r.left, r.top, r.right, r.bottom);
    let scroll = |plan: &Layout| plan.scroll.map(|s| (at(s.bar), s.total, s.page, s.content));
    let open = Shown { open: true, ..Shown::default() };
    let expanded = Config { main: units("The main instruction"), content: units("first"), expanded: lines(60, "top", "x", "end"), flags: TDF_EXPANDED_BY_DEFAULT, ..Config::default() };
    // 10102: the panel from the content's top to the information's
    // end, 925 high; the information as narrow as the content.
    let plan = layout_within(&expanded, open, &measure, 681);
    assert_eq!((plan.client, scroll(&plan)), ((773, 681), Some(((746, 46, 763, 625), 925, 579, true))));
    assert_eq!((plan.content.map(at), plan.expanded.map(at), plan.expander.map(|r| r.top), plan.buttons[0].top), (Some((10, 46, 746, 61)), Some((10, 71, 746, 971)), Some(650), 649));
    // 10104: no content: the panel from its place, 10 above the
    // information.
    let plan = layout_within(&Config { content: Vec::new(), ..expanded.clone() }, open, &measure, 681);
    assert_eq!((plan.client, scroll(&plan), plan.expanded.map(at)), ((766, 681), Some(((739, 46, 756, 625), 910, 579, true)), Some((10, 56, 739, 956))));
    // 10103: TDF_EXPAND_FOOTER_AREA: the whole client area, 1037.
    let plan = layout_within(&Config { flags: TDF_EXPANDED_BY_DEFAULT | TDF_EXPAND_FOOTER_AREA, ..expanded.clone() }, open, &measure, 681);
    assert_eq!((plan.client, scroll(&plan)), ((776, 681), Some(((759, 0, 776, 681), 1037, 681, false))));
    assert_eq!((plan.expander.map(|r| r.top), plan.expanded.map(at)), (Some(86), Some((10, 128, 749, 1028))));
    // 10105 and 10106: panels 63 and 41 high; 10107: 19, none.
    let content = Config { main: units("The main instruction"), content: lines(40, "first", "n", "last"), ..Config::default() };
    let radios = |n: u32| -> Vec<(u32, Vec<u16>)> { (0..n).map(|k| (200 + k, units(&format!("R{k}")))).collect() };
    for (count, client, expected) in [(23, 841, ((814, 46, 831, 109), 600, 63, true)), (24, 850, ((823, 46, 840, 87), 600, 41, true)), (25, 856, ((839, 0, 856, 681), 1262, 681, false))] {
        let plan = layout_within(&Config { radios: radios(count), ..content.clone() }, Shown::default(), &measure, 681);
        assert_eq!((plan.client, scroll(&plan)), ((client, 681), Some(expected)), "{count} radio buttons");
    }
    // The series: content of 40 or 4 lines, main instructions of 2 to
    // 23 lines, 24 to 3 radio buttons.
    let mut replayed = 0;
    let text = include_str!("../testdata/taskdialog1010-windows.txt");
    let mut rows = text.lines();
    while let Some(line) = rows.next() {
        let Some(rest) = line.strip_prefix("r1010 series: content ") else { continue };
        let numbers = |l: &str| -> Vec<i32> { l.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap()).collect() };
        let [content_lines, main_lines, count, ..] = numbers(rest)[..] else { panic!("{line}") };
        let next = rows.next().unwrap();
        let [w, h, l, t, r, b, _, max, page, ..] = numbers(next)[..] else { panic!("{next}") };
        let config = Config {
            main: lines(main_lines as usize, "m", "m", "m"),
            content: lines(content_lines as usize, "n", "n", "n"),
            radios: radios(count as u32),
            ..Config::default()
        };
        let plan = layout_within(&config, Shown::default(), &measure, 681);
        assert_eq!((plan.client, scroll(&plan)), ((w, h), Some(((l, t, r, b), max + 1, page, page < 681))), "{line}");
        replayed += 1;
    }
    assert_eq!(replayed, 44, "the series replayed");
}

/// #1010: content with hyperlinks (a SysLink) scrolled in its panel
/// moves as Windows' does (`taskdlg.c` round 1010, run 50509448493,
/// dialog 10101: a SysLink 900 high whose links 0, 29 and 59 are at
/// 46, 481 and 931, at 36, 471 and 921 after SB_LINEDOWN and at -275,
/// 160 and 610 after SB_BOTTOM (321), what is outside the panel 46 to
/// 625 cut; Tab to a link out of sight scrolls nothing): the SysLink
/// as high as the panel, its text drawn that much higher in it, its
/// links found where they are drawn.
#[test]
fn hyperlink_content_scrolls_in_its_panel_as_on_windows() {
    let (ctx, mut p) = program(8);
    let content = (0..60).map(|k| if k == 0 || k == 29 || k == 59 { format!("<a href=\"l{k}\">link {k}</a>") } else { "n".to_string() }).collect::<Vec<_>>().join("\n");
    let config = Config { flags: TDF_ENABLE_HYPERLINKS, main: units("The main instruction"), content: units(&content), ..Config::default() };
    let dialog = open(&ctx, &mut p, config);
    let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
    let scroll = task.plan.scroll.unwrap();
    assert!(scroll.content);
    let line = task.plan.content.unwrap().height() / 60;
    let (top, bottom) = (scroll.bar.top, scroll.bar.bottom);
    let rows = |ctx: &ApiContext| -> (i32, i32) {
        let element = with_task(ctx, dialog, |t| t.elements[0]).unwrap();
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(element).unwrap();
        (window.y, window.y + window.height)
    };
    assert_eq!(rows(&ctx).0, top);
    assert_eq!(rows(&ctx), (top, bottom), "the SysLink as high as its panel");
    // Which link is at a row of the dialog (the SysLink's top at the
    // panel's).
    let at_row = |ctx: &ApiContext, row: i32| -> Option<usize> {
        let element = with_task(ctx, dialog, |t| t.elements[0]).unwrap();
        crate::win32::syslink::link_at_point(ctx, element, 2, row - top)
    };
    assert_eq!((at_row(&ctx, top), at_row(&ctx, top + 29 * line + 1), at_row(&ctx, top + line + 1)), (Some(0), Some(1), None));
    // SB_LINEDOWN: all 10 higher.
    user::send(&ctx, &mut p, dialog, WM_VSCROLL, 1, task.scroll_bar);
    let bar = with_task(&ctx, dialog, |t| t.scroll_bar).unwrap();
    assert_eq!(at_row(&ctx, top + 29 * line - 10 + 1), Some(1));
    assert_eq!(at_row(&ctx, top + line - 10 - 1), Some(0), "the first link's line cut by the panel's top");
    // SB_BOTTOM: the last link at the panel's end.
    user::send(&ctx, &mut p, dialog, WM_VSCROLL, 7, bar);
    let pos = with_task(&ctx, dialog, |t| t.scroll).unwrap();
    assert_eq!(pos, scroll.total - scroll.page);
    assert_eq!((at_row(&ctx, bottom - 1), at_row(&ctx, top + 29 * line - pos + 1)), (Some(2), Some(1)));
    assert_eq!(rows(&ctx), (top, bottom), "the SysLink kept in its panel");
}

/// #1010: expanded information shown in the content's area scrolls
/// with the content in its panel: the lines above the panel gone,
/// none drawn below it.
#[test]
fn expanded_information_scrolls_with_the_content() {
    let (ctx, mut p) = program(8);
    let expanded = units(&(0..60).map(|k| format!("x{k}")).collect::<Vec<_>>().join("\n"));
    let config = Config { flags: TDF_EXPANDED_BY_DEFAULT, main: units("The main instruction"), content: units("first"), expanded, ..Config::default() };
    let dialog = open(&ctx, &mut p, config);
    let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
    let scroll = task.plan.scroll.unwrap();
    assert!(scroll.content, "the content's panel");
    let (top, bottom) = (scroll.bar.top, scroll.bar.bottom);
    let expanded = task.plan.expanded.unwrap();
    let line = expanded.height() / 60;
    let element = |ctx: &ApiContext, index: usize| -> (String, i32, i32) {
        let hwnd = with_task(ctx, dialog, |t| t.elements[index]).unwrap();
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(hwnd).unwrap();
        (window.title.split('\n').next().unwrap().to_string(), window.y, window.y + window.height)
    };
    assert_eq!(element(&ctx, 1), ("x0".to_string(), expanded.top, bottom), "cut at the panel's end");
    // Scrolled past the content: the content nothing high at the
    // panel's top, the information's lines above it gone.
    let to = expanded.top - top + 3 * line;
    user::send(&ctx, &mut p, dialog, WM_VSCROLL, 4 | ((to as u32) << 16), task.scroll_bar);
    assert_eq!(element(&ctx, 1), ("x3".to_string(), top, bottom));
    let (_, y0, y1) = element(&ctx, 0);
    assert_eq!(y0, y1, "the content out of sight");
}

#[test]
fn a_too_high_task_dialog_scrolls_by_windows_steps() {
    for (total, page, end) in [(900, 579, 321), (860, 681, 179), (875, 681, 194)] {
        assert_eq!(scrolled(0, 1, 0, total, page), 10, "SB_LINEDOWN");
        assert_eq!(scrolled(10, 3, 0, total, page), end, "SB_PAGEDOWN");
        assert_eq!(scrolled(end, 7, 0, total, page), end, "SB_BOTTOM");
        assert_eq!(scrolled(end, 0, 0, total, page), end - 10, "SB_LINEUP");
        assert_eq!(scrolled(end, 2, 0, total, page), (end - page).max(0), "SB_PAGEUP");
        assert_eq!(scrolled(end, 6, 0, total, page), 0, "SB_TOP");
        assert_eq!(scrolled(0, 4, 100, total, page), 100, "SB_THUMBPOSITION");
        assert_eq!(scrolled(0, 0, 0, total, page), 0);
    }
}

/// #991: a dialog too high for the work area has a scroll bar
/// (SBS_VERT, 0x50000001 as Windows' is) with its range, and
/// scrolled moves what scrolls: the whole client area, or the
/// content's lines in its panel.
#[test]
fn a_too_high_task_dialog_moves_what_scrolls() {
    let (ctx, mut p) = program(8);
    let radios: Vec<(u32, Vec<u16>)> = (0..40).map(|k| (200 + k, units(&format!("R{k}")))).collect();
    let dialog = open(&ctx, &mut p, Config { main: units("The main instruction"), radios, ..Config::default() });
    let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
    let scroll = task.plan.scroll.unwrap();
    let (style, client_h) = {
        let shared = ctx.shared.borrow();
        let bar = shared.gui.window(task.scroll_bar).unwrap();
        let window = shared.gui.window(dialog).unwrap();
        let (_, t, _, b) = user::nc_insets_for(window.style, window.ex_style, false);
        assert_eq!(window.height - t - b, 768 - user::TASKBAR_HEIGHT - t - b, "the dialog as high as the work area");
        assert_eq!((bar.class.as_str(), bar.scroll[0]), ("ScrollBar", (0, scroll.total - 1, 0, scroll.page as u32)));
        (user::full_style(bar), window.height - t - b)
    };
    assert_eq!((style, scroll.page, scroll.content), (0x5000_0001, client_h, false));
    let top = |ctx: &ApiContext, hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| w.y).unwrap();
    let first = with_task(&ctx, dialog, |t| t.radios[0].1).unwrap();
    let before = top(&ctx, first);
    // SB_LINEDOWN from the bar: all 10 higher; the bar kept.
    user::send(&ctx, &mut p, dialog, WM_VSCROLL, 1, task.scroll_bar);
    let (bar, first) = with_task(&ctx, dialog, |t| (t.scroll_bar, t.radios[0].1)).unwrap();
    assert_eq!((bar, top(&ctx, first), with_task(&ctx, dialog, |t| t.scroll).unwrap()), (task.scroll_bar, before - 10, 10));
    assert_eq!(ctx.shared.borrow().gui.window(bar).unwrap().scroll[0].2, 10);
    // SB_THUMBTRACK waits for SB_THUMBPOSITION.
    user::send(&ctx, &mut p, dialog, WM_VSCROLL, 5 | (100 << 16), bar);
    assert_eq!(with_task(&ctx, dialog, |t| t.scroll).unwrap(), 10);
    user::send(&ctx, &mut p, dialog, WM_VSCROLL, 4 | (100 << 16), bar);
    assert_eq!(with_task(&ctx, dialog, |t| t.scroll).unwrap(), 100);

    // Content that scrolls in its panel: the lines above it gone.
    let content = units(&(0..80).map(|k| format!("line {k}")).collect::<Vec<_>>().join("\n"));
    let dialog = open(&ctx, &mut p, Config { main: units("The main instruction"), content, ..Config::default() });
    let task = with_task(&ctx, dialog, |t| t.clone()).unwrap();
    let scroll = task.plan.scroll.unwrap();
    assert!(scroll.content);
    let text = |ctx: &ApiContext| {
        let element = with_task(ctx, dialog, |t| t.elements[0]).unwrap();
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(element).unwrap();
        (window.title.split('\n').next().unwrap().to_string(), window.y, window.height)
    };
    let (_, y, height) = text(&ctx);
    assert_eq!(height, scroll.page, "the content as high as its panel");
    let line = task.plan.content.unwrap().height() / 80;
    user::send(&ctx, &mut p, dialog, WM_VSCROLL, 4 | ((line as u32 * 3) << 16), task.scroll_bar);
    assert_eq!(text(&ctx), ("line 3".to_string(), y, scroll.page));
    user::send(&ctx, &mut p, dialog, WM_VSCROLL, 1, task.scroll_bar);
    assert_eq!(text(&ctx), ("line 3".to_string(), y - 10, scroll.page + 10), "a line cut above the panel");
}
