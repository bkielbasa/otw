//! What a program changes for the whole session against what Windows
//! Server 2025 gave `scripts/windows-oracle/tell2438.c` (run 52309194658,
//! `testdata/tell2438-windows.txt`, #2438): the probe's two processes are
//! two test processes here, a 64-bit and a 32-bit one each way round,
//! calling the functions as programs do, with the probe's windows.
//!
//! Each section's call is made, B's threads look for messages (its first
//! one only after a while in the "asleep" sections), and the windows that
//! got the message, with InSendMessageEx as each procedure saw it, are
//! the section's `got` lines in any order (Windows' order among threads
//! is the scheduler's). Not compared: what a sent broadcast answered
//! where a window of the runner's own programs refused it (`err 5`, and
//! the `other` window in the BSMINFO): here nobody refuses.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::rc::Rc;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt6::testing::Sparse;
use super::session;
use crate::win32::{kobj, ApiContext, GuestMemory, GuestWindow};

const ORACLE: &str = include_str!("testdata/tell2438-windows.txt");
const U32: &str = "USER32.dll";
const PROC: u32 = 0x0040_1000;
const MSG: u32 = 0x2_0000;
const RECIPIENTS: u32 = 0x2_1000;
const INFO: u32 = 0x2_2000;
const ELEMENTS: u32 = 0x2_3000;
const VALUES: u32 = 0x2_4000;
/// The probe's registered message.
const R: u32 = 0xC0DE;
const WM_SYSCOLORCHANGE: u32 = 0x0015;
const WM_TIMECHANGE: u32 = 0x001E;
/// A SYSTEMTIME or a time zone's description.
const BUFFER: u32 = 0x2_5000;
const BROADCAST_QUERY_DENY: u64 = 0x424D_5144;
const WS_CHILD: u32 = 0x4000_0000;
const WS_POPUP: u32 = 0x8000_0000;
const WS_DISABLED: u32 = 0x0800_0000;
const HWND_MESSAGE: u32 = 0xFFFF_FFFD;
/// The rounds of a waiting call B's first thread sleeps through.
const ASLEEP: usize = 3;

/// What the windows' procedures got, as the probe prints it.
type Board = Rc<RefCell<Vec<String>>>;

struct Program {
    ctx: ApiContext,
    memory: Sparse,
    thread: u32,
    /// "A" or "B".
    process: &'static str,
    /// Each window's name and handle.
    windows: Vec<(&'static str, u32)>,
    board: Board,
    /// The thread came off the CPU in the call it is making.
    off_cpu: bool,
}

impl Program {
    fn guest(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        if func != PROC {
            return None;
        }
        let (hwnd, message) = (args[0] as u32, args[1] as u32);
        let name = match message {
            R => "R",
            WM_SYSCOLORCHANGE => "SYSCOLORCHANGE",
            WM_TIMECHANGE => "TIMECHANGE",
            session::WM_WTSSESSION_CHANGE => "WTSSESSION_CHANGE",
            _ => return Some(0),
        };
        let window = self.windows.iter().find(|w| w.1 == hwnd)?.0;
        let how = crate::win32::user::in_send_message_ex(&self.ctx, self.thread);
        self.board.borrow_mut().push(format!("{} {window} got {name} w={:x} l={:x} ismex={how}", self.process, args[2], args[3]));
        Some(if window == "BH" && message == R && args[2] == 7 { BROADCAST_QUERY_DENY } else { 1 })
    }
}

impl GuestMemory for Program {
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
        self.memory.1
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    /// A thread that waits, or whose time slice is up, comes off the CPU:
    /// its call is made again.
    fn suspend_thread(&mut self) -> bool {
        self.off_cpu = true;
        true
    }
    fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        self.guest(func, &wide).map(|value| value as u32)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.guest(func, args)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.guest(func as u32, args)
    }
}

struct Process {
    program: Program,
    pid: u32,
    x64: bool,
    first: u32,
    second: u32,
    /// Each call it makes finds the thread's time slice used up.
    slices_end: bool,
    /// The calls made again because a time slice was up.
    remade: u32,
}

/// What a window is: a top-level one, a child of the window before it, a
/// popup the first window owns, or a message-only one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Is {
    Top,
    Hidden,
    Disabled,
    Owned,
    Child,
    MessageOnly,
}

impl Process {
    fn new(x64: bool, process: &'static str, board: Board) -> Process {
        let ctx = ApiContext::default();
        let pid = kobj::with(|k| k.new_pid(1, false));
        let (first, second) = (crate::win32::tid::first_thread(pid), crate::win32::tid::new_thread(pid));
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.pid = pid;
            shared.x64 = x64;
            shared.main_thread = first;
            // An administrator's, elevated: it may set the clock.
            shared.token = crate::win32::security::Token::legacy();
        }
        let program = Program { ctx, memory: Sparse::new(if x64 { 8 } else { 4 }), thread: first, process, windows: Vec::new(), board, off_cpu: false };
        Process { program, pid, x64, first, second, slices_end: false, remade: 0 }
    }

    fn window(&mut self, name: &'static str, is: Is, thread: u32) {
        let hwnd = kobj::window_slot(self.pid) << kobj::HWND_SLOT_SHIFT | (0x1000 + 0x10 * self.program.windows.len() as u32);
        let main = self.program.windows.first().map_or(0, |w| w.1);
        let (style, parent, owner) = match is {
            Is::Top | Is::Hidden => (0, 0, 0),
            Is::Disabled => (WS_DISABLED, 0, 0),
            Is::Owned => (WS_POPUP, 0, main),
            Is::Child => (WS_CHILD, main, 0),
            Is::MessageOnly => (0, 0, HWND_MESSAGE),
        };
        self.program.ctx.shared.borrow_mut().gui.windows.push(GuestWindow { hwnd, thread, wndproc: PROC, style, parent, owner, visible: is != Is::Hidden, width: 100, height: 100, ..Default::default() });
        let pid = self.pid;
        kobj::with(|k| {
            k.add_window(hwnd, pid);
            if is != Is::Child {
                k.add_top_level(kobj::TopLevel { hwnd, pid, class: "otw-tell".into(), title: name.into(), message_only: is == Is::MessageOnly, owned: is == Is::Owned });
            }
        });
        self.program.windows.push((name, hwnd));
    }

    fn hwnd(&self, name: &str) -> u32 {
        self.program.windows.iter().find(|w| w.0 == name).unwrap().1
    }

    /// `name` of USER32 as `thread` calls it: its answer and the last
    /// error after it (0 was set before).
    fn call(&mut self, thread: u32, name: &str, args: &[u32]) -> (u32, u32) {
        self.call_in(U32, thread, name, args)
    }

    /// [`Process::call`] of a function of `dll`. What a call answers as
    /// its thread comes off the CPU is no answer: the kernel makes the
    /// call again when the thread next runs, and so does this, unless the
    /// thread waits for another's window ([`Two::calls`] lets that one
    /// look first). A 64-bit program's thread comes off at any call once
    /// its time slice is up (`sync::preempt`): a PeekMessage's 0 taken for
    /// "no message", or a DispatchMessage that never ran, lost what a
    /// window was told whenever the host was busy (#2513).
    fn call_in(&mut self, dll: &str, thread: u32, name: &str, args: &[u32]) -> (u32, u32) {
        // (A call made again after a wait is not taken off before it.)
        if self.slices_end && !self.waits() {
            crate::win32::sync::use_up_slice(&self.program.ctx);
        }
        loop {
            self.program.off_cpu = false;
            let answer = self.call_once(dll, thread, name, args);
            if !self.program.off_cpu || self.waits() {
                return answer;
            }
            self.remade += 1;
            assert!(self.remade < 10_000, "{name} never gets the CPU");
        }
    }

    /// The call made once: its value and the last error after it.
    fn call_once(&mut self, dll: &str, thread: u32, name: &str, args: &[u32]) -> (u32, u32) {
        self.program.thread = thread;
        let ctx = self.program.ctx.clone();
        ctx.shared.borrow_mut().last_error = 0;
        let import = ImportName::ByName(name.into());
        let value = if self.x64 {
            let wide = Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
            crate::win32::x64::call(&ctx, &mut self.program, dll, &import, &wide, 0).unwrap_or_else(|| panic!("{name} (64-bit)")).value
        } else {
            assert_eq!(SystemCalls::arg_count(&ctx, dll, &import), Some(args.len()), "{name}'s stack arguments");
            SystemCalls::call(&ctx, &mut self.program, dll, &import, &Args::narrow(args), 0).unwrap_or_else(|| panic!("{name} (32-bit)")).value
        };
        let error = ctx.shared.borrow().last_error;
        (value, error)
    }

    /// `thread` looks for messages until there is none.
    fn looks(&mut self, thread: u32) {
        let mut taken = 0;
        while self.call(thread, "PeekMessageW", &[MSG, 0, 0, 0, 1]).0 != 0 {
            self.call(thread, "DispatchMessageW", &[MSG]);
            taken += 1;
            assert!(taken < 200, "messages without end");
        }
    }

    /// Whether a call of its first thread is still waiting for a window.
    fn waits(&self) -> bool {
        let shared = self.program.ctx.shared.borrow();
        !shared.gui.broadcasts.is_empty() || !shared.gui.remote_sends.is_empty()
    }
}

/// The probe's two processes; they end with it.
struct Two {
    a: Process,
    b: Process,
    board: Board,
}

impl Two {
    fn new(a_x64: bool, b_x64: bool) -> Two {
        let board = Board::default();
        let mut a = Process::new(a_x64, "A", board.clone());
        let mut b = Process::new(b_x64, "B", board.clone());
        let (a_first, b_first, b_second) = (a.first, b.first, b.second);
        a.window("AV", Is::Top, a_first);
        a.window("AM", Is::MessageOnly, a_first);
        b.window("BV", Is::Top, b_first);
        b.window("BH", Is::Hidden, b_first);
        b.window("BO", Is::Owned, b_first);
        b.window("BD", Is::Disabled, b_first);
        b.window("BC", Is::Child, b_first);
        b.window("BM", Is::MessageOnly, b_first);
        b.window("BT", Is::Top, b_second);
        crate::win32::xmsg::TEST_REACH.with(|reach| *reach.borrow_mut() = vec![a.pid, b.pid]);
        let mut two = Two { a, b, board };
        two.everyone_looks();
        let (a_ctx, b_ctx) = (two.a.program.ctx.clone(), two.b.program.ctx.clone());
        crate::win32::procs::publish(&a_ctx, &mut two.a.program);
        crate::win32::procs::publish(&b_ctx, &mut two.b.program);
        two.board.borrow_mut().clear();
        two
    }

    fn everyone_looks(&mut self) {
        for _ in 0..2 {
            let (first, second) = (self.b.first, self.b.second);
            self.b.looks(second);
            self.b.looks(first);
            let first = self.a.first;
            self.a.looks(first);
        }
    }

    /// A's call made, and again while it waits, B's threads looking
    /// meanwhile (its first one only after a while when `asleep`): what
    /// it answered, the last error, and whether it came back before B's
    /// first thread looked.
    fn calls(&mut self, name: &str, args: &[u32], asleep: bool) -> (u32, u32, bool) {
        let dll = if name.contains("Time") { "KERNEL32.dll" } else { U32 };
        for round in 0.. {
            let first = self.a.first;
            let (value, error) = self.a.call_in(dll, first, name, args);
            let b_slept = round <= if asleep { ASLEEP } else { 0 };
            if !self.a.waits() {
                return (value, error, b_slept);
            }
            assert!(round < 100, "{name} is still waiting");
            let (first, second) = (self.b.first, self.b.second);
            self.b.looks(second);
            if !asleep || round >= ASLEEP {
                self.b.looks(first);
            }
        }
        unreachable!()
    }
}

impl Drop for Two {
    fn drop(&mut self) {
        let (a, b) = (self.a.pid, self.b.pid);
        crate::win32::procs::forget(a);
        crate::win32::procs::forget(b);
        kobj::with(|k| {
            k.end(a, 0);
            k.end(b, 0);
        });
        crate::win32::xmsg::TEST_REACH.with(|reach| reach.borrow_mut().clear());
    }
}

/// The oracle's sections: each one's title and lines.
fn sections() -> Vec<(&'static str, Vec<&'static str>)> {
    // (What comes before the first section is the section "".)
    let mut all: Vec<(&str, Vec<&str>)> = vec![("", Vec::new())];
    for line in ORACLE.lines().filter(|line| !line.starts_with("# ")) {
        match line.strip_prefix("## ") {
            Some(title) => all.push((title, Vec::new())),
            None => all.last_mut().expect("a section first").1.push(line),
        }
    }
    all
}

/// `name=value` among a line's words, as a hexadecimal number.
fn field(line: &str, name: &str) -> u32 {
    let word = line.split(' ').find_map(|word| word.strip_prefix(name).and_then(|rest| rest.strip_prefix('='))).unwrap_or_else(|| panic!("{name} in `{line}`"));
    u32::from_str_radix(word, 16).unwrap()
}

/// `value err error` after ` -> `.
fn answer(line: &str) -> (u32, u32) {
    let after = line.split_once(" -> ").unwrap().1;
    let mut words = after.split([' ', ',']);
    let value = words.next().unwrap().parse().unwrap();
    assert_eq!(words.next(), Some("err"));
    (value, words.next().unwrap().parse().unwrap())
}

fn sorted(mut lines: Vec<String>) -> Vec<String> {
    lines.sort();
    lines
}

/// The sections of the oracle that begin with `kind`, replayed; how many.
fn replay(a_x64: bool, b_x64: bool, kind: &str) -> usize {
    replay_on(&mut Two::new(a_x64, b_x64), kind)
}

/// [`replay`] on two processes there are.
fn replay_on(two: &mut Two, kind: &str) -> usize {
    let (a_x64, b_x64) = (two.a.x64, two.b.x64);
    let what = format!("A {}-bit, B {}-bit", if a_x64 { 64 } else { 32 }, if b_x64 { 64 } else { 32 });
    let mut replayed = 0;
    for (title, lines) in sections().into_iter().filter(|(title, _)| title.starts_with(kind)) {
        let asleep = title.contains("asleep");
        // (The probe prints no answer of the call B slept through.)
        let function = title.split(':').next().unwrap();
        let unprinted = if function == "SetSysColors" { "SetSysColors(1) -> 1 err 0".to_string() } else { format!("{function} -> 1 err 0") };
        let call = lines.iter().find(|line| line.contains(" -> ")).copied().unwrap_or(&unprinted);
        assert!(call.starts_with(function) || call.starts_with("bsm "), "{title}: `{call}`");
        let expected: Vec<String> = lines.iter().filter(|line| line.contains(" got ")).map(|line| line.to_string()).collect();
        let slept = lines.iter().find_map(|line| line.strip_prefix("returned while B slept: "));
        two.board.borrow_mut().clear();
        let returned_asleep = if let Some(count) = call.strip_prefix("SetSysColors(") {
            let count: u32 = count.split(')').next().unwrap().parse().unwrap();
            let first = two.a.first;
            let colour = two.a.call(first, "GetSysColor", &[5]).0;
            two.a.program.memory.write_u32(ELEMENTS, 5).unwrap();
            two.a.program.memory.write_u32(VALUES, colour).unwrap();
            let (value, error, returned_asleep) = two.calls("SetSysColors", &[count, ELEMENTS, VALUES], asleep);
            assert_eq!((value, error), answer(call), "{title} ({what})");
            returned_asleep
        } else if call.starts_with("bsm ") {
            let (flags, recipients, wparam) = (field(call, "flags"), field(call, "recipients"), field(call, "w"));
            let (size, window_at) = if a_x64 { (32, 16) } else { (20, 8) };
            let memory = &mut two.a.program.memory;
            memory.write_u32(RECIPIENTS, recipients).unwrap();
            memory.write_bytes(INFO, &[0; 32]).unwrap();
            memory.write_u32(INFO, size).unwrap();
            let (value, error, returned_asleep) = two.calls("BroadcastSystemMessageExW", &[flags, RECIPIENTS, R, wparam, 0x1234, INFO], asleep);
            // (`err 5`: a window of the runner's own refused it.)
            let windows_answer = answer(call);
            assert_eq!((value, error), if windows_answer.1 == 5 { (1, 0) } else { windows_answer }, "{title} ({what})");
            let after = call.split_once(", recipients ").unwrap().1;
            let (named, window) = after.split_once(", info window ").unwrap();
            let memory = &mut two.a.program.memory;
            assert_eq!(format!("{:X}", memory.read_u32(RECIPIENTS).unwrap()), named, "{title} ({what})");
            let denied = if window == "BH" { two.b.hwnd("BH") } else { 0 };
            assert_eq!(memory.read_u32(INFO + window_at).unwrap(), denied, "{title}: the window in the BSMINFO ({what})");
            returned_asleep
        } else if let Some(get) = function.strip_prefix("Set").filter(|rest| rest.contains("Time")) {
            // What there is, set again.
            let first = two.a.first;
            two.a.call_in("KERNEL32.dll", first, &format!("Get{get}"), &[BUFFER]);
            let (value, error, returned_asleep) = two.calls(function, &[BUFFER], asleep);
            assert_eq!((value, error), answer(call), "{title} ({what})");
            returned_asleep
        } else {
            panic!("{title}: `{call}`");
        };
        if let Some(slept) = slept {
            assert_eq!(u32::from(returned_asleep).to_string(), slept, "{title}: returned while B slept ({what})");
        }
        two.everyone_looks();
        let got = two.board.borrow().clone();
        assert_eq!(sorted(got), sorted(expected), "{title} ({what})");
        replayed += 1;
    }
    replayed
}

#[test]
fn set_sys_colors_tells_every_top_level_window_of_every_process_without_waiting() {
    assert_eq!(replay(true, false, "SetSysColors"), 3);
    assert_eq!(replay(false, true, "SetSysColors"), 3);
}

#[test]
fn broadcast_system_message_goes_to_every_process_as_its_flags_say() {
    assert_eq!(replay(true, false, "BroadcastSystemMessageEx"), 14);
    assert_eq!(replay(false, true, "BroadcastSystemMessageEx"), 14);
    assert_eq!(replay(true, true, "BroadcastSystemMessageEx"), 14);
}

/// The clock and the zone are set to what they are, on a drive of the
/// test's own (the zone is the registry's), by an administrator.
#[test]
fn setting_the_clock_or_the_zone_posts_wm_timechange_to_every_top_level_window() {
    let _drive = crate::win32::crt::TestDir::drive("tell2438");
    for (a_x64, b_x64) in [(true, false), (false, true)] {
        // (SetSysColors' three sections and the five of the time.)
        assert_eq!(replay(a_x64, b_x64, "Set"), 3 + 5);
    }
}

/// The same with every thread's time slice up at every call it makes: the
/// calls are made again, and every window is told what it was (#2513).
#[test]
fn windows_are_told_the_same_when_every_call_finds_its_time_slice_used_up() {
    let _drive = crate::win32::crt::TestDir::drive("tell2513");
    for (kind, sections) in [("Set", 3 + 5), ("BroadcastSystemMessageEx", 14)] {
        let mut two = Two::new(true, true);
        (two.a.slices_end, two.b.slices_end) = (true, true);
        assert_eq!(replay_on(&mut two, kind), sections);
        assert!(two.a.remade > 0 && two.b.remade > 0, "{kind}: no thread came off the CPU");
    }
}

/// Without the privilege nothing is set and nobody is told.
#[test]
fn a_clock_that_was_not_set_tells_nobody() {
    let mut two = Two::new(true, true);
    let sid = crate::win32::security::Sid::parse("S-1-5-21-1-2-3-1001").unwrap();
    two.a.program.ctx.shared.borrow_mut().token = crate::win32::security::Token::user("Bob", sid, true, "C:\\Users\\Bob", false);
    let first = two.a.first;
    two.a.call_in("KERNEL32.dll", first, "GetSystemTime", &[BUFFER]);
    let before = kobj::with(|k| k.inbox.get(&two.b.pid).map_or(0, |inbox| inbox.len()));
    assert_eq!(two.a.call_in("KERNEL32.dll", first, "SetSystemTime", &[BUFFER]), (0, 1314));
    two.everyone_looks();
    assert_eq!(kobj::with(|k| k.inbox.get(&two.b.pid).map_or(0, |inbox| inbox.len())), before);
    assert!(two.board.borrow().is_empty());
}

/// The section `title`'s lines.
fn section(title: &str) -> Vec<&'static str> {
    sections().into_iter().find(|(name, _)| *name == title).unwrap().1
}

/// WTSRegisterSessionNotification's and WTSUnRegisterSessionNotification's
/// answers, then the session locked: the registered windows are posted
/// WM_WTSSESSION_CHANGE, the others nothing.
#[test]
fn windows_register_for_the_sessions_changes_and_are_told_when_it_locks() {
    const WTS: &str = "WTSAPI32.dll";
    for (a_x64, b_x64) in [(true, false), (false, true)] {
        session::testing_reset();
        let mut two = Two::new(a_x64, b_x64);
        let mut replayed = 0;
        for line in section("").into_iter().chain(section("WTSRegisterSessionNotification")) {
            let (call, windows_answer) = (line.split_once([' ', ':']).unwrap(), answer(&line.replace(": ", " -> ")));
            let got = if line.starts_with("B registers BV") {
                let (first, hwnd) = (two.b.first, two.b.hwnd("BV"));
                two.b.call_in(WTS, first, "WTSRegisterSessionNotification", &[hwnd, 0])
            } else {
                let rest = call.1;
                let hwnd = match rest.split([' ', ',']).next().unwrap() {
                    "a" => 0x12345,
                    "no" => 0,
                    "BH" => two.b.hwnd("BH"),
                    name => two.a.hwnd(name),
                };
                let flags = if rest.contains("all sessions") { 1 } else if rest.contains("flags 2") { 2 } else { 0 };
                let first = two.a.first;
                match call.0 {
                    "register" => two.a.call_in(WTS, first, "WTSRegisterSessionNotification", &[hwnd, flags]),
                    "unregister" => two.a.call_in(WTS, first, "WTSUnRegisterSessionNotification", &[hwnd]),
                    other => panic!("{other} in `{line}`"),
                }
            };
            assert_eq!(got, windows_answer, "`{line}`");
            replayed += 1;
        }
        assert_eq!(replayed, 15);
        two.everyone_looks();
        assert!(two.board.borrow().is_empty());
        // The shell locks the computer. (The runner's session was 2.)
        assert_eq!(session::changed(session::WTS_SESSION_LOCK), 3);
        two.everyone_looks();
        let expected: Vec<String> = section("the session locked").into_iter().filter(|line| line.contains(" got ")).map(|line| line.replace(" l=2 ", &format!(" l={} ", session::SESSION_ID))).collect();
        assert_eq!(sorted(two.board.borrow().clone()), sorted(expected));
        // And opens it again; a window that is gone and a process that
        // ended are not told.
        two.board.borrow_mut().clear();
        let (am, a_pid) = (two.a.hwnd("AM"), two.a.pid);
        session::window_destroyed(a_pid, am);
        session::process_ended(two.b.pid);
        assert_eq!(session::changed(session::WTS_SESSION_UNLOCK), 1);
        two.everyone_looks();
        assert_eq!(two.board.borrow().as_slice(), [format!("A AV got WTSSESSION_CHANGE w=8 l={} ismex=0", session::SESSION_ID)]);
    }
}

/// A window that is not waited for is told when its thread next looks,
/// and its process is woken for it.
#[test]
fn the_other_process_is_woken_for_what_it_is_told() {
    let mut two = Two::new(true, true);
    let first = two.a.first;
    let before = kobj::with(|k| k.inbox.get(&two.b.pid).map_or(0, |inbox| inbox.len()));
    assert_eq!(two.a.call(first, "SetSysColors", &[0, ELEMENTS, VALUES]), (1, 0));
    // B's five top-level windows, none of its child and message-only ones.
    assert_eq!(kobj::with(|k| k.inbox.get(&two.b.pid).map_or(0, |inbox| inbox.len())) - before, 5);
    assert_eq!(two.board.borrow().as_slice(), ["A AV got SYSCOLORCHANGE w=0 l=0 ismex=0"]);
}
