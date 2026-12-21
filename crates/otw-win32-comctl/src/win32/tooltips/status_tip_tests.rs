//! A status bar's own tooltip (SBT_TOOLTIPS), replayed from Windows
//! (#1267; `scripts/windows-oracle/sb1267.c`, run 50888810708, kept as
//! `testdata/sb1267-windows.txt` and `sb1267v6-windows.txt`, Windows
//! Server 2025; 2022 the same here).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::{BUF, PARENT, Program, TEXT, TI, info, program, quoted, OWN_REPLY};

const V5: &str = include_str!("../testdata/sb1267-windows.txt");
const V6: &str = include_str!("../testdata/sb1267v6-windows.txt");
const V2_SIZE: u32 = 44;
const SB_SETPARTS: u32 = 0x404;
const SB_SETTEXTW: u32 = 0x40B;
const SB_SIMPLE: u32 = 0x409;
const SB_GETRECT: u32 = 0x40A;
const SB_SETICON: u32 = 0x40F;
const EDGES: u32 = 0x2_5000;
const ASKED: u32 = 0x2_6000;
const LONG: &str = "A long part's text that cannot fit in its part at all";

fn session(themed: bool) -> (ApiContext, Program) {
    let (ctx, p) = program(4, true);
    ctx.shared.borrow_mut().uxtheme.themed = themed;
    // sb1267.c's window: a client 784 wide.
    set_parent_width(&ctx, 784);
    (ctx, p)
}

fn set_parent_width(ctx: &ApiContext, width: i32) {
    let mut shared = ctx.shared.borrow_mut();
    let parent = shared.gui.windows.iter_mut().find(|w| w.hwnd == PARENT).unwrap();
    parent.width = width;
    parent.height = 262;
}

/// A status bar as sb1267.c makes it (`tooltips`: SBARS_TOOLTIPS, with
/// SBARS_SIZEGRIP).
fn status_bar(ctx: &ApiContext, p: &mut Program, tooltips: bool) -> u32 {
    let style = 0x5000_0000 | if tooltips { 0x100 | SBT_TOOLTIPS } else { 0 };
    let params = user::CreateParams { class: "msctls_statusbar32".into(), style, parent: PARENT, ..Default::default() };
    let bar = user::create_window(ctx, p, params);
    assert_ne!(bar, 0);
    bar
}

fn set_parts(ctx: &ApiContext, p: &mut Program, bar: u32, edges: &[i32]) {
    for (i, &edge) in edges.iter().enumerate() {
        let _ = p.write_u32(EDGES + 4 * i as u32, edge as u32);
    }
    user::send(ctx, p, bar, SB_SETPARTS, edges.len() as u32, EDGES);
}

/// A W (or A) text of the program's, sent with `msg` for `part`; None:
/// NULL.
fn send_text(ctx: &ApiContext, p: &mut Program, bar: u32, msg: u32, part: u32, text: Option<&str>, wide: bool) {
    let at = match text {
        Some(text) => {
            let at = TEXT + 0x200 * (part & 0xF);
            crate::win32::nt6::write_text(p, at, text, wide);
            at
        }
        None => 0,
    };
    user::send(ctx, p, bar, msg, part, at);
}

fn bars_tip(ctx: &ApiContext, bar: u32) -> u32 {
    control_tip(ctx, bar).map_or(0, |c| c.tip)
}

/// The steps of sb1267.c up to the pointer resting: four parts, texts,
/// tips, an icon.
fn first_steps(ctx: &ApiContext, p: &mut Program, bar: u32) {
    set_parts(ctx, p, bar, &[150, 300, 450, -1]);
    send_text(ctx, p, bar, SB_SETTEXTW, 0, Some("Fits"), true);
    send_text(ctx, p, bar, SB_SETTEXTW, 1, Some(LONG), true);
    send_text(ctx, p, bar, SB_SETTIPTEXTW, 0, Some("Tip zero"), true);
    send_text(ctx, p, bar, SB_SETTIPTEXTW, 1, Some("Tip one \u{142}"), true);
    send_text(ctx, p, bar, SB_SETTIPTEXTA, 2, Some("Tip two A"), false);
    send_text(ctx, p, bar, SB_SETTIPTEXTW, 5, Some("Tip five"), true);
    assert_eq!(user::send(ctx, p, bar, SB_SETICON, 2, 0x1234), 1);
}

/// A tool's rect as sb1267.c's lines let it be compared: empty, the
/// client inset by 1, or part k's SB_GETRECT.
fn rect_kind(rect: Rect, client: (i32, i32), parts: &[Rect]) -> String {
    if rect == Rect::default() {
        "empty".into()
    } else if rect == Rect::new(1, 1, client.0 - 1, client.1 - 1) {
        "client inset by 1".into()
    } else if let Some(k) = parts.iter().position(|&r| r == rect) {
        format!("part {k}")
    } else {
        format!("other {rect:?}")
    }
}

fn numbers(text: &str) -> Vec<i32> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '-')).filter(|s| !s.is_empty()).map(|s| s.parse().unwrap()).collect()
}

/// The tools of step `step` as sb1267.c printed them: "id, flags, rect
/// kind; asked the parent; text" each, the rects against the client and
/// SB_GETRECTs printed last before it.
fn oracle_tools(oracle: &str, step: &str) -> Vec<String> {
    let lines: Vec<&str> = oracle.lines().collect();
    let header = lines.iter().position(|l| l.starts_with(&format!("  {step}: ")) && l.ends_with(" tools")).unwrap_or_else(|| panic!("no {step:?}"));
    // (Not the one printed while simple: SB_GETRECT gives no part's rect
    // then.)
    let client_at = (0..header).rev().find(|&i| lines[i].starts_with("  client (") && !lines[i + 1].starts_with("  SB_SIMPLE TRUE")).unwrap();
    let client_line = lines[client_at];
    let (head, rects) = client_line.split_once(" parts:").unwrap();
    let head = numbers(head);
    let client = (head[0], head[1]);
    let parts: Vec<Rect> = numbers(rects).chunks(4).map(|r| Rect::new(r[0], r[1], r[2], r[3])).collect();
    let count = numbers(lines[header].rsplit_once(": ").unwrap().1)[0] as usize;
    lines[header + 1..header + 1 + count]
        .iter()
        .map(|l| {
            let flags = l.split("flags ").nth(1).unwrap().split(',').next().unwrap();
            let id = l.split(", id ").nth(1).unwrap().split(',').next().unwrap();
            let rect = numbers(l.split("rect (").nth(1).unwrap().split(')').next().unwrap());
            let rect = Rect::new(rect[0], rect[1], rect[2], rect[3]);
            assert!(l.contains("hwnd bar") && l.contains("callback \"\""), "{l}");
            let asked = l.split("; TTM_GETTEXTW").nth(1).unwrap().contains("TTN_GETDISPINFOW(");
            let text = l.rsplit_once("; ").unwrap().1;
            format!("id {id}, flags {flags}, {}; asked {asked}; {text}", rect_kind(rect, client, &parts))
        })
        .collect()
}

/// The same of OTW's tooltip.
fn otw_tools(ctx: &ApiContext, p: &mut Program, tip: u32, bar: u32) -> Vec<String> {
    let client = ctx.shared.borrow().gui.window(bar).map(|w| (w.width, w.height)).unwrap();
    let mut parts = Vec::new();
    for part in 0..16 {
        if user::send(ctx, p, bar, SB_GETRECT, part, BUF) == 0 {
            break;
        }
        parts.push(crate::win32::gdi::read_rect(p, BUF).unwrap());
    }
    let count = user::send(ctx, p, tip, TTM_GETTOOLCOUNT, 0, 0);
    let mut out = Vec::new();
    for i in 0..count {
        info(p, V2_SIZE, 0, 0, 0, Rect::default(), 0, 0);
        assert_eq!(user::send(ctx, p, tip, TTM_ENUMTOOLSW, i, TI), 1);
        let view = View::new(p, &TOOLINFO, TI);
        let (flags, hwnd, id, text) = (view.get32(p, TI_FLAGS), view.get32(p, TI_HWND), view.get(p, TI_ID), view.get32(p, TI_TEXT));
        assert_eq!((hwnd, text), (bar, u32::MAX), "tool {i}: the bar's, a callback");
        let rect = crate::win32::gdi::read_rect(p, view.at(TI_RECT)).unwrap();
        let _ = p.write_bytes(BUF, &[0u8; 256]);
        info(p, V2_SIZE, 0, bar, id, Rect::default(), u64::from(BUF), 0);
        p.log.clear();
        user::send(ctx, p, tip, TTM_GETTEXTW, 100, TI);
        let asked = p.log.contains("TTN_GETDISPINFOW(");
        let got: Vec<u16> = crate::win32::nt6::read_text(p, BUF, true).encode_utf16().collect();
        out.push(format!("id {id}, flags {flags:x}, {}; asked {asked}; {}", rect_kind(rect, client, &parts), quoted(&got)));
    }
    out
}

/// sb1267.c: a status bar's tooltip is not there when the bar is made
/// nor after SB_SETPARTS, SB_SETTEXT, SB_SETTIPTEXT, SB_SETICON; the
/// first WM_MOUSEMOVE makes it (TTS_ALWAYSTIP, no NM_TOOLTIPSCREATED to
/// the parent) with a tool for SB_SIMPLEID (255, rect empty) first, then
/// one for each part, flags 0x40 (asked in UTF-16), a callback, rect
/// SB_GETRECT's. Its tools follow the parts at once (SB_SETPARTS fewer
/// and more, the size); while simple, 255's rect is the client inset by
/// 1 and the parts' are empty. A part's tool asks the parent only for a
/// text cut off or an icon with no text.
#[test]
fn a_status_bars_tooltip_has_a_tool_for_simple_mode_then_one_per_part() {
    for (oracle, themed) in [(V5, false), (V6, true)] {
        let (ctx, mut p) = session(themed);
        let bar = status_bar(&ctx, &mut p, true);
        first_steps(&ctx, &mut p, bar);
        for step in ["made", "SB_SETPARTS 150, 300, 450, -1", "SB_SETICON 2"] {
            assert!(oracle.lines().any(|l| l == format!("  {step}: 0 tooltips:")), "{step}");
        }
        assert_eq!(bars_tip(&ctx, bar), 0, "themed {themed}: no tooltip before the mouse moves");
        p.log.clear();
        user::send(&ctx, &mut p, bar, WM_MOUSEMOVE, 0, 20 | (10 << 16));
        let tip = bars_tip(&ctx, bar);
        assert!(is_tooltip(&ctx, tip));
        assert!(oracle.lines().any(|l| l == "  WM_MOUSEMOVE sent to the bar;"));
        assert_eq!(p.log, "", "themed {themed}: nothing to the parent");
        let style_line = oracle.lines().find(|l| l.starts_with("  WM_MOUSEMOVE sent to the bar: 1 tooltips:")).unwrap();
        let windows_style = u32::from_str_radix(style_line.split("style ").nth(1).unwrap().split(' ').next().unwrap(), 16).unwrap();
        assert_eq!(style_of(&ctx, tip) & TTS_ALWAYSTIP, windows_style & TTS_ALWAYSTIP);
        let check = |p: &mut Program, step: &str| {
            assert_eq!(otw_tools(&ctx, p, tip, bar), oracle_tools(oracle, step), "themed {themed}: {step}");
        };
        check(&mut p, "WM_MOUSEMOVE sent to the bar");
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 0, Some(""), true);
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 1, None, true);
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 2, Some(""), true);
        check(&mut p, "SB_SETTIPTEXTW 0 \"\", 1 NULL, 2 \"\"");
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 1, Some("Tip one again"), true);
        set_parts(&ctx, &mut p, bar, &[200, -1]);
        check(&mut p, "SB_SETPARTS 200, -1");
        set_parts(&ctx, &mut p, bar, &[100, 200, 300, 400, -1]);
        check(&mut p, "SB_SETPARTS 100, 200, 300, 400, -1");
        user::send(&ctx, &mut p, bar, SB_SIMPLE, 1, 0);
        send_text(&ctx, &mut p, bar, SB_SETTEXTW, 255, Some("A simple text that is long enough to be cut off in a narrow bar, very long indeed, yes"), true);
        check(&mut p, "SB_SIMPLE TRUE");
        user::send(&ctx, &mut p, bar, SB_SIMPLE, 0, 0);
        check(&mut p, "SB_SIMPLE FALSE");
        set_parent_width(&ctx, 384);
        user::send(&ctx, &mut p, bar, 0x0005, 0, 384 | (262 << 16));
        check(&mut p, "parent resized to 400");
    }
}

/// What sb1267.c's `ask` prints of a TTN_GETDISPINFOW and A sent to the
/// bar for `part`: lpszText's kind and text after each, and whether the
/// parent was sent W, then A.
fn otw_ask(ctx: &ApiContext, p: &mut Program, bar: u32, part: u32) -> String {
    let kind = |p: &mut Program, block: u32, layout: &Layout, wide: bool| {
        let view = View::new(p, layout, block);
        let (raw, sz) = (view.get32(p, DI_TEXT), view.at(DI_SZTEXT));
        let text = if raw < 0x10000 { String::new() } else { crate::win32::nt6::read_text(p, raw, wide) };
        let kind = match raw {
            0 => "null",
            r if r == sz => "szText",
            r if r < 0x10000 => "id",
            _ => "other",
        };
        format!("lpszText {kind} {}", quoted(&text.encode_utf16().collect::<Vec<_>>()))
    };
    let mut line = String::new();
    for (code, layout, wide) in [(TTN_GETDISPINFOW, &DISPINFO_W, true), (TTN_GETDISPINFOA, &DISPINFO_A, false)] {
        let _ = p.write_bytes(ASKED, &[0u8; 0x200]);
        let view = View::new(p, layout, ASKED);
        view.set(p, 1, part);
        view.set(p, 2, code);
        if wide {
            view.set(p, DI_FLAGS, 0x40);
        }
        let sz = view.at(DI_SZTEXT);
        view.set(p, DI_TEXT, sz);
        p.log.clear();
        user::send(ctx, p, bar, WM_NOTIFY, part, ASKED);
        let parent = if p.log.contains("TTN_GETDISPINFOW(") { " parent W" } else if p.log.contains("TTN_GETDISPINFOA(") { " parent A" } else { "" };
        line += &format!("{} {};{parent}; ", if wide { "W" } else { "A" }, kind(p, ASKED, layout, wide));
    }
    line
}

/// The same from sb1267.c's line; the parent's reply ("from the parent",
/// "from the parent A") as the test program's (`reply_own`: "W" or "A"
/// after it).
fn oracle_ask(line: &str) -> String {
    let line = line.replace("\"from the parent A\"", "\"from the parentA\"").replace("\"from the parent\"", "\"from the parentW\"");
    let (w, a) = line.split_once(" A -> 0, ").unwrap();
    let w = w.split_once("W -> 0, ").unwrap().1;
    let w_kind = w.split(", flags").next().unwrap();
    let w_parent = if w.contains("TTN_GETDISPINFOW(") { " parent W" } else { "" };
    let (a_kind, a_notes) = a.split_once(';').unwrap();
    let a_parent = if a_notes.contains("TTN_GETDISPINFOA(") { " parent A" } else { "" };
    format!("W {w_kind};{w_parent}; A {a_kind};{a_parent}; ")
}

fn oracle_asks<'a>(oracle: &'a str, header: &str) -> Vec<&'a str> {
    let mut lines = oracle.lines().skip_while(|l| *l != header).skip(1);
    let mut out = Vec::new();
    while let Some(l) = lines.next().filter(|l| l.starts_with("    part ")) {
        out.push(l);
    }
    assert!(!out.is_empty(), "no {header:?}");
    out
}

/// sb1267.c: TTN_GETDISPINFOW sent to the bar (by anyone) for a part
/// whose text fits, or with no text and no icon, or no such part: left
/// as it was, the parent not asked. For a part cut off, or with an icon
/// and no text: the parent's TTN_GETDISPINFOW (no A after it); a text it
/// gives wins, else lpszText is the bar's copy of the part's tip, NULL
/// when it has none. TTN_GETDISPINFOA goes to the parent as it came, for
/// any part.
#[test]
fn a_status_bar_answers_ttn_getdispinfo_for_a_part_cut_off_or_with_an_icon() {
    for (oracle, themed) in [(V5, false), (V6, true)] {
        let (ctx, mut p) = session(themed);
        let bar = status_bar(&ctx, &mut p, true);
        first_steps(&ctx, &mut p, bar);
        let check = |p: &mut Program, header: &str| {
            for (part, line) in oracle_asks(oracle, header).into_iter().enumerate() {
                assert_eq!(otw_ask(&ctx, p, bar, part as u32), oracle_ask(line), "themed {themed}: {header} part {part}");
            }
        };
        check(&mut p, "  TTN_GETDISPINFO sent to the bar, parent silent:");
        p.reply_own = Some("from the parent".into());
        check(&mut p, "  TTN_GETDISPINFO sent to the bar, parent answering:");
        p.reply_own = None;
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 0, Some(""), true);
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 1, None, true);
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 2, Some(""), true);
        check(&mut p, "  TTN_GETDISPINFO sent to the bar, no tips, parent silent:");
        p.reply_own = Some("from the parent".into());
        check(&mut p, "  TTN_GETDISPINFO sent to the bar, no tips, parent answering:");
    }
}

/// sb1267.c's SB_GETTIPTEXT line of `part`.
fn otw_get_tip(ctx: &ApiContext, p: &mut Program, bar: u32, part: u32) -> String {
    let _ = p.write_bytes(BUF, &[b'#', 0].repeat(64));
    let _ = p.write_bytes(OWN_REPLY, &[b'#'; 64]);
    let rw = user::send(ctx, p, bar, SB_GETTIPTEXTW, part | (64 << 16), BUF);
    let ra = user::send(ctx, p, bar, SB_GETTIPTEXTA, part | (64 << 16), OWN_REPLY);
    let _ = p.write_bytes(BUF + 126, &[0, 0]);
    let _ = p.write_bytes(OWN_REPLY + 63, &[0]);
    let w: Vec<u16> = crate::win32::nt6::read_text(p, BUF, true).encode_utf16().collect();
    let a = String::from_utf8_lossy(&p.read_bytes(OWN_REPLY, 64).unwrap().into_iter().take_while(|&b| b != 0).collect::<Vec<_>>()).into_owned();
    let _ = p.write_bytes(BUF, &[b'#', 0].repeat(8));
    let _ = p.write_bytes(OWN_REPLY, &[b'#'; 8]);
    let rs = user::send(ctx, p, bar, SB_GETTIPTEXTW, part | (4 << 16), BUF);
    user::send(ctx, p, bar, SB_GETTIPTEXTA, part | (4 << 16), OWN_REPLY);
    let small = p.read_bytes(BUF, 16).unwrap().chunks(2).map(|c| format!("{:x}", u16::from_le_bytes([c[0], c[1]]))).collect::<Vec<_>>().join(" ");
    let small_a = p.read_bytes(OWN_REPLY, 8).unwrap().iter().map(|b| format!("{b:x}")).collect::<Vec<_>>().join(" ");
    format!("  SB_GETTIPTEXT part {part}: W -> {rw} {}; A -> {ra} \"{a}\"; W in 4 -> {rs} \"{small}; A in 4: {small_a}\"", quoted(&w))
}

/// sb1267.c: SB_GETTIPTEXTA/W give 0 and the part's tip (A's in the
/// code page, a best fit); W's size is in bytes, A's buffer filled to
/// its size with no 0 when the tip does not fit; a part with no tip
/// (none set, NULL set, no such part when set, a part SB_SETPARTS took
/// away) leaves the buffer as it was (version 5 is not asked: it
/// crashes). With or without SBT_TOOLTIPS.
#[test]
fn sb_gettiptext_gives_the_parts_tip_as_windows_does() {
    for (oracle, themed) in [(V5, false), (V6, true)] {
        let (ctx, mut p) = session(themed);
        let mut lines = oracle.lines().filter(|l| l.starts_with("  SB_GETTIPTEXT part "));
        let mut check = |p: &mut Program, bar: u32| {
            for part in 0..6 {
                let line = lines.next().unwrap();
                if !line.ends_with("not asked (version 5)") {
                    assert_eq!(otw_get_tip(&ctx, p, bar, part), line, "themed {themed}");
                }
            }
        };
        let bar = status_bar(&ctx, &mut p, true);
        first_steps(&ctx, &mut p, bar);
        check(&mut p, bar);
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 0, Some(""), true);
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 1, None, true);
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 2, Some(""), true);
        check(&mut p, bar);
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 1, Some("Tip one again"), true);
        set_parts(&ctx, &mut p, bar, &[200, -1]);
        check(&mut p, bar);
        user::destroy_window(&ctx, &mut p, bar);
        let plain = status_bar(&ctx, &mut p, false);
        set_parts(&ctx, &mut p, plain, &[200, -1]);
        send_text(&ctx, &mut p, plain, SB_SETTIPTEXTW, 0, Some("Tip zero"), true);
        check(&mut p, plain);
        assert_eq!(bars_tip(&ctx, plain), 0);
    }
}

/// sb1267.c: the pointer resting on each part (tips set, the parent
/// silent): the tip shows for the part cut off and the icon with no
/// text, not for the text that fits nor the empty part.
#[test]
fn a_status_bars_tip_shows_for_a_part_cut_off_or_an_icon_alone() {
    for (oracle, themed) in [(V5, false), (V6, true)] {
        let (ctx, mut p) = session(themed);
        let bar = status_bar(&ctx, &mut p, true);
        first_steps(&ctx, &mut p, bar);
        user::send(&ctx, &mut p, bar, WM_MOUSEMOVE, 0, 0);
        let tip = bars_tip(&ctx, bar);
        let mut lines = oracle.lines().skip_while(|l| *l != "  pointer resting, tips set, parent silent:").filter(|l| l.starts_with("    part "));
        let origin = user::client_screen_origin(&ctx.shared.borrow().gui, bar);
        for part in 0..4u32 {
            let line = lines.next().unwrap();
            let shown = line.contains("tooltip shown");
            let r = crate::win32::commctrl::status_parts(&ctx, bar)[part as usize].0;
            let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            ctx.shared.borrow_mut().gui.cursor = (origin.0 + x, origin.1 + y);
            user::send(&ctx, &mut p, bar, WM_MOUSEMOVE, 0, x as u32 | ((y as u32) << 16));
            user::send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
            assert_eq!(visible(&ctx, tip), shown, "themed {themed}: part {part}");
            if shown {
                let text: Vec<u16> = with_tip(&ctx, tip, |t| t.text.clone());
                assert!(line.contains(&format!("tooltip shown {}", quoted(&text))), "{line}");
                hide(&ctx, &mut p, tip);
            }
        }
    }
}

/// sb1267.c: whether a text is cut off is decided when it is set and
/// when the bar is painted, not when SB_SETPARTS changes its part; an
/// icon with a text that fits shows no tip, with no text it does
/// (painted or not), its tip gone with the icon.
#[test]
fn a_status_bar_decides_a_text_is_cut_off_when_it_is_set_or_drawn() {
    for (oracle, themed) in [(V5, false), (V6, true)] {
        let (ctx, mut p) = session(themed);
        let params = user::CreateParams { class: "msctls_statusbar32".into(), style: 0x5000_0000 | SBT_TOOLTIPS, parent: PARENT, ..Default::default() };
        let bar = user::create_window(&ctx, &mut p, params);
        let paint = |p: &mut Program| {
            user::send(&ctx, p, bar, 0x000F, 0, 0);
        };
        let check = |p: &mut Program, header: &str| {
            let line = oracle_asks(oracle, &format!("  {header}:"))[0];
            assert_eq!(otw_ask(&ctx, p, bar, 0), oracle_ask(line), "themed {themed}: {header}");
        };
        paint(&mut p);
        set_parts(&ctx, &mut p, bar, &[400, -1]);
        send_text(&ctx, &mut p, bar, SB_SETTIPTEXTW, 0, Some("T"), true);
        send_text(&ctx, &mut p, bar, SB_SETTEXTW, 0, Some(LONG), true);
        check(&mut p, "400 wide, set, not painted");
        paint(&mut p);
        check(&mut p, "painted");
        set_parts(&ctx, &mut p, bar, &[100, -1]);
        check(&mut p, "100 wide, not painted");
        paint(&mut p);
        let painted: Vec<&str> = oracle.lines().skip_while(|l| !l.starts_with("when cut off is decided")).skip_while(|l| *l != "  100 wide, not painted:").collect();
        let after = |from: &str| -> String { oracle_ask(painted.iter().skip_while(|l| **l != from).nth(3).unwrap()) };
        assert_eq!(otw_ask(&ctx, &mut p, bar, 0), after("  100 wide, not painted:"), "themed {themed}: painted at 100");
        set_parts(&ctx, &mut p, bar, &[400, -1]);
        check(&mut p, "400 wide, not painted");
        paint(&mut p);
        assert_eq!(otw_ask(&ctx, &mut p, bar, 0), after("  400 wide, not painted:"), "themed {themed}: painted at 400");
        set_parts(&ctx, &mut p, bar, &[100, -1]);
        send_text(&ctx, &mut p, bar, SB_SETTEXTW, 0, Some(LONG), true);
        check(&mut p, "100 wide, the text set again, not painted");
        paint(&mut p);
        set_parts(&ctx, &mut p, bar, &[400, -1]);
        send_text(&ctx, &mut p, bar, SB_SETTEXTW, 0, Some(LONG), true);
        check(&mut p, "painted at 100, then 400 wide and the text set again, not painted");
        paint(&mut p);
        send_text(&ctx, &mut p, bar, SB_SETTEXTW, 0, Some("Fits"), true);
        user::send(&ctx, &mut p, bar, SB_SETICON, 0, 0x1234);
        paint(&mut p);
        check(&mut p, "an icon and a text that fits, painted");
        send_text(&ctx, &mut p, bar, SB_SETTEXTW, 0, Some(""), true);
        check(&mut p, "an icon and no text, not painted");
        user::send(&ctx, &mut p, bar, SB_SETICON, 0, 0);
        paint(&mut p);
        check(&mut p, "the icon taken off, painted");
    }
}

fn visible(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some_and(|w| w.visible)
}
