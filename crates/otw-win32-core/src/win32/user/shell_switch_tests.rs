//! Tests of the shell's switch to a window, the one path of a taskbar
//! click, Alt+Tab, Win+number and "Switch to it" (#3027): replayed on a
//! main window with a dialog open whose owner is disabled, as Windows'
//! modal dialogs leave it, and one whose owner is not, as LibreOffice's
//! (26.8.3 in the runner: Tools > Options is owned by the main window,
//! which stays enabled; activated as it is, the main window's title lit
//! and Esc did nothing, as in the VM).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::activation_tests::history_program;
use super::windowpos_tests::OrderProgram;

const KEPT: &str = include_str!("testdata/lastpopup3027-windows.txt");

/// The main window, its dialog, and another unowned window.
const M: u32 = 0x10;
const D: u32 = 0x20;
const N: u32 = 0x30;

/// The window Windows' Alt+Tab left in front in the kept case `case`.
fn measured(case: &str) -> u32 {
    let line = KEPT.lines().find(|l| l.starts_with(&format!("{case} alttab "))).unwrap_or_else(|| panic!("no case {case}"));
    match line.split(' ').find_map(|word| word.strip_prefix("fg=")).unwrap() {
        "M" => M,
        "D" => D,
        other => panic!("{other}"),
    }
}

/// A main window and its dialog, the dialog activated after it (`modal`:
/// the main window disabled under it), and then another program in the
/// foreground: none of them active.
fn opened(ctx: &ApiContext, modal: bool) -> OrderProgram<'_> {
    let mut program = history_program(ctx, &[M, D, N], &[D]);
    {
        let gui = &mut ctx.shared.borrow_mut().gui;
        gui.window_mut(M).unwrap().title = "Main".into();
        gui.window_mut(N).unwrap().title = "Other".into();
    }
    activate(ctx, &mut program, N, 1);
    activate(ctx, &mut program, M, 1);
    ctx.shared.borrow_mut().gui.window_mut(M).unwrap().disabled = modal;
    activate(ctx, &mut program, D, 1);
    deactivate_program(ctx, &mut program);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0);
    program
}

/// A few GetMessages: the request waiting is taken at the first.
fn pump(ctx: &ApiContext, program: &mut OrderProgram) {
    for _ in 0..10 {
        if fetch_message(ctx, program, 0, 0, 0, true, false).is_none() {
            return;
        }
    }
}

fn active_and_focus(ctx: &ApiContext) -> (u32, u32) {
    let gui = &ctx.shared.borrow().gui;
    (gui.active_hwnd, gui.focus_hwnd)
}

#[test]
fn the_switch_goes_to_the_dialog_whether_its_owner_is_disabled_or_not() {
    for (modal, case) in [(true, "modal"), (false, "modeless-popup")] {
        assert_eq!(measured(case), D, "{case}");
        let ctx = ApiContext::default();
        let mut program = opened(&ctx,modal);
        program.seen.clear();
        let front = shell_switch(&mut ctx.shared.borrow_mut().gui, M);
        assert_eq!(front, D, "{case}: the foreground window named");
        pump(&ctx, &mut program);
        assert_eq!(active_and_focus(&ctx), (D, D), "{case}");
        // The main window is not made active on the way: its title stays
        // unlit, and it is told nothing of the activation.
        assert!(!program.seen.iter().any(|&(hwnd, msg, _)| hwnd == M && matches!(msg, WM_NCACTIVATE | WM_ACTIVATE | WM_SETFOCUS)), "{case}: {:x?}", program.seen);
        assert!(program.seen.contains(&(D, WM_ACTIVATE, 1)), "{case}: {:x?}", program.seen);
    }
}

#[test]
fn a_switch_twice_and_to_the_window_in_front_keeps_the_dialog() {
    // (A second click on the button, the release after the press, Alt+Tab
    // after the click.)
    let ctx = ApiContext::default();
    let mut program = opened(&ctx,false);
    for _ in 0..3 {
        assert_eq!(shell_switch(&mut ctx.shared.borrow_mut().gui, M), D);
        pump(&ctx, &mut program);
        assert_eq!(active_and_focus(&ctx), (D, D));
    }
}

#[test]
fn no_window_named_is_the_first_on_the_taskbar_and_its_dialog() {
    let ctx = ApiContext::default();
    let mut program = opened(&ctx,false);
    // (The microphone's panel names a program, not a window.)
    ctx.shared.borrow_mut().gui.window_mut(N).unwrap().title.clear();
    assert_eq!(taskbar_windows(&ctx.shared.borrow().gui).map(|w| w.hwnd).collect::<Vec<_>>(), [M]);
    assert_eq!(shell_switch(&mut ctx.shared.borrow_mut().gui, 0), D);
    pump(&ctx, &mut program);
    assert_eq!(active_and_focus(&ctx), (D, D));
}

#[test]
fn a_program_with_no_such_window_is_asked_for_nothing() {
    let ctx = ApiContext::default();
    let _program = opened(&ctx,false);
    let gui = &mut ctx.shared.borrow_mut().gui;
    assert_eq!(shell_switch(gui, 0x99), 0x99);
    assert_eq!(gui.pending_activate, None);
}

#[test]
fn the_main_window_used_after_the_dialog_is_the_one_switched_to() {
    // (A tool window left open: Windows' `modeless-main`.)
    assert_eq!(measured("modeless-main"), M);
    let ctx = ApiContext::default();
    let mut program = opened(&ctx,false);
    activate(&ctx, &mut program, M, 1);
    deactivate_program(&ctx, &mut program);
    assert_eq!(shell_switch(&mut ctx.shared.borrow_mut().gui, M), M);
    pump(&ctx, &mut program);
    assert_eq!(active_and_focus(&ctx).0, M);
}

#[test]
fn a_plain_request_for_the_window_does_not_undo_the_switch_waiting() {
    // The foreground handed on, the shell's dialog closed over it or
    // another process's SetForegroundWindow, between the user's click and
    // the program's next look for messages: each named the main window,
    // and the last request won.
    for way in 0..2 {
        let ctx = ApiContext::default();
        let mut program = opened(&ctx,false);
        {
            let gui = &mut ctx.shared.borrow_mut().gui;
            shell_switch(gui, M);
            match way {
                0 => activate_plainly(gui, M),
                _ => assert!(activate_again(gui, M)),
            }
            assert_eq!((gui.pending_activate, gui.pending_restore), (Some(M), true), "way {way}");
        }
        pump(&ctx, &mut program);
        assert_eq!(active_and_focus(&ctx), (D, D), "way {way}");
    }
}

#[test]
fn a_plain_request_is_carried_out_as_it_is_otherwise() {
    // Alone: the window named, dialog or not (Windows' `modal sfw`).
    let ctx = ApiContext::default();
    let mut program = opened(&ctx,false);
    activate_plainly(&mut ctx.shared.borrow_mut().gui, M);
    pump(&ctx, &mut program);
    assert_eq!(active_and_focus(&ctx).0, M);
    // For another window than the one the switch waits for: the later
    // request, as before.
    let ctx = ApiContext::default();
    let mut program = opened(&ctx,false);
    {
        let gui = &mut ctx.shared.borrow_mut().gui;
        shell_switch(gui, M);
        activate_plainly(gui, N);
        assert_eq!((gui.pending_activate, gui.pending_restore), (Some(N), false));
    }
    pump(&ctx, &mut program);
    assert_eq!(active_and_focus(&ctx).0, N);
    // And a switch after a plain request is the switch.
    let ctx = ApiContext::default();
    let mut program = opened(&ctx,false);
    {
        let gui = &mut ctx.shared.borrow_mut().gui;
        activate_plainly(gui, M);
        shell_switch(gui, M);
    }
    pump(&ctx, &mut program);
    assert_eq!(active_and_focus(&ctx), (D, D));
}

#[test]
fn a_minimized_main_window_comes_back_under_its_dialog() {
    let ctx = ApiContext::default();
    let mut program = opened(&ctx,false);
    ctx.shared.borrow_mut().gui.window_mut(M).unwrap().minimized = true;
    shell_switch(&mut ctx.shared.borrow_mut().gui, M);
    pump(&ctx, &mut program);
    assert!(!ctx.shared.borrow().gui.window(M).unwrap().minimized);
    assert_eq!(active_and_focus(&ctx).0, D);
}
