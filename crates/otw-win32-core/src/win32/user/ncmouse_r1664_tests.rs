//! The probe's round r1664 (#1664; runs 51337067752 and 51338294033,
//! Server 2025 kept, Server 2022 the same but for where a timer came
//! among the posted messages): what a modal loop of the system's does
//! with its thread's other messages while it is up. The menu loop (a
//! popup tracked, the bar, the system menu), the move and size loops (by
//! the keys and by the mouse) and a scroll bar's arrow held hand out the
//! messages posted to the thread's windows and to the thread, its timers
//! (a TIMERPROC called), its paints and what other threads send, each
//! past the thread's WH_MSGFILTER hook with the loop's code first;
//! DragDetect hands out nothing. The menu loop takes keys posted to the
//! owner as its input, eats a WM_QUIT posted to the thread, sends
//! WM_ENTERIDLE again after each posted message, input event or message
//! a hook took (not after a paint, a timer or a sent message), and shows
//! each WM_MENUSELECT to the hook first, which can keep it from the
//! owner. Replayed step by step: the helper thread's script runs on the
//! probe's clock (`pump`), as the probe timed it, and the main thread's
//! own loop (`spin`) takes what is left as the probe's did.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::VecDeque;

use super::*;

const KEPT_R1664: &str = include_str!("../testdata/ncmouse1600-r1664-windows.txt");
/// The probe's WH_MSGFILTER hook and its thread timer's TIMERPROC.
const FILTER: u32 = 0x40_A000;
const TIMERPROC: u32 = 0x40_B000;
/// Where the probe keeps a MSG for TranslateMessage.
const MSG_VA: u32 = 0x62_0000;
const WM_APP: u32 = 0x8000;
const WM_TIMER: u32 = 0x0113;
const WM_VSCROLL: u32 = 0x0115;
const VK_F10: u32 = 0x79;
const VK_UP: u32 = 0x26;
/// The probe's helper thread (it sends WM_APP+4 to the owner).
const HELPER: u32 = 3;

/// A step of the helper's script.
#[derive(Clone, Copy, Debug)]
enum Op {
    Move(i32, i32),
    Down,
    Up,
    Key(u32),
    /// Alt held, the key typed, Alt let go.
    AltKey(u32),
    Wait(u64),
    /// The probe's `do1664`.
    Do(u32),
}

/// Round r1664's part of the probe.
#[derive(Default)]
pub(super) struct State {
    /// The helper's script as it is written, then when (the clock's
    /// milliseconds) each step comes.
    script: Vec<Op>,
    timed: VecDeque<(u64, Op)>,
    /// The pointer's place for a press.
    at: (i32, i32),
    /// The line printed last (one that repeats it is left out).
    last: String,
    post_to: u32,
    hook_takes: bool,
    dd_at: bool,
    /// The helper's SendMessage waiting for its answer (its
    /// SendMessageTimeout's, round r1696's, with `ok`).
    sending: Option<u64>,
    sending_ok: bool,
    /// Round r1696's part (#1696, #1687).
    r1696: r1696::State,
}

fn state<'p>(p: &'p mut Probe<'_>) -> &'p mut State {
    p.r1664.as_mut().unwrap()
}

/// Whether the helper has steps left (the probe waits for it).
pub(super) fn helper_busy(p: &Probe) -> bool {
    p.r1664.as_ref().is_some_and(|s| !s.timed.is_empty() || s.sending.is_some())
}

fn api(p: &mut Probe, name: &'static str, args: &[u32]) -> u32 {
    let ctx = p.ctx;
    crate::win32::dispatch_with_memory(ctx, p, "USER32.dll", crate::kernel::pe::ImportName::named(name), args, 0).unwrap().value
}

fn add(p: &mut Probe, op: Op) {
    state(p).script.push(op);
}

/// The helper thread starts: 200 ms in, its steps one after another,
/// each followed by its Sleep (a wait's own, else 150 ms). (It starts a
/// little after the probe set its timers: a timer and a post due at the
/// same time come in that order, as on Windows.)
fn start_helper(p: &mut Probe) {
    let mut at = crate::win32::clock::uptime_ms() + 205;
    let s = state(p);
    for op in core::mem::take(&mut s.script) {
        s.timed.push_back((at, op));
        at += match op {
            Op::Wait(ms) => ms,
            _ => 150,
        };
    }
}

/// The probe's clock goes on a millisecond each time a loop waits: the
/// helper's steps that are due are done, its send's answer taken.
pub(super) fn pump(p: &mut Probe, block: bool) {
    if !block {
        return;
    }
    crate::win32::clock::pass(1);
    let now = crate::win32::clock::uptime_ms();
    while let Some(&(at, op)) = state(p).timed.front() {
        if at > now {
            break;
        }
        state(p).timed.pop_front();
        helper_does(p, op);
    }
    if let Some(id) = state(p).sending {
        let answer = {
            let mut shared = p.ctx.shared.borrow_mut();
            let answer = shared.gui.sent.iter().find(|s| s.id == id).and_then(|s| s.result);
            if answer.is_some() {
                shared.gui.sent.retain(|s| s.id != id);
            }
            answer
        };
        if let Some(result) = answer {
            let ok = if state(p).sending_ok { " ok 1" } else { "" };
            p.lines.push(format!("helper sent returned {result}{ok}"));
            state(p).sending = None;
        }
    }
}

fn helper_does(p: &mut Probe, op: Op) {
    let ctx = p.ctx;
    let push = |event| ctx.shared.borrow_mut().gui.push_input(event);
    // (Escape and Space as the desktop gives them: with their character.)
    let key = |vk: u32, down| RawInput::Key { vk, down, ch: (down && (vk == 0x1B || vk == 0x20)).then_some(vk), origin: None, given: None };
    match op {
        Op::Move(x, y) => {
            state(p).at = (x, y);
            push(RawInput::Move { x, y });
        }
        Op::Down | Op::Up => {
            let (x, y) = state(p).at;
            push(RawInput::Button { x, y, button: 0, down: matches!(op, Op::Down) });
        }
        Op::Key(vk) => {
            push(key(vk, true));
            push(key(vk, false));
        }
        Op::AltKey(vk) => {
            for (vk, down) in [(0x12, true), (vk, true), (vk, false), (0x12, false)] {
                push(key(vk, down));
            }
        }
        Op::Wait(_) => {}
        Op::Do(x) => do1664(p, x),
    }
}

/// The probe's `do1664`: x's low four bits what, the rest a number.
fn do1664(p: &mut Probe, x: u32) {
    let ctx = p.ctx;
    let arg = x >> 4;
    let to = state(p).post_to;
    match x & 15 {
        0 => post(ctx, to, WM_APP + arg, arg, 0),
        1 => post(ctx, p.w2, WM_APP + arg, arg, 0),
        2 => ctx.shared.borrow_mut().gui.thread_posted.push_back((p.thread, GuestMessage { hwnd: 0, message: WM_APP + arg, wparam: arg, lparam: 0 })),
        3 | 7 => {
            // (SendMessage from the helper thread: the owner's thread
            // carries it out, the helper waits; 7 round r1696's
            // SendMessageTimeout, answered in time.)
            state(p).sending_ok = x & 15 == 7;
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.next_sent += 1;
            let id = shared.gui.next_sent;
            let thread = p.thread;
            shared.gui.sent.push(crate::win32::SentMessage { id, from: HELPER, to: thread, hwnd: to, message: WM_APP + arg, wparam: arg, wide: true, ..Default::default() });
            drop(shared);
            state(p).sending = Some(id);
        }
        4 => {
            api(p, "InvalidateRect", &[to, 0, 1]);
            if p.w2 != 0 {
                let w2 = p.w2;
                api(p, "InvalidateRect", &[w2, 0, 1]);
            }
        }
        5 => post(ctx, to, WM_KEYDOWN, if arg != 0 { 0x1B } else { 0x28 }, if arg != 0 { 0x0001_0001 } else { 0x0150_0001 }),
        _ => ctx.shared.borrow_mut().gui.thread_posted.push_back((p.thread, GuestMessage { hwnd: 0, message: WM_QUIT, wparam: 7, lparam: 0 })),
    }
}

fn name1664(m: u32) -> Option<String> {
    if (WM_APP..WM_APP + 16).contains(&m) {
        return Some(format!("WM_APP+{}", m - WM_APP));
    }
    Some(
        match m {
            WM_ENTERIDLE => "WM_ENTERIDLE",
            WM_TIMER => "WM_TIMER",
            WM_PAINT => "WM_PAINT",
            0 => "WM_NULL",
            WM_QUIT => "WM_QUIT",
            WM_KEYDOWN => "WM_KEYDOWN",
            WM_KEYUP => "WM_KEYUP",
            WM_CHAR => "WM_CHAR",
            WM_SYSKEYDOWN => "WM_SYSKEYDOWN",
            WM_SYSKEYUP => "WM_SYSKEYUP",
            WM_SYSCHAR => "WM_SYSCHAR",
            WM_LBUTTONDOWN => "WM_LBUTTONDOWN",
            WM_LBUTTONUP => "WM_LBUTTONUP",
            WM_VSCROLL => "WM_VSCROLL",
            WM_ENTERMENULOOP => "WM_ENTERMENULOOP",
            WM_EXITMENULOOP => "WM_EXITMENULOOP",
            WM_INITMENU => "WM_INITMENU",
            WM_INITMENUPOPUP => "WM_INITMENUPOPUP",
            WM_UNINITMENUPOPUP => "WM_UNINITMENUPOPUP",
            WM_MENUSELECT => "WM_MENUSELECT",
            WM_CAPTURECHANGED => "WM_CAPTURECHANGED",
            WM_COMMAND => "WM_COMMAND",
            WM_SYSCOMMAND => "WM_SYSCOMMAND",
            WM_ENTERSIZEMOVE => "WM_ENTERSIZEMOVE",
            WM_EXITSIZEMOVE => "WM_EXITSIZEMOVE",
            WM_CANCELMODE => "WM_CANCELMODE",
            WM_DESTROY => "WM_DESTROY",
            WM_NCLBUTTONDOWN => "WM_NCLBUTTONDOWN",
            _ => return None,
        }
        .to_string(),
    )
}

/// The probe's `wname1664`.
fn wname(p: &Probe, hwnd: u32) -> &'static str {
    match hwnd {
        0 => "0",
        h if h == p.win => "win",
        h if h != 0 && h == p.w2 => "w2",
        h if h != 0 && h == p.wo => "wo",
        h if p.ctx.shared.borrow().gui.window(h).is_some_and(|w| w.class == "#32768") => "popup",
        _ => "other",
    }
}

/// The probe's `args1664`.
fn args(p: &Probe, m: u32, wp: u32, lp: u32) -> String {
    match m {
        WM_INITMENU | WM_UNINITMENUPOPUP => format!(" {}", p.menu_name(wp)),
        WM_INITMENUPOPUP => format!(" {} {}", p.menu_name(wp), lp >> 16),
        WM_MENUSELECT => format!(" {:x} {:x} {}", wp & 0xFFFF, wp >> 16, p.menu_name(lp)),
        WM_ENTERIDLE => format!(" {wp:x} {}", wname(p, lp)),
        WM_CAPTURECHANGED => format!(" {}", wname(p, lp)),
        WM_SYSCOMMAND => format!(" {:x}", wp & 0xFFF0),
        WM_VSCROLL => format!(" {}", wp & 0xFFFF),
        WM_PAINT | WM_DESTROY | WM_CANCELMODE | WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE => String::new(),
        _ => format!(" {wp:x}"),
    }
}

/// The probe's `line1664`: a line that repeats the last one is left out.
fn line(p: &mut Probe, text: String) {
    if state(p).last == text {
        return;
    }
    state(p).last = text.clone();
    p.lines.push(text);
}

/// The probe's code while round r1664 runs: its window procedure, its
/// WH_MSGFILTER hook and its TIMERPROC.
pub(super) fn call(p: &mut Probe, func: u32, args_in: &[u32]) -> u32 {
    let ctx = p.ctx;
    // (Round r1696's drop source and data object.)
    if let Some(result) = r1696::com(p, func, args_in) {
        return result;
    }
    match func {
        FILTER => {
            let (code, lparam) = (args_in[0], args_in[2]);
            if (code as i32) < 0 || !p.logging {
                return 0;
            }
            let m = read_message(&mut p.memory, lparam);
            let Some(name) = name1664(m.message) else { return 0 };
            let text = format!("filter {code} {} {name}{}", wname(p, m.hwnd), args(p, m.message, m.wparam, m.lparam));
            line(p, text);
            let takes = (WM_APP..WM_APP + 16).contains(&m.message) || m.message == WM_TIMER || m.message == WM_MENUSELECT || (m.message == WM_KEYDOWN && m.wparam == VK_DOWN);
            if state(p).hook_takes && takes {
                line(p, "filter took it".into());
                if m.message == WM_TIMER {
                    api(p, "KillTimer", &[m.hwnd, m.wparam]);
                }
                return 1;
            }
            0
        }
        TIMERPROC => {
            let (hwnd, id) = (args_in[0], args_in[2]);
            api(p, "KillTimer", &[hwnd, id]);
            let text = format!("timerproc {} {}", p.depth, wname(p, hwnd));
            line(p, text);
            0
        }
        _ => {
            assert_eq!(func, PROC);
            let (hwnd, msg, wp, lp) = (args_in[0], args_in[1], args_in[2], args_in[3]);
            if p.logging {
                if let Some(name) = name1664(msg) {
                    let text = format!("msg {} {} {name}{}", p.depth, wname(p, hwnd), args(p, msg, wp, lp));
                    line(p, text);
                }
            }
            match msg {
                WM_TIMER if wp == 1664 || wp == 1665 => {
                    api(p, "KillTimer", &[hwnd, wp]);
                    return 0;
                }
                WM_PAINT => {
                    let ps = scratch(ctx, 80);
                    let hdc = begin_paint(ctx, p, hwnd, ps);
                    end_paint(ctx, hwnd, hdc);
                    free_scratch(ctx, ps);
                    return 0;
                }
                WM_CLOSE => return 0,
                WM_LBUTTONDOWN if state(p).r1696.dodrag => return r1696::drag(p),
                // (Round r1696: WM_APP+9 destroys its window.)
                m if m == WM_APP + 9 && state(p).r1696.on => {
                    destroy_window(ctx, p, hwnd);
                    return 0;
                }
                WM_LBUTTONDOWN if state(p).dd_at => {
                    state(p).dd_at = false;
                    let (x, y) = rtl::client_to_screen(&ctx.shared.borrow().gui, hwnd, lo(lp), hi(lp));
                    p.depth += 1;
                    let r = api(p, "DragDetect", &[hwnd, x as u32, y as u32]);
                    p.depth -= 1;
                    let text = format!("dragdetect {} returned {r}", p.depth);
                    line(p, text);
                    return 0;
                }
                m if (WM_APP..WM_APP + 16).contains(&m) => return if m == WM_APP + 4 { 44 } else { 0 },
                _ => {}
            }
            p.depth += 1;
            let r = def_window_proc(ctx, p, hwnd, msg, wp, lp);
            p.depth -= 1;
            r
        }
    }
}

/// The probe's `spin`: its own message loop for `ms` (a thread message
/// it gets logged).
fn spin(p: &mut Probe, ms: u64) {
    let ctx = p.ctx;
    let end = crate::win32::clock::uptime_ms() + ms;
    loop {
        while let Some(m) = fetch_message(ctx, p, 0, 0, 0, true, false) {
            if p.logging && m.hwnd == 0 {
                if let Some(name) = name1664(m.message) {
                    let text = format!("thread {} {name} {:x}", p.depth, m.wparam);
                    line(p, text);
                }
            }
            write_message(ctx, p, MSG_VA, m);
            api(p, "TranslateMessage", &[MSG_VA]);
            dispatch_message(ctx, p, m);
        }
        if crate::win32::clock::uptime_ms() >= end {
            break;
        }
        pump(p, true);
    }
}

/// The probe's `begin1664`.
fn begin1664(p: &mut Probe) {
    begin(p, false);
    p.lines.clear();
    state(p).last.clear();
}

/// The probe's `run`: the helper's script with the probe's loop
/// meanwhile, then 400 ms more, then where the window is.
fn run(p: &mut Probe) {
    p.logging = true;
    start_helper(p);
    while helper_busy(p) {
        spin(p, 20);
    }
    spin(p, 400);
    p.logging = false;
    let (x, y, w, h, zoomed, iconic) = p.ctx.shared.borrow().gui.window(p.win).map(|w| (w.x, w.y, w.width, w.height, w.maximized, w.minimized)).unwrap();
    p.lines.push(format!("after: {},{},{},{} zoomed {} iconic {}", x, y, x + w, y + h, zoomed as u32, iconic as u32));
    spin(p, 200);
}

/// The probe's `tracked1664`: TrackPopupMenu(ctx) owned by `owner`
/// with the helper's script; whether a WM_QUIT waits; its own loop.
fn tracked(p: &mut Probe, owner: u32) {
    let ctx = p.ctx;
    p.logging = true;
    state(p).post_to = owner;
    start_helper(p);
    let (x, y) = parts(p).client;
    let menu = p.ctx_menu;
    p.depth = 1;
    let r = crate::win32::menu::dispatch(ctx, p, "TrackPopupMenu", &[menu, 0, x as u32, y as u32, 0, owner, 0], 7).unwrap().value;
    p.depth = 0;
    let quit = fetch_message(ctx, p, 0, WM_QUIT, WM_QUIT, true, false).filter(|m| m.message == WM_QUIT);
    let text = format!("TrackPopupMenu returned {r} quit {} {:x}", quit.is_some() as u32, quit.map_or(0, |m| m.wparam));
    line(p, text);
    while helper_busy(p) {
        spin(p, 20);
    }
    spin(p, 300);
    p.logging = false;
}

/// The probe's `make_w2_1664`: w2, shown without being activated.
fn make_w2(p: &mut Probe, scroll: bool) {
    let ctx = p.ctx;
    let class_va = p.cstr("ncmouse1600");
    let title_va = p.cstr("W2");
    const WS_VSCROLL: u32 = 0x0020_0000;
    let w2 = create_window(ctx, p, CreateParams { class: "ncmouse1600".into(), class_va, title: b"W2".to_vec(), title_va, style: WS_OVERLAPPEDWINDOW | if scroll { WS_VSCROLL } else { 0 }, x: 560, y: 100, width: 300, height: 200, ..Default::default() });
    if scroll {
        api(p, "SetScrollRange", &[w2, 1, 0, 100, 0]);
    }
    p.w2 = w2;
    show_window(ctx, p, w2, 4);
}

/// The probe's `done1664`.
fn done(p: &mut Probe) {
    let ctx = p.ctx;
    p.logging = false;
    let w2 = p.w2;
    if w2 != 0 && is_window(ctx, w2) {
        destroy_window(ctx, p, w2);
    }
    p.w2 = 0;
    let win = p.win;
    api(p, "KillTimer", &[win, 1664]);
    spin(p, 100);
}

/// The probe's `posts1664`.
fn posts(p: &mut Probe) {
    add(p, Op::Do(1 << 4));
    add(p, Op::Do(3 << 4 | 2));
    if p.w2 != 0 {
        add(p, Op::Do(5 << 4 | 1));
    }
    add(p, Op::Do(2 << 4));
}

/// The probe's `timers1664`.
fn timers(p: &mut Probe, owner: u32, ms: u32) {
    api(p, "SetTimer", &[owner, 1664, ms, 0]);
    if p.w2 != 0 {
        let w2 = p.w2;
        api(p, "SetTimer", &[w2, 1665, ms + 100, 0]);
    }
    api(p, "SetTimer", &[0, 0, ms + 200, TIMERPROC]);
}

fn escape_after(p: &mut Probe) {
    add(p, Op::Wait(300));
    add(p, Op::Key(VK_ESCAPE));
}

/// SendMessage(win, WM_SYSCOMMAND, `wp`, 0) with the helper's script,
/// as the probe's SC_MOVE and SC_SIZE steps.
fn sent_syscommand(p: &mut Probe, wp: u32) {
    let ctx = p.ctx;
    p.logging = true;
    start_helper(p);
    p.depth += 1;
    let win = p.win;
    send(ctx, p, win, WM_SYSCOMMAND, wp, 0);
    p.depth -= 1;
    while helper_busy(p) {
        spin(p, 20);
    }
    spin(p, 300);
}

/// A step of the round; OTW's lines.
fn do_step(p: &mut Probe, name: &str) -> Vec<String> {
    let ctx = p.ctx;
    let part = name.split_once(": ").unwrap().1;
    let win = p.win;
    make_w2(p, part.starts_with("scroll bar"));
    begin1664(p);
    state(p).post_to = win;
    match part {
        "popup, posted before TrackPopupMenu" => {
            post(ctx, win, WM_APP + 1, 1, 0);
            ctx.shared.borrow_mut().gui.thread_posted.push_back((p.thread, GuestMessage { hwnd: 0, message: WM_APP + 3, wparam: 3, lparam: 0 }));
            post(ctx, p.w2, WM_APP + 5, 5, 0);
            post(ctx, win, WM_APP + 2, 2, 0);
            escape_after(p);
            tracked(p, win);
        }
        "popup, posted meanwhile" => {
            add(p, Op::Wait(300));
            posts(p);
            escape_after(p);
            tracked(p, win);
        }
        "popup, timers" => {
            timers(p, win, 300);
            add(p, Op::Wait(900));
            escape_after(p);
            tracked(p, win);
        }
        "popup, sent from another thread" => {
            add(p, Op::Wait(300));
            add(p, Op::Do(4 << 4 | 3));
            escape_after(p);
            tracked(p, win);
        }
        "popup, windows invalidated" => {
            add(p, Op::Wait(300));
            add(p, Op::Do(4));
            escape_after(p);
            tracked(p, win);
        }
        "popup, WM_KEYDOWN Down then Escape posted" => {
            add(p, Op::Wait(300));
            add(p, Op::Do(5));
            add(p, Op::Wait(300));
            add(p, Op::Do(1 << 4 | 5));
            escape_after(p);
            tracked(p, win);
        }
        "popup, WM_QUIT posted" => {
            add(p, Op::Wait(300));
            add(p, Op::Do(6));
            escape_after(p);
            tracked(p, win);
        }
        "popup, the hook takes posted messages, timers, WM_MENUSELECT, Down; Up typed" => {
            timers(p, win, 900);
            add(p, Op::Wait(300));
            posts(p);
            add(p, Op::Do(5));
            add(p, Op::Wait(900));
            add(p, Op::Key(VK_UP));
            escape_after(p);
            state(p).hook_takes = true;
            tracked(p, win);
            state(p).hook_takes = false;
        }
        _ if part.starts_with("bar, ") || part.starts_with("system menu") => {
            if part.contains("F10") {
                add(p, Op::Key(VK_F10));
            } else if part.contains("File clicked") {
                let (x, y) = parts(p).item0;
                add(p, Op::Move(x, y));
                add(p, Op::Down);
                add(p, Op::Up);
            } else {
                add(p, Op::AltKey(0x20));
            }
            add(p, Op::Wait(300));
            posts(p);
            add(p, Op::Wait(900));
            add(p, Op::Key(VK_ESCAPE));
            add(p, Op::Key(VK_ESCAPE));
            timers(p, win, 1300);
            run(p);
        }
        _ if part.starts_with("SC_MOVE") || part.starts_with("SC_SIZE") => {
            add(p, Op::Wait(300));
            posts(p);
            add(p, Op::Wait(900));
            add(p, Op::Key(VK_ESCAPE));
            timers(p, win, 1000);
            sent_syscommand(p, if part.starts_with("SC_MOVE") { 0xF010 } else { 0xF000 });
        }
        _ if part.starts_with("caption dragged") || part.starts_with("right edge dragged") => {
            let (x, y) = if part.starts_with("caption") { parts(p).caption } else { parts(p).right };
            add(p, Op::Move(x, y));
            add(p, Op::Down);
            add(p, Op::Move(x + 10, y));
            add(p, Op::Wait(200));
            posts(p);
            add(p, Op::Wait(900));
            add(p, Op::Move(x + 20, y));
            add(p, Op::Up);
            timers(p, win, 1500);
            run(p);
            set_window_pos(ctx, p, win, 0, 100, 100, 400, 300, 0x14);
        }
        _ if part.starts_with("scroll bar") => {
            let w2 = p.w2;
            set_foreground_window(ctx, p, w2);
            spin(p, 200);
            state(p).post_to = w2;
            let (x, y) = {
                let shared = ctx.shared.borrow();
                let window = shared.gui.window(w2).unwrap().clone();
                let (wx, wy) = window_screen_origin(&shared.gui, w2);
                let (column, _, _) = rtl::scroll_bar_rects(&window, scroll_style(&window));
                let column = column.unwrap().offset(wx, wy);
                ((column.left + column.right) / 2, column.bottom - window.metrics.scroll_arrow() / 2)
            };
            add(p, Op::Move(x, y));
            add(p, Op::Down);
            add(p, Op::Wait(200));
            add(p, Op::Do(1 << 4));
            add(p, Op::Do(3 << 4 | 2));
            add(p, Op::Do(2 << 4));
            add(p, Op::Wait(900));
            add(p, Op::Up);
            timers(p, w2, 1400);
            run(p);
        }
        _ => {
            assert!(part.starts_with("DragDetect"), "{part}");
            let (x, y) = parts(p).client;
            add(p, Op::Move(x, y));
            add(p, Op::Down);
            add(p, Op::Wait(200));
            posts(p);
            add(p, Op::Wait(900));
            add(p, Op::Move(x + 20, y + 20));
            add(p, Op::Up);
            state(p).dd_at = true;
            timers(p, win, 1500);
            run(p);
            state(p).dd_at = false;
        }
    }
    done(p);
    core::mem::take(&mut p.lines)
}

/// The kept steps of round r1664: their names and lines.
fn kept() -> Vec<(String, Vec<String>)> {
    kept_of(KEPT_R1664)
}

/// A kept round's steps: their names and lines.
fn kept_of(kept: &str) -> Vec<(String, Vec<String>)> {
    let mut steps: Vec<(String, Vec<String>)> = Vec::new();
    for text in kept.lines() {
        if let Some(name) = text.strip_prefix("step ") {
            steps.push((name.to_string(), Vec::new()));
        } else if let (Some(step), Some(rest)) = (steps.last_mut(), text.strip_prefix("  ")) {
            if !rest.starts_with("rect ") && !rest.starts_with("SendMessage returned") {
                step.1.push(rest.to_string());
            }
        }
    }
    steps
}

/// What is compared of a step's lines. Left out: the thread timer's id
/// (Windows' own numbering); the hook's look at a menu window's own
/// WM_PAINT and at a scroll bar's own timer (0xFFFE): OTW draws its
/// menus and repeats a held arrow itself; the scroll bar's repeats past
/// the first, which come as the time goes; a line that then repeats the
/// one before. And what other issues are about: the move and size
/// loops' own input shown to the hook in OTW (#1688); the scroll bar's
/// WM_SYSCOMMAND, with the depth it gives the loop's messages (#1692); a
/// window sized by the mouse painted during the loop in OTW (#1693);
/// Alt's release after Space a WM_SYSKEYUP in OTW (#1694). In the bar's
/// File step, where a WM_ENTERIDLE falls against the owner's timer 50 ms
/// after a post: Server 2022 and 2025 differ there (the helper's Sleep
/// and the timer are not that exact), the other steps pin WM_ENTERIDLE
/// down.
fn compared(name: &str, lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut scrolled = false;
    let scroll = name.contains("scroll bar");
    let move_size = ["SC_MOVE", "SC_SIZE", "caption dragged", "right edge dragged"].iter().any(|n| name.contains(n));
    for text in lines {
        let mut text = text.clone();
        if (text.starts_with("filter ") && text.contains(" 0 WM_TIMER ")) || text.starts_with("thread 0 WM_TIMER ") {
            text = format!("{} id", text.rsplit_once(' ').unwrap().0);
        }
        if text.contains("filter 2 popup WM_PAINT") || text.contains("WM_TIMER fffe") {
            continue;
        }
        if move_size && text.starts_with("filter ") && (text.contains("WM_KEYDOWN") || text.contains("WM_LBUTTONUP")) {
            continue;
        }
        if name.contains("right edge") && text.contains("WM_PAINT") {
            continue;
        }
        if name.contains("File clicked") && text.contains("WM_ENTERIDLE") {
            continue;
        }
        if name.contains("Alt+Space") {
            text = text.replace("WM_SYSKEYUP 12", "WM_KEYUP 12");
        }
        if scroll {
            if text.contains("WM_SYSCOMMAND") {
                continue;
            }
            text = text.replace("msg 2 w2", "msg 1 w2").replace("timerproc 2", "timerproc 1");
        }
        if text.ends_with("WM_VSCROLL 1") {
            if scrolled {
                continue;
            }
            scrolled = true;
        }
        if out.last() != Some(&text) {
            out.push(text);
        }
    }
    out
}

/// Round r1664 replayed: each kept step's lines are OTW's.
#[test]
fn round_r1664_modal_loops_hand_out_the_threads_messages() {
    let ctx = context();
    let mut p = probe(&ctx);
    p.round = true;
    p.r1664 = Some(State::default());
    let gamma = p.cstr("&Gamma");
    let alpha = p.cstr("&Alpha");
    let beta = p.cstr("&Beta");
    let ctx_sub = crate::win32::menu::dispatch(&ctx, &mut p, "CreatePopupMenu", &[], 0).unwrap().value;
    let ctx_menu = crate::win32::menu::dispatch(&ctx, &mut p, "CreatePopupMenu", &[], 0).unwrap().value;
    crate::win32::menu::dispatch(&ctx, &mut p, "AppendMenuA", &[ctx_sub, 0, 203, gamma], 4);
    crate::win32::menu::dispatch(&ctx, &mut p, "AppendMenuA", &[ctx_menu, 0, 201, alpha], 4);
    crate::win32::menu::dispatch(&ctx, &mut p, "AppendMenuA", &[ctx_menu, 0x10, ctx_sub, beta], 4);
    (p.ctx_menu, p.ctx_sub) = (ctx_menu, ctx_sub);
    let thread = p.thread;
    api(&mut p, "SetWindowsHookExA", &[(-1i32) as u32, FILTER, 0, thread]);
    let steps = kept();
    let mut differ = Vec::new();
    for (name, lines) in &steps {
        let (ours, theirs) = (compared(name, &do_step(&mut p, name)), compared(name, lines));
        if ours != theirs {
            differ.push(format!("step {name}:\n  Windows:\n    {}\n  OTW:\n    {}", theirs.join("\n    "), ours.join("\n    ")));
        }
    }
    assert!(differ.is_empty(), "{} of {} steps differ:\n{}", differ.len(), steps.len(), differ.join("\n"));
    assert_eq!(steps.len(), 17);
}

#[path = "ncmouse_r1696_tests.rs"]
mod r1696;
