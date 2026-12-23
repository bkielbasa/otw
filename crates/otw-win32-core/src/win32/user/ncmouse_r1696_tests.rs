//! The probe's round r1696 (#1696, #1687; run 51351884421, Server 2025
//! kept, Server 2022 the same but for the thread timer's id, the order
//! two windows are painted in and a list view's own timers). The loops
//! round r1664 left out, with its posts, thread messages, timers, paints
//! and a send from the helper while they run: a scroll bar's thumb
//! dragged hands them out past the WH_MSGFILTER hook (MSGF_SCROLLBAR); a
//! caption held still hands out only what is sent until it is the move
//! loop (MSGF_MOVE), maximized too, and hears it lost the mouse when that
//! wait ends; a caption button held answers what is sent and nothing
//! else; DoDragDrop dispatches the posted messages, timers and paints
//! past no hook, asks the source again after each, drops a thread
//! message, takes a posted Escape as its input and ends with E_FAIL at a
//! WM_QUIT, which it posts again; the menu's closing WM_MENUSELECT of a
//! destroyed owner and of SC_MOUSEMENU with nothing to track go to the
//! hook first. Then the order the thread's own GetMessage and
//! PeekMessage give its messages in: one queue for the ones posted to the
//! thread and to its windows; WM_QUIT once none is left, whatever the
//! filter; input after it, then WM_PAINT, then WM_TIMER; PM_QS_* taking
//! only their kinds. comctl32's steps are its own crate's
//! (`comctl32::tests::list_loops`), or follow-ups.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const KEPT_R1696: &str = include_str!("../testdata/ncmouse1600-r1696-windows.txt");
/// The probe's IDropSource and IDataObject, each with its vtable at +0x40
/// whose method i is at its code + i; DoDragDrop's effect.
const SOURCE: u32 = 0x63_0000;
const DATA: u32 = 0x63_1000;
const SOURCE_CODE: u32 = 0x40_C000;
const DATA_CODE: u32 = 0x40_C100;
const EFFECT: u32 = 0x63_2000;
const S_OK: u32 = 0;
const DRAGDROP_S_DROP: u32 = 0x0004_0100;
const DRAGDROP_S_CANCEL: u32 = 0x0004_0101;
const DRAGDROP_S_USEDEFAULTCURSORS: u32 = 0x0004_0102;
const PM_QS_INPUT: u32 = 0x0407 << 16;
const PM_QS_POSTMESSAGE: u32 = 0x0098 << 16;
const PM_QS_PAINT: u32 = 0x0020 << 16;
const PM_QS_SENDMESSAGE: u32 = 0x0040 << 16;

/// Round r1696's part of the probe.
#[derive(Default)]
pub(super) struct State {
    /// The round runs (WM_APP+9 destroys its window).
    pub(super) on: bool,
    /// win's next WM_LBUTTONDOWN starts DoDragDrop.
    pub(super) dodrag: bool,
    /// The order steps' sender thread's SendMessage, waiting.
    sender: Option<u64>,
}

fn r<'p>(p: &'p mut Probe<'_>) -> &'p mut State {
    &mut state(p).r1696
}

/// The probe's drop source and data object: QueryContinueDrag logs and
/// answers as the probe's, GiveFeedback logs; the data object has
/// nothing. None for another function.
pub(super) fn com(p: &mut Probe, func: u32, args: &[u32]) -> Option<u32> {
    match func {
        f if (SOURCE_CODE..SOURCE_CODE + 3).contains(&f) || (DATA_CODE + 1..DATA_CODE + 3).contains(&f) => Some(1),
        // QueryInterface: no other interface.
        f if f == DATA_CODE => Some(0x8000_4002),
        f if f == SOURCE_CODE + 3 => {
            let (escape, keys) = (args[1], args[2]);
            let text = format!("qcd {} esc {escape} keys {keys:x}", p.depth);
            line(p, text);
            Some(if escape != 0 {
                DRAGDROP_S_CANCEL
            } else if keys & 1 != 0 {
                S_OK
            } else {
                DRAGDROP_S_DROP
            })
        }
        f if f == SOURCE_CODE + 4 => {
            let text = format!("feedback {} {:x}", p.depth, args[1]);
            line(p, text);
            Some(DRAGDROP_S_USEDEFAULTCURSORS)
        }
        // IDataObject's others: DV_E_FORMATETC, E_NOTIMPL, OLE_E_ADVISENOTSUPPORTED.
        f if (DATA_CODE + 3..DATA_CODE + 12).contains(&f) => Some(0x8004_0064),
        _ => None,
    }
}

/// The probe's `drag1696`: DoDragDrop from win's WM_LBUTTONDOWN.
pub(super) fn drag(p: &mut Probe) -> u32 {
    let ctx = p.ctx;
    r(p).dodrag = false;
    for (object, code) in [(SOURCE, SOURCE_CODE), (DATA, DATA_CODE)] {
        p.write_u32(object, object + 0x40).unwrap();
        for index in 0..12 {
            p.write_u32(object + 0x40 + 4 * index, code + index).unwrap();
        }
    }
    p.write_u32(EFFECT, 0).unwrap();
    p.depth += 1;
    let hr = crate::win32::dragdrop::do_drag_drop(ctx, p, DATA, Some(SOURCE), 3, u64::from(EFFECT));
    p.depth -= 1;
    let effect = p.read_u32(EFFECT).unwrap();
    let text = format!("DoDragDrop {} returned {hr:x} effect {effect:x}", p.depth);
    line(p, text);
    0
}

/// The probe's `held1696`: a press held at x,y, moved by `pre` first,
/// round r1664's posts, a send from the helper, the windows invalidated,
/// then moved by dx,dy and let go; the timers come meanwhile.
fn held(p: &mut Probe, owner: u32, (x, y): (i32, i32), pre: i32, (dx, dy): (i32, i32)) {
    state(p).post_to = owner;
    add(p, Op::Move(x, y));
    add(p, Op::Down);
    if pre != 0 {
        add(p, Op::Move(x + pre, y + pre));
    }
    add(p, Op::Wait(200));
    posts(p);
    add(p, Op::Do(4 << 4 | 7));
    add(p, Op::Do(4));
    add(p, Op::Wait(900));
    add(p, Op::Move(x + dx, y + dy));
    add(p, Op::Up);
    timers(p, owner, if pre != 0 { 1900 } else { 1750 });
    run(p);
}

/// The probe's `run` of a maximized step: the window put back after.
fn restore(p: &mut Probe) {
    let ctx = p.ctx;
    let win = p.win;
    if ctx.shared.borrow().gui.window(win).is_some_and(|w| w.maximized || w.minimized) {
        show_window(ctx, p, win, 9);
    }
}

/// w2's vertical bar's thumb's middle, on the screen.
fn thumb(p: &Probe) -> (i32, i32) {
    let shared = p.ctx.shared.borrow();
    let window = shared.gui.window(p.w2).unwrap().clone();
    let (wx, wy) = window_screen_origin(&shared.gui, p.w2);
    let (column, _, _) = rtl::scroll_bar_rects(&window, scroll_style(&window));
    let column = column.unwrap().offset(wx, wy);
    let (min, max, pos, page) = window.scroll[1];
    let (start, size) = scroll_thumb(column.height(), window.metrics.scroll_arrow(), min, max, pos, page).unwrap();
    ((column.left + column.right) / 2, column.top + start + size / 2)
}

/// What a GetMessage or PeekMessage call gave, as the probe prints it;
/// a paint validated, a timer killed.
fn got(p: &mut Probe, how: &str, m: GuestMessage) {
    let name = name1664(m.message).unwrap_or_else(|| format!("0x{:x}", m.message));
    let text = format!("got {how} {} {name} {:x}", wname(p, m.hwnd), m.wparam);
    p.lines.push(text);
    if m.message == WM_PAINT {
        api(p, "ValidateRect", &[m.hwnd, 0]);
    }
    if m.message == WM_TIMER {
        api(p, "KillTimer", &[m.hwnd, m.wparam]);
    }
    answered(p);
}

/// The sender thread's SendMessage answered: it says so.
fn answered(p: &mut Probe) {
    let Some(id) = r(p).sender else { return };
    let answer = {
        let mut shared = p.ctx.shared.borrow_mut();
        let answer = shared.gui.sent.iter().find(|s| s.id == id).and_then(|s| s.result);
        if answer.is_some() {
            shared.gui.sent.retain(|s| s.id != id);
        }
        answer
    };
    if let Some(result) = answer {
        p.lines.push(format!("sender returned {result}"));
        r(p).sender = None;
    }
}

fn peek(p: &mut Probe, hwnd: u32, lo: u32, hi: u32, flags: u32) -> Option<GuestMessage> {
    (api(p, "PeekMessageA", &[MSG_VA, hwnd, lo, hi, flags]) != 0).then(|| read_message(&mut p.memory, MSG_VA))
}

/// The probe's `drain1696`: PeekMessage(PM_REMOVE | flags) until nothing.
fn drain(p: &mut Probe, how: &str, hwnd: u32, lo: u32, hi: u32, flags: u32) {
    for _ in 0..30 {
        let Some(m) = peek(p, hwnd, lo, hi, 1 | flags) else { break };
        got(p, how, m);
    }
    p.lines.push(format!("none {how}"));
    answered(p);
}

/// The probe's `peek1696`: one PeekMessage(PM_NOREMOVE).
fn peek_once(p: &mut Probe, how: &str, hwnd: u32) {
    match peek(p, hwnd, 0, 0, 0) {
        Some(m) => got(p, how, m),
        None => p.lines.push(format!("none {how}")),
    }
}

/// GetMessage `n` times or until WM_QUIT (or `until`).
fn get(p: &mut Probe, how: &str, n: usize, until: Option<u32>) {
    for _ in 0..n {
        let more = api(p, "GetMessageA", &[MSG_VA, 0, 0, 0]) != 0;
        let m = read_message(&mut p.memory, MSG_VA);
        got(p, how, m);
        if !more || Some(m.message) == until {
            break;
        }
    }
}

fn post_thread(p: &mut Probe, message: u32, wparam: u32) {
    let thread = p.thread;
    p.ctx.shared.borrow_mut().gui.thread_posted.push_back((thread, GuestMessage { hwnd: 0, message, wparam, lparam: 0 }));
}

/// A key typed: its down and up for the window with the focus.
fn key(p: &mut Probe, vk: u32) {
    for down in [true, false] {
        p.ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
    }
}

/// The probe's `posts1696`.
fn posts1696(p: &mut Probe) {
    let (ctx, win, w2) = (p.ctx, p.win, p.w2);
    post(ctx, win, WM_APP + 1, 1, 0);
    post_thread(p, WM_APP + 3, 3);
    post(ctx, w2, WM_APP + 5, 5, 0);
    post(ctx, win, WM_APP + 2, 2, 0);
    post_thread(p, WM_APP + 6, 6);
}

/// The probe's `everything1696`: win invalidated, its 1 ms timer,
/// posts, PostQuitMessage(9) among them, a key typed, WM_APP+4 sent from
/// another thread; then 200 ms.
fn everything(p: &mut Probe) {
    let (ctx, win) = (p.ctx, p.win);
    api(p, "InvalidateRect", &[win, 0, 1]);
    api(p, "SetTimer", &[win, 7, 1, 0]);
    post(ctx, win, WM_APP + 1, 1, 0);
    post_thread(p, WM_APP + 3, 3);
    api(p, "PostQuitMessage", &[9]);
    post(ctx, win, WM_APP + 2, 2, 0);
    key(p, 0x41);
    let thread = p.thread;
    let id = {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.next_sent += 1;
        let id = shared.gui.next_sent;
        shared.gui.sent.push(crate::win32::SentMessage { id, from: HELPER, to: thread, hwnd: win, message: WM_APP + 4, wparam: 4, wide: true, ..Default::default() });
        id
    };
    r(p).sender = Some(id);
    crate::win32::clock::pass(200);
}

fn order_end(p: &mut Probe) {
    drain(p, "left", 0, 0, 0, 0);
    let win = p.win;
    api(p, "KillTimer", &[win, 7]);
}

/// A step of the round; OTW's lines (None: not replayed here).
fn do_step(p: &mut Probe, name: &str) -> Option<Vec<String>> {
    let ctx = p.ctx;
    let part = name.split_once(": ").unwrap().1;
    let win = p.win;
    if part.contains("scroll bar control") || ["list view", "tree view", "trackbar", "header"].iter().any(|c| part.starts_with(c)) {
        return None;
    }
    make_w2(p, part.starts_with("scroll thumb"));
    begin(p, part.starts_with("maximized"));
    p.lines.clear();
    state(p).last.clear();
    state(p).post_to = win;
    let caption = parts(p).caption;
    match part {
        _ if part.starts_with("scroll thumb") => {
            let w2 = p.w2;
            set_foreground_window(ctx, p, w2);
            spin(p, 200);
            let at = thumb(p);
            held(p, w2, at, 10, (0, 30));
        }
        _ if part.starts_with("caption held still, sent and posted at once") => {
            let (x, y) = caption;
            add(p, Op::Move(x, y));
            add(p, Op::Down);
            add(p, Op::Do(4 << 4 | 7));
            add(p, Op::Do(1 << 4));
            add(p, Op::Wait(900));
            add(p, Op::Up);
            run(p);
        }
        _ if part.starts_with("caption held still") || part.starts_with("maximized caption") => {
            let moved = if part.ends_with("moved +20") { 20 } else { 0 };
            held(p, win, caption, 0, (moved, 0));
            restore(p);
        }
        _ if part.starts_with("close button") => {
            let at = parts(p).close;
            held(p, win, at, 0, (0, 0));
        }
        _ if part.starts_with("maximize button") => {
            let at = parts(p).max;
            held(p, win, at, 0, (-80, 40));
        }
        _ if part.starts_with("DoDragDrop") => {
            r(p).dodrag = true;
            let (x, y) = parts(p).client;
            if part.contains("let go") && part.contains("timers") {
                held(p, win, (x, y), 20, (40, 40));
            } else {
                add(p, Op::Move(x, y));
                add(p, Op::Down);
                add(p, Op::Move(x + 20, y + 20));
                add(p, Op::Wait(200));
                if !part.contains("WM_QUIT") {
                    posts(p);
                }
                add(p, if part.contains("Escape typed") {
                    Op::Key(VK_ESCAPE)
                } else if part.contains("WM_KEYDOWN Escape") {
                    Op::Do(1 << 4 | 5)
                } else {
                    Op::Do(6)
                });
                add(p, Op::Wait(600));
                add(p, Op::Move(x + 40, y + 40));
                add(p, Op::Up);
                run(p);
                let quit = fetch_message(ctx, p, 0, WM_QUIT, WM_QUIT, true, false).filter(|m| m.message == WM_QUIT);
                p.lines.push(format!("quit waiting {} {:x}", quit.is_some() as u32, quit.map_or(0, |m| m.wparam)));
            }
            r(p).dodrag = false;
        }
        "popup owned by wo, wo destroyed by a posted message" => {
            let class_va = p.cstr("ncmouse1600");
            let title_va = p.cstr("WO");
            let wo = create_window(ctx, p, CreateParams { class: "ncmouse1600".into(), class_va, title: b"WO".to_vec(), title_va, style: WS_OVERLAPPEDWINDOW, x: 200, y: 150, width: 300, height: 200, ..Default::default() });
            p.wo = wo;
            show_window(ctx, p, wo, 5);
            set_foreground_window(ctx, p, wo);
            spin(p, 200);
            add(p, Op::Wait(300));
            add(p, Op::Do(9 << 4));
            escape_after(p);
            tracked(p, wo);
            let alive = is_window(ctx, wo) as u32;
            p.lines.push(format!("wo alive {alive}"));
            p.wo = 0;
        }
        _ if part.starts_with("SC_MOUSEMENU") => {
            add(p, Op::Wait(300));
            add(p, Op::Key(VK_ESCAPE));
            sent_syscommand(p, if part.contains("HTMENU") { 0xF095 } else { 0xF090 });
        }
        _ => {
            p.logging = true;
            order(p, part);
        }
    }
    done(p);
    Some(core::mem::take(&mut p.lines))
}

/// Round r1696's #1687 steps: the thread's own calls.
fn order(p: &mut Probe, part: &str) {
    let (ctx, win, w2) = (p.ctx, p.win, p.w2);
    const APP: u32 = WM_APP;
    match part {
        "posted to windows and the thread, PeekMessage" => {
            posts1696(p);
            drain(p, "all", 0, 0, 0, 0);
        }
        "posted to windows and the thread, GetMessage" => {
            posts1696(p);
            post_thread(p, APP + 15, 15);
            get(p, "get", 30, Some(APP + 15));
        }
        "posted, filtered by window, then (HWND)-1, then any" => {
            posts1696(p);
            drain(p, "win", win, 0, 0, 0);
            drain(p, "thread", u32::MAX, 0, 0, 0);
            drain(p, "all", 0, 0, 0, 0);
        }
        "posted, filtered WM_APP+2..WM_APP+5, then any" => {
            posts1696(p);
            drain(p, "range", 0, APP + 2, APP + 5, 0);
            drain(p, "all", 0, 0, 0, 0);
        }
        "posted, PM_NOREMOVE twice, for win, then removed" => {
            posts1696(p);
            peek_once(p, "noremove", 0);
            peek_once(p, "noremove", 0);
            peek_once(p, "noremove-win", win);
            peek_once(p, "noremove-w2", w2);
            drain(p, "all", 0, 0, 0, 0);
        }
        "everything, PeekMessage any" => {
            everything(p);
            drain(p, "all", 0, 0, 0, 0);
        }
        "everything, PM_QS_PAINT, PM_QS_INPUT, PM_QS_POSTMESSAGE, PM_QS_SENDMESSAGE, any" => {
            everything(p);
            drain(p, "qs-paint", 0, 0, 0, PM_QS_PAINT);
            drain(p, "qs-input", 0, 0, 0, PM_QS_INPUT);
            drain(p, "qs-post", 0, 0, 0, PM_QS_POSTMESSAGE);
            drain(p, "qs-send", 0, 0, 0, PM_QS_SENDMESSAGE);
            drain(p, "all", 0, 0, 0, 0);
        }
        "everything, filtered by win, WM_APP..WM_APP+15, WM_TIMER, (HWND)-1, any" => {
            everything(p);
            drain(p, "win", win, 0, 0, 0);
            drain(p, "app", 0, APP, APP + 15, 0);
            drain(p, "timer", 0, WM_TIMER, WM_TIMER, 0);
            drain(p, "thread", u32::MAX, 0, 0, 0);
            drain(p, "all", 0, 0, 0, 0);
        }
        "everything, GetMessage" => {
            everything(p);
            get(p, "get", 12, None);
        }
        "a key typed, then posted to win and the thread" => {
            key(p, 0x42);
            crate::win32::clock::pass(100);
            post(ctx, win, APP + 1, 1, 0);
            post_thread(p, APP + 3, 3);
            drain(p, "all", 0, 0, 0, 0);
        }
        "timers of win, w2 and the thread, w2 invalidated, posted; for w2, WM_TIMER, any" => {
            let thread_timer = api(p, "SetTimer", &[0, 0, 1, 0]);
            api(p, "SetTimer", &[win, 7, 1, 0]);
            api(p, "SetTimer", &[w2, 8, 1, 0]);
            api(p, "InvalidateRect", &[w2, 0, 1]);
            post(ctx, win, APP + 1, 1, 0);
            post_thread(p, APP + 3, 3);
            crate::win32::clock::pass(100);
            drain(p, "w2", w2, 0, 0, 0);
            drain(p, "timer", 0, WM_TIMER, WM_TIMER, 0);
            drain(p, "all", 0, 0, 0, 0);
            api(p, "KillTimer", &[0, thread_timer]);
            api(p, "KillTimer", &[w2, 8]);
        }
        "PostQuitMessage, then posted; GetMessage" => {
            api(p, "PostQuitMessage", &[5]);
            post(ctx, win, APP + 1, 1, 0);
            post_thread(p, APP + 3, 3);
            get(p, "get", 6, None);
        }
        "PostQuitMessage, posted to win; for (HWND)-1, w2, win, any" => {
            api(p, "PostQuitMessage", &[9]);
            post(ctx, win, APP + 1, 1, 0);
            drain(p, "thread", u32::MAX, 0, 0, 0);
            drain(p, "w2", w2, 0, 0, 0);
            drain(p, "win", win, 0, 0, 0);
            drain(p, "all", 0, 0, 0, 0);
        }
        "PostQuitMessage, a key typed; PM_QS_INPUT, any" => {
            api(p, "PostQuitMessage", &[9]);
            key(p, 0x44);
            crate::win32::clock::pass(100);
            drain(p, "qs-input", 0, 0, 0, PM_QS_INPUT);
            drain(p, "all", 0, 0, 0, 0);
        }
        _ => {
            // "win invalidated[, one more thing]; PM_QS_PAINT, any"
            let what = part.strip_prefix("win invalidated").unwrap().split(';').next().unwrap();
            api(p, "InvalidateRect", &[win, 0, 1]);
            match what {
                "" => {}
                ", posted to win" => post(ctx, win, APP + 1, 1, 0),
                ", posted to the thread" => post_thread(p, APP + 3, 3),
                ", PostQuitMessage" => {
                    api(p, "PostQuitMessage", &[9]);
                }
                ", a key typed" => key(p, 0x43),
                _ => {
                    assert_eq!(what, ", its timer", "{part}");
                    api(p, "SetTimer", &[win, 7, 1, 0]);
                }
            }
            crate::win32::clock::pass(100);
            drain(p, "qs-paint", 0, 0, 0, PM_QS_PAINT);
            drain(p, "all", 0, 0, 0, 0);
        }
    }
    order_end(p);
}

/// What is compared of a step's lines. Left out: DoDragDrop's call
/// counts (the machine's); the thread timer's id (Windows' numbering);
/// a menu window's own paint and timer shown to the hook (OTW draws its
/// menus itself); where the window is when it is maximized (the work
/// area's). The order two windows are painted in (Server 2022 and 2025
/// differ) is set aside: a run of paint lines is compared sorted. For
/// the scroll thumb, as round r1664's arrow: the press's WM_SYSCOMMAND,
/// with the depth it gives the loop's messages and the capture it takes
/// again (#1692). For the caption held, as round r1664's move loop: the
/// loop's own release shown to the hook in OTW (#1688). For DoDragDrop:
/// where the helper's line falls against the next QueryContinueDrag (the
/// helper's thread prints it), and the question between two windows'
/// paints (Windows' loop dispatched both at once, OTW asks between). The
/// thread's timers due at once, for a call by range: the order of the
/// window's and the thread's (#1728).
fn compared(name: &str, lines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let scroll = name.contains("scroll thumb");
    let caption = name.contains("caption held still");
    let drag = name.contains("DoDragDrop");
    let mut paints: Vec<String> = Vec::new();
    for (index, text) in lines.iter().enumerate() {
        let mut text = text.clone();
        if text.starts_with("qcd-stats") || text.contains("popup WM_PAINT") || text.contains("filter 2 other WM_TIMER") {
            continue;
        }
        if caption && text.starts_with("filter 4 win WM_LBUTTONUP") {
            continue;
        }
        if scroll && text.ends_with("WM_CAPTURECHANGED w2") {
            continue;
        }
        if drag && (text.starts_with("helper sent returned") || (text.starts_with("qcd") && index > 0 && lines[index - 1].contains("WM_PAINT") && lines.get(index + 1).is_some_and(|l| l.contains("WM_PAINT")))) {
            continue;
        }
        if text.contains(" 0 WM_TIMER ") {
            text = format!("{} id", text.rsplit_once(' ').unwrap().0);
        }
        if name.contains("maximized") && text.starts_with("after:") {
            text = text.split_once(" zoomed").map_or(text.clone(), |(_, rest)| format!("after: zoomed{rest}"));
        }
        if scroll {
            if text.contains("WM_SYSCOMMAND") {
                continue;
            }
            text = text.replace("msg 2 w2", "msg 1 w2").replace("timerproc 2", "timerproc 1");
        }
        let kind = |t: &str| if t.contains("WM_PAINT") { 1 } else if t.starts_with("got timer ") { 2 } else { 0 };
        if paints.last().is_some_and(|l| kind(l) != kind(&text)) {
            paints.sort();
            out.append(&mut paints);
        }
        if kind(&text) != 0 {
            paints.push(text);
            continue;
        }
        if !(scroll && out.last() == Some(&text)) {
            out.push(text);
        }
    }
    paints.sort();
    out.append(&mut paints);
    out
}

/// Round r1696 replayed: each kept step's lines are OTW's.
#[test]
fn round_r1696_more_modal_loops_and_the_queues_order() {
    let ctx = context();
    let mut p = probe(&ctx);
    p.round = true;
    p.r1664 = Some(super::State::default());
    state(&mut p).r1696.on = true;
    let alpha = p.cstr("&Alpha");
    let ctx_menu = crate::win32::menu::dispatch(&ctx, &mut p, "CreatePopupMenu", &[], 0).unwrap().value;
    crate::win32::menu::dispatch(&ctx, &mut p, "AppendMenuA", &[ctx_menu, 0, 201, alpha], 4);
    p.ctx_menu = ctx_menu;
    let thread = p.thread;
    api(&mut p, "SetWindowsHookExA", &[(-1i32) as u32, FILTER, 0, thread]);
    let steps = kept_of(KEPT_R1696);
    let mut differ = Vec::new();
    let mut replayed = 0;
    for (name, lines) in &steps {
        let Some(ours) = do_step(&mut p, name) else { continue };
        replayed += 1;
        let (ours, theirs) = (compared(name, &ours), compared(name, lines));
        if ours != theirs {
            differ.push(format!("step {name}:\n  Windows:\n    {}\n  OTW:\n    {}", theirs.join("\n    "), ours.join("\n    ")));
        }
    }
    assert!(differ.is_empty(), "{} of {replayed} steps differ:\n{}", differ.len(), differ.join("\n"));
    assert_eq!((steps.len(), replayed), (42, 34));
}
