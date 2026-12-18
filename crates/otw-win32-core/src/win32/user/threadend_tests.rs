//! What becomes of a thread's windows when the thread ends, against what
//! Windows does (#856): `testdata/threadend-windows.txt` is what
//! scripts/windows-oracle/threadend.c printed on Windows Server 2025
//! (10.0.26100.34034, windows-oracle run 50344909612, the 64-bit build;
//! the 32-bit one printed the same). [`Program`] is that program again,
//! its two threads run one at a time by the test; each test compares a
//! part of the file with what it prints. The three ways a thread ends (its
//! function returns, ExitThread, TerminateThread) printed the same lines
//! on Windows, and end the same way here (`sync::thread_exited`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

const ORACLE: &str = include_str!("../testdata/threadend-windows.txt");

const M_PING: u32 = 0x8001;
const PROC: u32 = 0x0040_1000;
const GET_HOOK: u32 = 0x0040_2000;
const CALL_HOOK: u32 = 0x0040_3000;
const IDLE_HOOK: u32 = 0x0040_4000;
/// EnumThreadWindows' callback: it counts.
const COUNT: u32 = 0x0040_5000;
const MAIN: u32 = 1;
const WORKER: u32 = 2;
const MSG: u32 = 0xA000;

const WM: u32 = 0x100;
const A: u32 = 0x200;
const C: u32 = 0x210;
const P: u32 = 0x220;
const O: u32 = 0x230;
const MC: u32 = 0x240;
const MP: u32 = 0x250;
const TC: u32 = 0x260;
const TP: u32 = 0x270;

fn name_of(hwnd: u32) -> &'static str {
    match hwnd {
        0 => "none",
        WM => "WM",
        A => "A",
        C => "C",
        P => "P",
        O => "O",
        MC => "MC",
        MP => "MP",
        TC => "TC",
        TP => "TP",
        _ => "another",
    }
}

struct Program {
    ctx: ApiContext,
    bytes: Sparse,
    thread: u32,
    lines: Rc<RefCell<Vec<String>>>,
    /// How often the worker's two hooks saw M_PING.
    hook_calls: (u32, u32),
    /// The windows EnumThreadWindows called back for.
    counted: u32,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        4
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        match func {
            PROC => Some(self.procedure(args[0], args[1], args[2], args[3])),
            // (MSG: the message after the window; CWPSTRUCT: lParam,
            // wParam, message, hwnd.)
            GET_HOOK => {
                if self.bytes.read_u32(args[2] + 4) == Some(M_PING) {
                    self.hook_calls.0 += 1;
                }
                Some(0)
            }
            CALL_HOOK => {
                if self.bytes.read_u32(args[2] + 8) == Some(M_PING) {
                    self.hook_calls.1 += 1;
                }
                Some(0)
            }
            IDLE_HOOK => Some(0),
            COUNT => {
                self.counted += 1;
                Some(1)
            }
            _ => None,
        }
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        self.call_guest(func, &narrow).map(u64::from)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.call_guest_wide(func as u32, args)
    }
}

impl Program {
    /// The main thread's window WM, on show and active.
    fn new() -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().main_thread = MAIN;
        let mut p = Program { ctx, bytes: Sparse::new(4), thread: MAIN, lines: Rc::default(), hook_calls: (0, 0), counted: 0 };
        p.window(WM, MAIN, 0, 0, 0);
        p
    }

    /// A window of `thread`: a child of `parent`, or a popup `owner` owns.
    fn window(&mut self, hwnd: u32, thread: u32, parent: u32, owner: u32, style: u32) {
        let mut shared = self.ctx.shared.borrow_mut();
        let style = style | if parent != 0 { WS_CHILD } else { 0 };
        shared.gui.windows.push(GuestWindow { hwnd, thread, parent, owner, style, wndproc: PROC, visible: true, title: name_of(hwnd).into(), width: 200, height: 150, ..Default::default() });
    }

    fn line(&mut self, text: String) {
        self.lines.borrow_mut().push(text);
    }

    /// A call of the running thread: what it returned and the last error.
    fn api(&mut self, name: &'static str, args: &[u32]) -> (u32, u32) {
        let ctx = self.ctx.clone();
        ctx.shared.borrow_mut().last_error = 0xDEAD;
        let _program = crate::win32::crt::PathText::code_page(&ctx, self.thread);
        let outcome = crate::win32::dispatch_forwarded(&ctx, self, "USER32.dll", ImportName::named(name), args, 0);
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        let outcome = outcome.or_else(|| crate::win32::nt6::call(&ctx, self, name, &wide)).or_else(|| crate::win32::procs::api::call(&ctx, self, name, &wide));
        // (Desktops are the sandbox's.)
        let outcome = outcome.or_else(|| crate::win32::sandbox::call(&ctx, self, "USER32.dll", name, &wide));
        let value = outcome.unwrap_or_else(|| panic!("{name} not handled")).value;
        let error = ctx.shared.borrow().last_error;
        (value, error)
    }

    /// threadend.c's window procedure.
    fn procedure(&mut self, hwnd: u32, message: u32, wparam: u32, lparam: u32) -> u32 {
        let (who, on) = (name_of(hwnd), if self.thread == MAIN { "the main thread" } else { "the worker" });
        let text = match message {
            WM_DESTROY => Some("WM_DESTROY".to_string()),
            WM_NCDESTROY => Some("WM_NCDESTROY".to_string()),
            WM_CLOSE => Some("WM_CLOSE".to_string()),
            WM_PARENTNOTIFY if wparam & 0xFFFF == WM_DESTROY => Some(format!("WM_PARENTNOTIFY WM_DESTROY of {}", name_of(lparam))),
            WM_ACTIVATE => Some(format!("WM_ACTIVATE {}, the other {}", wparam & 0xFFFF, name_of(lparam))),
            WM_NCACTIVATE => Some(format!("WM_NCACTIVATE {wparam}")),
            WM_ACTIVATEAPP => Some(format!("WM_ACTIVATEAPP {wparam}")),
            WM_SETFOCUS => Some(format!("WM_SETFOCUS from {}", name_of(wparam))),
            WM_KILLFOCUS => Some(format!("WM_KILLFOCUS to {}", name_of(wparam))),
            WM_CAPTURECHANGED => Some(format!("WM_CAPTURECHANGED to {}", name_of(lparam))),
            _ => None,
        };
        if let Some(text) = text {
            self.line(format!("  {who} on {on}: {text}"));
        }
        self.api("DefWindowProcA", &[hwnd, message, wparam, lparam]).0
    }

    /// `thread` looks for messages until there is none.
    fn looks(&mut self, thread: u32) {
        let running = std::mem::replace(&mut self.thread, thread);
        let msg = MSG + 0x100 * thread;
        while self.api("PeekMessageA", &[msg, 0, 0, 0, 1]).0 != 0 {
            self.api("DispatchMessageA", &[msg]);
        }
        self.thread = running;
    }

    /// The worker ends.
    fn worker_ends(&mut self, code: u32) {
        crate::win32::sync::new_thread_handle(&self.ctx, WORKER);
        crate::win32::sync::thread_exited(&self.ctx, WORKER, code);
    }

    fn is_windows(&mut self, way: &str, when: &str, windows: &[u32]) {
        let mut line = format!("{way}: {when}:");
        for &hwnd in windows {
            let there = self.api("IsWindow", &[hwnd]).0;
            line.push_str(&format!(" IsWindow({})={there}", name_of(hwnd)));
        }
        self.line(line);
    }

    fn lines(&self) -> Vec<String> {
        self.lines.borrow().clone()
    }
}

/// The oracle's lines under the heading that starts with `section`.
fn oracle(section: &str) -> Vec<String> {
    let lines: Vec<String> = ORACLE.lines().skip_while(|line| !line.starts_with(&format!("# {section}"))).skip(1).take_while(|line| !line.starts_with('#') && *line != "done").map(str::to_string).collect();
    assert!(!lines.is_empty(), "no section {section:?}");
    lines
}

fn same(ours: Vec<String>, windows: Vec<String>) {
    for (index, (ours_line, windows_line)) in ours.iter().zip(&windows).enumerate() {
        assert_eq!(ours_line, windows_line, "line {index}: OTW's, then Windows'; all of OTW's: {ours:#?}");
    }
    assert_eq!(ours.len(), windows.len(), "OTW's lines: {ours:#?}\nWindows': {windows:#?}");
}

const WAYS: [(&str, u32); 3] = [("returns", 0), ("ExitThread", 3), ("TerminateThread", 4)];

/// #856: the windows of a thread that ends are destroyed at once, without
/// a message to any of them (no WM_DESTROY, no WM_NCDESTROY): its
/// top-level window, that one's child, the popup it owns and a
/// message-only window; the messages posted to them and their timers go
/// with them. The window that was active gone, another thread's window is
/// activated when its thread next looks for messages. Every call that
/// names such a window fails with ERROR_INVALID_WINDOW_HANDLE, and
/// PostThreadMessage to the thread with ERROR_INVALID_THREAD_ID. (OTW's
/// windows stayed, on the screen too, and a message sent to one was
/// carried out by the sender.)
#[test]
fn a_threads_windows_are_destroyed_without_a_message_when_it_ends() {
    let mut ours = Vec::new();
    for (way, code) in WAYS {
        let mut p = Program::new();
        p.window(A, WORKER, 0, 0, 0);
        p.window(C, WORKER, A, 0, 0);
        p.window(P, WORKER, 0, A, 0);
        p.window(O, WORKER, 0, 0, 0);
        {
            let mut shared = p.ctx.shared.borrow_mut();
            shared.gui.window_mut(O).unwrap().visible = false;
            shared.gui.active_hwnd = A;
            shared.gui.focus_hwnd = A;
            shared.gui.timers.push(crate::win32::GuestTimer { hwnd: A, thread: WORKER, id: 1, interval: 60_000, proc_va: 0, due: u64::MAX });
            shared.gui.posted.push_back(crate::win32::GuestMessage { hwnd: A, message: M_PING, wparam: 0, lparam: 0 });
        }
        p.worker_ends(code);
        p.is_windows(way, "at once", &[A, C, P, O]);
        {
            let shared = p.ctx.shared.borrow();
            assert!(shared.gui.posted.is_empty() && shared.gui.timers.is_empty(), "its messages and timers went");
            assert_eq!((shared.gui.active_hwnd, shared.gui.focus_hwnd), (0, 0));
        }
        p.looks(MAIN);
        p.is_windows(way, "after the main thread looked", &[A, C, P, O]);
        let (owner, error) = p.api("GetWindowThreadProcessId", &[A, 0]);
        p.line(format!("{way}: GetWindowThreadProcessId(A)={owner}, error {error}"));
        for (name, text) in [("SendMessageW", "SendMessage"), ("PostMessageW", "PostMessage"), ("SendNotifyMessageW", "SendNotifyMessage")] {
            let (sent, error) = p.api(name, &[A, M_PING, 0, 0]);
            p.line(format!("{way}: {text}(A)={sent}, error {error}"));
        }
        let (ok, error) = p.api("KillTimer", &[A, 1]);
        p.line(format!("{way}: KillTimer(A)={ok}, error {error}"));
        let (ok, error) = p.api("PostThreadMessageW", &[WORKER, M_PING, 0, 0]);
        p.line(format!("{way}: PostThreadMessage(the worker)={ok}, error {error}"));
        // (#873: TRUE, no window, ERROR_INVALID_PARAMETER.)
        p.counted = 0;
        let (ok, error) = p.api("EnumThreadWindows", &[WORKER, COUNT, 0]);
        let counted = p.counted;
        p.line(format!("{way}: EnumThreadWindows(the worker)={ok}, error {error}, {counted} windows"));
        let (ok, error) = p.api("DestroyWindow", &[A]);
        p.line(format!("{way}: DestroyWindow(A)={ok}, error {error}"));
        assert_eq!(p.ctx.shared.borrow().gui.active_hwnd, WM);
        ours.extend(p.lines());
    }
    same(ours, oracle("the worker's own windows"));
}

/// #856: across threads. Another thread's child of a window whose thread
/// ended is still a window until its own thread looks for messages: then
/// it gets WM_NCDESTROY (and no WM_DESTROY) and is gone. Another thread's
/// popup that such a window owned stays (owned by nobody). The ended
/// thread's child of another thread's window and the popup that window
/// owns go at once, and their parent hears nothing (no WM_PARENTNOTIFY).
#[test]
fn other_threads_windows_inside_an_ended_threads_window_get_wm_ncdestroy_alone() {
    let mut ours = Vec::new();
    for (way, code) in WAYS {
        let mut p = Program::new();
        p.window(A, WORKER, 0, 0, 0);
        p.window(MC, MAIN, A, 0, 0);
        p.window(MP, MAIN, 0, A, 0);
        p.window(TC, WORKER, WM, 0, 0);
        p.window(TP, WORKER, 0, WM, 0);
        p.ctx.shared.borrow_mut().gui.active_hwnd = WM;
        p.worker_ends(code);
        p.is_windows(way, "at once", &[A, MC, MP, TC, TP]);
        p.looks(MAIN);
        p.is_windows(way, "after the main thread looked", &[A, MC, MP, TC, TP]);
        assert_eq!(p.ctx.shared.borrow().gui.window(MP).map(|w| w.owner), Some(0), "owned by nobody now");
        assert_eq!(p.api("DestroyWindow", &[MC]), (0, 1400));
        // (threadend.c destroys MP itself here.)
        p.ctx.shared.borrow_mut().gui.window_mut(MP).unwrap().visible = false;
        assert_eq!(p.api("DestroyWindow", &[MP]).0, 1);
        ours.extend(p.lines());
    }
    same(ours, oracle("windows across threads"));
}

/// #856: the hooks a thread set for another thread go when it ends (they
/// are called no more, and UnhookWindowsHookEx says
/// ERROR_INVALID_HOOK_HANDLE); a hook another thread set for the ended
/// thread is refused by UnhookWindowsHookEx without an error code.
#[test]
fn an_ended_threads_hooks_go_with_it() {
    const WH_GETMESSAGE: u32 = 3;
    const WH_CALLWNDPROC: u32 = 4;
    let mut ours = Vec::new();
    for (way, code) in WAYS {
        let mut p = Program::new();
        p.window(A, WORKER, 0, 0, 0);
        p.ctx.shared.borrow_mut().gui.active_hwnd = WM;
        crate::win32::sync::new_thread_handle(&p.ctx, WORKER);
        p.thread = WORKER;
        let get = p.api("SetWindowsHookExW", &[WH_GETMESSAGE, GET_HOOK, 0, MAIN]).0;
        let call = p.api("SetWindowsHookExW", &[WH_CALLWNDPROC, CALL_HOOK, 0, MAIN]).0;
        p.thread = MAIN;
        let mains = p.api("SetWindowsHookExW", &[WH_GETMESSAGE, IDLE_HOOK, 0, WORKER]).0;
        let ping = |p: &mut Program| {
            p.hook_calls = (0, 0);
            p.api("PostMessageW", &[WM, M_PING, 0, 0]);
            p.looks(MAIN);
            p.api("SendMessageW", &[WM, M_PING, 0, 0]);
            p.hook_calls
        };
        let (first, second) = ping(&mut p);
        p.line(format!(
            "{way}: before: the worker's hooks for the main thread: set {} and {}, called {first} and {second} times; the main thread's for the worker: set {}",
            (get != 0) as u32,
            (call != 0) as u32,
            (mains != 0) as u32
        ));
        p.worker_ends(code);
        let (first, second) = ping(&mut p);
        p.line(format!("{way}: after: the worker's hooks called {first} and {second} times"));
        for (hook, text) in [(get, "the worker's WH_GETMESSAGE for the main thread"), (call, "the worker's WH_CALLWNDPROC for the main thread"), (mains, "the main thread's for the worker")] {
            let (ok, error) = p.api("UnhookWindowsHookEx", &[hook]);
            p.line(format!("{way}: UnhookWindowsHookEx({text})={ok}, error {error}"));
        }
        assert!(p.ctx.shared.borrow().gui.hooks.is_empty());
        ours.extend(p.lines());
    }
    same(ours, oracle("hooks"));
}

/// #856: when the thread whose windows were active, had the focus and the
/// capture ends, nothing is active, focused or captured at once; the
/// window of another thread is activated and gets the focus when its
/// thread next looks for messages (WM_ACTIVATEAPP, WM_NCACTIVATE,
/// WM_ACTIVATE with no other window, WM_SETFOCUS from none), and no window has the capture.
#[test]
fn another_threads_window_is_activated_when_the_active_windows_thread_ends() {
    let state = |p: &Program, way: &str, when: &str| {
        let shared = p.ctx.shared.borrow();
        let gui = &shared.gui;
        format!("{way}: {when}: foreground {0}, the main thread's active {0}, focus {1}, capture {2}", name_of(gui.active_hwnd), name_of(gui.focus_hwnd), name_of(gui.capture))
    };
    let mut ours = Vec::new();
    for (way, code) in WAYS {
        let mut p = Program::new();
        p.window(A, WORKER, 0, 0, 0);
        p.window(C, WORKER, A, 0, 0);
        {
            let mut shared = p.ctx.shared.borrow_mut();
            shared.gui.active_hwnd = A;
            shared.gui.focus_hwnd = C;
            shared.gui.capture = A;
        }
        p.worker_ends(code);
        let line = state(&p, way, "at once");
        p.line(line);
        p.looks(MAIN);
        let line = state(&p, way, "after the main thread looked");
        p.line(line);
        ours.extend(p.lines());
    }
    // (Not compared: what the worker printed before, and the program's
    // own SetForegroundWindow afterwards.)
    let windows: Vec<String> = oracle("the foreground").into_iter().filter(|line| !line.contains("before, on the worker") && !line.contains("asked to the front")).collect();
    same(ours, windows);
}

/// threadend.c's `calls_naming`: what each call that takes a thread id
/// answers for `tid`, asked by the thread `main`.
fn calls_naming(p: &mut Program, who: &str, tid: u32, main: u32) {
    const INFO: u32 = 0xB000;
    p.counted = 0;
    let (ok, error) = p.api("EnumThreadWindows", &[tid, COUNT, 0]);
    let counted = p.counted;
    p.line(format!("{who}: EnumThreadWindows={ok}, error {error}, {counted} windows"));
    let _ = p.bytes.write_u32(INFO, 48);
    let (ok, error) = p.api("GetGUIThreadInfo", &[tid, INFO]);
    p.line(format!("{who}: GetGUIThreadInfo={ok}, error {error}"));
    let (ok, error) = p.api("PostThreadMessageW", &[tid, M_PING, 0, 0]);
    p.line(format!("{who}: PostThreadMessage={ok}, error {error}"));
    let (ok, error) = p.api("AttachThreadInput", &[main, tid, 1]);
    p.line(format!("{who}: AttachThreadInput(the main thread, it, TRUE)={ok}, error {error}"));
    if ok != 0 {
        let (ok, error) = p.api("AttachThreadInput", &[main, tid, 0]);
        p.line(format!("{who}: AttachThreadInput(the main thread, it, FALSE)={ok}, error {error}"));
    }
    let (ok, error) = p.api("AttachThreadInput", &[tid, main, 1]);
    p.line(format!("{who}: AttachThreadInput(it, the main thread, TRUE)={ok}, error {error}"));
    if ok != 0 {
        p.api("AttachThreadInput", &[tid, main, 0]);
    }
    let (ok, error) = p.api("AttachThreadInput", &[main, tid, 0]);
    p.line(format!("{who}: AttachThreadInput(the main thread, it, FALSE) when not attached={ok}, error {error}"));
    let own = p.api("GetKeyboardLayout", &[0]).0;
    let (layout, error) = p.api("GetKeyboardLayout", &[tid]);
    let which = |value: u32, own: u32| if value == 0 { "0" } else if value == own { "the caller's" } else { "another" };
    p.line(format!("{who}: GetKeyboardLayout={}, error {error}", which(layout, own)));
    for (kind, name) in [(3, "WH_GETMESSAGE"), (2, "WH_KEYBOARD")] {
        let (hook, error) = p.api("SetWindowsHookExW", &[kind, IDLE_HOOK, 0, tid]);
        p.line(format!("{who}: SetWindowsHookEx({name})={}, error {error}", if hook != 0 { "a hook" } else { "0" }));
        if hook != 0 {
            p.api("UnhookWindowsHookEx", &[hook]);
        }
    }
    let own = p.api("GetThreadDesktop", &[main]).0;
    let (desktop, error) = p.api("GetThreadDesktop", &[tid]);
    p.line(format!("{who}: GetThreadDesktop={}, error {error}", which(desktop, own)));
}

/// #873: the calls that take a thread id, for a thread that ended and
/// for an id no thread ever had (Windows answers both alike):
/// EnumThreadWindows says TRUE, calls back for no window and leaves
/// ERROR_INVALID_PARAMETER; GetGUIThreadInfo, AttachThreadInput (either
/// way round) and SetWindowsHookEx fail with ERROR_INVALID_PARAMETER,
/// PostThreadMessage with ERROR_INVALID_THREAD_ID; GetKeyboardLayout and
/// GetThreadDesktop give 0 and leave the last error alone. For the
/// calling thread and another running one they answer; AttachThreadInput
/// of a thread to itself, and a detach of threads not attached, are
/// refused with ERROR_INVALID_PARAMETER. (OTW's EnumThreadWindows listed
/// every thread's windows for any id, GetGUIThreadInfo, GetKeyboardLayout
/// and GetThreadDesktop answered for any id, PostThreadMessage to an id
/// that never was went to the process's queue, and AttachThreadInput
/// left no error.)
#[test]
fn calls_that_name_a_thread_that_ended_or_never_was() {
    let mut p = Program::new();
    // (Thread ids of the system's registry: AttachThreadInput joins
    // threads the system knows.)
    let pid = p.ctx.shared.borrow().pid;
    let main = crate::win32::tid::new_thread(pid);
    {
        let mut shared = p.ctx.shared.borrow_mut();
        shared.main_thread = main;
        shared.gui.window_mut(WM).unwrap().thread = main;
    }
    p.thread = main;
    calls_naming(&mut p, "the calling thread", main, main);
    for (running, ended, window) in [("a running thread with a window", "a thread with a window that ended", true), ("", "a thread that made no USER call and ended", false)] {
        let worker = crate::win32::tid::new_thread(pid);
        crate::win32::sync::new_thread_handle(&p.ctx, worker);
        if window {
            p.window(A, worker, 0, 0, 0);
            calls_naming(&mut p, running, worker, main);
        }
        crate::win32::sync::thread_exited(&p.ctx, worker, 0);
        p.looks(main);
        calls_naming(&mut p, ended, worker, main);
    }
    calls_naming(&mut p, "a thread that never was", 0x7FFF_0000, main);
    crate::win32::tid::thread_ended(main);
    // Not compared: a running thread that has made no USER call (it has
    // no message queue on Windows and is answered like one that ended;
    // OTW knows no such state). A running thread's windows are counted
    // with the two input-method windows Windows gives each thread: here
    // each has the one it made.
    let windows: Vec<String> = oracle("calls that name a thread")
        .into_iter()
        .filter(|line| !line.starts_with("a running thread that made no USER call:"))
        .map(|line| match line.rsplit_once(", ") {
            Some((before, count)) if line.contains("EnumThreadWindows=") && count != "0 windows" => format!("{before}, 1 windows"),
            _ => line,
        })
        .collect();
    same(p.lines(), windows);
}
