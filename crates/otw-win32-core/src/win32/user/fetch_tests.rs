//! #1687: the order a thread's GetMessage and PeekMessage give its
//! messages in, as Windows gave them (ncmouse1600.c round r1696, runs
//! 51350920258 and 51351884421, Server 2022 and 2025 alike).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::user::windowpos_tests::{Program, PROGRAM_PROC};
use crate::win32::{GuestMessage, GuestWindow, RawInput};

const WIN: u32 = 0x10;
const W2: u32 = 0x20;
const APP: u32 = 0x8000;
const PM_QS_INPUT: u32 = 0x0407 << 16;
const PM_QS_POSTMESSAGE: u32 = 0x0098 << 16;
const PM_QS_SENDMESSAGE: u32 = 0x0040 << 16;

/// Two windows of the thread.
fn two_windows() -> (ApiContext, Program) {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        for hwnd in [WIN, W2] {
            shared.gui.windows.push(GuestWindow { hwnd, class: "Main".into(), wndproc: PROGRAM_PROC, visible: true, width: 300, height: 200, ..Default::default() });
        }
        shared.gui.active_hwnd = WIN;
        shared.gui.focus_hwnd = WIN;
    }
    (ctx, Program::default())
}

/// PostThreadMessage to the program's thread.
fn post_thread(ctx: &ApiContext, message: u32, wparam: u32) {
    let thread = Program::default().current_thread();
    ctx.shared.borrow_mut().gui.thread_posted.push_back((thread, GuestMessage { hwnd: 0, message, wparam, lparam: 0 }));
}

/// The probe's posts: WM_APP+1 to win, +3 to the thread, +5 to w2, +2
/// to win, +6 to the thread.
fn posts(ctx: &ApiContext) {
    post(ctx, WIN, APP + 1, 1, 0);
    post_thread(ctx, APP + 3, 3);
    post(ctx, W2, APP + 5, 5, 0);
    post(ctx, WIN, APP + 2, 2, 0);
    post_thread(ctx, APP + 6, 6);
}

/// PeekMessage(PM_REMOVE | `flags`) until nothing: (window, message,
/// wParam) of each.
fn drain(ctx: &ApiContext, program: &mut Program, hwnd: u32, min: u32, max: u32, flags: u32) -> Vec<(u32, u32, u32)> {
    let mut got = Vec::new();
    while let Some(m) = fetch_filtered(ctx, program, MessageFilter { hwnd, min, max }, peek_kinds(flags), true, false) {
        got.push((m.hwnd, m.message, m.wparam));
        assert!(got.len() < 30);
    }
    got
}

fn key(ctx: &ApiContext, vk: u32) {
    for down in [true, false] {
        ctx.shared.borrow_mut().gui.push_input(RawInput::Key { vk, down, ch: None, origin: None, given: None });
    }
}

#[test]
fn messages_posted_to_the_thread_and_its_windows_come_in_the_order_posted() {
    let (ctx, mut program) = two_windows();
    posts(&ctx);
    let order: Vec<u32> = drain(&ctx, &mut program, 0, 0, 0, 0).iter().map(|m| m.2).collect();
    assert_eq!(order, [1, 3, 5, 2, 6]);
    // GetMessage the same.
    posts(&ctx);
    let order: Vec<u32> = (0..5).map(|_| fetch_message(&ctx, &mut program, 0, 0, 0, true, false).unwrap().wparam).collect();
    assert_eq!(order, [1, 3, 5, 2, 6]);
}

#[test]
fn a_window_filter_takes_its_own_and_hwnd_minus_one_the_threads_in_order() {
    let (ctx, mut program) = two_windows();
    posts(&ctx);
    assert_eq!(drain(&ctx, &mut program, WIN, 0, 0, 0), [(WIN, APP + 1, 1), (WIN, APP + 2, 2)]);
    assert_eq!(drain(&ctx, &mut program, u32::MAX, 0, 0, 0), [(0, APP + 3, 3), (0, APP + 6, 6)]);
    assert_eq!(drain(&ctx, &mut program, 0, 0, 0, 0), [(W2, APP + 5, 5)]);
    // A range keeps the order posted.
    posts(&ctx);
    assert_eq!(drain(&ctx, &mut program, 0, APP + 2, APP + 5, 0), [(0, APP + 3, 3), (W2, APP + 5, 5), (WIN, APP + 2, 2)]);
}

#[test]
fn wm_quit_comes_once_nothing_posted_is_left_before_input() {
    let (ctx, mut program) = two_windows();
    // Posted before and after PostQuitMessage, a key typed before.
    key(&ctx, 0x41);
    post(&ctx, WIN, APP + 1, 1, 0);
    post_thread(&ctx, APP + 3, 3);
    post_quit(&ctx, &program, 9);
    post(&ctx, WIN, APP + 2, 2, 0);
    let got = drain(&ctx, &mut program, 0, 0, 0, 0);
    let (posted, rest) = got.split_at(4);
    assert_eq!(posted, [(WIN, APP + 1, 1), (0, APP + 3, 3), (WIN, APP + 2, 2), (0, WM_QUIT, 9)]);
    assert!(rest.iter().all(|m| m.0 == WIN && [WM_KEYDOWN, WM_CHAR, WM_KEYUP].contains(&m.1)), "{rest:x?}");
    // A filter of another window or of the thread: no WM_QUIT while win's
    // message waits; win's: its message, then WM_QUIT.
    post_quit(&ctx, &program, 9);
    post(&ctx, WIN, APP + 1, 1, 0);
    assert_eq!(drain(&ctx, &mut program, u32::MAX, 0, 0, 0), []);
    assert_eq!(drain(&ctx, &mut program, W2, 0, 0, 0), []);
    assert_eq!(drain(&ctx, &mut program, WIN, 0, 0, 0), [(WIN, APP + 1, 1), (0, WM_QUIT, 9)]);
    // Win's filter while the thread's message waits: that message stays,
    // and WM_QUIT with it.
    post_quit(&ctx, &program, 9);
    post_thread(&ctx, APP + 3, 3);
    assert_eq!(drain(&ctx, &mut program, WIN, 0, 0, 0), []);
    assert_eq!(drain(&ctx, &mut program, 0, 0, 0, 0), [(0, APP + 3, 3), (0, WM_QUIT, 9)]);
}

#[test]
fn pm_qs_flags_take_only_their_kinds() {
    let (ctx, mut program) = two_windows();
    // A key typed, a posted message, WM_QUIT and win's timer, due.
    key(&ctx, 0x42);
    post(&ctx, WIN, APP + 1, 1, 0);
    post_quit(&ctx, &program, 9);
    ctx.shared.borrow_mut().gui.timers.push(crate::win32::GuestTimer { hwnd: WIN, thread: 0, id: 7, interval: 60_000, proc_va: 0, due: 0 });
    assert_eq!(drain(&ctx, &mut program, 0, 0, 0, PM_QS_SENDMESSAGE), []);
    let input = drain(&ctx, &mut program, 0, 0, 0, PM_QS_INPUT);
    assert_eq!(input.first().map(|m| m.1), Some(WM_KEYDOWN));
    assert!(input.iter().all(|m| [WM_KEYDOWN, WM_CHAR, WM_KEYUP].contains(&m.1)), "{input:x?}");
    assert_eq!(drain(&ctx, &mut program, 0, 0, 0, PM_QS_POSTMESSAGE), [(WIN, APP + 1, 1), (0, WM_QUIT, 9), (WIN, WM_TIMER, 7)]);
}

/// PostQuitMessage of the program's thread.
fn post_quit(ctx: &ApiContext, program: &Program, code: u32) {
    let thread = program.current_thread();
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.quit = true;
    shared.gui.quit_code = code;
    shared.gui.quit_thread = thread;
}
