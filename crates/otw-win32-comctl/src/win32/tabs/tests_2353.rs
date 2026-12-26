//! #2353: the tab control against what Windows printed of it
//! (`scripts/windows-oracle/tab2353.c`, run 51931498941, kept as
//! `testdata/tab2353-windows.txt`; Windows Server 2022 and 2025, x86 and
//! x64, comctl32 versions 5 and 6 printed these lines alike): which
//! rows a TCS_MULTILINE control's tabs go in, a row of buttons scrolled
//! by the selection, TCS_FIXEDWIDTH buttons without an up-down, what a
//! stretched tab shows, WM_GETFONT, an owner-drawn tab's rectangle at
//! the bottom, where a label's line is.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::tests_2222::{control, insert, rows_line, Host};
use super::*;

const ORACLE: &str = include_str!("../testdata/tab2353-windows.txt");
const IMAGES: u32 = 0x00A1_0001;
const STYLE: u32 = 0x5401_0000;
const NAMES_A: [&str; 12] = ["One", "Second tab", "Three", "A much longer fourth", "5", "Sixth", "Seven of them", "Eight", "Ninth tab here", "Ten", "Eleven", "Twelve tabs"];
const NAMES: [&str; 9] = ["General", "Advanced settings", "Images", "Four", "Five", "Six", "Seven", "Eight", "Nine"];

/// The lines of the probe's section `name`.
fn section(name: &str) -> Vec<&'static str> {
    ORACLE.lines().skip_while(|line| line.strip_suffix(':') != Some(name)).skip(1).take_while(|line| line.starts_with(' ')).collect()
}

/// tab2353's `rows_line`: tab2222's and where the up-down is (-1: none
/// shown).
fn line_of(ctx: &ApiContext, host: &mut Host, tabs: u32, what: &str) -> String {
    let updown = ctx.shared.borrow().gui.windows.iter().find(|w| w.parent == tabs && w.visible).map(|w| w.hwnd);
    let at = updown.map_or(-1, |updown| user::send(ctx, host, updown, crate::win32::updown::UDM_GETPOS32, 0, 0) as i32);
    format!("{} up-down {at}", rows_line(ctx, host, tabs, what))
}

/// The probe's "hits y N" line: TCM_HITTEST along the row, where the
/// tab or the flags change.
fn hits(ctx: &ApiContext, host: &mut Host, tabs: u32, y: u32, width: u32) -> String {
    let (mut found, mut last) = (Vec::new(), (i32::MIN, 0));
    for x in 0..width {
        let _ = host.write_u32(0x7_2000, x);
        let _ = host.write_u32(0x7_2004, y);
        let now = (user::send(ctx, host, tabs, 0x130D, 0, 0x7_2000) as i32, host.read_u32(0x7_2008).unwrap());
        if now != last {
            found.push(format!("{x}:{},{}", now.0, now.1));
            last = now;
        }
    }
    format!("    hits y {y}: {}", found.join(" "))
}

/// "row fit": sets of tab widths in controls of many widths, how many
/// tabs each row has. The last row takes the tab before it while that
/// leaves 2 free and the row above is wider by more than an eighth of
/// the control; the rows above then take one each when it leaves 2
/// free; the first that takes none ends it.
#[test]
fn the_rows_tabs_go_in_are_windows() {
    let (mut widths, mut set, mut layouts) = (Vec::new(), "", 0);
    for line in section("row fit") {
        let line = line.trim_start();
        if let Some(name) = line.strip_prefix("set ") {
            set = name;
        } else if let Some(list) = line.strip_prefix("widths: ") {
            widths = list.split(' ').map(|w| w.parse::<i32>().unwrap()).collect();
        } else {
            let (client, rows) = line.split_once(": ").unwrap();
            let client: i32 = client.parse().unwrap();
            let ours = rows::laid(&widths, &rows::Shape { start: 2, limit: client - 2, gap: 0, justify: true }).0;
            let ours: Vec<String> = ours.iter().map(|row| row.tabs.len().to_string()).collect();
            assert_eq!(ours.join(" "), rows, "set {set} {client} wide");
            layouts += 1;
        }
    }
    assert_eq!(layouts, 128);
}

/// A section of steps replayed: what OTW's control prints at each.
fn replayed(name: &str, ptr_size: u32, themed: bool) -> Vec<String> {
    let fixed = name.starts_with("fixed");
    let (size, style) = if fixed { ((120, 28), TCS_BUTTONS | TCS_FIXEDWIDTH) } else { ((300, 150), TCS_BUTTONS) };
    let (ctx, mut host, tabs) = control(ptr_size, themed, STYLE | style, size);
    if fixed {
        user::send(&ctx, &mut host, tabs, 0x1329, 0, 50 | 20 << 16);
        for at in 0..6 {
            insert(&ctx, &mut host, tabs, at, &format!("Tab {at}"), None);
        }
    } else {
        for (at, name) in NAMES_A.iter().enumerate() {
            insert(&ctx, &mut host, tabs, at as u32, name, None);
        }
    }
    host.log.clear();
    let (mut out, mut focused) = (Vec::new(), false);
    for line in section(name) {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["notify", ..] | ["focus", "is", "tab"] => continue,
            ["focus", "tab"] => {
                user::set_focus(&ctx, &mut host, tabs);
                focused = true;
                host.log.clear();
                continue;
            }
            ["tab", "key", vk] => {
                out.push(line.to_string());
                let vk = vk.parse().unwrap();
                user::send(&ctx, &mut host, tabs, user::WM_KEYDOWN, vk, 0);
                user::send(&ctx, &mut host, tabs, 0x0101, vk, 0);
                out.append(&mut host.log);
                continue;
            }
            ["tab", "left", "click", x, y] => {
                out.push(line.to_string());
                let at = x.parse::<u32>().unwrap() | y.parse::<u32>().unwrap() << 16;
                user::send(&ctx, &mut host, tabs, WM_LBUTTONDOWN, 1, at);
                user::send(&ctx, &mut host, tabs, WM_LBUTTONUP, 0, at);
                out.append(&mut host.log);
                continue;
            }
            _ => {}
        }
        let (what, _) = line.trim_start().split_once(": count ").unwrap_or_else(|| panic!("{name}: {line}"));
        let number = || what.rsplit(' ').next().unwrap().parse::<u32>().unwrap();
        let count = user::send(&ctx, &mut host, tabs, 0x1304, 0, 0);
        // (The probe gives the focus back to its window before it goes
        // on selecting.)
        if focused && !["with the focus", "right", "space", "end", "home"].contains(&what) && !what.starts_with("clicked") {
            user::set_focus(&ctx, &mut host, 0x100);
            focused = false;
            host.log.clear();
        }
        match what {
            "made" | "six" | "with the focus" | "right" | "space" | "end" | "home" => {}
            // SWP_NOMOVE | SWP_NOZORDER
            "1 wider" | "as before" => {
                user::set_window_pos(&ctx, &mut host, tabs, 0, 0, 0, size.0 + i32::from(what == "1 wider"), size.1, 0x6);
            }
            "one more" => insert(&ctx, &mut host, tabs, count, if fixed { "Tab 6" } else { "New" }, None),
            "one fewer" => assert_eq!(user::send(&ctx, &mut host, tabs, 0x1308, 12, 0), 1),
            "the first deleted" => assert_eq!(user::send(&ctx, &mut host, tabs, 0x1308, 0, 0), 1),
            "the font set" => {
                user::send(&ctx, &mut host, tabs, 0x0030, gdi::STOCK_BASE + 13 * 4, 1);
            }
            "the padding set" => {
                user::send(&ctx, &mut host, tabs, 0x132B, 0, 6 | 3 << 16);
            }
            _ if what.starts_with("selected ") => {
                user::send(&ctx, &mut host, tabs, 0x130C, number(), 0);
            }
            _ if what.starts_with("focus ") => {
                user::send(&ctx, &mut host, tabs, 0x1330, number(), 0);
            }
            _ if what.starts_with("clicked ") => {}
            _ => panic!("{name}: {what}"),
        }
        out.append(&mut host.log);
        out.push(line_of(&ctx, &mut host, tabs, what));
    }
    out
}

/// The lines of `ours` that are not Windows', each with Windows' line.
fn differences(ours: &[String], name: &str) -> Vec<String> {
    let windows: Vec<&str> = section(name).into_iter().filter(|line| !["focus tab", "focus is tab"].contains(&line.trim_start())).collect();
    assert_eq!(ours.len(), windows.len(), "\n{}\n-- Windows --\n{}", ours.join("\n"), windows.join("\n"));
    ours.iter().zip(windows).filter(|(o, w)| o != w).map(|(o, w)| format!("{}\n  Windows: {}", o.trim_start(), w.trim_start())).collect()
}

/// "scrolled buttons": twelve buttons in a control 300 wide. A button
/// selected past the room left of the up-down moves the row left by the
/// first button's width, then the next one's, until it ends inside, so
/// the first button shown is not at 2; a resize, a button put in or
/// taken out put it there, a font or a padding do not; the focus alone
/// and the keys scroll to a button at 2.
#[test]
fn a_row_of_buttons_scrolled_by_the_selection_is_windows() {
    for (ptr_size, themed) in [(4, false), (8, false), (4, true), (8, true)] {
        let ours = replayed("scrolled buttons", ptr_size, themed);
        assert_eq!(differences(&ours, "scrolled buttons"), Vec::<String>::new(), "x{ptr_size} themed {themed}");
    }
}

/// "fixed buttons 120 x 28, 50 wide": TCS_FIXEDWIDTH buttons have no
/// up-down until the control is resized and scroll all the same; the
/// up-down a resize gives keeps its range when a button is put in.
#[test]
fn fixed_width_buttons_scroll_without_an_up_down() {
    for (ptr_size, themed) in [(4, false), (8, true)] {
        let name = "fixed buttons 120 x 28, 50 wide";
        let ours = replayed(name, ptr_size, themed);
        assert_eq!(differences(&ours, name), Vec::<String>::new(), "x{ptr_size} themed {themed}");
    }
}

/// `scroll::picked` alone, with the numbers of the sections not kept:
/// "scrolled flat buttons" (10 apart: button 3 selected leaves button 2
/// at 22) and "fixed buttons 200 x 100" (96 wide, no up-down: button 5
/// selected is itself at 2, and so is button 4 from button 2, which
/// would end at the client area's 200).
#[test]
fn the_row_moves_by_the_buttons_widths() {
    let row = |widths: &[i32], gap: i32| -> Vec<Rect> {
        let mut x = 2;
        widths
            .iter()
            .map(|&w| {
                x += w + gap;
                Rect::new(x - w - gap, 0, x - gap, 24)
            })
            .collect()
    };
    let twelve = [54, 84, 54, 145, 54, 54, 105, 54, 103, 54, 57, 90];
    assert_eq!(scroll::picked(&row(&twelve, 3), 0, 0, 3, 260), (2, 138));
    assert_eq!(scroll::picked(&row(&twelve, 10), 0, 0, 3, 260), (2, 138));
    assert_eq!(row(&twelve, 10)[2].left - 138, 22);
    let six = row(&[96; 6], 3);
    assert_eq!(scroll::picked(&six, 0, 0, 5, 200), (5, 495));
    assert_eq!(scroll::picked(&six, 2, 198, 4, 200), (4, 396));
    // (A button before the first one shown: itself, at 2.)
    assert_eq!(scroll::picked(&six, 4, 396, 1, 200), (1, 99));
}

/// "stretched": a TCS_MULTILINE control's tabs with images, in controls
/// 300 to 304 wide and with nine tabs: where the tabs are and what
/// TCM_HITTEST says along each row. What a tab shows is in the middle
/// of the tab as it was before its row's odd pixels were shared out.
#[test]
fn what_a_stretched_tab_shows_is_in_the_middle_of_its_even_share() {
    let lines = section("stretched");
    for themed in [false, true] {
        let mut made: Option<(ApiContext, Host, u32, u32)> = None;
        let mut blocks = 0;
        for line in &lines {
            let text = line.trim_start();
            if let Some(y) = text.strip_prefix("hits y ") {
                let (ctx, host, tabs, width) = made.as_mut().unwrap();
                let y = y.split(':').next().unwrap().parse().unwrap();
                assert_eq!(hits(ctx, host, *tabs, y, *width), *line, "themed {themed}");
                continue;
            }
            let (what, _) = text.split_once(": count ").unwrap();
            let words: Vec<&str> = what.split(' ').collect();
            let (count, width): (usize, u32) = (words[0].parse().unwrap(), words[2].parse().unwrap());
            let (ctx, mut host, tabs) = control(4, themed, STYLE | TCS_MULTILINE, (width as i32, 150));
            user::send(&ctx, &mut host, tabs, 0x1303, 0, IMAGES);
            for (at, name) in NAMES[..count].iter().enumerate() {
                insert(&ctx, &mut host, tabs, at as u32, name, Some(if at == 1 { -1 } else { at as i32 % 3 }));
            }
            assert_eq!(line_of(&ctx, &mut host, tabs, what), *line, "themed {themed}");
            made = Some((ctx, host, tabs, width));
            blocks += 1;
        }
        assert_eq!(blocks, 6);
    }
}

/// What a WM_DRAWITEM line says of the tab: its state, its index and
/// its rectangle.
fn drawn(line: &str) -> Vec<i32> {
    let words: Vec<&str> = line.split(' ').collect();
    let after = |key: &str, count: usize| -> Vec<i32> {
        let at = words.iter().position(|word| *word == key).unwrap();
        words[at + 1..at + 1 + count].iter().map(|word| word.parse().unwrap()).collect()
    };
    [after("state", 1), after("item", 1), after("rc", 4)].concat()
}

/// "owner draw at the bottom", one row and two: a TCS_BOTTOM tab's
/// WM_DRAWITEM rectangle is 2 less at its sides and at its top, the
/// selected one's 2 more all round and told last.
#[test]
fn an_owner_drawn_tabs_rectangle_at_the_bottom_is_windows() {
    for (name, style, count) in [("owner draw at the bottom", TCS_BOTTOM, 3), ("owner draw multiline at the bottom", TCS_BOTTOM | TCS_MULTILINE, 5)] {
        let lines = section(name);
        let (ctx, mut host, tabs) = control(4, false, STYLE | TCS_OWNERDRAWFIXED | style, (300, 150));
        for (at, name) in NAMES[..count].iter().enumerate() {
            insert(&ctx, &mut host, tabs, at as u32, name, None);
        }
        let mut windows = lines.iter().copied().filter(|line| !line.starts_with("  paint tab"));
        for (what, select) in [("made", None), ("tab 1 selected", Some(1)), ("none selected", Some(-1i32 as u32))] {
            if let Some(select) = select {
                user::send(&ctx, &mut host, tabs, 0x130C, select, 0);
            }
            assert_eq!(line_of(&ctx, &mut host, tabs, what), windows.next().unwrap(), "{name}");
            host.made.clear();
            user::send(&ctx, &mut host, tabs, user::WM_PAINT, 0, 0);
            let ours: Vec<Vec<i32>> = host.made.iter().map(|line| drawn(line)).collect();
            assert_eq!(ours, windows.by_ref().take(count).map(drawn).collect::<Vec<_>>(), "{name}: {what}");
        }
        assert_eq!(windows.next(), None);
    }
    assert_eq!(classic::owner_rect(&Rect::new(65, 127, 196, 148), false, false, true), Rect::new(67, 129, 194, 148));
    assert_eq!(classic::owner_rect(&Rect::new(2, 127, 65, 148), true, false, true), Rect::new(0, 125, 67, 150));
}

/// "fonts": WM_GETFONT of a TCS_MULTILINE control answers 0 until its
/// tabs are asked for (TCM_GETITEMRECT), then the stock System font as
/// a single row's does from the start, also after WM_SETFONT 0.
#[test]
fn a_multiline_control_has_no_font_until_its_tabs_are_asked_for() {
    let lines = section("fonts");
    let mut styles = 0;
    for (name, style) in [("plain", 0), ("multiline", TCS_MULTILINE), ("multiline buttons", TCS_MULTILINE | TCS_BUTTONS), ("ragged right", TCS_MULTILINE | TCS_RAGGEDRIGHT)] {
        let start = lines.iter().position(|line| *line == format!("  fonts {name}:")).unwrap();
        let (ctx, mut host, tabs) = control(4, false, 0x5400_0000 | style, (300, 150));
        for line in lines[start + 1..].iter().take_while(|line| line.starts_with("    ")) {
            let (what, font) = line.trim_start().split_once(": ").unwrap();
            match what {
                "made" | "after the messages" => {}
                "after TCM_GETITEMCOUNT" => assert_eq!(user::send(&ctx, &mut host, tabs, 0x1304, 0, 0), 0),
                "after a tab" => insert(&ctx, &mut host, tabs, 0, "General", None),
                "after TCM_GETITEMRECT" => assert_eq!(user::send(&ctx, &mut host, tabs, 0x130A, 0, 0x7_2000), 1),
                "after WM_SETFONT 0" => {
                    user::send(&ctx, &mut host, tabs, 0x0030, 0, 1);
                }
                _ => panic!("{what}"),
            }
            let ours = match user::send(&ctx, &mut host, tabs, 0x0031, 0, 0) {
                0 => "none",
                font if font == gdi::STOCK_BASE + 13 * 4 => "the stock system font",
                _ => "another",
            };
            assert_eq!(ours, font, "fonts {name}: {what}");
        }
        styles += 1;
    }
    assert_eq!(styles, 4);
}

/// "labels ...": where a label's line is down its tab, with the
/// numbers Windows drew them at (the ink's top less where the same
/// text's is when drawn at 0): one under the middle of a tab, 2 nearer
/// the edge in the selected one, mirrored at the bottom; in the middle
/// of a button less its bottom edge, 1 further down (and right) in the
/// selected one and in one held down.
#[test]
fn a_labels_line_is_where_windows_draws_it() {
    let top = |rect: (i32, i32), line: i32, selected: bool, bottom: bool, button: bool| classic::label_top(&Rect::new(0, rect.0, 50, rect.1), line, selected, bottom, button);
    // Tahoma 8 (13 high), Segoe UI 9 (15), with images, System (16).
    assert_eq!((top((2, 20), 13, false, false, false), top((2, 20), 13, true, false, false)), (5, 3));
    assert_eq!((top((2, 21), 13, false, false, false), top((2, 21), 13, true, false, false)), (6, 4));
    assert_eq!((top((2, 22), 15, false, false, false), top((2, 22), 15, true, false, false)), (5, 3));
    assert_eq!((top((2, 23), 16, false, false, false), top((2, 23), 16, true, false, false)), (5, 3));
    // TCS_BOTTOM.
    assert_eq!((top((128, 148), 15, false, true, false), top((128, 148), 15, true, true, false)), (130, 132));
    assert_eq!((top((130, 148), 13, false, true, false), top((130, 148), 13, true, true, false)), (132, 134));
    // Buttons.
    assert_eq!((top((0, 24), 16, false, false, true), top((0, 24), 16, true, false, true)), (3, 4));
    assert_eq!((top((0, 21), 13, false, false, true), top((0, 21), 13, true, false, true)), (3, 4));
    assert_eq!((top((0, 22), 13, false, false, true), top((0, 22), 13, true, false, true)), (4, 5));
    assert_eq!((top((0, 23), 15, false, false, true), top((0, 23), 15, true, false, true)), (3, 4));
    assert_eq!((classic::pushed(true), classic::pushed(false)), (1, 0));
}
