//! #3080: who gets the foreground when a dialog owned by a window of
//! another process goes, and what becomes of a window that could not take
//! it when asked. Windows' part: scripts/windows-oracle/fgpass3081.c
//! (notes/fgpass3081.md, runs 52775558965 and 52777292173, Windows Server
//! 2025 and 2022).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::activation_tests::history_program;
use super::message_tests::Sparse;
use super::screen_tests::{another_process, end_process, process_with_window};
use super::*;
use crate::win32::foreground;
use crate::win32::kobj;
use crate::win32::xmsg;
use crate::win32::GuestWindow;

const CONSOLE: u32 = 0x70;
const BROWSER: u32 = 0x50;
const OLDER: u32 = 0x30;
const DIALOG: u32 = 0x20;

/// A program with one window on show.
fn program_with(hwnd: u32, class: &str) -> (ApiContext, u32) {
    let ctx = another_process();
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, class: class.into(), style: WS_POPUP | WS_CAPTION, visible: true, width: 300, height: 200, ..Default::default() });
    let pid = ctx.shared.borrow().pid;
    (ctx, pid)
}

/// What `ctx`'s process was asked to activate, taken from its inbox.
fn asked(ctx: &ApiContext) -> Option<u32> {
    xmsg::take(ctx);
    ctx.shared.borrow_mut().gui.pending_activate.take()
}

fn disable(ctx: &ApiContext, hwnd: u32, disabled: bool) {
    ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().disabled = disabled;
}

/// The windows that had the foreground, the last first.
fn remembered() -> Vec<u32> {
    kobj::with(|k| k.recent_but(0, 0)).into_iter().map(|(_, hwnd)| hwnd).collect()
}

/// Firefox's Open dialog is its utility process's, owned by the browser's
/// window, which the browser disables itself and enables only once the
/// dialog went. A console was in use before the browser. Windows gives the
/// disabled owner the activation, the focus and the foreground (pre-file,
/// pre-box, pre-msgbox: WM_NCACTIVATE 1, WM_ACTIVATE 1, WM_SETFOCUS with
/// the window disabled, fg=S); OTW asked it, it declined as any disabled
/// window, and the console came up and got the keys.
#[test]
fn a_disabled_owner_in_another_process_gets_the_foreground_when_its_dialog_goes() {
    let ctx = ApiContext::default();
    let me = ctx.shared.borrow().pid;
    let (console, console_pid) = program_with(CONSOLE, "ConsoleWindowClass");
    let (browser, browser_pid) = program_with(BROWSER, "MozillaWindowClass");
    kobj::with(|k| {
        k.set_foreground(console_pid, CONSOLE);
        k.set_foreground(browser_pid, BROWSER);
    });
    let mut program = history_program(&ctx, &[DIALOG], &[]);
    ctx.shared.borrow_mut().gui.window_mut(DIALOG).unwrap().owner = BROWSER;
    disable(&browser, BROWSER, true);
    foreground::set_by_user(me, DIALOG);
    activate(&ctx, &mut program, DIALOG, 1);
    assert_eq!(foreground::current().hwnd, DIALOG);

    destroy_window(&ctx, &mut program, DIALOG);
    assert_eq!(asked(&browser), Some(BROWSER), "the owner, disabled as it is");
    assert_eq!(asked(&console), None, "not the window in use before it");
    assert!(kobj::with(|k| k.take_foreground(browser_pid, BROWSER)), "nobody took the foreground meanwhile");
    assert_eq!(remembered(), [BROWSER, CONSOLE]);
    end_process(&browser);
    end_process(&console);
}

/// A disabled window that does not own the window that went is passed
/// over (the one in use before it is asked), but it is not forgotten:
/// enabled again, it is the next to have the foreground when the window
/// that got it instead goes. OTW dropped it, so that with the console
/// closed an older program's window came up, not the browser's.
#[test]
fn a_window_disabled_when_asked_is_passed_over_and_still_remembered() {
    let ctx = ApiContext::default();
    let me = ctx.shared.borrow().pid;
    let (older, older_pid) = program_with(OLDER, "MozillaWindowClass");
    let (console, console_pid) = program_with(CONSOLE, "ConsoleWindowClass");
    let (browser, browser_pid) = program_with(BROWSER, "MozillaWindowClass");
    kobj::with(|k| {
        k.set_foreground(older_pid, OLDER);
        k.set_foreground(console_pid, CONSOLE);
        k.set_foreground(browser_pid, BROWSER);
    });
    // (A window nobody owns.)
    let mut program = history_program(&ctx, &[DIALOG], &[]);
    disable(&browser, BROWSER, true);
    foreground::set_by_user(me, DIALOG);
    activate(&ctx, &mut program, DIALOG, 1);
    destroy_window(&ctx, &mut program, DIALOG);
    assert_eq!(asked(&browser), None, "disabled: it declines");
    assert_eq!(asked(&console), Some(CONSOLE), "the one in use before it");
    assert_eq!(asked(&older), None);
    assert_eq!(remembered(), [BROWSER, CONSOLE, OLDER], "the browser's window where it was");
    assert!(kobj::with(|k| k.take_foreground(console_pid, CONSOLE)));

    // The browser enables its window; the console closes (`exit`).
    disable(&browser, BROWSER, false);
    end_process(&console);
    assert_eq!(asked(&browser), Some(BROWSER), "the window in use before the console");
    assert_eq!(asked(&older), None, "not the program in use long before");
    end_process(&browser);
    end_process(&older);
}

/// Each window asked in turn declines: the asking goes on to older
/// windows only and ends (none is asked twice).
#[test]
fn windows_that_decline_are_each_asked_once() {
    let ctx = ApiContext::default();
    let me = ctx.shared.borrow().pid;
    let (older, older_pid) = program_with(OLDER, "MozillaWindowClass");
    let (browser, browser_pid) = program_with(BROWSER, "MozillaWindowClass");
    kobj::with(|k| {
        k.set_foreground(older_pid, OLDER);
        k.set_foreground(browser_pid, BROWSER);
    });
    let mut program = history_program(&ctx, &[DIALOG], &[]);
    disable(&browser, BROWSER, true);
    disable(&older, OLDER, true);
    foreground::set_by_user(me, DIALOG);
    activate(&ctx, &mut program, DIALOG, 1);
    destroy_window(&ctx, &mut program, DIALOG);
    assert_eq!(asked(&browser), None);
    assert_eq!(asked(&older), None);
    assert_eq!(asked(&browser), None, "not asked again");
    assert_eq!(asked(&older), None);
    assert_eq!(foreground::current().hwnd, 0, "nobody has it");
    assert_eq!(remembered(), [BROWSER, OLDER]);
    end_process(&browser);
    end_process(&older);
}

/// The same in one process: the popup's owner, disabled by the program
/// (not by a dialog of OTW's, which enables it before it goes), is
/// activated when the popup is destroyed; a disabled window that does not
/// own it is not.
#[test]
fn a_disabled_owner_of_this_process_is_activated_when_its_popup_goes() {
    let (owner, popup, other) = (0x10, 0x20, 0x40);
    for owned in [true, false] {
        let ctx = ApiContext::default();
        let owned_ones = [popup];
        let mut program = history_program(&ctx, &[owner, popup, other], if owned { &owned_ones } else { &[] });
        activate(&ctx, &mut program, other, 1);
        activate(&ctx, &mut program, owner, 1);
        activate(&ctx, &mut program, popup, 1);
        disable(&ctx, owner, true);
        destroy_window(&ctx, &mut program, popup);
        let expected = if owned { owner } else { other };
        assert_eq!(ctx.shared.borrow().gui.active_hwnd, expected, "owned: {owned}");
        assert_eq!(foreground::current().hwnd, expected, "owned: {owned}");
    }
}

/// Firefox names a hidden child of its window as its file dialogs' parent
/// (its ScopedRtlShimWindow): the dialog's owner is the window that child
/// is in, in another process as in one, so that window has the foreground
/// when the dialog goes. OTW kept the child as the owner.
#[test]
fn a_child_window_of_another_process_named_as_parent_gives_its_top_level_window_as_owner() {
    const SHIM: u32 = 0x58;
    let (browser, browser_pid) = program_with(BROWSER, "MozillaWindowClass");
    let (console, console_pid) = program_with(CONSOLE, "ConsoleWindowClass");
    kobj::with(|k| {
        k.embed.note_parent(browser_pid, SHIM, BROWSER);
        k.set_foreground(console_pid, CONSOLE);
        k.set_foreground(browser_pid, BROWSER);
    });
    disable(&browser, BROWSER, true);
    let (ctx, dialog) = process_with_window("OTW_Shim_Dialog", WS_POPUP | WS_CAPTION, SHIM, "");
    assert_eq!(ctx.shared.borrow().gui.window(dialog).map(|w| w.owner), Some(BROWSER));
    let pid = ctx.shared.borrow().pid;
    let mut memory = Sparse(Default::default(), crate::win32::tid::first_thread(pid));
    foreground::set_by_user(pid, dialog);
    show_window(&ctx, &mut memory, dialog, 5);
    activate(&ctx, &mut memory, dialog, 1);
    assert_eq!(foreground::current().hwnd, dialog);
    destroy_window(&ctx, &mut memory, dialog);
    assert_eq!(asked(&browser), Some(BROWSER));
    assert_eq!(asked(&console), None);
    end_process(&browser);
    end_process(&console);
    end_process(&ctx);
}
