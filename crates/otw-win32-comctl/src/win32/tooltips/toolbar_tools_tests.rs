//! The tools of a toolbar's own tooltip and the flag that says a tool is
//! asked in UTF-16, replayed from Windows (#1229).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::{PARENT, Program, TEXT, TI, info, program};

const V2_SIZE: u32 = 44;
const TB_BUTTONSTRUCTSIZE: u32 = 0x41E;
const TB_ADDSTRINGW: u32 = 0x44D;
const TB_ADDBUTTONSW: u32 = 0x444;
const TB_INSERTBUTTONW: u32 = 0x443;
const TB_DELETEBUTTON: u32 = 0x416;
const BUTTONS: u32 = 0x2_4000;
const V5: &str = include_str!("../testdata/tip1229-windows.txt");
const V6: &str = include_str!("../testdata/tip1229v6-windows.txt");

/// A TBSTYLE_TOOLTIPS toolbar as tip1229.c makes it.
fn toolbar(ctx: &ApiContext, p: &mut Program) -> u32 {
    let style = 0x5000_0000 | 0x4 | 0x8 | 0x40 | TBSTYLE_TOOLTIPS;
    let params = user::CreateParams { class: "ToolbarWindow32".into(), style, parent: PARENT, width: 700, height: 90, ..Default::default() };
    let bar = user::create_window(ctx, p, params);
    assert_ne!(bar, 0);
    user::send(ctx, p, bar, TB_BUTTONSTRUCTSIZE, 20, 0);
    bar
}

/// Buttons (command) labelled, added (or inserted at `insert`).
fn buttons(ctx: &ApiContext, p: &mut Program, bar: u32, commands: &[u32], insert: Option<u32>) {
    for (i, &command) in commands.iter().enumerate() {
        let label = TEXT + 0x100 + 0x40 * i as u32;
        unicode::write_wide(p, label, &"Label".encode_utf16().collect::<Vec<_>>(), true);
        let at = BUTTONS + 20 * i as u32;
        for (offset, value) in [(0, 0), (4, command), (8, 0x04), (12, 0), (16, label)] {
            let _ = p.write_u32(at + offset, value);
        }
    }
    match insert {
        Some(index) => user::send(ctx, p, bar, TB_INSERTBUTTONW, index, BUTTONS),
        None => user::send(ctx, p, bar, TB_ADDBUTTONSW, commands.len() as u32, BUTTONS),
    };
}

/// Each tool's id ("toolbar" for the toolbar's) and flags, as tip1229.c
/// prints them.
fn tool_list(ctx: &ApiContext, p: &mut Program, tip: u32, bar: u32) -> String {
    let count = user::send(ctx, p, tip, TTM_GETTOOLCOUNT, 0, 0);
    let mut line = String::new();
    for i in 0..count {
        info(p, V2_SIZE, 0, 0, 0, Rect::default(), 0, 0);
        assert_eq!(user::send(ctx, p, tip, TTM_ENUMTOOLSW, i, TI), 1);
        let view = View::new(p, &TOOLINFO, TI);
        let (flags, id) = (view.get32(p, TI_FLAGS), view.get(p, TI_ID));
        let id = if id == u64::from(bar) { "toolbar".to_string() } else { id.to_string() };
        line += &format!(" {id} {flags:x}");
    }
    line
}

/// The line after the one starting with `header`.
fn after<'a>(oracle: &'a str, header: &str) -> &'a str {
    let mut lines = oracle.lines();
    lines.by_ref().find(|l| l.starts_with(header)).unwrap_or_else(|| panic!("no {header:?}"));
    lines.next().unwrap()
}

fn line_of<'a>(oracle: &'a str, start: &str) -> &'a str {
    oracle.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no {start:?}"))
}

fn session(themed: bool) -> (ApiContext, Program) {
    let (ctx, p) = program(4, true);
    ctx.shared.borrow_mut().uxtheme.themed = themed;
    (ctx, p)
}

/// #1229 (`scripts/windows-oracle/tip1229.c`, run 50876821485, kept as
/// `testdata/tip1229-windows.txt` and `tip1229v6-windows.txt`, Server
/// 2025; 2022 the same here): a toolbar's tooltip, made by
/// TB_GETTOOLTIPS, has a tool for the toolbar itself first (TTF_IDISHWND
/// | 0x40, version 6 with TTF_SUBCLASS and TTF_ABSOLUTE too: 41 and d1),
/// then one for each button there is, in their order, flags 0x40; a
/// button added later gets its tool at once, version 6's with
/// TTF_SUBCLASS (50), those of one TB_ADDBUTTONS last first. (The image
/// list and TB_ADDSTRING change nothing there.)
#[test]
fn a_toolbars_tooltip_has_a_tool_for_itself_then_one_for_each_button() {
    for (oracle, themed) in [(V5, false), (V6, true)] {
        for (order, first) in [("TB_GETTOOLTIPS first", true), ("buttons, then TB_GETTOOLTIPS", false), ("TB_BUTTONSTRUCTSIZE, image list, TB_ADDSTRING, buttons, then TB_GETTOOLTIPS", false), ("TB_GETTOOLTIPS, then image list and buttons", true)] {
            let (ctx, mut p) = session(themed);
            let bar = toolbar(&ctx, &mut p);
            let mut tip = if first { user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0) } else { 0 };
            if order.contains("TB_ADDSTRING") {
                unicode::write_wide(&mut p, TEXT, &"Numbered\0\0".encode_utf16().collect::<Vec<_>>(), false);
                user::send(&ctx, &mut p, bar, TB_ADDSTRINGW, 0, TEXT);
            }
            if order != "TB_GETTOOLTIPS first" {
                buttons(&ctx, &mut p, bar, &[1, 2], None);
            }
            if tip == 0 {
                tip = user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0);
            }
            assert_ne!(tip, 0);
            assert_eq!(format!("   {}", tool_list(&ctx, &mut p, tip, bar)), after(oracle, &format!("{order}:")), "themed {themed}: {order}");
        }
    }
}

/// #1229 (as above, "TB_ADDBUTTONSW 3" on): tools of buttons added once
/// the tooltip is there go at the end, after the program's own; a
/// deleted button's tool's place is taken by the last tool.
#[test]
fn a_toolbars_buttons_added_and_deleted_change_its_tools_at_once() {
    for (oracle, themed) in [(V5, false), (V6, true)] {
        let (ctx, mut p) = session(themed);
        let bar = toolbar(&ctx, &mut p);
        buttons(&ctx, &mut p, bar, &[1, 2], None);
        let tip = user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0);
        info(&mut p, V2_SIZE, 0, PARENT, 50, Rect::new(500, 0, 505, 5), u64::from(u32::MAX), 7);
        assert_eq!(user::send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI), 1);
        for step in ["TB_ADDBUTTONSW 3", "TB_ADDBUTTONSW 4", "TB_INSERTBUTTONW 0 id 5", "TB_ADDBUTTONSW 6 and 7", "TB_DELETEBUTTON 1"] {
            match step {
                "TB_ADDBUTTONSW 3" => buttons(&ctx, &mut p, bar, &[3], None),
                "TB_ADDBUTTONSW 4" => buttons(&ctx, &mut p, bar, &[4], None),
                "TB_INSERTBUTTONW 0 id 5" => buttons(&ctx, &mut p, bar, &[5], Some(0)),
                "TB_ADDBUTTONSW 6 and 7" => buttons(&ctx, &mut p, bar, &[6, 7], None),
                _ => assert_eq!(user::send(&ctx, &mut p, bar, TB_DELETEBUTTON, 1, 0), 1),
            }
            let got = format!("  {step}:{}", tool_list(&ctx, &mut p, tip, bar));
            assert_eq!(got, line_of(oracle, &format!("  {step}:")), "themed {themed}");
        }
    }
}

/// tip1229.c's "ANSI and Unicode" tools: (TTM_ADDTOOLA?, the window
/// answers NFR_ANSI?, flags given, id).
const ADDS: [(bool, bool, u32, u64); 6] = [(true, false, 0, 70), (false, true, 0, 71), (true, true, 0, 72), (true, false, 0x40, 73), (false, false, 0, 74), (false, true, 0x40, 75)];

/// Each tool's id, flags and the TTN_GETDISPINFO TTM_GETTEXTW sent it,
/// as `tool N: flags F, W|A`.
fn asked(ctx: &ApiContext, p: &mut Program, tip: u32) -> Vec<String> {
    let count = user::send(ctx, p, tip, TTM_GETTOOLCOUNT, 0, 0);
    (0..count)
        .map(|i| {
            info(p, V2_SIZE, 0, 0, 0, Rect::default(), 0, 0);
            user::send(ctx, p, tip, TTM_ENUMTOOLSW, i, TI);
            let view = View::new(p, &TOOLINFO, TI);
            let (flags, id) = (view.get32(p, TI_FLAGS), view.get(p, TI_ID));
            p.seen.clear();
            info(p, V2_SIZE, 0, PARENT, id, Rect::default(), u64::from(super::test_support::BUF), 0);
            user::send(ctx, p, tip, TTM_GETTEXTW, 100, TI);
            let code = match p.codes().as_slice() {
                [TTN_GETDISPINFOW] => "W",
                [TTN_GETDISPINFOA] => "A",
                other => panic!("{other:?}"),
            };
            format!("id {id}: flags {flags:x}, {code}")
        })
        .collect()
}

/// The same from the kept lines of the section after `header`.
fn kept(oracle: &str, header: &str) -> Vec<String> {
    let mut lines = oracle.lines().skip_while(|l| !l.starts_with(header));
    lines.next();
    lines
        .take_while(|l| l.starts_with("    tool "))
        .map(|l| {
            let flags = l.split("; flags ").nth(1).unwrap().split(',').next().unwrap();
            let id = l.split(", id ").nth(1).unwrap().split(',').next().unwrap();
            let code = if l.contains("TTN_GETDISPINFOW") { "W" } else { "A" };
            format!("id {id}: flags {flags}, {code}")
        })
        .collect()
}

/// #1229 (tip1229.c, the program's own tooltip, versions 5 and 6 alike):
/// flags 0x40 is the tooltip's mark of a tool it asks with
/// TTN_GETDISPINFOW. TTM_ADDTOOLA and W alike set it when the window
/// answers WM_NOTIFYFORMAT NFR_UNICODE and do not ask when it is given
/// (an ANSI window then gets W); TTM_SETTOOLINFO's flags replace it
/// unasked (0: A to a Unicode window). TTM_DELTOOL puts the last tool in
/// the place of the one gone.
#[test]
fn flag_0x40_says_the_tool_is_asked_in_utf16() {
    for (oracle, themed) in [(V5, false), (V6, true)] {
        let (ctx, mut p) = session(themed);
        let tip = super::test_support::create_tip(&ctx, &mut p, 0);
        for (ansi_add, ansi_window, flags, id) in ADDS {
            p.format = if ansi_window { 1 } else { 2 };
            p.format_asked = 0;
            info(&mut p, V2_SIZE, flags, PARENT, id, Rect::default(), u64::from(u32::MAX), 0);
            assert_eq!(user::send(&ctx, &mut p, tip, if ansi_add { TTM_ADDTOOLA } else { TTM_ADDTOOLW }, 0, TI), 1);
            // "TTM_ADDTOOLW flags 40 on ansi window id 75 -> 1": not asked.
            assert_eq!(p.format_asked, u32::from(flags == 0), "id {id}");
        }
        assert_eq!(asked(&ctx, &mut p, tip), kept(oracle, "  ANSI and Unicode:"), "themed {themed}");

        p.format_asked = 0;
        for (id, flags, wide) in [(74, 0, true), (70, 0, false), (71, 0x40, true)] {
            info(&mut p, V2_SIZE, flags, PARENT, id, Rect::default(), u64::from(u32::MAX), 0);
            user::send(&ctx, &mut p, tip, if wide { TTM_SETTOOLINFOW } else { TTM_SETTOOLINFOA }, 0, TI);
        }
        assert_eq!(p.format_asked, 0);
        assert_eq!(asked(&ctx, &mut p, tip), kept(oracle, "  TTM_SETTOOLINFOW flags 0 on 74"), "themed {themed}");

        info(&mut p, V2_SIZE, 0, PARENT, 71, Rect::default(), 0, 0);
        user::send(&ctx, &mut p, tip, TTM_DELTOOLW, 0, TI);
        let count = user::send(&ctx, &mut p, tip, TTM_GETTOOLCOUNT, 0, 0);
        let mut ids = String::from("  TTM_DELTOOLW 71:");
        for i in 0..count {
            info(&mut p, V2_SIZE, 0, 0, 0, Rect::default(), 0, 0);
            user::send(&ctx, &mut p, tip, TTM_ENUMTOOLSW, i, TI);
            let view = View::new(&mut p, &TOOLINFO, TI);
            ids += &format!(" {}", view.get(&mut p, TI_ID));
        }
        assert_eq!(ids, line_of(oracle, "  TTM_DELTOOLW 71:"));
    }
}

/// Each tool's id and rect as tip1266.c prints them: ` tool ID (l, t, r, b)`.
fn tool_rects(ctx: &ApiContext, p: &mut Program, tip: u32, bar: u32) -> String {
    let count = user::send(ctx, p, tip, TTM_GETTOOLCOUNT, 0, 0);
    let mut line = String::new();
    for i in 0..count {
        info(p, V2_SIZE, 0, 0, 0, Rect::default(), 0, 0);
        assert_eq!(user::send(ctx, p, tip, TTM_ENUMTOOLSW, i, TI), 1);
        let view = View::new(p, &TOOLINFO, TI);
        let id = view.get(p, TI_ID);
        let id = if id == u64::from(bar) { "toolbar".to_string() } else { id.to_string() };
        let at = view.at(TI_RECT);
        let r: Vec<i32> = (0..4).map(|k| p.read_u32(at + 4 * k).unwrap() as i32).collect();
        line += &format!(" tool {id} ({}, {}, {}, {})", r[0], r[1], r[2], r[3]);
    }
    line
}

/// #1229's kept lines read again for the rects (tip1229.c, run
/// 50876821485, Server 2025): a toolbar whose tooltip is asked for
/// first gives the tools of the buttons added after it an empty rect,
/// and neither deleting a button nor resizing the toolbar gives them
/// one: nothing painted it (#1266 says when they get one).
#[test]
fn a_toolbars_button_tools_have_no_rect_until_it_paints() {
    for (oracle, themed) in [(V5, false), (V6, true)] {
        for list in [false, true] {
            let header = if list { "TBSTYLE_LIST: created;" } else { "not TBSTYLE_LIST: created;" };
            let section: Vec<&str> = oracle.lines().skip_while(|l| !l.starts_with(header)).skip(1).take_while(|l| l.starts_with("  ")).collect();
            let (ctx, mut p) = session(themed);
            let style = 0x5000_0000 | 0x4 | 0x8 | 0x40 | TBSTYLE_TOOLTIPS | if list { TBSTYLE_LIST } else { 0 };
            let params = user::CreateParams { class: "ToolbarWindow32".into(), style, parent: PARENT, x: 10, y: 150, width: 700, height: 90, ..Default::default() };
            let bar = user::create_window(&ctx, &mut p, params);
            let tip = user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0);
            user::send(&ctx, &mut p, bar, TB_BUTTONSTRUCTSIZE, 20, 0);
            let mut checked = 0;
            for (step, title) in [(0, "  made:"), (1, "  two buttons, a separator, a button:"), (2, "  the first deleted:"), (3, "  resized:")] {
                match step {
                    1 => {
                        // One, Two, a separator, Nine (I_IMAGENONE, BTNS_SHOWTEXT).
                        for (i, (command, sep)) in [(1, false), (2, false), (0, true), (9, false)].into_iter().enumerate() {
                            let label = TEXT + 0x100 + 0x40 * i as u32;
                            unicode::write_wide(&mut p, label, &"Label".encode_utf16().collect::<Vec<_>>(), true);
                            let at = BUTTONS + 20 * i as u32;
                            let (image, state_style, string) = if sep { (0, 0x0100, 0) } else { (u32::MAX - 1, 0x4004, label) };
                            for (offset, value) in [(0, image), (4, command), (8, state_style), (12, 0), (16, string)] {
                                let _ = p.write_u32(at + offset, value);
                            }
                        }
                        user::send(&ctx, &mut p, bar, TB_ADDBUTTONSW, 4, BUTTONS);
                    }
                    2 => assert_eq!(user::send(&ctx, &mut p, bar, TB_DELETEBUTTON, 0, 0), 1),
                    3 => {
                        user::send(&ctx, &mut p, bar, 0x421, 0, 0);
                        user::set_window_pos(&ctx, &mut p, bar, 0, 0, 0, 300, 50, 0x2 | 0x4);
                    }
                    _ => {}
                }
                // "    tool 1: 1; flags 40, hwnd toolbar, id 9, rect (0, 0, 0, 0), ...".
                let want: String = section
                    .iter()
                    .skip_while(|l| !l.starts_with(title))
                    .skip(1)
                    .take_while(|l| l.starts_with("    tool "))
                    .map(|l| format!(" tool {} ({})", l.split(", id ").nth(1).unwrap().split(',').next().unwrap(), l.split("rect (").nth(1).unwrap().split(')').next().unwrap()))
                    .collect();
                assert!(!want.is_empty(), "{title}");
                assert_eq!(tool_rects(&ctx, &mut p, tip, bar), want, "themed {themed}, list {list}: {title}");
                checked += 1;
            }
            assert_eq!(checked, 4);
        }
    }
}

const PART2_V5: &str = include_str!("../testdata/tip1266-windows.txt");
const PART2_V6: &str = include_str!("../testdata/tip1266v6-windows.txt");

/// #1266 (`scripts/windows-oracle/tip1266.c`, run 50884667387, kept as
/// `testdata/tip1266-windows.txt` and `tip1266v6-windows.txt`, Server
/// 2025; Server 2022 the same but for what was in memory in version 5's
/// rects): a toolbar's button tools are added with an empty rect and get
/// the buttons' rects when the toolbar lays its buttons out at its next
/// paint (TTM_NEWTOOLRECTW for every button, a hidden one's empty), or
/// at once when its tooltip is made with buttons there. Adding,
/// deleting, TB_AUTOSIZE and TB_SETBUTTONSIZE change no rect before
/// the paint. Every "tools:" line of part 2 is compared.
#[test]
fn a_toolbar_tells_its_tooltip_where_its_buttons_are_when_it_paints() {
    for (oracle, themed) in [(PART2_V5, false), (PART2_V6, true)] {
        let mut checked = 0;
        for part in ["part 2, TB_GETTOOLTIPS first:", "part 2, buttons first:"] {
            let (ctx, mut p) = session(themed);
            let (mut bar, mut tip) = (0, 0);
            for line in oracle.lines().skip_while(|l| *l != part).skip(1).take_while(|l| l.starts_with("  ")) {
                let Some(step) = line.strip_prefix("  ").filter(|s| !s.starts_with(' ')) else { continue };
                if let Some(want) = step.strip_prefix("tools:") {
                    assert_eq!(tool_rects(&ctx, &mut p, tip, bar), want, "themed {themed}: {part} {checked}");
                    checked += 1;
                    continue;
                }
                match step {
                    "create" => {
                        let style = 0x5000_0000 | 0x4 | 0x8 | 0x40 | TBSTYLE_TOOLTIPS;
                        let params = user::CreateParams { class: "ToolbarWindow32".into(), style, parent: PARENT, x: 10, y: 150, width: 500, height: 40, ..Default::default() };
                        bar = user::create_window(&ctx, &mut p, params);
                        user::send(&ctx, &mut p, bar, TB_BUTTONSTRUCTSIZE, 20, 0);
                    }
                    "TB_GETTOOLTIPS" => tip = user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0),
                    "TB_ADDBUTTONSW 201, 202" | "TB_ADDBUTTONSW 203" => {
                        let commands: &[u32] = if step.ends_with("203") { &[203] } else { &[201, 202] };
                        for (i, &command) in commands.iter().enumerate() {
                            let at = BUTTONS + 20 * i as u32;
                            for (offset, value) in [(0, 0), (4, command), (8, 0x04), (12, 0), (16, u32::MAX)] {
                                let _ = p.write_u32(at + offset, value);
                            }
                        }
                        user::send(&ctx, &mut p, bar, TB_ADDBUTTONSW, commands.len() as u32, BUTTONS);
                    }
                    "TB_AUTOSIZE" => {
                        user::send(&ctx, &mut p, bar, 0x421, 0, 0);
                    }
                    "UpdateWindow" | "messages pumped" => user::update_window(&ctx, &mut p, bar),
                    "TB_SETBUTTONSIZE 40x30, TB_AUTOSIZE" => {
                        user::send(&ctx, &mut p, bar, 0x41F, 0, 40 | (30 << 16));
                        user::send(&ctx, &mut p, bar, 0x421, 0, 0);
                    }
                    "TB_DELETEBUTTON 0" => assert_eq!(user::send(&ctx, &mut p, bar, TB_DELETEBUTTON, 0, 0), 1),
                    "TB_HIDEBUTTON 202" => assert_eq!(user::send(&ctx, &mut p, bar, 0x404, 202, 1), 1),
                    other => panic!("{other:?}"),
                }
            }
        }
        assert_eq!(checked, 25, "themed {themed}");
    }
}
