//! #3081: a window activated without the foreground (the rules refused
//! its program) lies under the foreground window and looks inactive.
//! Windows' part: scripts/windows-oracle/fgpass3081.c
//! (notes/fgpass3081.md, runs 52775558965 and 52777292173, Windows Server
//! 2025 and 2022).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::activation_tests::history_program;
use super::screen_tests::{another_process, end_process, process_with_window};
use super::windowpos_tests::OrderProgram;
use super::*;
use crate::win32::{foreground, kobj, zorder};

const M: u32 = 0x20;

/// The activation messages the program's window was sent, with wParam's
/// low word.
fn told(program: &OrderProgram) -> Vec<(u32, u32)> {
    program.seen.iter().filter(|s| matches!(s.1, WM_NCACTIVATE | WM_ACTIVATE | WM_SETFOCUS | WM_KILLFOCUS)).map(|s| (s.1, s.2)).collect()
}

fn programs() -> Vec<u32> {
    kobj::with(|k| k.stack.programs().to_vec())
}

/// `w-child-key`, `w-child-click-x`, `c-child-click-x`: M, shown by a
/// program that may not take the foreground, is its thread's active
/// window and has the focus (WM_ACTIVATE 1, WM_SETFOCUS), but its frame
/// is told to look inactive (WM_NCACTIVATE 0), it lies right under the
/// foreground window (`[ S M1 X ]`), and the foreground stays where it
/// was. OTW had it on top of the window the keys went to, drawn active.
/// `w-child-key-click`: the user clicks it: it has the foreground and is
/// told WM_NCACTIVATE 1 alone.
#[test]
fn a_window_refused_the_foreground_lies_under_the_foreground_window_and_looks_inactive() {
    let (user, theirs) = process_with_window("OTW_Refused_Front", WS_POPUP | WS_VISIBLE, 0, "");
    let user_pid = user.shared.borrow().pid;
    foreground::set_by_user(user_pid, theirs);
    let ctx = another_process();
    let me = ctx.shared.borrow().pid;
    let mut program = history_program(&ctx, &[M], &[]);
    // (A program not stacked yet comes in at the front.)
    zorder::publish_state(&mut ctx.shared.borrow_mut());
    assert_eq!(programs().last(), Some(&me));

    activate(&ctx, &mut program, M, 1);
    assert_eq!(foreground::current().hwnd, theirs, "refused");
    assert_eq!(told(&program), [(WM_NCACTIVATE, 0), (WM_ACTIVATE, 1), (WM_SETFOCUS, 0)]);
    {
        let gui = &ctx.shared.borrow().gui;
        assert_eq!((gui.active_hwnd, gui.focus_hwnd, gui.refused_active), (M, M, M));
        assert_eq!(gui.flashing, [M], "its taskbar button flashes");
    }
    assert!(programs().ends_with(&[me, user_pid]), "right under the foreground program: {:x?}", programs());

    program.seen.clear();
    foreground::set_by_user(me, M);
    activate(&ctx, &mut program, M, 2);
    assert_eq!(told(&program), [(WM_NCACTIVATE, 1)]);
    assert_eq!(foreground::current().hwnd, M);
    {
        let gui = &ctx.shared.borrow().gui;
        assert_eq!((gui.active_hwnd, gui.refused_active), (M, 0));
        assert!(gui.flashing.is_empty());
    }
    assert_eq!(programs().last(), Some(&me));
    end_process(&ctx);
    end_process(&user);
}

/// A window that takes the foreground is told WM_NCACTIVATE 1 as before
/// (`w-child`), and stays in front.
#[test]
fn a_window_that_takes_the_foreground_looks_active_and_stays_in_front() {
    let ctx = another_process();
    let me = ctx.shared.borrow().pid;
    let mut program = history_program(&ctx, &[M], &[]);
    foreground::set_by_user(0, 0);
    activate(&ctx, &mut program, M, 1);
    assert_eq!(foreground::current().hwnd, M);
    assert_eq!(told(&program), [(WM_NCACTIVATE, 1), (WM_ACTIVATE, 1), (WM_SETFOCUS, 0)]);
    assert_eq!(ctx.shared.borrow().gui.refused_active, 0);
    assert_eq!(programs().last(), Some(&me));
    end_process(&ctx);
}
