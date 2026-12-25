//! Version 6's tooltip asking for the pointer leaving a TTF_SUBCLASS
//! tool's window (TrackMouseEvent TME_LEAVE), replayed from Windows
//! (#1293).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use super::current_tool_tests::wait;
use super::test_support::{PARENT, PARENT_PROC, Program, TEXT, TI, create_tip, info, program, text_at};

const PANE: u32 = 0x180;
const PANE2: u32 = 0x184;
const MSG_AT: u32 = 0x2_7000;
const TME_AT: u32 = 0x2_8000;
/// TTTOOLINFOW_V2_SIZE of a 64-bit program.
const V2_SIZE: u32 = 64;
const TME_LEAVE: u32 = 2;
const TME_HOVER: u32 = 1;
const TME_QUERY: u32 = 0x4000_0000;

fn who(h: u32, tip: u32) -> &'static str {
    match h {
        0 => "0",
        PARENT => "parent",
        PANE => "pane",
        PANE2 => "pane2",
        h if h == tip => "tip",
        _ => "other",
    }
}

/// TrackMouseEvent(&TRACKMOUSEEVENT { 24, flags, hwnd, hover }).
fn track(ctx: &ApiContext, p: &mut Program, flags: u32, hwnd: u32, hover: u32) -> u32 {
    let _ = p.write_bytes(TME_AT, &[0u8; 24]);
    let _ = p.write_u32(TME_AT, 24);
    let _ = p.write_u32(TME_AT + 4, flags);
    let _ = p.write_u32(TME_AT + 8, hwnd);
    let _ = p.write_u32(TME_AT + 16, hover);
    user::track_mouse_event(ctx, p, u64::from(TME_AT))
}

/// tip1293.c's `tracking`: TrackMouseEvent(TME_QUERY).
fn tracking(ctx: &ApiContext, p: &mut Program, tip: u32) -> String {
    let ok = track(ctx, p, TME_QUERY, 0, 0);
    let flags = p.read_u32(TME_AT + 4).unwrap();
    let hwnd = p.read_u32(TME_AT + 8).unwrap();
    let hover = p.read_u32(TME_AT + 16).unwrap();
    let flags = if flags == 0 { "0".to_string() } else { format!("{flags:#x}") };
    format!("tracking {ok} flags {flags} hwnd {} hover {hover}", who(hwnd, tip))
}

fn state(ctx: &ApiContext, p: &mut Program, tip: u32, when: &str) -> String {
    let shown = ctx.shared.borrow().gui.window(tip).is_some_and(|w| w.visible);
    let current = user::send(ctx, p, tip, TTM_GETCURRENTTOOLW, 0, 0);
    format!("  {when}: tip {}; current {current}; {}", if shown { "shown" } else { "hidden" }, tracking(ctx, p, tip))
}

/// The pointer moved to (`x`, `y`) of `window` (the pane 300 by 100 at
/// (10, 50) of the parent, pane2 70 by 100 at (320, 50)), as OTW's input
/// routing has it: the leave watches that ends left in the queue.
fn pointer_to(ctx: &ApiContext, window: u32, (x, y): (i32, i32)) {
    let mut shared = ctx.shared.borrow_mut();
    let gui = &mut shared.gui;
    let origin = user::client_screen_origin(gui, window);
    let (sx, sy) = (origin.0 + x, origin.1 + y);
    let parent = user::client_screen_origin(gui, PARENT);
    let (px, py) = (sx - parent.0, sy - parent.1);
    let target = if (10..310).contains(&px) && (50..150).contains(&py) {
        PANE
    } else if (320..390).contains(&px) && (50..150).contains(&py) {
        PANE2
    } else {
        PARENT
    };
    gui.cursor = (sx, sy);
    gui.pointer_over = Some((target, 1));
    user::mouse_left(gui, target, true);
}

/// The WM_MOUSELEAVE OTW's tracking queued for `window`, taken.
fn take_leave(ctx: &ApiContext, window: u32) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    let queue = &mut shared.gui.queue;
    let at = queue.iter().position(|m| m.hwnd == window && m.message == WM_MOUSELEAVE);
    at.and_then(|i| queue.remove(i)).is_some()
}

/// One tip1293.c run replayed from the lines of `section`: the tools, each
/// step, the mouse messages the panes got (relayed by them, or with
/// TTF_SUBCLASS sent to them) and what is tracked as each arrives; the
/// program asking `asks` itself at each move. A WM_MOUSELEAVE is not
/// fed: it must be one OTW's tracking queued.
fn replay(section: &[&str], themed: bool, subclass: bool, asks: u32) -> (Vec<String>, Vec<String>) {
    let (ctx, mut p) = program(8, true);
    ctx.shared.borrow_mut().uxtheme.themed = themed;
    p.format = NFR_UNICODE;
    p.reply_own = Some("Tip".into());
    for (hwnd, x, width) in [(PANE, 10, 300), (PANE2, 320, 70)] {
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd, wndproc: PARENT_PROC, parent: PARENT, style: WS_CHILD, x, y: 50, width, height: 100, visible: true, class: "Program".into(), ..Default::default() });
    }
    let tip = create_tip(&ctx, &mut p, TTS_ALWAYSTIP | TTS_NOPREFIX);
    for (which, time) in [(TTDT_INITIAL, 500), (TTDT_RESHOW, 100), (TTDT_AUTOPOP, 5000)] {
        user::send(&ctx, &mut p, tip, TTM_SETDELAYTIME, which, time);
    }
    let sub = if subclass { TTF_SUBCLASS } else { 0 };
    let (want, mut got): (Vec<String>, Vec<String>) = (section.iter().map(|l| l.to_string()).collect(), Vec::new());
    let tools = [(sub, PANE, 1u64, Rect::new(10, 10, 60, 40), "One"), (sub, PANE, 2, Rect::new(150, 10, 200, 40), "Two"), (sub | TTF_IDISHWND, PARENT, u64::from(PANE2), Rect::default(), "Pane 2")];
    for (i, (flags, owner, id, r, text)) in tools.into_iter().enumerate() {
        let words = text_at(&mut p, TEXT + 0x40 * i as u32, text, true);
        info(&mut p, V2_SIZE, flags, owner, id, r, words, 0);
        got.push(format!("  TTM_ADDTOOLW -> {}", user::send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI)));
    }
    ctx.shared.borrow_mut().gui.cursor = (5, 5);
    let mut answer = 0;
    let mut last_step = "";
    let mut relayed = false;
    for line in &section[3..] {
        if let Some(rest) = line.strip_prefix("    ") {
            let (window, what) = rest.split_once(' ').unwrap();
            let window = match window {
                "pane" => PANE,
                "pane2" => PANE2,
                _ => PARENT,
            };
            if what.contains("TTN_SHOW") {
                // The tip showed: its initial or reshow delay was over.
                if has_timer(&ctx, tip, TIMER_SHOW) {
                    user::send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
                }
                got.push(line.to_string());
                continue;
            }
            if what.contains("TTN_POP") {
                // Hidden by the message the line after it relays, or by
                // the leave check: before a move reached the panes since
                // the step (and no leave queued to do it), that ran
                // first (it runs every reshow delay, so it may within
                // the 40 ms tip1293.c waits after a move).
                let queued = ctx.shared.borrow().gui.queue.iter().any(|m| m.message == WM_MOUSELEAVE);
                if !relayed && !queued && last_step.contains("pointer to") {
                    user::send(&ctx, &mut p, tip, 0x0113, TIMER_LEAVE as u32, 0);
                }
                got.push(line.to_string());
                continue;
            }
            let (msg, lparam) = if let Some(at) = what.strip_prefix("message 0x200 (") {
                let at = at.split(')').next().unwrap();
                let (x, y) = at.split_once(", ").unwrap();
                let (x, y): (i32, i32) = (x.parse().unwrap(), y.parse().unwrap());
                (WM_MOUSEMOVE, (x as u32 & 0xFFFF) | ((y as u32) << 16))
            } else {
                assert!(what.starts_with("message 0x2a3"), "{line:?}");
                if !take_leave(&ctx, window) {
                    got.push(format!("    (no WM_MOUSELEAVE for {})", who(window, tip)));
                    continue;
                }
                (WM_MOUSELEAVE, 0)
            };
            relayed |= msg == WM_MOUSEMOVE;
            if subclass {
                user::send(&ctx, &mut p, window, msg, 0, lparam);
            } else {
                crate::win32::x64::write_struct(&mut p, &crate::win32::x64::MSG, MSG_AT, &[window, msg, 0, lparam]);
                user::send(&ctx, &mut p, tip, TTM_RELAYEVENT, 0, MSG_AT);
            }
            let query = tracking(&ctx, &mut p, tip);
            got.push(match msg {
                WM_MOUSEMOVE => format!("    {} message 0x200 ({}); {query}", who(window, tip), what.trim_start_matches("message 0x200 (").split(')').next().unwrap()),
                _ => format!("    {} message 0x2a3; {query}", who(window, tip)),
            });
            if msg == WM_MOUSEMOVE && asks != 0 {
                track(&ctx, &mut p, if asks == 1 { TME_LEAVE } else { TME_LEAVE | TME_HOVER }, window, 10000);
            }
            continue;
        }
        if let Some(a) = line.strip_prefix("  -> ") {
            let _ = a;
            got.push(format!("  -> {answer}"));
            continue;
        }
        if let Some(when) = line.strip_prefix("  ").filter(|s| !s.starts_with(' ')) {
            let when = when.split(':').next().unwrap();
            if when == "after the wait" {
                wait(&ctx, &mut p, tip, 900);
            }
            got.push(state(&ctx, &mut p, tip, when));
            continue;
        }
        let step = line.strip_prefix(' ').unwrap();
        // A WM_MOUSELEAVE OTW queued that Windows did not send.
        let stray: Vec<u32> = ctx.shared.borrow().gui.queue.iter().filter(|m| m.message == WM_MOUSELEAVE).map(|m| m.hwnd).collect();
        assert!(stray.is_empty(), "after {last_step:?}: WM_MOUSELEAVE for {stray:x?}");
        last_step = step;
        relayed = false;
        got.push(line.to_string());
        match step {
            "TTM_ACTIVATE FALSE" => answer = user::send(&ctx, &mut p, tip, TTM_ACTIVATE, 0, 0),
            "TTM_ACTIVATE TRUE" => answer = user::send(&ctx, &mut p, tip, TTM_ACTIVATE, 1, 0),
            "TTM_DELTOOLW 1" => {
                info(&mut p, V2_SIZE, 0, PANE, 1, Rect::default(), 0, 0);
                answer = user::send(&ctx, &mut p, tip, TTM_DELTOOLW, 0, TI);
            }
            s if s.contains("pointer to") => {
                let (head, of) = s.rsplit_once(" of ").unwrap();
                let window = if of == "pane2" { PANE2 } else { PANE };
                let at = head.rsplit('(').next().unwrap().trim_end_matches(')');
                let (x, y) = at.split_once(", ").unwrap();
                pointer_to(&ctx, window, (x.parse().unwrap(), y.parse().unwrap()));
            }
            other => panic!("{other:?}"),
        }
    }
    let stray: Vec<u32> = ctx.shared.borrow().gui.queue.iter().filter(|m| m.message == WM_MOUSELEAVE).map(|m| m.hwnd).collect();
    assert!(stray.is_empty(), "after {last_step:?}: WM_MOUSELEAVE for {stray:x?}");
    (want, got)
}

/// #1293 (`scripts/windows-oracle/tip1293.c`, run 50895163418, kept as
/// `testdata/tip1293-windows.txt` and `tip1293v6-windows.txt`, Server
/// 2025; Server 2022 the same but for when a window manager's move
/// arrives): version 6's tooltip, once it shows the tip of a TTF_SUBCLASS
/// tool (a rect tool or a window's own), asks TME_LEAVE for the tool's
/// window and keeps the watch after the tip pops; the pointer leaving
/// brings WM_MOUSELEAVE, which pops the tip and reaches the window. The
/// program's own TME_LEAVE and TME_HOVER on the window are kept, its
/// hover time too. A window relaying by hand, and version 5, get no
/// watch from the tooltip. Every line, the messages the panes got and
/// what TME_QUERY says as each arrives, is compared whole.
#[test]
fn version_6_watches_a_subclassed_tools_window_for_the_pointer_leaving_as_windows_does() {
    let mut wrong = Vec::new();
    let mut checked = 0;
    for (oracle, themed) in [(include_str!("../testdata/tip1293-windows.txt"), false), (include_str!("../testdata/tip1293v6-windows.txt"), true)] {
        let lines: Vec<&str> = oracle.lines().collect();
        let mut runs = 0;
        for (start, header) in lines.iter().enumerate().filter(|(_, l)| l.ends_with(':') && !l.starts_with(' ')) {
            let (how, asking) = header.strip_suffix(':').unwrap().split_once(", the program ").unwrap();
            let subclass = match how {
                "every tool TTF_SUBCLASS" => true,
                "the panes relay" => false,
                other => panic!("{other:?}"),
            };
            let asks = ["asking nothing", "asking TME_LEAVE", "asking TME_LEAVE | TME_HOVER"].iter().position(|a| *a == asking).unwrap() as u32;
            let section: Vec<&str> = lines[start + 1..].iter().take_while(|l| l.starts_with(' ')).copied().collect();
            let (want, got) = replay(&section, themed, subclass, asks);
            assert_eq!(want.len(), got.len(), "v6 {themed}, {header}: {} lines, {} replayed\n{}", want.len(), got.len(), got.join("\n"));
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
    assert!(checked > 700, "{checked}");
    assert!(wrong.is_empty(), "{} of {checked} lines differ:\n{}", wrong.len(), wrong.iter().take(40).cloned().collect::<Vec<_>>().join("\n"));
}

/// The watch alone, without a replay: version 6 asks for a TTF_SUBCLASS
/// tool's window once its tip shows, not before; the pointer leaving
/// brings WM_MOUSELEAVE, which pops the tip at once. Version 5, and a
/// tool whose window relays by hand, get no watch (tip1293.c, #1293).
#[test]
fn a_shown_subclassed_tool_is_watched_in_version_6_only() {
    for (themed, sub, watched) in [(true, TTF_SUBCLASS, true), (false, TTF_SUBCLASS, false), (true, 0, false)] {
        let (ctx, mut p) = program(8, true);
        ctx.shared.borrow_mut().uxtheme.themed = themed;
        p.format = NFR_UNICODE;
        ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: PANE, wndproc: PARENT_PROC, parent: PARENT, style: WS_CHILD, x: 10, y: 50, width: 300, height: 100, visible: true, class: "Program".into(), ..Default::default() });
        let tip = create_tip(&ctx, &mut p, TTS_ALWAYSTIP);
        let words = text_at(&mut p, TEXT, "One", true);
        info(&mut p, V2_SIZE, sub, PANE, 1, Rect::new(10, 10, 60, 40), words, 0);
        assert_eq!(user::send(&ctx, &mut p, tip, TTM_ADDTOOLW, 0, TI), 1);
        pointer_to(&ctx, PANE, (20, 15));
        crate::win32::x64::write_struct(&mut p, &crate::win32::x64::MSG, MSG_AT, &[PANE, WM_MOUSEMOVE, 0, 15 << 16 | 20]);
        user::send(&ctx, &mut p, tip, TTM_RELAYEVENT, 0, MSG_AT);
        assert_eq!(ctx.shared.borrow().gui.mouse_leave, 0, "before the tip shows");
        user::send(&ctx, &mut p, tip, 0x0113, TIMER_SHOW as u32, 0);
        assert!(ctx.shared.borrow().gui.window(tip).is_some_and(|w| w.visible));
        assert_eq!(ctx.shared.borrow().gui.mouse_leave, if watched { PANE } else { 0 }, "v6 {themed}, flags {sub:#x}");
        pointer_to(&ctx, PANE, (20, -30));
        let left = take_leave(&ctx, PANE);
        assert_eq!(left, watched);
        if left {
            user::send(&ctx, &mut p, PANE, WM_MOUSELEAVE, 0, 0);
            assert!(!ctx.shared.borrow().gui.window(tip).is_some_and(|w| w.visible), "the tip pops at once");
            assert_eq!(user::send(&ctx, &mut p, tip, TTM_GETCURRENTTOOLW, 0, 0), 0);
        }
    }
}
