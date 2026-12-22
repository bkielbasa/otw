//! Which tool a tooltip calls current (TTM_GETCURRENTTOOL) and which
//! TTM_HITTEST finds as the pointer moves, replayed from Windows (#1280).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::test_support::{BUF, PARENT, PARENT_PROC, Program, TEXT, TI, create_tip, info, program, text_at};

const TB_BUTTONSTRUCTSIZE: u32 = 0x41E;
const TB_ADDBUTTONSW: u32 = 0x444;
const TB_GETITEMRECT: u32 = 0x41D;
const BUTTONS: u32 = 0x2_4000;
const HIT: u32 = 0x2_5000;
const RECT_AT: u32 = 0x2_6000;
/// TTTOOLINFOW_V2_SIZE of a 64-bit program.
const V2_SIZE: u32 = 64;

/// Fires the tooltip's timers as `ms` milliseconds pass, each when it is
/// due (a timer set again counts from then).
pub(super) fn wait(ctx: &ApiContext, p: &mut Program, tip: u32, ms: u64) {
    let mut now = 0u64;
    // id -> (the due time set, when it fires here)
    let mut seen: Vec<(u64, u64, u64)> = Vec::new();
    for _ in 0..1000 {
        let timers: Vec<(u64, u64, u64)> = ctx.shared.borrow().gui.timers.iter().filter(|t| t.hwnd == tip).map(|t| (t.id, t.due, u64::from(t.interval))).collect();
        seen.retain(|s| timers.iter().any(|t| t.0 == s.0));
        for &(id, due, interval) in &timers {
            match seen.iter_mut().find(|s| s.0 == id) {
                Some(s) if s.1 == due => {}
                Some(s) => *s = (id, due, now + interval),
                None => seen.push((id, due, now + interval)),
            }
        }
        let Some(&(id, _, at)) = seen.iter().min_by_key(|s| s.2) else { return };
        if at > ms {
            return;
        }
        now = at;
        user::send(ctx, p, tip, 0x0113, id as u32, 0);
        // (Still there: it fires again an interval on.)
        let interval = timers.iter().find(|t| t.0 == id).map_or(0, |t| t.2);
        if let Some(s) = seen.iter_mut().find(|s| s.0 == id) {
            s.2 = now + interval.max(1);
        }
    }
}

/// tip1266.c's `print_ti`.
fn print_ti(p: &mut Program, va: u32, bar: u32) -> String {
    let view = View::new(p, &TOOLINFO, va);
    let name = |h: u64| match h {
        0 => "0".to_string(),
        h if h == u64::from(bar) => "toolbar".into(),
        h if h == u64::from(PARENT) => "parent".into(),
        h if h > 0xFFFF => "big".into(),
        h => h.to_string(),
    };
    let at = view.at(TI_RECT);
    let r: Vec<i32> = (0..4).map(|k| p.read_u32(at + 4 * k).unwrap() as i32).collect();
    let text = view.get(p, TI_TEXT);
    let kind = if text == u64::MAX { "callback" } else if text == 0 { "null" } else if text < 0x10000 { "id" } else { "text" };
    format!(
        " {{size {}, flags {:x}, hwnd {}, id {}, rect ({}, {}, {}, {}), {kind}}}",
        view.get32(p, TI_SIZE),
        view.get32(p, TI_FLAGS),
        name(u64::from(view.get32(p, TI_HWND))),
        name(view.get(p, TI_ID)),
        r[0],
        r[1],
        r[2],
        r[3]
    )
}

/// A V2 TTTOOLINFOW at `va` asking for its text in `BUF`.
fn blank(p: &mut Program, va: u32) {
    let _ = p.write_bytes(va, &[0u8; 72]);
    let view = View::new(p, &TOOLINFO, va);
    view.set(p, TI_SIZE, V2_SIZE);
    view.set_wide(p, TI_TEXT, u64::from(BUF));
}

/// tip1266.c's `state`: whether the tip shows, TTM_GETCURRENTTOOLW,
/// TTM_HITTESTW at (x, y) of the toolbar, then every tool's rect.
/// (The parent answers TTN_GETDISPINFOW only while tip1266.c logs, so
/// not here.)
fn state(ctx: &ApiContext, p: &mut Program, tip: u32, bar: u32, when: &str, (x, y): (i32, i32)) -> [String; 2] {
    let reply = p.reply_own.take();
    let shown = ctx.shared.borrow().gui.window(tip).is_some_and(|w| w.visible);
    let mut line = format!("  {when}: tip {}", if shown { "shown" } else { "hidden" });
    blank(p, TI);
    let current = user::send(ctx, p, tip, TTM_GETCURRENTTOOLW, 0, TI);
    line += &format!("; current {current}");
    if current != 0 {
        line += &print_ti(p, TI, bar);
    }
    let _ = p.write_bytes(HIT, &[0u8; 96]);
    let _ = p.write_u32(HIT, bar);
    let _ = p.write_u32(HIT + 8, x as u32);
    let _ = p.write_u32(HIT + 12, y as u32);
    blank(p, HIT + 16);
    let hit = user::send(ctx, p, tip, TTM_HITTESTW, 0, HIT);
    line += &format!("; hit test ({x}, {y}) {hit}");
    if hit != 0 {
        line += &print_ti(p, HIT + 16, bar);
    }
    let count = user::send(ctx, p, tip, TTM_GETTOOLCOUNT, 0, 0);
    let mut tools = "   ".to_string();
    for i in 0..count {
        blank(p, TI);
        user::send(ctx, p, tip, TTM_ENUMTOOLSW, i, TI);
        let view = View::new(p, &TOOLINFO, TI);
        let id = view.get(p, TI_ID);
        let id = if id == u64::from(bar) { "toolbar".to_string() } else { id.to_string() };
        let at = view.at(TI_RECT);
        let r: Vec<i32> = (0..4).map(|k| p.read_u32(at + 4 * k).unwrap() as i32).collect();
        tools += &format!(" tool {id} ({}, {}, {}, {})", r[0], r[1], r[2], r[3]);
    }
    p.reply_own = reply;
    [line, tools]
}

/// A mouse message as tip1266.c and tip1280.c log one a window got:
/// "WM_MOUSEMOVE (x, y)", "message 0x201(0x1, 0xd0058)" (wParam,
/// lParam) or "message 0x200 (x, y)".
fn mouse_message(sent: &str) -> Option<(u32, u32, u32)> {
    let pack = |x: i32, y: i32| (x as u32 & 0xFFFF) | ((y as u32) << 16);
    if let Some(rest) = sent.strip_prefix("WM_MOUSEMOVE ") {
        let (x, y) = point(rest);
        return Some((WM_MOUSEMOVE, 0, pack(x, y)));
    }
    let rest = sent.strip_prefix("message 0x")?;
    let (msg, args) = rest.split_at(rest.find(|c: char| !c.is_ascii_hexdigit())?);
    let msg = u32::from_str_radix(msg, 16).ok()?;
    if !(0x200..=0x20A).contains(&msg) && msg != WM_MOUSELEAVE {
        return None;
    }
    let inner = args.trim_start().trim_start_matches('(').trim_end_matches(')');
    let mut parts = inner.split(", ");
    let (a, b) = (parts.next()?, parts.next()?);
    let hex = |v: &str| v.strip_prefix("0x").map_or_else(|| v.parse::<i64>().ok().map(|n| n as u32), |h| u32::from_str_radix(h, 16).ok());
    if args.starts_with(' ') {
        // "(x, y)": a point.
        return Some((msg, 0, pack(a.parse().ok()?, b.parse().ok()?)));
    }
    Some((msg, hex(a)?, hex(b)?))
}

/// "(x, y)" at the end of a step's line.
fn point(line: &str) -> (i32, i32) {
    let inner = line.rsplit('(').next().unwrap().trim_end_matches(')');
    let mut parts = inner.split(", ").map(|n| n.parse::<i32>().unwrap());
    (parts.next().unwrap(), parts.next().unwrap())
}

/// tip1266.c's part 1 replayed on OTW: every state line it printed.
fn replay(oracle: &str, themed: bool) -> (Vec<String>, Vec<String>) {
    let (ctx, mut p) = program(8, true);
    ctx.shared.borrow_mut().uxtheme.themed = themed;
    p.format = NFR_UNICODE;
    p.reply_own = Some("Tip".into());
    let style = 0x5000_0000 | 0x4 | 0x8 | 0x40 | TBSTYLE_TOOLTIPS;
    let params = user::CreateParams { class: "ToolbarWindow32".into(), style, parent: PARENT, x: 10, y: 50, width: 500, height: 40, ..Default::default() };
    let bar = user::create_window(&ctx, &mut p, params);
    assert_ne!(bar, 0);
    // TBBUTTON of a 64-bit program: 32 bytes.
    user::send(&ctx, &mut p, bar, TB_BUTTONSTRUCTSIZE, 32, 0);
    for (i, command) in [101u32, 102, 0, 104, 105].into_iter().enumerate() {
        let at = BUTTONS + 32 * i as u32;
        let _ = p.write_bytes(at, &[0u8; 32]);
        let _ = p.write_u32(at + 4, command);
        let _ = p.write_bytes(at + 8, &[0x04, if command == 0 { 0x01 } else { 0 }]);
        let _ = p.write_u32(at + 24, u32::MAX);
        let _ = p.write_u32(at + 28, u32::MAX);
    }
    user::send(&ctx, &mut p, bar, TB_ADDBUTTONSW, 5, BUTTONS);
    let tip = user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0);
    assert_ne!(tip, 0);
    let mut buttons = "buttons:".to_string();
    for (i, command) in [101, 102, 0, 104, 105].into_iter().enumerate() {
        user::send(&ctx, &mut p, bar, TB_GETITEMRECT, i as u32, RECT_AT);
        let r = crate::win32::gdi::read_rect(&mut p, RECT_AT).unwrap();
        buttons += &format!(" {command} ({}, {}, {}, {})", r.left, r.top, r.right, r.bottom);
    }
    let origin = user::client_screen_origin(&ctx.shared.borrow().gui, bar);
    let mut want = vec![oracle.lines().nth(1).unwrap().to_string()];
    let mut got = vec![buttons];
    ctx.shared.borrow_mut().gui.cursor = (5, 5);
    let lines: Vec<&str> = oracle.lines().take_while(|l| !l.starts_with("part 2")).collect();
    let mut at = (-1, -1);
    for (n, line) in lines.iter().enumerate() {
        // What the toolbar was sent as it happened (the messages the
        // pointer brought, the window manager's own moves too).
        if let Some(sent) = line.strip_prefix("    toolbar ") {
            if let Some((msg, wparam, lparam)) = mouse_message(sent) {
                user::send(&ctx, &mut p, bar, msg, wparam, lparam);
            }
            continue;
        }
        let Some(step) = line.strip_prefix(' ') else { continue };
        if let Some(when) = step.strip_prefix(' ').filter(|s| !s.starts_with(' ')) {
            // A state line: "after the move: ...", its tools the next.
            let when = when.split(':').next().unwrap();
            if when == "after the wait" {
                let ms = if lines[..n].iter().rev().find(|l| l.starts_with(' ') && !l.starts_with("  ")).is_some_and(|l| l.contains("click")) { 700 } else { 900 };
                wait(&ctx, &mut p, tip, ms);
            }
            want.extend([line.to_string(), lines[n + 1].to_string()]);
            got.extend(state(&ctx, &mut p, tip, bar, when, at));
            continue;
        }
        if step.starts_with(' ') {
            continue;
        }
        at = point(step);
        ctx.shared.borrow_mut().gui.cursor = (origin.0 + at.0, origin.1 + at.1);
    }
    (want, got)
}

/// #1280, found by #1266 (`scripts/windows-oracle/tip1266.c`, run
/// 50884667387, kept as `testdata/tip1266-windows.txt` and
/// `tip1266v6-windows.txt`, Server 2025): part 1, a TBSTYLE_TOOLTIPS
/// toolbar's tooltip as the pointer moves over its buttons, a separator,
/// past them, a click and off the toolbar. Every state line is compared
/// whole: whether the tip shows, TTM_GETCURRENTTOOLW, TTM_HITTESTW at the
/// pointer and every tool's rect.
#[test]
fn a_toolbars_tooltip_tracks_the_tool_under_the_pointer_as_windows_does() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (oracle, themed) in [(include_str!("../testdata/tip1266-windows.txt"), false), (include_str!("../testdata/tip1266v6-windows.txt"), true)] {
        let (want, got) = replay(oracle, themed);
        assert_eq!(want.len(), got.len());
        for (w, g) in want.iter().zip(&got) {
            checked += 1;
            if w != g {
                wrong.push(format!("v6 {themed}\n  windows: {w}\n  otw:     {g}"));
            }
        }
    }
    assert_eq!(checked, 2 * (1 + 2 * 20));
    assert!(wrong.is_empty(), "{} of {checked} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}

const PANE: u32 = 0x180;
const MSG_AT: u32 = 0x2_7000;
/// A 64-bit program's whole TTTOOLINFOW.
const V3_SIZE: u32 = 72;

/// tip1280.c's `print_ti`.
fn print_plain(p: &mut Program, va: u32) -> String {
    let view = View::new(p, &TOOLINFO, va);
    let name = |h: u64| match h {
        0 => "0".to_string(),
        h if h == u64::from(PARENT) => "parent".into(),
        h if h == u64::from(PANE) => "pane".into(),
        h => h.to_string(),
    };
    let at = view.at(TI_RECT);
    let r: Vec<i32> = (0..4).map(|k| p.read_u32(at + 4 * k).unwrap() as i32).collect();
    let hwnd = match view.get32(p, TI_HWND) {
        h if h == PARENT => "parent".to_string(),
        h if h == PANE => "pane".to_string(),
        0 => "0".to_string(),
        _ => "other".to_string(),
    };
    format!(" {{size {}, flags {:x}, hwnd {hwnd}, id {}, rect ({}, {}, {}, {})}}", view.get32(p, TI_SIZE), view.get32(p, TI_FLAGS), name(view.get(p, TI_ID)), r[0], r[1], r[2], r[3])
}

/// tip1280.c's `state`: whether the tip shows, TTM_GETCURRENTTOOLW with
/// a TOOLINFO and without, TTM_HITTESTW at a point in each tool.
fn plain_state(ctx: &ApiContext, p: &mut Program, tip: u32, when: &str) -> [String; 2] {
    let shown = ctx.shared.borrow().gui.window(tip).is_some_and(|w| w.visible);
    let mut line = format!("  {when}: tip {}", if shown { "shown" } else { "hidden" });
    blank(p, TI);
    let current = user::send(ctx, p, tip, TTM_GETCURRENTTOOLW, 0, TI);
    line += &format!("; current {current}");
    if current != 0 {
        line += &print_plain(p, TI);
    }
    line += &format!("; without {}", user::send(ctx, p, tip, TTM_GETCURRENTTOOLW, 0, 0));
    let points: [(&str, u32, i32, i32); 9] = [
        ("1", PANE, 20, 15),
        ("1+2", PANE, 50, 30),
        ("2", PANE, 80, 50),
        ("3", PANE, 170, 20),
        ("4", PANE, 230, 20),
        ("pane", PANE, 250, 80),
        ("off (-1, -1)", PANE, -1, -1),
        ("off (20, -30)", PANE, 20, -30),
        ("parent at 1", PARENT, 30, 65),
    ];
    let mut hits = "   ".to_string();
    for (name, window, x, y) in points {
        let _ = p.write_bytes(HIT, &[0u8; 96]);
        let _ = p.write_u32(HIT, window);
        let _ = p.write_u32(HIT + 8, x as u32);
        let _ = p.write_u32(HIT + 12, y as u32);
        blank(p, HIT + 16);
        let hit = user::send(ctx, p, tip, TTM_HITTESTW, 0, HIT);
        hits += &format!(" hit {name} {hit}");
        if hit != 0 {
            hits += &print_plain(p, HIT + 16);
        }
        hits += ";";
    }
    [line, hits]
}

/// tip1280.c's tool list.
fn plain_tools(ctx: &ApiContext, p: &mut Program, tip: u32) -> String {
    let count = user::send(ctx, p, tip, TTM_GETTOOLCOUNT, 0, 0);
    let mut line = "  tools:".to_string();
    for i in 0..count {
        blank(p, TI);
        user::send(ctx, p, tip, TTM_ENUMTOOLSW, i, TI);
        line += &print_plain(p, TI);
    }
    line
}

/// The pointer moved to `screen`, (`x`, `y`) of the pane (300 by 100;
/// off it, over the parent), as OTW's input routing has it: the leave
/// watches that ends taken from the queue, to be sent.
fn pointer_to(ctx: &ApiContext, screen: (i32, i32), (x, y): (i32, i32)) -> Vec<crate::win32::GuestMessage> {
    let target = if (0..300).contains(&x) && (0..100).contains(&y) { PANE } else { PARENT };
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    gui.cursor = screen;
    gui.pointer_over = Some((target, 1));
    user::mouse_left(gui, target, true);
    let (leaves, rest): (Vec<_>, Vec<_>) = gui.queue.drain(..).partition(|m| m.message == WM_MOUSELEAVE);
    gui.queue.extend(rest);
    leaves
}

/// One tip1280.c run of part 1 (`variant` as its `run`), replayed from
/// the lines of `section`: the tools added as Windows took them, each
/// step, and the messages the pane got (relayed by the pane, or with
/// TTF_SUBCLASS sent to it).
fn replay_plain(section: &[&str], themed: bool, variant: u32) -> (Vec<String>, Vec<String>) {
    let (ctx, mut p) = program(8, true);
    ctx.shared.borrow_mut().uxtheme.themed = themed;
    p.format = NFR_UNICODE;
    p.reply_own = Some("Tip".into());
    ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PANE, wndproc: PARENT_PROC, parent: PARENT, style: WS_CHILD, x: 10, y: 50, width: 300, height: 100, visible: true, class: "Program".into(), ..Default::default() });
    let tip = create_tip(&ctx, &mut p, TTS_ALWAYSTIP | TTS_NOPREFIX);
    for (which, time) in [(TTDT_INITIAL, 500), (TTDT_RESHOW, 100), (TTDT_AUTOPOP, 5000)] {
        user::send(&ctx, &mut p, tip, TTM_SETDELAYTIME, which, time);
    }
    let subclass = if variant == 0 { TTF_SUBCLASS } else { 0 };
    let (r1, r2, r3, r4) = (Rect::new(10, 10, 60, 40), Rect::new(40, 20, 100, 60), Rect::new(150, 10, 200, 40), Rect::new(210, 10, 260, 40));
    // (flags, owner, id, rect, text, size) in tip1280.c's order.
    let pane_tool = (subclass | TTF_IDISHWND, if variant >= 3 { PANE } else { PARENT }, u64::from(PANE), Rect::default(), "Pane", V2_SIZE);
    let callback = variant == 4;
    let rect = |r: Rect| if variant == 5 { Rect::default() } else { r };
    let mut tools = Vec::new();
    if variant >= 3 {
        tools.push(pane_tool);
    }
    tools.push((subclass, PANE, 1, rect(r1), "One", if variant >= 2 { V2_SIZE } else { V3_SIZE }));
    if variant < 3 {
        tools.push(pane_tool);
    }
    tools.push((subclass, PANE, 2, rect(r2), "Two", V2_SIZE));
    tools.push((subclass, PANE, 3, rect(r3), "Three", V2_SIZE));
    if variant == 2 {
        tools.push((subclass, PANE, 4, r4, "Four", V3_SIZE));
    }
    // Windows' answers to the adds: version 5 takes no whole TTTOOLINFOW
    // (#1292).
    let added: Vec<u32> = section.iter().filter_map(|l| l.strip_prefix("  TTM_ADDTOOLW -> ")).map(|a| a.parse().unwrap()).collect();
    assert_eq!(added.len(), tools.len());
    for (i, ((flags, owner, id, r, text, size), answer)) in tools.into_iter().zip(added).enumerate() {
        let words = if callback && id != u64::from(PANE) { u64::MAX } else { text_at(&mut p, TEXT + 0x40 * i as u32, text, true) };
        info(&mut p, size, flags, owner, id, r, words, 0);
        assert_eq!(user::send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI), answer, "TTM_ADDTOOLW of tool {id} with {size} bytes, themed {themed}");
    }
    if variant == 5 {
        for (id, r) in [(1, r1), (2, r2), (3, r3)] {
            info(&mut p, V2_SIZE, 0, PANE, id, r, 0, 0);
            user::send(&ctx, &mut p, tip, TTM_NEWTOOLRECTW, 0, TI);
        }
    }
    let origin = user::client_screen_origin(&ctx.shared.borrow().gui, PANE);
    ctx.shared.borrow_mut().gui.cursor = (5, 5);
    let (mut want, mut got) = (Vec::new(), Vec::new());
    let mut last_step = "";
    let mut answer = 0;
    let mut relayed = false;
    // The WM_MOUSELEAVEs OTW's tracking brought, not yet matched to a
    // line Windows logged.
    let mut left: Vec<String> = Vec::new();
    for (n, line) in section.iter().enumerate() {
        // A tip popped on a move before the pane got anything: the
        // tooltip's own leave check ran first (it runs every reshow
        // delay, so it may within the 40 ms the probe waits).
        if line.contains(" TTN_POP ") && !relayed && last_step.contains("pointer to") {
            user::send(&ctx, &mut p, tip, 0x0113, TIMER_LEAVE as u32, 0);
            continue;
        }
        if let Some(sent) = line.strip_prefix("    pane ") {
            if let Some((WM_MOUSELEAVE, ..)) = mouse_message(sent) {
                // Not fed: OTW's own tracking brought it at the step,
                // asked for by version 6's tooltip (#1293).
                want.push(line.to_string());
                got.push(if left.is_empty() { "    (no WM_MOUSELEAVE)".into() } else { left.remove(0) });
                continue;
            }
            if let Some((msg, wparam, lparam)) = mouse_message(sent) {
                relayed = true;
                if variant == 0 {
                    user::send(&ctx, &mut p, PANE, msg, wparam, lparam);
                } else {
                    crate::win32::x64::write_struct(&mut p, &crate::win32::x64::MSG, MSG_AT, &[PANE, msg, wparam, lparam]);
                    user::send(&ctx, &mut p, tip, TTM_RELAYEVENT, 0, MSG_AT);
                }
            }
            continue;
        }
        if line.starts_with("  tools:") {
            want.push(line.to_string());
            got.push(plain_tools(&ctx, &mut p, tip));
            continue;
        }
        if let Some(a) = line.strip_prefix("  -> ") {
            want.push(line.to_string());
            got.push(format!("  -> {answer}"));
            let _ = a;
            continue;
        }
        if let Some(when) = line.strip_prefix("  ").filter(|s| !s.starts_with(' ') && !s.starts_with("TTM_")) {
            let when = when.split(':').next().unwrap();
            if when == "after the wait" {
                wait(&ctx, &mut p, tip, if last_step.starts_with("click") { 700 } else { 900 });
            }
            want.extend([line.to_string(), section[n + 1].to_string()]);
            got.extend(plain_state(&ctx, &mut p, tip, when));
            continue;
        }
        let Some(step) = line.strip_prefix(' ').filter(|s| !s.starts_with(' ')) else { continue };
        for extra in left.drain(..) {
            want.push(format!("    (no WM_MOUSELEAVE after {last_step:?})"));
            got.push(extra);
        }
        last_step = step;
        relayed = false;
        match step {
            "TTM_POP" => answer = user::send(&ctx, &mut p, tip, TTM_POP, 0, 0),
            "TTM_ACTIVATE FALSE" => answer = user::send(&ctx, &mut p, tip, TTM_ACTIVATE, 0, 0),
            "TTM_ACTIVATE TRUE" => answer = user::send(&ctx, &mut p, tip, TTM_ACTIVATE, 1, 0),
            "TTM_RELAYEVENT WM_MOUSELEAVE" => {
                crate::win32::x64::write_struct(&mut p, &crate::win32::x64::MSG, MSG_AT, &[PANE, WM_MOUSELEAVE, 0, 0]);
                answer = user::send(&ctx, &mut p, tip, TTM_RELAYEVENT, 0, MSG_AT);
            }
            s if s.contains("pointer to") => {
                let (x, y) = point(s);
                let leaves = pointer_to(&ctx, (origin.0 + x, origin.1 + y), (x, y));
                relayed |= !leaves.is_empty();
                for m in leaves {
                    user::send(&ctx, &mut p, m.hwnd, m.message, m.wparam, m.lparam);
                    left.push(format!("    pane message {:#x} (0, 0)", m.message));
                }
            }
            s if s.starts_with("click at") => {}
            other => panic!("{other:?}"),
        }
    }
    for extra in left {
        want.push(format!("    (no WM_MOUSELEAVE after {last_step:?})"));
        got.push(extra);
    }
    (want, got)
}

/// #1280 (`scripts/windows-oracle/tip1280.c`, run 50891724435, kept as
/// `testdata/tip1280-windows.txt` and `tip1280v6-windows.txt`, Server
/// 2025; Server 2022 the same but for when a pointer leaving reaches
/// version 6's tooltip): a plain tooltip whose tools overlap (rect tool
/// 1, the pane's own TTF_IDISHWND, 2 over part of 1, 3 apart) as the
/// pointer moves into each, a click, TTM_POP, TTM_ACTIVATE and a relayed
/// WM_MOUSELEAVE, with each tool set tip1280.c tries. TTM_GETCURRENTTOOL
/// is the tool under the pointer from the move on (after TTM_POP and a
/// click too, none once inactive or off all tools); the tool whose tip
/// shows is kept while the pointer is anywhere on it; else the last tool
/// added there, for a move and TTM_HITTEST alike. Every line of part 1
/// but the adds version 5 refuses is compared whole.
#[test]
fn a_tooltip_tracks_and_hit_tests_the_last_tool_added_as_windows_does() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (oracle, themed) in [(include_str!("../testdata/tip1280-windows.txt"), false), (include_str!("../testdata/tip1280v6-windows.txt"), true)] {
        let lines: Vec<&str> = oracle.lines().take_while(|l| !l.starts_with("part 2")).collect();
        let names = ["every tool TTF_SUBCLASS", "the pane relays", "tool 1 V2, tool 4 V3", "the pane's tool its own, first", "the pane's tool its own, first; the others' text a callback", "the pane's tool its own, first; the others' rects given by TTM_NEWTOOLRECTW"];
        let mut runs = 0;
        for (start, header) in lines.iter().enumerate().filter(|(_, l)| l.ends_with(':') && !l.starts_with(' ')) {
            let variant = names.iter().position(|n| header.strip_suffix(':') == Some(*n)).unwrap_or_else(|| panic!("{header:?}")) as u32;
            let section: Vec<&str> = lines[start + 1..].iter().take_while(|l| l.starts_with(' ')).copied().collect();
            let (want, got) = replay_plain(&section, themed, variant);
            for (w, g) in want.iter().zip(&got) {
                checked += 1;
                if w != g {
                    wrong.push(format!("v6 {themed}, {header}\n  windows: {w}\n  otw:     {g}"));
                }
            }
            runs += 1;
        }
        assert_eq!(runs, 6);
    }
    assert!(checked > 600, "{checked}");
    assert!(wrong.is_empty(), "{} of {checked} lines differ:\n{}", wrong.len(), wrong.iter().take(12).cloned().collect::<Vec<_>>().join("\n"));
}

/// tip1280.c's part 2 `tools_of`.
fn bar_tools(ctx: &ApiContext, p: &mut Program, tip: u32, bar: u32) -> String {
    let count = user::send(ctx, p, tip, TTM_GETTOOLCOUNT, 0, 0);
    let mut line = "  tools:".to_string();
    for i in 0..count {
        blank(p, TI);
        user::send(ctx, p, tip, TTM_ENUMTOOLSW, i, TI);
        let view = View::new(p, &TOOLINFO, TI);
        let id = view.get(p, TI_ID);
        let id = if id == u64::from(bar) { "toolbar".to_string() } else { id.to_string() };
        let at = view.at(TI_RECT);
        let r: Vec<i32> = (0..4).map(|k| p.read_u32(at + 4 * k).unwrap() as i32).collect();
        let hwnd = if view.get32(p, TI_HWND) == bar { "toolbar" } else { "other" };
        line += &format!(" {id} flags {:x} hwnd {hwnd} rect ({}, {}, {}, {});", view.get32(p, TI_FLAGS), r[0], r[1], r[2], r[3]);
    }
    line
}

/// tip1280.c's part 2 `hits`.
fn bar_hits(ctx: &ApiContext, p: &mut Program, tip: u32, bar: u32, what: &str) -> String {
    let mut line = format!("  {what}:");
    for (x, y) in [(11, 11), (34, 11), (70, 11), (140, 11), (-1, -1), (11, -30)] {
        let _ = p.write_bytes(HIT, &[0u8; 96]);
        let _ = p.write_u32(HIT, bar);
        let _ = p.write_u32(HIT + 8, x as u32);
        let _ = p.write_u32(HIT + 12, y as u32);
        blank(p, HIT + 16);
        let hit = user::send(ctx, p, tip, TTM_HITTESTW, 0, HIT);
        line += &format!(" ({x}, {y}) {hit}");
        if hit != 0 {
            let view = View::new(p, &TOOLINFO, HIT + 16);
            let id = view.get(p, TI_ID);
            let id = if id == u64::from(bar) { "toolbar".to_string() } else { id.to_string() };
            line += &format!(" {id} size {} flags {:x}", view.get32(p, TI_SIZE), view.get32(p, TI_FLAGS));
        }
        line += ";";
    }
    line
}

/// #1280 (tip1280.c part 2, run 50891724435, Server 2025; Server 2022
/// the same but for what was in memory in version 5's toolbar's own
/// tool's rect): TTM_HITTESTW passes over a tool that has no text, a
/// callback the window answers with nothing included. A toolbar's
/// tooltip with the parent silent gives its own tool (lpszText NULL) at
/// its buttons in version 5, nothing in version 6 (no tip shown yet);
/// with the parent giving texts, the buttons'. A tool the program adds
/// (with a text) is found. A tooltip of ours given the same tools as
/// callbacks marks them TTF_UNICODE (the toolbar answers its
/// WM_NOTIFYFORMAT Unicode) and finds the buttons' tools only, the
/// parent answering TTN_GETDISPINFOW: the toolbar asks the parent for
/// its buttons alone, the tooltip no parent itself (#1296). Every line
/// of part 2 is compared.
#[test]
fn a_hit_test_passes_over_a_tool_without_text_as_windows_does() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (oracle, themed) in [(include_str!("../testdata/tip1280-windows.txt"), false), (include_str!("../testdata/tip1280v6-windows.txt"), true)] {
        let mut want: Vec<&str> = Vec::new();
        let mut got: Vec<String> = Vec::new();
        for answer in [false, true] {
            let header = format!("part 2, a toolbar's tooltip, the parent {}:", if answer { "giving each tool a text" } else { "silent" });
            want.extend(oracle.lines().skip_while(|l| *l != header).skip(1).take(9));
            let (ctx, mut p) = program(8, true);
            ctx.shared.borrow_mut().uxtheme.themed = themed;
            p.format = NFR_UNICODE;
            // (tip1280.c's parent answers TTN_GETDISPINFOW alone.)
            p.reply_own = answer.then(|| "Tip".to_string());
            p.reply_wide_only = true;
            let style = 0x5000_0000 | 0x4 | 0x8 | 0x40 | TBSTYLE_TOOLTIPS;
            let params = user::CreateParams { class: "ToolbarWindow32".into(), style, parent: PARENT, x: 10, y: 180, width: 500, height: 40, ..Default::default() };
            let bar = user::create_window(&ctx, &mut p, params);
            user::send(&ctx, &mut p, bar, TB_BUTTONSTRUCTSIZE, 32, 0);
            for (i, command) in [101u32, 102].into_iter().enumerate() {
                let at = BUTTONS + 32 * i as u32;
                let _ = p.write_bytes(at, &[0u8; 32]);
                let _ = p.write_u32(at + 4, command);
                let _ = p.write_bytes(at + 8, &[0x04, 0]);
                let _ = p.write_u32(at + 24, u32::MAX);
                let _ = p.write_u32(at + 28, u32::MAX);
            }
            user::send(&ctx, &mut p, bar, TB_ADDBUTTONSW, 2, BUTTONS);
            let own = user::send(&ctx, &mut p, bar, TB_GETTOOLTIPS, 0, 0);
            user::update_window(&ctx, &mut p, bar);
            got.push(bar_tools(&ctx, &mut p, own, bar));
            got.push(bar_hits(&ctx, &mut p, own, bar, "the toolbar's"));
            let seven = text_at(&mut p, TEXT, "Seven", true);
            info(&mut p, V2_SIZE, 0, bar, 7, Rect::new(60, 0, 90, 22), seven, 0);
            got.push(format!("  TTM_ADDTOOLW 7 -> {}", user::send(&ctx, &mut p, own, TTM_ADDTOOLW, 0, TI)));
            got.push(bar_tools(&ctx, &mut p, own, bar));
            got.push(bar_hits(&ctx, &mut p, own, bar, "the toolbar's with 7"));
            // A tooltip of ours given the same tools, texts a callback,
            // then a text each (#1296).
            let mine = create_tip(&ctx, &mut p, 0);
            let count = user::send(&ctx, &mut p, own, TTM_GETTOOLCOUNT, 0, 0);
            let callback = if p.ptr_size() == 8 { u64::MAX } else { u64::from(u32::MAX) };
            for i in 0..count {
                blank(&mut p, TI);
                user::send(&ctx, &mut p, own, TTM_ENUMTOOLSW, i, TI);
                let view = View::new(&p, &TOOLINFO, TI);
                let flags = view.get32(&mut p, TI_FLAGS);
                view.set(&mut p, TI_FLAGS, flags & TTF_IDISHWND);
                view.set_wide(&mut p, TI_TEXT, callback);
                user::send(&ctx, &mut p, mine, TTM_ADDTOOLW, 0, TI);
            }
            got.push(bar_tools(&ctx, &mut p, mine, bar));
            got.push(bar_hits(&ctx, &mut p, mine, bar, "ours"));
            let text = text_at(&mut p, TEXT + 0x100, "Text", true);
            for _ in 0..count {
                blank(&mut p, TI);
                user::send(&ctx, &mut p, mine, TTM_ENUMTOOLSW, 0, TI);
                user::send(&ctx, &mut p, mine, TTM_DELTOOLW, 0, TI);
                View::new(&p, &TOOLINFO, TI).set_wide(&mut p, TI_TEXT, text);
                user::send(&ctx, &mut p, mine, TTM_ADDTOOLW, 0, TI);
            }
            got.push(bar_tools(&ctx, &mut p, mine, bar));
            got.push(bar_hits(&ctx, &mut p, mine, bar, "ours with texts"));
        }
        assert_eq!(want.len(), got.len(), "v6 {themed}");
        for (w, g) in want.iter().zip(&got) {
            checked += 1;
            if *w != g.as_str() {
                wrong.push(format!("v6 {themed}\n  windows: {w}\n  otw:     {g}"));
            }
        }
    }
    assert_eq!(checked, 2 * 2 * 9);
    assert!(wrong.is_empty(), "{} of {checked} lines differ:\n{}", wrong.len(), wrong.join("\n"));
}
