//! The toolbar and the status bar as the three-way comparison of the
//! common controls found Windows' (#2222), replayed from Windows Server
//! 2025 x64, comctl32 version 5 and 6 (`scripts/windows-oracle/tb2222.c`
//! and `sb2222.c` with `ctl2222.h`, run 51832492557, kept as
//! `testdata/tb2222-windows.txt`, `tb2222v6-windows.txt`,
//! `sb2222-windows.txt` and `sb2222v6-windows.txt`; Server 2022 and x86
//! the same in these lines).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::*;
use super::toolbar_mouse::{NM_CLICK, NM_LDOWN, NM_RCLICK, NM_RELEASEDCAPTURE, TBN_BEGINDRAG, TBN_DELETINGBUTTON, TBN_ENDDRAG};
use super::*;

const TB_V5: &str = include_str!("../testdata/tb2222-windows.txt");
const TB_V6: &str = include_str!("../testdata/tb2222v6-windows.txt");
const SB_V5: &str = include_str!("../testdata/sb2222-windows.txt");
const SB_V6: &str = include_str!("../testdata/sb2222v6-windows.txt");
const TBN_DROPDOWN: u32 = -710i32 as u32;
const NM_DBLCLK: u32 = -3i32 as u32;
const SBN_SIMPLEMODECHANGE: u32 = -880i32 as u32;
const SB: u32 = 0x800;
const SB_ID: u32 = 400;

/// The lines of a section ("plain:") up to the next one.
fn section<'a>(oracle: &'a str, name: &str) -> Vec<&'a str> {
    let start = format!("{name}:");
    oracle.lines().skip_while(|l| *l != start).skip(1).take_while(|l| l.starts_with(' ')).collect()
}

/// The probes' "colours" line: GetSysColor of the colours the controls
/// are drawn in (#2352: the highlight was Server 2022's, d77800).
#[test]
fn the_colours_the_controls_draw_with_are_server_2025s() {
    // COLOR_WINDOW, WINDOWTEXT, HIGHLIGHT, 3DFACE, 3DSHADOW, 3DDKSHADOW,
    // GRAYTEXT, 3DLIGHT and HOTLIGHT, by ctl2222.h's letters.
    let line = [("W", 5), ("T", 8), ("H", 13), ("F", 15), ("S", 16), ("D", 21), ("G", 17), ("L", 22), ("k", 26)]
        .iter()
        .map(|&(letter, index)| format!(" {letter} {:06x}", crate::win32::gfx::rgb_to_colorref(sys_color(index))))
        .collect::<String>();
    for oracle in [TB_V5, TB_V6, SB_V5, SB_V6] {
        assert_eq!(oracle.lines().find(|l| l.starts_with("colours")), Some(format!("colours{line}").as_str()));
    }
}

/// The notifications and commands told after `step` up to the next
/// step, as names: "NM_CLICK 12" (the spec or item), "command 12".
fn told_after(lines: &[&str], step: &str) -> Vec<String> {
    let at = lines.iter().position(|l| *l == step).unwrap_or_else(|| panic!("no {step:?}"));
    lines[at + 1..]
        .iter()
        .take_while(|l| l.starts_with("    "))
        .filter_map(|l| {
            let words: Vec<&str> = l.split_whitespace().collect();
            match words.as_slice() {
                ["notify", _, code, "spec" | "item", spec, ..] => Some(format!("{code} {spec}")),
                ["notify", _, code] => Some(code.to_string()),
                ["command", "from", _, "id", id, ..] => Some(format!("command {id}")),
                _ => None,
            }
        })
        .collect()
}

fn name_of(code: u32) -> &'static str {
    match code {
        NM_CLICK => "NM_CLICK",
        NM_RCLICK => "NM_RCLICK",
        NM_DBLCLK => "NM_DBLCLK",
        NM_LDOWN => "NM_LDOWN",
        NM_RELEASEDCAPTURE => "NM_RELEASEDCAPTURE",
        TBN_BEGINDRAG => "TBN_BEGINDRAG",
        TBN_ENDDRAG => "TBN_ENDDRAG",
        TBN_DROPDOWN => "TBN_DROPDOWN",
        TBN_DELETINGBUTTON => "TBN_DELETINGBUTTON",
        SBN_SIMPLEMODECHANGE => "SBN_SIMPLEMODECHANGE",
        _ => "other",
    }
}

/// What the program was told since the last call, in the same words.
fn told(program: &mut TbProgram) -> Vec<String> {
    core::mem::take(&mut program.told)
        .into_iter()
        .map(|(code, spec, _, _)| match code {
            WM_COMMAND => format!("command {}", spec & 0xFFFF),
            NM_RELEASEDCAPTURE | SBN_SIMPLEMODECHANGE => name_of(code).to_string(),
            _ => format!("{} {}", name_of(code), spec as i32),
        })
        .collect()
}

/// The probe's buttons: ids 10 to 16, 11 disabled, 13 a separator, 14 a
/// check, 15 a drop-down, 16 a whole drop-down; dwData 400 on.
const PROBE_BUTTONS: [(i32, u32, u8, u8, &str, u32); 7] = [
    (0, 10, TBSTATE_ENABLED, 0, "", 400),
    (1, 11, 0, 0, "", 401),
    (2, 12, TBSTATE_ENABLED, 0, "", 402),
    (6, 13, TBSTATE_ENABLED, BTNS_SEP, "", 403),
    (1, 14, TBSTATE_ENABLED, BTNS_CHECK, "", 404),
    (2, 15, TBSTATE_ENABLED, BTNS_DROPDOWN, "", 405),
    (0, 16, TBSTATE_ENABLED, BTNS_WHOLEDROPDOWN, "", 406),
];

fn toolbar(v6: bool) -> (ApiContext, TbProgram) {
    let (ctx, mut program) = hot_toolbar(8, 0, &PROBE_BUTTONS);
    ctx.shared.borrow_mut().uxtheme.themed = v6;
    program.told.clear();
    (ctx, program)
}

/// The probe's "    is" line: TB_ISBUTTONENABLED, CHECKED, PRESSED,
/// HIDDEN, INDETERMINATE and HIGHLIGHTED of ids 10 to 16.
fn is_line(ctx: &ApiContext, program: &mut TbProgram) -> String {
    let mut line = "    is".to_string();
    for id in 10..=16 {
        let answers: Vec<String> = (0x409..=0x40E).map(|msg| (program.send(ctx, msg, id, 0) as i32).to_string()).collect();
        line += &format!(" {id}:{}", answers.join(","));
    }
    line
}

fn point(x: i32, y: i32) -> u32 {
    (x as u32 & 0xFFFF) | ((y as u32) << 16)
}

fn middle(rect: Rect) -> (i32, i32) {
    ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2)
}

#[test]
fn a_toolbars_tb_isbutton_answers_are_its_state_bits_as_on_windows() {
    for (oracle, v6) in [(TB_V5, false), (TB_V6, true)] {
        let lines = section(oracle, "plain");
        let windows: Vec<&str> = lines.iter().copied().filter(|l| l.starts_with("    is ")).collect();
        let (ctx, mut program) = toolbar(v6);
        assert_eq!(is_line(&ctx, &mut program), windows[0], "as made, v6 {v6}");
        for (msg, id) in [(0x402, 14), (0x401, 11), (0x403, 12), (0x405, 15), (0x406, 16)] {
            program.send(&ctx, msg, id, 1);
        }
        assert_eq!(is_line(&ctx, &mut program), windows[1], "TB_CHECKBUTTON .. TB_MARKBUTTON, v6 {v6}");
        for (msg, id) in [(0x402, 14), (0x403, 12), (0x405, 15), (0x406, 16)] {
            program.send(&ctx, msg, id, 0);
        }
        // TB_DELETEBUTTON 2 tells TBN_DELETINGBUTTON of command 12 first,
        // its TBBUTTON with it.
        let deleting = lines.iter().position(|l| l.starts_with("  tb TB_DELETEBUTTON 2 0 -> 1")).unwrap();
        assert_eq!(lines[deleting - 1], "    notify tb TBN_DELETINGBUTTON item 12 rc 0 0 0 0 button id 12 image 2 state 4 style 0 data 402 text 0");
        program.told.clear();
        assert_eq!(program.send(&ctx, 0x416, 2, 0), 1, "TB_DELETEBUTTON");
        assert_eq!(told(&mut program), ["TBN_DELETINGBUTTON 12"]);
        // iItem 12; iBitmap 2, idCommand 12, fsState 4, fsStyle 0, dwData 402; cchText 0.
        assert_eq!(program.deleting, [[12, 2, 12, 4, 0, 402, 0]], "v6 {v6}");
        assert_eq!(program.send(&ctx, 0x404, 10, 1), 1, "TB_HIDEBUTTON");
        let hidden = windows.iter().find(|l| l.contains("12:-1,")).unwrap();
        assert_eq!(is_line(&ctx, &mut program), *hidden, "a hidden button, a deleted one, v6 {v6}");
        // The hidden button has no rectangle: "button 0 (1) id 10 ...
        // rect 0 0 0 0 0", TB_GETITEMRECT failing.
        assert!(lines.contains(&"    button 0 (1) id 10 image 0 state c style 0 rect 0 0 0 0 0"));
        assert_eq!(program.send(&ctx, 0x41D, 0, 0x2_8000), 0, "TB_GETITEMRECT of the hidden button");
        assert_eq!(program.send(&ctx, 0x41D, 1, 0x2_8000), 1);
    }
}

#[test]
fn tb_getstyle_answers_the_toolbars_whole_style_as_on_windows() {
    // "count 7 ... style 50000001": WS_CHILD | WS_VISIBLE and CCS_TOP;
    // 50008801 of a flat one, 50009801 with TBSTYLE_LIST (#2342).
    for (oracle, v6) in [(TB_V5, false), (TB_V6, true)] {
        for (name, given) in [("plain", 0), ("flat", TBSTYLE_FLAT), ("flat list", TBSTYLE_FLAT | TBSTYLE_LIST), ("flat with arrows", TBSTYLE_FLAT)] {
            let windows: Vec<&str> = section(oracle, name).into_iter().filter(|l| l.contains(" count 7 ")).collect();
            assert!(!windows.is_empty(), "{name}");
            let (ctx, mut program) = toolbar(v6);
            // The window as CreateWindowEx makes it: OTW keeps WS_VISIBLE
            // apart from the style (#2303: TB_GETSTYLE answered the style
            // without it, 40000001).
            let window = |ctx: &ApiContext, visible: bool| {
                let mut shared = ctx.shared.borrow_mut();
                let window = shared.gui.window_mut(TB_HWND).unwrap();
                (window.style, window.visible) = (0x4000_0000 | CCS_TOP | given, visible);
            };
            window(&ctx, true);
            program.send(&ctx, user::WM_NCCREATE, 0, 0);
            let style = format!(" style {:08x} ", program.send(&ctx, 0x439, 0, 0));
            assert!(windows.iter().all(|l| l.contains(&style)), "{name}, v6 {v6}: {style}, not {windows:?}");
            assert_eq!(ctx.shared.borrow().gui.window(TB_HWND).map(user::full_style), Some(0x5000_0001 | given), "GetWindowLong(GWL_STYLE)'s");
            window(&ctx, false);
            assert_eq!(style, format!(" style {:08x} ", program.send(&ctx, 0x439, 0, 0)), "{name}: hidden, the same");
        }
    }
}

#[test]
fn a_toolbar_tells_its_parent_of_the_mouse_buttons_as_on_windows() {
    for (oracle, v6) in [(TB_V5, false), (TB_V6, true)] {
        let lines = section(oracle, "plain");
        let (ctx, mut program) = toolbar(v6);
        program.send(&ctx, 0x401, 11, 1);
        let (x, y) = middle(program.rect_of(&ctx, 2));
        let step = |what: &str| -> String {
            let found = lines.iter().find(|l| l.starts_with(&format!("  tb {what} "))).unwrap_or_else(|| panic!("no {what}"));
            found.to_string()
        };
        let expect = |what: &str| told_after(&lines, &step(what));
        assert_eq!(expect("left down"), ["TBN_BEGINDRAG 12", "NM_LDOWN 12"], "v6 {v6}");
        assert_eq!(expect("left up"), ["NM_RELEASEDCAPTURE", "TBN_ENDDRAG 12", "command 12", "NM_CLICK 12"], "v6 {v6}");
        program.send(&ctx, 0x0201, 1, point(x, y));
        assert_eq!(told(&mut program), expect("left down"), "the left button down, v6 {v6}");
        program.send(&ctx, 0x0202, 0, point(x, y));
        assert_eq!(told(&mut program), expect("left up"), "and up, v6 {v6}");
        program.send(&ctx, 0x0204, 2, point(x, y));
        assert_eq!(told(&mut program), expect("right down"), "the right button down, v6 {v6}");
        program.send(&ctx, 0x0205, 0, point(x, y));
        assert_eq!(told(&mut program), expect("right up"), "and up, v6 {v6}");
        // Off the buttons: NM_LDOWN and NM_CLICK with -1.
        let off = lines.iter().position(|l| l.starts_with("  tb left down and up off the buttons")).unwrap();
        let windows: Vec<String> = told_after(&lines, lines[off]);
        assert_eq!(windows, ["NM_LDOWN -1", "NM_CLICK -1"]);
        program.send(&ctx, 0x0201, 1, point(560, 5));
        program.send(&ctx, 0x0202, 0, point(560, 5));
        assert_eq!(told(&mut program), windows, "off the buttons, v6 {v6}");
        // A drop-down: TBN_DROPDOWN, NM_LDOWN, NM_CLICK of its command.
        let windows: Vec<String> = told_after(&lines, &step("left click 212"));
        assert_eq!(windows, ["TBN_DROPDOWN 15", "NM_LDOWN 15", "NM_CLICK 15"]);
        let (x, y) = middle(program.rect_of(&ctx, 5));
        program.send(&ctx, 0x0201, 1, point(x, y));
        program.send(&ctx, 0x0202, 0, point(x, y));
        assert_eq!(told(&mut program), windows, "a drop-down, v6 {v6}");
    }
}

/// A status bar 584 x 22 in the program's window.
fn status_bar(v6: bool) -> (ApiContext, TbProgram) {
    let (ctx, mut program) = toolbar(v6);
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow {
        hwnd: SB,
        parent: TB_PARENT,
        id: SB_ID,
        class: "msctls_statusbar32".into(),
        style: 0x5000_0000,
        width: 584,
        height: 22,
        visible: true,
        ..Default::default()
    });
    program.told.clear();
    (ctx, program)
}

#[test]
fn a_status_bar_has_one_part_to_its_right_edge_before_sb_setparts_as_on_windows() {
    for oracle in [SB_V5, SB_V6] {
        assert!(section(oracle, "grip").contains(&"    parts 1: -1 borders 0 2 2 simple 0"));
    }
    let (ctx, mut program) = status_bar(false);
    let _ = program.write_u32(0x2_8000, 77);
    assert_eq!(status_proc(&ctx, &mut program, SB, 0x406, 4, 0x2_8000), 1, "SB_GETPARTS");
    assert_eq!(program.read_u32(0x2_8000), Some(u32::MAX));
}

#[test]
fn sb_simple_answers_0_and_tells_a_change_and_sb_getrect_fails_in_simple_mode_as_on_windows() {
    for (oracle, v6) in [(SB_V5, false), (SB_V6, true)] {
        let lines = section(oracle, "grip");
        let (ctx, mut program) = status_bar(v6);
        let mut seen = 0;
        for (n, line) in lines.iter().enumerate() {
            let Some(rest) = line.strip_prefix("  sb SB_SIMPLE ") else { continue };
            let words: Vec<&str> = rest.split_whitespace().collect();
            let simple: u32 = words[0].parse().unwrap();
            let notified = lines[n - 1] == "    notify sb SBN_SIMPLEMODECHANGE";
            assert_eq!(status_proc(&ctx, &mut program, SB, 0x409, simple, 0), words[3].parse::<u32>().unwrap(), "{line}");
            let expected: Vec<String> = if notified { vec!["SBN_SIMPLEMODECHANGE".into()] } else { vec![] };
            assert_eq!(told(&mut program), expected, "line {n}: {line}, v6 {v6}");
            if simple != 0 {
                // "part 0 rect 0 0 0 0 0": SB_GETRECT fails.
                assert_eq!(status_proc(&ctx, &mut program, SB, 0x40A, 0, 0x2_8000), 0);
            }
            seen += 1;
        }
        assert_eq!(seen, 6, "v6 {v6}");
        assert!(lines.contains(&"    part 0 rect 0 0 0 0 0 length 11 type 0 text 11 0 \"Simple text\""));
    }
}

#[test]
fn a_status_bar_tells_its_parent_of_clicks_with_the_part_as_on_windows() {
    for (oracle, v6) in [(SB_V5, false), (SB_V6, true)] {
        let lines = section(oracle, "grip");
        let (ctx, mut program) = status_bar(v6);
        for (i, edge) in [100u32, 200, u32::MAX].iter().enumerate() {
            let _ = program.write_u32(0x2_8000 + i as u32 * 4, *edge);
        }
        assert_eq!(status_proc(&ctx, &mut program, SB, 0x404, 3, 0x2_8000), 1, "SB_SETPARTS");
        program.told.clear();
        for (step, msg, x) in [("  sb double click 250 10", 0x0203, 250), ("  sb left down 60 10", 0x0201, 60), ("  sb left up 60 10", 0x0202, 60), ("  sb right down 160 10", 0x0204, 160), ("  sb right up 160 10", 0x0205, 160)] {
            let windows: Vec<String> = lines[lines.iter().position(|l| *l == step).unwrap() + 1..]
                .iter()
                .take_while(|l| l.starts_with("    "))
                .filter_map(|l| l.strip_prefix("    notify sb "))
                .map(|l| {
                    let words: Vec<&str> = l.split_whitespace().collect();
                    assert_eq!(&words[3..6], ["pt", &x.to_string(), "10"], "{l}");
                    format!("{} {}", words[0], words[2])
                })
                .collect();
            status_proc(&ctx, &mut program, SB, msg, 0, point(x, 10));
            let seen = core::mem::take(&mut program.told);
            assert!(seen.iter().all(|(_, _, px, py)| (*px, *py) == (x, 10)), "{step}");
            program.told = seen;
            assert_eq!(told(&mut program), windows, "{step}, v6 {v6}");
        }
    }
}
