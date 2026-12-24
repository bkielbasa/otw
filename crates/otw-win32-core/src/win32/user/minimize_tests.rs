//! Tests of minimizing, restoring and the foreground.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::windowpos_tests::{DefProgram, PROGRAM_PROC, Program};

pub(super) const FRAME_WINDOW: u32 = 0x00CF_0000;

pub(super) fn framed_window(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.windows.push(GuestWindow { hwnd: 0x10, class: "MozillaWindowClass".into(), style: FRAME_WINDOW, wndproc: PROGRAM_PROC, visible: true, x: 50, y: 40, width: 800, height: 600, ..Default::default() });
    shared.gui.active_hwnd = 0x10;
}

/// The messages of `sent` that `minimize_and_restore` tests look at.
fn window_state_messages(sent: &[(u32, u32, u32, (bool, bool), u32)]) -> Vec<(u32, u32, (bool, bool))> {
    sent.iter()
        .filter(|m| matches!(m.1, WM_QUERYOPEN | WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED | WM_SIZE | WM_SYSCOMMAND))
        .map(|m| (m.1, m.2, m.3))
        .collect()
}

#[test]
fn a_window_minimized_and_restored_hears_its_frame_change_and_size_as_on_windows() {
    // #683: Firefox reads its size mode from GetWindowPlacement when
    // WM_WINDOWPOSCHANGED says SWP_FRAMECHANGED (nsWindow::
    // OnWindowPosChanged); it stops presenting while minimized and
    // starts again only once a restore tells it so. ShowWindow's
    // minimize and restore go through SetWindowPos with the frame
    // changed, as Windows' (and Wine's WINPOS_ShowWindow) do.
    let ctx = ApiContext::default();
    framed_window(&ctx);
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    show_window(&ctx, &mut program, 0x10, 6);
    let minimized = (true, false);
    assert_eq!(
        window_state_messages(&program.sent),
        [(WM_WINDOWPOSCHANGING, 0, minimized), (WM_WINDOWPOSCHANGED, 0, minimized), (WM_SIZE, 1, minimized)]
    );
    let changed = program.sent.iter().find(|m| m.1 == WM_WINDOWPOSCHANGED).unwrap().4;
    assert_eq!(changed & 0x37, 0x37, "SWP_NOSIZE|NOMOVE|NOZORDER|NOACTIVATE|FRAMECHANGED: {changed:#x}");
    let size = program.sent.iter().find(|m| m.1 == WM_SIZE).map(|m| m.2);
    assert_eq!(size, Some(1), "SIZE_MINIMIZED");
    // Restored: asked first, then the frame changes back, SIZE_RESTORED
    // with the client size, and the whole window is to be painted.
    program.sent.clear();
    ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().update = Default::default();
    show_window(&ctx, &mut program, 0x10, 9);
    let normal = (false, false);
    assert_eq!(
        window_state_messages(&program.sent),
        [(WM_QUERYOPEN, 0, minimized), (WM_WINDOWPOSCHANGING, 0, normal), (WM_WINDOWPOSCHANGED, 0, normal), (WM_SIZE, 0, normal)]
    );
    let changed = program.sent.iter().find(|m| m.1 == WM_WINDOWPOSCHANGED).unwrap().4;
    assert_eq!(changed & 0x20, 0x20, "SWP_FRAMECHANGED");
    assert_eq!(changed & 0x10, 0, "not SWP_NOACTIVATE: Firefox ignores a frame change of a minimized window that is not activated");
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(0x10).unwrap();
    assert_eq!(window.update.bounds(), Rect::new(0, 0, client_size(window).0, client_size(window).1), "the whole client area is repainted");
    assert_eq!(shared.gui.active_hwnd, 0x10, "activated");
}

#[test]
fn the_size_minimized_window_has_no_client_area() {
    let ctx = ApiContext::default();
    framed_window(&ctx);
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    show_window(&ctx, &mut program, 0x10, 2);
    let size: Vec<_> = program.sent.iter().filter(|m| m.1 == WM_SIZE).map(|m| m.2).collect();
    assert_eq!(size, [1]);
    // WM_SIZE's lparam: not in the record; DefWindowProc sends 0 x 0.
    let mut plain = Program::default();
    ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().minimized = true;
    def_window_proc(&ctx, &mut plain, 0x10, WM_WINDOWPOSCHANGED, 0, 0);
    let wp = scratch(&ctx, 48);
    crate::win32::x64::View::new(&mut plain, &crate::win32::x64::WINDOWPOS, wp).set(&mut plain, 6, 0x37);
    def_window_proc(&ctx, &mut plain, 0x10, WM_WINDOWPOSCHANGED, 0, wp);
    assert_eq!(plain.sent, [(0x10, WM_SIZE, 1, 0)]);
}

#[test]
fn a_window_minimized_from_maximized_is_restored_maximized() {
    let ctx = ApiContext::default();
    framed_window(&ctx);
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    show_window(&ctx, &mut program, 0x10, 3);
    let maximized_rect = ctx.shared.borrow().gui.window(0x10).map(|w| (w.x, w.y, w.width, w.height));
    show_window(&ctx, &mut program, 0x10, 6);
    program.sent.clear();
    show_window(&ctx, &mut program, 0x10, 9);
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(0x10).unwrap();
    assert!(window.maximized && !window.minimized);
    assert_eq!(Some((window.x, window.y, window.width, window.height)), maximized_rect);
    drop(shared);
    let size: Vec<_> = program.sent.iter().filter(|m| m.1 == WM_SIZE).map(|m| m.2).collect();
    assert_eq!(size, [2], "SIZE_MAXIMIZED");
    // Restored again from maximized: its size from before.
    show_window(&ctx, &mut program, 0x10, 9);
    let shared = ctx.shared.borrow();
    let window = shared.gui.window(0x10).unwrap();
    assert!(!window.maximized);
    assert_eq!((window.x, window.y, window.width, window.height), (50, 40, 800, 600));
}

#[test]
fn a_window_that_refuses_wm_queryopen_stays_minimized() {
    let ctx = ApiContext::default();
    framed_window(&ctx);
    ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().minimized = true;
    // Program answers 0 to everything: it refuses.
    let mut program = Program::default();
    show_window(&ctx, &mut program, 0x10, 9);
    assert_eq!(program.sent.iter().map(|m| m.1).collect::<Vec<_>>(), [WM_QUERYOPEN]);
    assert!(ctx.shared.borrow().gui.window(0x10).unwrap().minimized);
}

#[test]
fn the_taskbar_restores_a_minimized_window_with_sc_restore() {
    // #683: Windows' taskbar sends WM_SYSCOMMAND SC_RESTORE to a
    // minimized window it brings back; DefWindowProc restores it.
    let ctx = ApiContext::default();
    framed_window(&ctx);
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    show_window(&ctx, &mut program, 0x10, 6);
    program.sent.clear();
    activate_from_taskbar(&mut ctx.shared.borrow_mut().gui, 0x10);
    // The pending activation is handled before any message is taken.
    let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
    let messages = window_state_messages(&program.sent);
    assert_eq!(messages.first(), Some(&(WM_SYSCOMMAND, 0xF120, (true, false))), "{messages:x?}");
    assert!(messages.contains(&(WM_SIZE, 0, (false, false))), "{messages:x?}");
    let shared = ctx.shared.borrow();
    assert!(!shared.gui.window(0x10).unwrap().minimized);
    assert_eq!(shared.gui.active_hwnd, 0x10);
}

#[test]
fn a_window_is_restored_from_the_taskbar_on_its_own_thread() {
    // #683: Firefox's other threads pump messages too. The taskbar's
    // restore taken by one of them ran the main window's procedure on
    // it, and Gecko crashed (nsThread::DispatchToQueue on a thread
    // that was not the main one).
    let ctx = ApiContext::default();
    framed_window(&ctx);
    ctx.shared.borrow_mut().gui.window_mut(0x10).unwrap().thread = 1;
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 1 };
    show_window(&ctx, &mut program, 0x10, 6);
    activate_from_taskbar(&mut ctx.shared.borrow_mut().gui, 0x10);
    program.thread = 2;
    // The pending activation is handled before any message is taken.
    let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
    assert!(ctx.shared.borrow().gui.window(0x10).unwrap().minimized, "another thread leaves it");
    assert_eq!(ctx.shared.borrow().gui.pending_activate, Some(0x10));
    // Its own thread, waiting in MsgWaitForMultipleObjects as
    // Firefox's main thread does when idle, wakes for it; another does not.
    assert!(messages_for(&ctx.shared.borrow().gui, 0, 1));
    assert!(!messages_for(&ctx.shared.borrow().gui, 0, 2));
    assert!(messages_for_filter(&ctx.shared.borrow().gui, 0, 1, MessageFilter::default()));
    program.thread = 1;
    // The pending activation is handled before any message is taken.
    let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
    assert!(!ctx.shared.borrow().gui.window(0x10).unwrap().minimized);
    assert_eq!(ctx.shared.borrow().gui.pending_activate, None);
}

#[test]
fn a_window_hears_its_program_lost_the_foreground_on_its_own_thread() {
    // #713: a drop of Firefox's picture on the desktop or into another
    // program gives that one the foreground. The deactivation taken by
    // whichever of Firefox's threads pumped first ran the main
    // window's WM_ACTIVATE and WM_KILLFOCUS on it: Gecko stopped on
    // MOZ_RELEASE_ASSERT(NS_IsMainThread()), or later crashed in
    // nsThread::DispatchToQueue (a thread without an event queue).
    let ctx = ApiContext::default();
    framed_window(&ctx);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.window_mut(0x10).unwrap().thread = 1;
        shared.gui.focus_hwnd = 0x10;
        shared.gui.pending_deactivate = true;
    }
    // Another thread of the program, pumping messages (it asserts
    // each window procedure runs on its window's thread): it leaves it.
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 2 };
    let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
    assert!(program.sent.is_empty(), "{:x?}", program.sent);
    assert!(ctx.shared.borrow().gui.pending_deactivate);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0x10);
    // The window's thread, idle in MsgWaitForMultipleObjects as
    // Firefox's main thread is, wakes for it; another one does not.
    assert!(deactivation_waits_for(&ctx.shared.borrow().gui, 1));
    assert!(!deactivation_waits_for(&ctx.shared.borrow().gui, 2));
    assert!(messages_for(&ctx.shared.borrow().gui, 0, 1));
    assert!(!messages_for(&ctx.shared.borrow().gui, 0, 2));
    assert!(messages_for_filter(&ctx.shared.borrow().gui, 0, 1, MessageFilter::default()));
    assert!(!messages_for_filter(&ctx.shared.borrow().gui, 0, 2, MessageFilter::default()));
    // Its own thread takes it: the window is inactive and loses the focus.
    program.thread = 1;
    let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
    let heard: Vec<u32> = program.sent.iter().map(|m| m.1).collect();
    assert_eq!(heard.iter().filter(|&&m| matches!(m, WM_NCACTIVATE | WM_ACTIVATE | WM_ACTIVATEAPP | WM_KILLFOCUS)).copied().collect::<Vec<_>>(), [WM_NCACTIVATE, WM_ACTIVATE, WM_ACTIVATEAPP, WM_KILLFOCUS]);
    let shared = ctx.shared.borrow();
    assert!(!shared.gui.pending_deactivate);
    assert_eq!((shared.gui.active_hwnd, shared.gui.focus_hwnd), (0, 0));
}

#[test]
fn a_deactivation_with_no_active_window_is_any_threads() {
    // Nothing to tell (the active window went meanwhile): whichever
    // thread looks clears it, and nobody waits for it for good.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().gui.pending_deactivate = true;
    assert!(deactivation_waits_for(&ctx.shared.borrow().gui, 7));
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 7 };
    let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
    assert!(!ctx.shared.borrow().gui.pending_deactivate);
    assert!(program.sent.is_empty());
}

#[test]
fn only_the_taskbar_brings_a_minimized_window_back() {
    // #698: Firefox minimized came back on its own when another
    // program started or a dialog of the shell's closed. Windows
    // activates a minimized window without restoring it, and never
    // gives the activation back to one.
    let ctx = ApiContext::default();
    framed_window(&ctx);
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    show_window(&ctx, &mut program, 0x10, 6);
    assert!(!activate_again(&mut ctx.shared.borrow_mut().gui, 0x10), "a shell dialog closing");
    assert_eq!(ctx.shared.borrow().gui.pending_activate, None);
    // Another process's SetForegroundWindow: activated, still minimized.
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.pending_activate = Some(0x10);
        shared.gui.pending_restore = false;
    }
    program.sent.clear();
    let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
    assert!(ctx.shared.borrow().gui.window(0x10).unwrap().minimized);
    assert!(!program.sent.iter().any(|m| m.1 == WM_SYSCOMMAND || m.1 == WM_QUERYOPEN), "{:x?}", program.sent);
    assert_eq!(ctx.shared.borrow().gui.active_hwnd, 0x10);
    // The taskbar's: restored.
    activate_from_taskbar(&mut ctx.shared.borrow_mut().gui, 0x10);
    let _ = fetch_message(&ctx, &mut program, 0, 0, 0, true, false);
    assert!(!ctx.shared.borrow().gui.window(0x10).unwrap().minimized);
    assert!(!ctx.shared.borrow().gui.pending_restore);
    // A window that is not minimized is activated again.
    assert!(activate_again(&mut ctx.shared.borrow_mut().gui, 0x10));
    assert_eq!(ctx.shared.borrow().gui.pending_activate, Some(0x10));
    assert!(!ctx.shared.borrow().gui.pending_restore);
}

#[test]
fn a_minimized_foreground_window_is_the_foreground_no_longer() {
    // #698: the shell gave the foreground back to the window that had
    // it before its Run box, a minimized one, and restored it.
    let ctx = ApiContext::default();
    let pid = ctx.shared.borrow().pid;
    framed_window(&ctx);
    let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
    let foreground = || {
        let fg = crate::win32::foreground::current();
        (fg.pid, fg.hwnd)
    };
    crate::win32::foreground::set_by_user(pid, 0x10);
    assert_eq!(foreground(), (pid, 0x10));
    show_window(&ctx, &mut program, 0x10, 6);
    // No window has it then.
    assert_eq!(foreground(), (pid, 0));
}

#[test]
fn the_window_activated_when_a_program_ends_is_the_top_one_not_minimized() {
    // #698: the next program's first window, minimized or not, was
    // activated (and restored) when the foreground program ended.
    let mut gui = GuiState::default();
    for (hwnd, minimized) in [(0x10, false), (0x20, false), (0x30, true)] {
        gui.windows.push(GuestWindow { hwnd, visible: true, minimized, width: 100, height: 100, ..Default::default() });
    }
    gui.windows.push(GuestWindow { hwnd: 0x40, visible: true, style: WS_CHILD, parent: 0x10, width: 10, height: 10, ..Default::default() });
    assert_eq!(gui.window_to_activate_next(), Some(0x20));
    gui.windows[1].minimized = true;
    assert_eq!(gui.window_to_activate_next(), Some(0x10));
    gui.windows[0].minimized = true;
    assert_eq!(gui.window_to_activate_next(), None, "every one minimized: none");
}

/// #1829: a program started with a show command (STARTUPINFO's
/// wShowWindow: ShellExecute's nShow or its shortcut's) shows its main
/// window so when it asks for SW_SHOWDEFAULT, as its WinMain's nCmdShow
/// says (SW_SHOWMAXIMIZED: maximized and active; SW_SHOWMINNOACTIVE:
/// minimized, not active; SW_HIDE: not on show); started with none, as
/// before. Other commands, and children, are as they are.
#[test]
fn show_default_shows_as_the_program_was_started() {
    assert_eq!(show_default(Some(3), false, 10), 3);
    assert_eq!(show_default(Some(3), false, 5), 5, "only SW_SHOWDEFAULT");
    assert_eq!(show_default(Some(3), true, 10), 10, "not a child");
    assert_eq!(show_default(None, false, 10), 10);
    assert_eq!(show_default(Some(10), false, 10), 10);
    for (startup, visible, maximized, minimized, active) in [(Some(3), true, true, false, true), (Some(7), true, false, true, false), (Some(0), false, false, false, false), (None, true, false, false, true)] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().startup_show = startup;
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x10, class: "Main".into(), style: FRAME_WINDOW, wndproc: PROGRAM_PROC, x: 50, y: 40, width: 400, height: 300, ..Default::default() });
        let mut program = DefProgram { ctx: &ctx, memory: crate::win32::nt6::testing::Sparse::new(4), sent: Vec::new(), thread: 0 };
        show_window(&ctx, &mut program, 0x10, 10);
        let shared = ctx.shared.borrow();
        let window = shared.gui.window(0x10).unwrap();
        assert_eq!((window.visible, window.maximized, window.minimized, shared.gui.active_hwnd == 0x10), (visible, maximized, minimized, active), "started with {startup:?}");
    }
}
