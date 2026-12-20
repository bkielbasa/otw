//! Tests of messages to windows of other threads, hooks and the window tree.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::GuestWindow;
use super::message_tests::{PBM_GETPOS, PBM_SETPOS, SEND_CALLBACK, Sparse, sent, with_progress_bar};

#[test]
fn messages_to_own_windows_are_delivered_at_once() {
    let ctx = with_progress_bar(0x300, 1);
    let mut memory = Sparse(Default::default(), 1);
    assert_eq!(send_across_threads(&ctx, &mut memory, false, &[0x300, PBM_SETPOS, 5, 0]), None);
    // Windows of any thread, and broadcasts, too.
    ctx.shared.borrow_mut().gui.windows[0].thread = 0;
    memory.1 = 2;
    assert_eq!(send_across_threads(&ctx, &mut memory, false, &[0x300, PBM_SETPOS, 5, 0]), None);
    assert_eq!(send_across_threads(&ctx, &mut memory, false, &[0xFFFF, PBM_SETPOS, 5, 0]), None);
    assert!(ctx.shared.borrow().gui.sent.is_empty());
}

#[test]
fn the_window_thread_delivers_what_others_send() {
    let ctx = with_progress_bar(0x300, 2);
    ctx.shared.borrow_mut().gui.sent.push(sent(3, 0x300, PBM_SETPOS, 40));
    {
        let shared = ctx.shared.borrow();
        assert!(messages_for(&shared.gui, 0, 2), "the window's thread is told");
        assert!(!messages_for(&shared.gui, 0, 3), "the sender is not");
    }
    // Not by another thread.
    let mut memory = Sparse(Default::default(), 3);
    assert!(!deliver_sent(&ctx, &mut memory));
    // By the window's own: the procedure ran there, the sender has the
    // result.
    memory.1 = 2;
    assert!(deliver_sent(&ctx, &mut memory));
    assert_eq!(progress_pos(&ctx, &mut memory), 40);
    let entry = ctx.shared.borrow().gui.sent[0];
    assert!(entry.taken);
    assert_eq!(entry.result, Some(0), "PBM_SETPOS answers the old position");
    assert!(!messages_for(&ctx.shared.borrow().gui, 0, 2));
    assert!(!deliver_sent(&ctx, &mut memory), "each is delivered once");
}

fn progress_pos(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
    crate::win32::controls::progress_proc(ctx, memory, 0x300, PBM_GETPOS, 0, 0)
}

#[test]
fn the_sender_takes_its_answer_when_the_call_is_made_again() {
    let ctx = with_progress_bar(0x300, 2);
    let mut answered = sent(3, 0x300, PBM_SETPOS, 40);
    answered.taken = true;
    answered.result = Some(7);
    ctx.shared.borrow_mut().gui.sent.push(answered);
    let mut memory = Sparse(Default::default(), 3);
    assert_eq!(send_across_threads(&ctx, &mut memory, false, &[0x300, PBM_SETPOS, 40, 0]), Some(7));
    assert!(ctx.shared.borrow().gui.sent.is_empty());
}

/// A 64-bit program's threads, one on the CPU at a time (`thread`):
/// a thread that waits comes off it (the call is made again when it
/// is back), and each call into the program is noted with the thread
/// it ran on: a window procedure's four arguments, or a hook's code,
/// wParam and the wParam and lParam of the structure it was handed.
struct Threads64 {
    memory: crate::win32::nt6::testing::Sparse,
    thread: u32,
    calls: Vec<(u32, u32, Vec<u64>)>,
}

const USER_MESSAGE: u32 = 0x400;
const PROC_2: u32 = 0x0040_2000;
const PROC_3: u32 = 0x0040_3000;
const CWP_HOOK: u32 = 0x0040_4000;
const RET_HOOK: u32 = 0x0040_5000;
/// What PROC_2 answers: a value that does not fit 32 bits.
const ANSWER_2: u64 = 0x0000_7FF6_0000_0042;

impl GuestMemory for Threads64 {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn suspend_thread(&mut self) -> bool {
        true
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.call_guest_wide(func as u32, args)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        let noted = match func {
            CWP_HOOK | RET_HOOK => {
                let layout = if func == CWP_HOOK { crate::win32::x64::CWPSTRUCT } else { crate::win32::x64::CWPRETSTRUCT };
                let first = usize::from(func == RET_HOOK);
                let view = crate::win32::x64::View::new(self, &layout, args[2] as u32);
                vec![args[0], args[1], view.get(self, first + 1), view.get(self, first)]
            }
            _ => args.to_vec(),
        };
        self.calls.push((self.thread, func, noted));
        Some(match func {
            PROC_2 => ANSWER_2,
            PROC_3 => 7,
            _ => 0,
        })
    }
}

/// #839: a 64-bit program's SendMessage to a window of another thread
/// was carried out by the sender, on its own thread (so the window's
/// thread's WH_CALLWNDPROC hooks never ran: WCTOMB.EXE's
/// cwp-other-thread lines, 0 calls where Windows made 1, oracle run
/// 50309333321). As on Windows and in a 32-bit program, the sender
/// waits, the window's thread calls the procedure and its hooks
/// (wParam 1) when it next looks for messages, a message sent back to
/// the waiting sender meanwhile is carried out by it, and the
/// parameters and the result cross whole.
#[test]
fn a_64_bit_programs_message_to_another_threads_window_runs_on_that_thread() {
    let ctx = ApiContext::default();
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.x64 = true;
        for (hwnd, thread, wndproc) in [(0x300, 2, PROC_2), (0x400, 3, PROC_3)] {
            shared.gui.windows.push(GuestWindow { hwnd, thread, wndproc, ..Default::default() });
        }
        for (handle, kind, proc_va) in [(0x51, WH_CALLWNDPROC, CWP_HOOK), (0x52, WH_CALLWNDPROCRET, RET_HOOK)] {
            shared.gui.hooks.push(crate::win32::GuestHook { handle, kind, proc_va, thread: 2, owner: 2 });
        }
    }
    let mut threads = Threads64 { memory: crate::win32::nt6::testing::Sparse::new(8), thread: 3, calls: Vec::new() };
    const MESSAGE: u32 = USER_MESSAGE + 9;
    const W: u64 = 0x0000_0001_0000_0005;
    const L: u64 = 0x0000_7FF6_1234_5678;
    let send = |threads: &mut Threads64, hwnd: u32, message: u32, wparam: u64, lparam: u64| {
        let whole = [u64::from(hwnd), u64::from(message), wparam, lparam];
        crate::win32::x64::with_whole(&ctx, &whole, || {
            let narrow = [hwnd, message, wparam as u32, lparam as u32];
            crate::win32::dispatch_with_memory(&ctx, threads, "USER32.dll", ImportName::named("SendMessageW"), &narrow, 0).map(|o| o.value)
        })
    };
    // Thread 3 sends to thread 2's window: nothing is called; it waits
    // off the CPU, and thread 2 has a message to look for.
    assert_eq!(send(&mut threads, 0x300, MESSAGE, W, L), Some(0));
    assert!(threads.calls.is_empty(), "the sender calls nothing: {:x?}", threads.calls);
    assert!(messages_for(&ctx.shared.borrow().gui, 0, 2));
    // Thread 2 sends one back. A sender carries out what was sent to
    // it first: thread 3's message runs on thread 2, between thread
    // 2's hooks (wParam 1: another thread's), whole. Then it waits.
    threads.thread = 2;
    assert_eq!(send(&mut threads, 0x400, MESSAGE + 1, 1, 2), Some(0));
    assert_eq!(
        threads.calls,
        [
            (2, CWP_HOOK, vec![0, 1, W, L]),
            (2, PROC_2, vec![0x300, u64::from(MESSAGE), W, L]),
            (2, RET_HOOK, vec![0, 1, W, L]),
        ]
    );
    threads.calls.clear();
    // Thread 3's call made again: still in its SendMessage, it
    // carries out the one sent back, on thread 3 (no hook of thread
    // 2's), and has its own answer, whole.
    threads.thread = 3;
    assert_eq!(send(&mut threads, 0x300, MESSAGE, W, L), Some(ANSWER_2 as u32));
    assert_eq!(crate::win32::x64::result_whole(&ctx, ANSWER_2 as u32), ANSWER_2);
    assert_eq!(threads.calls, [(3, PROC_3, vec![0x400, u64::from(MESSAGE + 1), 1, 2])]);
    threads.calls.clear();
    // Thread 2's call made again: its answer.
    threads.thread = 2;
    assert_eq!(send(&mut threads, 0x400, MESSAGE + 1, 1, 2), Some(7));
    assert!(threads.calls.is_empty());
    assert!(ctx.shared.borrow().gui.sent.is_empty());
    threads.thread = 3;
    // A window of its own: at once, with no hook of thread 2's.
    assert_eq!(send(&mut threads, 0x400, MESSAGE, 0, 0), Some(7));
    assert_eq!(threads.calls, [(3, PROC_3, vec![0x400, u64::from(MESSAGE), 0, 0])]);
}

/// #839: SendMessageCallback and SendMessageTimeout of a 64-bit
/// program go to the window's thread too; SendMessageTimeout's result
/// is a DWORD_PTR, written whole.
#[test]
fn a_64_bit_programs_callback_and_timeout_sends_run_on_the_windows_thread() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd: 0x300, thread: 2, wndproc: PROC_2, ..Default::default() });
    let mut threads = Threads64 { memory: crate::win32::nt6::testing::Sparse::new(8), thread: 3, calls: Vec::new() };
    assert_eq!(send_message_callback(&ctx, &mut threads, true, &[0x300, USER_MESSAGE, 1, 2, SEND_CALLBACK, 0x77]), 1);
    assert!(threads.calls.is_empty(), "not by the sender");
    threads.thread = 2;
    assert!(deliver_sent(&ctx, &mut threads));
    assert_eq!(threads.calls, [(2, PROC_2, vec![0x300, u64::from(USER_MESSAGE), 1, 2])]);
    threads.calls.clear();
    // The sender is called back with the whole result when it looks.
    threads.thread = 3;
    assert!(send_callbacks(&ctx, &mut threads));
    assert_eq!(threads.calls, [(3, SEND_CALLBACK, vec![0x300, u64::from(USER_MESSAGE), 0x77, ANSWER_2])]);
    threads.calls.clear();
    // SendMessageTimeout(window, message, wParam, lParam, flags, ms, &result).
    const RESULT: u32 = 0x9000;
    let _ = threads.write_bytes(RESULT, &[0xEE; 8]);
    let timeout = |threads: &mut Threads64| {
        let args = [0x300, USER_MESSAGE + 1, 3, 4, 0, 1000, RESULT];
        crate::win32::dispatch_with_memory(&ctx, threads, "USER32.dll", ImportName::named("SendMessageTimeoutW"), &args, 0).map(|o| o.value)
    };
    timeout(&mut threads);
    assert!(threads.calls.is_empty(), "not by the sender");
    threads.thread = 2;
    assert!(deliver_sent(&ctx, &mut threads));
    assert_eq!(threads.calls, [(2, PROC_2, vec![0x300, u64::from(USER_MESSAGE + 1), 3, 4])]);
    threads.thread = 3;
    assert_eq!(timeout(&mut threads), Some(1));
    assert_eq!(threads.read_bytes(RESULT, 8).unwrap(), ANSWER_2.to_le_bytes());
}

/// #835: which module handles SetWindowsHookEx takes, as
/// scripts/windows-oracle/hookmod.c measured with a hook DLL on
/// Windows Server 2025 (10.0.26100.34034, windows-oracle runs
/// 50318464717 and 50319092095, 64-bit and 32-bit the same, the EXE
/// with relocations and at a fixed base the same), each kind from
/// WH_MSGFILTER to WH_MOUSE_LL but the journal ones, in its lines'
/// order. OTW made a hook for every thread with the program's own EXE
/// as its module, and with any number as its module.
#[test]
fn set_windows_hook_ex_takes_the_modules_windows_takes() {
    const KINDS: [i32; 13] = [-1, 2, 3, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14];
    const EXE: u32 = 0x0040_0000;
    const HOOK_DLL: u32 = 0x1000_0000;
    const USER32: u32 = 0xBFF6_0000;
    const BOGUS: u32 = 0x1234_0000;
    const PROC: u32 = 0x0040_1000;
    const NO_THREAD: u32 = 0x7FFF_FFF0;
    let ctx = ApiContext { image_base: EXE, ..ApiContext::default() };
    for (name, image_base) in [("HOOKMOD.EXE", EXE), ("HOOKDLL.DLL", HOOK_DLL)] {
        ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: name.into(), image_base, size: 0x1000, ..Default::default() });
    }
    crate::win32::sync::new_thread_handle(&ctx, 2);
    let errors = |module: u32, thread: u32, proc: u32| -> Vec<u32> { KINDS.iter().map(|&kind| hook_refused(&ctx, kind, proc, module, thread, 1).unwrap_or(0)).collect() };
    let needs_module = [[1428; 11].as_slice(), &[0, 0]].concat();
    let thread_only = [0, 0, 0, 0, 0, 1429, 0, 0, 0, 0, 0, 1429, 1429];
    // Every thread: no module and the program's own EXE alike (only
    // the low-level kinds); any loaded DLL, each kind.
    assert_eq!(errors(0, 0, PROC), needs_module, "every-thread module=none");
    assert_eq!(errors(EXE, 0, PROC), needs_module, "every-thread module=exe");
    assert_eq!(errors(HOOK_DLL, 0, PROC), [0; 13], "every-thread module=dll");
    assert_eq!(errors(USER32, 0, PROC), [0; 13], "every-thread module=user32");
    // One thread, this or another: any module or none.
    for thread in [1, 2] {
        for module in [0, EXE, HOOK_DLL, USER32] {
            assert_eq!(errors(module, thread, PROC), thread_only, "thread {thread} module {module:#x}");
        }
    }
    // No module at that handle: ERROR_MOD_NOT_FOUND, before all else.
    for (thread, proc) in [(0, PROC), (1, PROC), (2, PROC), (NO_THREAD, PROC), (0, 0), (1, 0)] {
        assert_eq!(errors(BOGUS, thread, proc), [126; 13], "module=bogus thread {thread:#x} proc {proc:#x}");
    }
    assert_eq!(hook_refused(&ctx, 100, 0, BOGUS, NO_THREAD, 1), Some(126));
    // A thread there is not: ERROR_INVALID_PARAMETER, with a procedure
    // or none.
    for (module, proc) in [(0, PROC), (EXE, PROC), (HOOK_DLL, PROC), (0, 0)] {
        assert_eq!(errors(module, NO_THREAD, proc), [87; 13], "no-such-thread module {module:#x}");
    }
    // No procedure: ERROR_INVALID_FILTER_PROC, before the kind's own.
    for (module, thread) in [(HOOK_DLL, 0), (0, 0), (EXE, 0), (0, 1)] {
        assert_eq!(errors(module, thread, 0), [1427; 13], "proc=null module {module:#x} thread {thread}");
    }
    // Kinds there are not: ERROR_INVALID_HOOK_FILTER; 8 is taken.
    for kind in [-2, 15, 100] {
        assert_eq!(hook_refused(&ctx, kind, PROC, 0, 1, 1), Some(1426), "kind {kind}");
        assert_eq!(hook_refused(&ctx, kind, PROC, HOOK_DLL, 0, 1), Some(1426), "kind {kind}");
    }
    assert_eq!(hook_refused(&ctx, 8, PROC, 0, 1, 1), None);
    assert_eq!(hook_refused(&ctx, 8, PROC, HOOK_DLL, 0, 1), None);
    // Through SetWindowsHookExA: no hook, and the error.
    let mut memory = Sparse(Default::default(), 1);
    let mut set = |module: u32| {
        ctx.shared.borrow_mut().last_error = 0;
        let hook = dispatch(&ctx, &mut memory, &ImportName::ByName("SetWindowsHookExA".into()), &[WH_CBT as u32, PROC, module, 0], 0).unwrap().value;
        (hook != 0, ctx.shared.borrow().last_error)
    };
    assert_eq!(set(EXE), (false, 1428));
    assert_eq!(set(BOGUS), (false, 126));
    assert_eq!(set(HOOK_DLL), (true, 0));
    assert_eq!(ctx.shared.borrow().gui.hooks.len(), 1);
}

#[test]
fn messages_to_windows_of_ended_threads_are_delivered_at_once() {
    let ctx = with_progress_bar(0x300, 2);
    crate::win32::sync::new_thread_handle(&ctx, 2);
    crate::win32::sync::thread_exited(&ctx, 2, 0);
    let mut memory = Sparse(Default::default(), 3);
    assert_eq!(send_across_threads(&ctx, &mut memory, false, &[0x300, PBM_SETPOS, 5, 0]), None);
}

#[test]
fn windows_are_found_among_a_parents_children() {
    let mut gui = GuiState::default();
    let window = |hwnd, parent, class: &str, title: &str| GuestWindow {
        hwnd,
        parent,
        class: class.into(),
        title: title.into(),
        style: if parent == 0 { 0 } else { WS_CHILD },
        ..Default::default()
    };
    // Bottom to top: a wizard, its button, its page, a second page.
    gui.windows = vec![
        window(0x10, 0, "#32770", "Setup"),
        window(0x30, 0x10, "#32770", ""),
        window(0x20, 0x10, "Button", "Next"),
        window(0x40, 0x10, "#32770", "Two"),
    ];
    assert_eq!(find_window(&gui, 0x10, 0, Some("#32770"), None), 0x40);
    assert_eq!(find_window(&gui, 0x10, 0x40, Some("#32770"), None), 0x30);
    assert_eq!(find_window(&gui, 0x10, 0x30, Some("#32770"), None), 0);
    assert_eq!(find_window(&gui, 0x10, 0, Some("button"), Some("Next")), 0x20);
    assert_eq!(find_window(&gui, 0, 0, Some("#32770"), None), 0x10);
    assert_eq!(find_window(&gui, 0, 0, None, Some("Two")), 0);
    assert_eq!(find_window(&gui, 0x10, 0x99, None, None), 0);
}

#[test]
fn siblings_paint_from_the_top_down_after_their_parent() {
    let mut gui = GuiState::default();
    let child = |hwnd, parent| GuestWindow { hwnd, parent, style: WS_CHILD, ..Default::default() };
    // The window list runs from the bottom of the z-order up; a child
    // made later goes to the bottom of its siblings.
    gui.windows = vec![child(0x30, 0x10), child(0x20, 0x10), child(0x21, 0x20), GuestWindow { hwnd: 0x10, ..Default::default() }];
    assert_eq!(paint_order(&gui), vec![0x10, 0x20, 0x21, 0x30]);
}

/// #740: IrfanView's Open dialog template, a child dialog covering
/// the whole file dialog below its standard controls. With
/// WS_CLIPSIBLINGS the template's own controls do not paint over the
/// standard ones above it either: a child draws inside its parent's
/// visible region, as on Windows.
#[test]
fn a_child_of_a_clipsiblings_window_does_not_paint_over_its_parents_siblings_above() {
    let mut gui = GuiState::default();
    let window = |hwnd, parent, style, (x, y, width, height)| GuestWindow { hwnd, parent, style, x, y, width, height, visible: true, ..Default::default() };
    gui.windows = vec![
        // The template (bottom), and its stc32 static over its top.
        window(0x20, 0x10, WS_CHILD | WS_CLIPSIBLINGS, (0, 0, 200, 200)),
        window(0x21, 0x20, WS_CHILD, (0, 0, 200, 100)),
        // A standard control above the template.
        window(0x30, 0x10, WS_CHILD, (10, 10, 50, 20)),
        window(0x10, 0, WS_POPUP, (0, 0, 200, 200)),
    ];
    for hwnd in [0x20, 0x21] {
        let (_, _, _, clip) = dc_geometry(&gui, hwnd, true).unwrap();
        assert!(!clip.contains(20, 15), "{hwnd:#x} paints over the control above its parent");
        assert!(clip.contains(5, 5) && clip.contains(100, 50));
    }
    // Without WS_CLIPSIBLINGS, as before.
    gui.windows[0].style = WS_CHILD;
    let (_, _, _, clip) = dc_geometry(&gui, 0x21, true).unwrap();
    assert!(clip.contains(20, 15));
}

#[test]
fn taskbar_buttons_are_titled_top_level_windows_and_bring_theirs_back() {
    let mut gui = GuiState::default();
    let window = |hwnd: u32, title: &str| GuestWindow { hwnd, title: title.into(), visible: true, ..Default::default() };
    gui.windows = vec![
        window(0x10, "Untitled - Notepad"),
        window(0x20, ""),
        GuestWindow { parent: 0x10, ..window(0x30, "Edit") },
        GuestWindow { visible: false, ..window(0x40, "Hidden") },
        GuestWindow { minimized: true, ..window(0x50, "Find") },
    ];
    let buttons: Vec<u32> = taskbar_windows(&gui).map(|w| w.hwnd).collect();
    assert_eq!(buttons, [0x10, 0x50], "a minimized window keeps its button");
    // Clicking one: the program's thread restores and activates it.
    activate_from_taskbar(&mut gui, 0x50);
    assert_eq!(gui.pending_activate, Some(0x50));
    gui.pending_activate = None;
    activate_from_taskbar(&mut gui, 0x99);
    assert_eq!(gui.pending_activate, None, "a window gone meanwhile");
}

#[test]
fn an_installer_that_re_ran_itself_elevated_has_one_button() {
    // Issue #100, Firefox's stub installer (NSIS with the UAC plug-in),
    // as OTW's window trace showed it. The unelevated outer copy keeps
    // an IPC window off screen and, while it waits, a full-screen
    // layered tool window titled with its file name; the elevated
    // inner copy has the wizard and, at the end, a message box it owns.
    let window = |hwnd: u32, class: &str, title: &str, ex_style: u32, owner: u32| GuestWindow { hwnd, class: class.into(), title: title.into(), visible: true, ex_style, owner, ..Default::default() };
    let mut outer = GuiState::default();
    outer.windows = vec![
        GuestWindow { visible: false, ..window(0x50_1000, "NSISUACIPC", "", WS_EX_TOOLWINDOW, 0) },
        window(0x50_1002, "Button", "setup-stub.exe", 0x8_00A0, 0),
    ];
    let mut inner = GuiState::default();
    inner.windows = vec![window(0x60_1000, "#32770", "Firefox Installer", 0, 0), window(0x60_1016, "#32770", "Firefox Installer", WS_EX_DLGMODALFRAME, 0x60_1000)];
    let buttons: Vec<u32> = taskbar_windows(&outer).chain(taskbar_windows(&inner)).map(|w| w.hwnd).collect();
    assert_eq!(buttons, [0x60_1000], "one button: the wizard's");
    // WS_EX_APPWINDOW gives an owned or tool window its button.
    inner.windows[1].ex_style |= WS_EX_APPWINDOW;
    outer.windows[1].ex_style |= WS_EX_APPWINDOW;
    assert_eq!(taskbar_windows(&inner).count(), 2);
    assert_eq!(taskbar_windows(&outer).count(), 1);
}
