//! #2367: GetMessage's and PeekMessage's window and message range
//! against Windows' answers to `gui2366.c`'s `peekwindow`, `getwindow`,
//! `range` and `getrange` parts (testdata/gui2366-windows.txt, run
//! 51925434994). A call the probe found waiting is one that finds
//! nothing here without waiting; what woke it there is then posted and
//! the call made.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gui2261b_lines::{api, both, c_hex, Sparse};
use crate::win32::gui2366_lines::starting;
use crate::win32::{GuestMessage, GuestTimer, GuestWindow, SentMessage};

const U32: &str = "USER32.dll";
const MSG: u32 = 0x3000;
const OWN: u32 = 0x0002_3670;
const OTHERS: u32 = 0x0002_3672;
const DEAD: u32 = 0x0002_3674;
const MARK: u32 = 0xDEAD_BEEF;
const APP: u32 = 0x8000;

/// The thread's window and one of another thread.
fn windows_made(ctx: &ApiContext, m: &Sparse) {
    let thread = m.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.windows.push(GuestWindow { hwnd: OWN, class: "gui2366_get".into(), width: 200, height: 100, style: 0x8000_0000, thread, visible: true, ..Default::default() });
    shared.gui.windows.push(GuestWindow { hwnd: OTHERS, class: "gui2366_main".into(), width: 200, height: 100, style: 0x8000_0000, thread: thread + 77, ..Default::default() });
}

fn post_thread(ctx: &ApiContext, m: &Sparse, message: u32, wparam: u32) {
    ctx.shared.borrow_mut().gui.thread_posted.push_back((m.current_thread(), GuestMessage { hwnd: 0, message, wparam, lparam: 0 }));
}

/// The probe's words for what waits: a thread message WM_APP+1, a
/// message WM_APP+2 to the thread's window.
fn queue(ctx: &ApiContext, m: &Sparse, queued: &str) {
    if queued.contains("a thread message") {
        post_thread(ctx, m, APP + 1, 0);
    }
    if queued.contains("window's") {
        post(ctx, OWN, APP + 2, 0, 0);
    }
}

/// The window the probe's words name.
fn filter_of(words: &str) -> u32 {
    match words {
        "its own window" => OWN,
        "a destroyed window" => DEAD,
        "another thread's window" => OTHERS,
        "the desktop window" => DESKTOP_HWND,
        hex => u32::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap_or_else(|_| panic!("{hex}")),
    }
}

/// The probe's name of a message.
fn name(message: u32) -> String {
    match message {
        0 => "WM_NULL".into(),
        WM_QUIT => "WM_QUIT".into(),
        WM_PAINT => "WM_PAINT".into(),
        WM_TIMER => "WM_TIMER".into(),
        0x405 => "WM_USER+5".into(),
        0x8001..=0x8004 => format!("WM_APP+{}", message - APP),
        other => format!("{other:#x}"),
    }
}

/// The number of a message the probe named.
fn number(word: &str) -> u32 {
    let word = word.trim_start_matches("thread:");
    match word {
        "WM_NULL" => 0,
        "WM_PAINT" => WM_PAINT,
        "WM_TIMER" => WM_TIMER,
        "WM_USER+5" => 0x405,
        "WM_KEYDOWN(A)" | "WM_KEYDOWN(B)" => WM_KEYDOWN,
        "WM_KEYUP(B)" => WM_KEYUP,
        "WM_APP+1" => APP + 1,
        "WM_APP+2" => APP + 2,
        hex => u32::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap_or_else(|_| panic!("{hex}")),
    }
}

/// The MSG a call filled (zeros before it): the message and its window
/// in the probe's words.
fn fetched(m: &mut Sparse) -> String {
    let hwnd = m.read_u32(MSG).unwrap_or(0);
    let message = m.read_u32(MSG + m.1).unwrap_or(0);
    format!("message={} for={}", name(message), if hwnd == 0 { "NULL" } else if hwnd == OWN { "its window" } else { "other" })
}

fn marked(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> (u32, u32) {
    let _ = m.write_bytes(MSG, &[0; 48]);
    ctx.shared.borrow_mut().last_error = MARK;
    let value = api(ctx, m, U32, name, args);
    (value, ctx.shared.borrow().last_error)
}

/// GetMessage(filter, min, max) as the probe's thread made it and as
/// the probe told it: at once, or waiting until one of its three
/// messages came, or through all of them.
fn get_line(ctx: &ApiContext, m: &mut Sparse, filter: u32, min: u32, max: u32) -> String {
    let ready = |m: &mut Sparse| get_refused(ctx, filter, min, max).is_some() || fetch_filtered(ctx, m, MessageFilter { hwnd: filter, min, max }, QS_ALL_KINDS, false, false).is_some();
    let mut woke = None;
    if !ready(m) {
        for wake in ["a thread message WM_APP+3", "a message WM_APP+4 to its window", "a posted WM_QUIT"] {
            match wake {
                "a thread message WM_APP+3" => post_thread(ctx, m, APP + 3, 0),
                "a message WM_APP+4 to its window" => post(ctx, OWN, APP + 4, 0, 0),
                _ => post_thread(ctx, m, WM_QUIT, 7),
            }
            if ready(m) {
                woke = Some(wake);
                break;
            }
        }
        if woke.is_none() {
            return "waits, and through a thread message, a window's and WM_QUIT".into();
        }
    }
    let (ret, error) = marked(ctx, m, "GetMessageA", &[MSG, filter, min, max]);
    let result = format!("ret={} {} err={}", ret as i32, fetched(m), c_hex(error));
    match woke {
        Some(wake) => format!("waits; returned after {wake}: {result}"),
        None => format!("returned at once: {result}"),
    }
}

/// user32's msg test waited without end in GetMessage((HWND)0xFFFF)
/// with a message posted to its thread.
#[test]
fn get_message_takes_a_window_that_is_none_as_windows_does() {
    let mut seen = 0;
    for kept in starting("getwindow ") {
        let (case, kept) = kept.split_once(": ").unwrap();
        let (filter, queued) = case.split_once(", ").unwrap();
        for (ctx, mut m) in both() {
            windows_made(&ctx, &m);
            queue(&ctx, &m, queued);
            assert_eq!(get_line(&ctx, &mut m, filter_of(filter), 0, 0), kept, "{case}, {} bytes a pointer", m.1);
        }
        seen += 1;
    }
    assert_eq!(seen, 20);
}

#[test]
fn peek_message_takes_a_window_that_is_none_as_windows_does() {
    let mut seen = 0;
    for kept in starting("peekwindow ") {
        let (case, kept) = kept.split_once(": ").unwrap();
        let (filter, queued) = case.split_once(", ").unwrap();
        for (ctx, mut m) in both() {
            windows_made(&ctx, &m);
            queue(&ctx, &m, queued);
            let (ok, error) = marked(&ctx, &mut m, "PeekMessageA", &[MSG, filter_of(filter), 0, 0, 1]);
            assert_eq!(format!("ok={ok} {} err={}", fetched(&mut m), c_hex(error)), kept, "{case}, {} bytes a pointer", m.1);
        }
        seen += 1;
    }
    assert_eq!(seen, 20);
}

/// The probe's range in a line's `MIN..MAX`.
fn range_of(words: &str) -> (u32, u32) {
    let (min, max) = words.split_once("..").unwrap();
    (number(min), number(max))
}

#[test]
fn get_message_with_a_range_answers_or_waits_as_windows_does() {
    let mut seen = 0;
    for kept in starting("getrange ") {
        let (case, kept) = kept.split_once(": ").unwrap();
        let (range, queued) = case.split_once(", ").unwrap();
        let (min, max) = range_of(range);
        for (ctx, mut m) in both() {
            windows_made(&ctx, &m);
            queue(&ctx, &m, queued);
            assert_eq!(get_line(&ctx, &mut m, 0, min, max), kept, "{case}, {} bytes a pointer", m.1);
        }
        seen += 1;
    }
    assert_eq!(seen, 27);
}

/// Every kept `range` line: what the call took is in the range as
/// [`in_range`] has it, what it left is not.
#[test]
fn a_range_takes_the_messages_windows_takes() {
    let mut seen = 0;
    for kept in starting("range ").filter(|line| line.contains(": took ")) {
        let (case, rest) = kept.split_once(": took ").unwrap();
        let (min, max) = range_of(case.rsplit(' ').next().unwrap());
        let (took, left) = rest.split_once(" (then err=0xdeadbeef); left ").unwrap();
        for word in took.split(' ').filter(|word| *word != "nothing") {
            assert!(in_range(min, max, number(word)), "{case}: {word} taken");
        }
        for word in left.split(' ').filter(|word| *word != "nothing") {
            assert!(!in_range(min, max, number(word)), "{case}: {word} left");
        }
        seen += 1;
    }
    assert_eq!(seen, 31);
}

/// The probe's `range` cases made: messages posted to the window and to
/// the thread, a window to paint and a timer due, then PeekMessage with
/// the range until it finds nothing, and with no range for the rest.
#[test]
fn peek_message_with_a_range_takes_posted_messages_paint_and_timer_as_windows_does() {
    let take = |ctx: &ApiContext, m: &mut Sparse, min: u32, max: u32| {
        let mut words = Vec::new();
        while let Some(message) = fetch_filtered(ctx, m, MessageFilter { hwnd: 0, min, max }, QS_ALL_KINDS, true, false) {
            let word = if message.message == WM_KEYDOWN { "WM_KEYDOWN(A)".to_string() } else { name(message.message) };
            words.push(format!("{}{word}", if message.hwnd == 0 { "thread:" } else { "" }));
            assert!(words.len() < 16, "{min:#x}..{max:#x}: {words:?}");
        }
        if words.is_empty() {
            words.push("nothing".into());
        }
        words
    };
    let mut seen = 0;
    for kept in starting("range posted, timer, paint ") {
        let (range, rest) = kept.split_once(": took ").unwrap();
        let (min, max) = range_of(range);
        let (took, left) = rest.split_once(" (then err=0xdeadbeef); left ").unwrap();
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        windows_made(&ctx, &m);
        post(&ctx, OWN, APP + 1, 0, 0);
        post_thread(&ctx, &m, APP + 2, 0);
        post(&ctx, OWN, 0x405, 0, 0);
        post(&ctx, OWN, WM_KEYDOWN, 0x41, 0);
        post(&ctx, OWN, 0, 0, 0);
        post(&ctx, OWN, 0xFFFF, 0, 0);
        post(&ctx, OWN, 0x18001, 0, 0);
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.timers.push(GuestTimer { hwnd: OWN, thread: 0, id: 7, interval: 60_000, proc_va: 0, due: 0 });
            shared.gui.window_mut(OWN).unwrap().internal_paint = true;
        }
        assert_eq!(take(&ctx, &mut m, min, max).join(" "), took, "{range}");
        // (What is left comes with the timer before the window to
        // paint in one of the probe's lines: compared as a set.)
        let mut rest = take(&ctx, &mut m, 0, 0);
        rest.sort();
        let mut kept_rest: Vec<&str> = left.split(' ').collect();
        kept_rest.sort();
        assert_eq!(rest, kept_rest, "{range}: left");
        seen += 1;
    }
    assert_eq!(seen, 27);
}

/// What another thread sent is carried out by a look with any range.
#[test]
fn a_sent_message_is_carried_out_whatever_the_range() {
    for kept in starting("range ").filter(|line| line.contains("a message another thread sent waiting")) {
        let (range, answer) = kept.split_once(", a message another thread sent waiting: ").unwrap();
        assert_eq!(answer, "carried out before the call=0 by the call=1");
        let (min, max) = range_of(range);
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        windows_made(&ctx, &m);
        let me = m.current_thread();
        ctx.shared.borrow_mut().gui.sent.push(SentMessage { id: 1, from: me + 77, to: me, hwnd: OWN, message: APP + 9, notify: true, ..Default::default() });
        assert_eq!(fetch_filtered(&ctx, &mut m, MessageFilter { hwnd: 0, min, max }, QS_ALL_KINDS, true, false), None, "{range}");
        assert!(!ctx.shared.borrow().gui.sent.iter().any(|sent| !sent.taken && sent.result.is_none()), "{range}: carried out");
    }
}
