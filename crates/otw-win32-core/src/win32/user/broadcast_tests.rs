//! Messages to HWND_BROADCAST, against what Windows does (#871):
//! `testdata/sendmsg-broadcast-windows.txt` is what
//! `scripts/windows-oracle/sendmsg.exe broadcast` printed on Windows
//! Server 2025 (10.0.26100.34034, the 64-bit build, on a desktop of its
//! own so that no other program's window is in the way; the 32-bit build
//! printed the same but for the high halves of the data). [`World`] is
//! that program and its second process again, their threads run one at a
//! time by the test: the same windows, the same calls, the same lines.
//! Where a thread of the real program did not look for messages for a
//! while, the test's does not look until the call has come back (the time
//! limits are that much shorter), or its process says that it is not
//! responding. Not compared: when each call came back, and the order the
//! windows got the message in (their z-order).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::kobj;
use crate::win32::nt6::testing::Sparse;
use crate::win32::GuestWindow;

const ORACLE: &str = include_str!("../testdata/sendmsg-broadcast-windows.txt");

/// The broadcasts' message (a registered one on Windows).
const BMSG: u32 = 0xC0DE;
const PROC: u32 = 0x0040_1000;
const CALLBACK: u32 = 0x0040_2000;
const RESULT: u32 = 0x9000;
const MSG: u32 = 0xA000;
/// A time limit that passes for each window of a thread that does not
/// look, and one that does not pass. Both are longer than any real wait
/// of a loaded host: the time passes on the test thread's own clock
/// (`clock::pass`), SHORT once each round the sender waits in
/// ([`World::waited`]). (With a real 4 ms, a test thread kept off the CPU
/// that long gave up on a window whose thread did look: "QP: not at
/// all", #993.)
const SHORT: u32 = 30_000;
const LONG: u32 = 600_000;

/// sendmsg.c's windows, in its order. The sender's process: S on its
/// first thread; on its second RV (shown), RI (never shown), RD
/// (disabled), RP and RQ (popups RV owns), RU (a popup nobody owns), RT (a
/// tool window), RC (a child of RV) and RM (message-only). The other
/// process: QV, QI, QP (QV owns it), QC (a child of QV) and QM
/// (message-only) on its first thread, QW and QX on its second.
const NAMES: [&str; 17] = ["S", "RV", "RI", "RD", "RP", "RQ", "RU", "RT", "RC", "RM", "QV", "QI", "QP", "QC", "QM", "QW", "QX"];
const S: usize = 0;
const RV: usize = 1;
const QV: usize = 10;
/// What a slot's window is: its thread, then whether it is a child of,
/// owned by (the slot given) or message-only.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Top,
    Child(usize),
    Owned(usize),
    MessageOnly,
}
const KINDS: [(u32, Kind); 17] = [
    (1, Kind::Top),
    (2, Kind::Top),
    (2, Kind::Top),
    (2, Kind::Top),
    (2, Kind::Owned(RV)),
    (2, Kind::Owned(RV)),
    (2, Kind::Top),
    (2, Kind::Top),
    (2, Kind::Child(RV)),
    (2, Kind::MessageOnly),
    (1, Kind::Top),
    (1, Kind::Top),
    (1, Kind::Owned(QV)),
    (1, Kind::Child(QV)),
    (1, Kind::MessageOnly),
    (2, Kind::Top),
    (2, Kind::Top),
];

/// What the windows' procedures and the callback noted since it was last
/// read.
#[derive(Default)]
struct Board {
    /// (slot, on the window's own thread, InSendMessage/InSendMessageEx).
    seen: Vec<(usize, bool, String)>,
    /// (slot, result, data, state).
    called: Vec<(usize, u64, u64, String)>,
}

struct Program {
    ctx: ApiContext,
    bytes: Sparse,
    ptr: u32,
    thread: u32,
    board: Rc<RefCell<Board>>,
    /// Each slot's window (0: another process's).
    windows: [u32; 17],
    /// All the windows, to name the one a callback is for.
    all: [u32; 17],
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
        self.ptr
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    /// A thread that waits comes off the CPU: its call is made again.
    fn suspend_thread(&mut self) -> bool {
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

fn hex(value: u64) -> String {
    if value == 0 {
        "0".into()
    } else {
        format!("{value:#x}")
    }
}

impl Program {
    /// The process `pid` with the windows of `slots`.
    fn new(ptr: u32, pid: u32, slots: std::ops::Range<usize>, board: Rc<RefCell<Board>>) -> Self {
        let ctx = ApiContext::default();
        let mut windows = [0; 17];
        for slot in slots.clone() {
            windows[slot] = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT | (0x1000 + 0x10 * slot as u32);
        }
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr == 8;
            shared.pid = pid;
            shared.main_thread = 1;
            for slot in slots {
                let (thread, kind) = KINDS[slot];
                let hwnd = windows[slot];
                let (style, parent, owner) = match kind {
                    Kind::Top => (0, 0, 0),
                    Kind::Child(of) => (WS_CHILD, windows[of], 0),
                    Kind::Owned(by) => (WS_POPUP, 0, windows[by]),
                    Kind::MessageOnly => (0, 0, HWND_MESSAGE),
                };
                shared.gui.windows.push(GuestWindow { hwnd, thread, wndproc: PROC, style, parent, owner, ..Default::default() });
                kobj::with(|k| {
                    k.add_window(hwnd, pid);
                    if !matches!(kind, Kind::Child(_)) {
                        k.add_top_level(kobj::TopLevel { hwnd, pid, class: "otw-sendmsg-b".into(), title: NAMES[slot].into(), message_only: kind == Kind::MessageOnly, owned: matches!(kind, Kind::Owned(_)) });
                    }
                });
            }
        }
        Program { ctx, bytes: Sparse::new(ptr), ptr, thread: 1, board, windows, all: [0; 17] }
    }

    /// A USER32 call of the running thread, its arguments and result whole.
    fn api(&mut self, name: &'static str, args: &[u64]) -> u64 {
        let ctx = self.ctx.clone();
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let _program = crate::win32::crt::PathText::code_page(&ctx, self.thread);
        let outcome = crate::win32::x64::with_whole(&ctx, args, || {
            crate::win32::dispatch_forwarded(&ctx, self, "USER32.dll", ImportName::named(name), &narrow, 0)
        });
        let outcome = outcome.or_else(|| crate::win32::nt6::call(&ctx, self, name, args)).or_else(|| crate::win32::procs::api::call(&ctx, self, name, args));
        let low = outcome.unwrap_or_else(|| panic!("{name} not handled")).value;
        if self.ptr == 8 {
            crate::win32::x64::result_whole(&ctx, low)
        } else {
            u64::from(low)
        }
    }

    fn state(&mut self) -> String {
        let (inside, how) = (self.api("InSendMessage", &[]), self.api("InSendMessageEx", &[0]));
        format!("InSendMessage={inside} InSendMessageEx={}", hex(how & 0xFFFF_FFFF))
    }

    fn guest(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        match func {
            PROC => {
                let (hwnd, message) = (args[0] as u32, args[1] as u32);
                let slot = self.windows.iter().position(|&w| w == hwnd)?;
                if message != BMSG {
                    return Some(0);
                }
                let state = self.state();
                self.board.borrow_mut().seen.push((slot, self.thread == KINDS[slot].0, state));
                Some(0x100 + slot as u64)
            }
            CALLBACK => {
                let slot = self.all.iter().position(|&w| w == args[0] as u32)?;
                let state = self.state();
                self.board.borrow_mut().called.push((slot, args[3], args[2], state));
                Some(0)
            }
            _ => None,
        }
    }

    /// `thread` looks for messages until there is none.
    fn looks(&mut self, thread: u32) {
        let running = std::mem::replace(&mut self.thread, thread);
        let msg = u64::from(MSG + 0x100 * thread);
        while self.api("PeekMessageW", &[msg, 0, 0, 0, 1]) != 0 {
            self.api("DispatchMessageW", &[msg]);
        }
        self.thread = running;
    }

}

/// Which thread does not look for messages.
#[derive(Clone, Copy, PartialEq)]
enum Busy {
    Nobody,
    /// The second thread of the sender's process.
    Thread,
    /// The first thread of the other process.
    Process,
}

struct World {
    /// The sender's process (its first thread sends) and the other one.
    p: Program,
    q: Program,
    lines: Vec<String>,
    busy: Busy,
    /// The busy thread has not looked for so long that it is not
    /// responding.
    hung: bool,
}

impl World {
    fn new(ptr: u32) -> Self {
        let (p_pid, q_pid) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
        let board = Rc::new(RefCell::new(Board::default()));
        let mut p = Program::new(ptr, p_pid, 0..10, board.clone());
        let mut q = Program::new(ptr, q_pid, 10..17, board);
        let mut all = p.windows;
        all[10..].copy_from_slice(&q.windows[10..]);
        p.all = all;
        q.all = all;
        // (A sent broadcast of this test's reaches these two alone.)
        crate::win32::xmsg::TEST_REACH.with(|reach| *reach.borrow_mut() = vec![p_pid, q_pid]);
        let mut world = World { p, q, lines: Vec::new(), busy: Busy::Nobody, hung: false };
        world.everyone_looks();
        world.tell();
        world
    }

    fn end(self) {
        let (p, q) = (self.p.ctx.shared.borrow().pid, self.q.ctx.shared.borrow().pid);
        crate::win32::procs::forget(p);
        crate::win32::procs::forget(q);
        kobj::with(|k| {
            k.end(p, 0);
            k.end(q, 0);
        });
        crate::win32::xmsg::TEST_REACH.with(|reach| reach.borrow_mut().clear());
    }

    fn line(&mut self, text: String) {
        self.lines.push(text);
    }

    /// Each process tells the others of its windows and threads (as it
    /// does about once a second).
    fn tell(&mut self) {
        let (p, q) = (self.p.ctx.clone(), self.q.ctx.clone());
        crate::win32::procs::publish(&p, &mut self.p);
        crate::win32::procs::publish(&q, &mut self.q);
    }

    /// Five seconds pass in which the busy thread does not look for
    /// messages (and every other thread does).
    fn five_seconds_pass(&mut self) {
        use crate::win32::procs::{now, tests::SKEW, HUNG_AFTER_US};
        SKEW.with(|s| s.set(s.get() + HUNG_AFTER_US + 1));
        let stale = now() - HUNG_AFTER_US - 1;
        let busy = std::mem::replace(&mut self.busy, Busy::Nobody);
        self.everyone_looks();
        self.busy = busy;
        let (program, thread) = if busy == Busy::Thread { (&self.p, 2) } else { (&self.q, 1) };
        program.ctx.shared.borrow().procs.heartbeat.pumped(thread, stale);
        // (sendmsg.c's other process has a window in front by then: its
        // start is over, #880.)
        program.ctx.shared.borrow().procs.heartbeat.start_over();
        self.tell();
        self.hung = true;
    }

    /// The threads that look for messages do, but for the sender.
    fn others_look(&mut self) {
        if self.busy != Busy::Thread {
            self.p.looks(2);
        }
        if self.busy != Busy::Process {
            self.q.looks(1);
        }
        self.q.looks(2);
    }

    fn everyone_looks(&mut self) {
        for _ in 0..2 {
            self.p.looks(2);
            self.q.looks(1);
            self.q.looks(2);
            self.p.looks(1);
        }
    }

    /// sendmsg.c's `breport`: how often each window got the message since
    /// the last report, on which thread and as what.
    fn report(&mut self) {
        let board = std::mem::take(&mut *self.p.board.borrow_mut());
        for (slot, name) in NAMES.iter().enumerate() {
            let seen: Vec<&(usize, bool, String)> = board.seen.iter().filter(|s| s.0 == slot).collect();
            let text = match seen.first() {
                None => format!("  {name}: not at all"),
                Some((_, own, state)) => {
                    let times = if seen.len() == 1 { "1 time".to_string() } else { format!("{} times", seen.len()) };
                    format!("  {name}: {times}, on {}, {state}", if *own { "its own thread" } else { "ANOTHER thread" })
                }
            };
            self.lines.push(text);
        }
        self.p.board.borrow_mut().called = board.called;
    }

    fn report_callbacks(&mut self) {
        let called = std::mem::take(&mut self.p.board.borrow_mut().called);
        for (slot, name) in NAMES.iter().enumerate() {
            let mine: Vec<&(usize, u64, u64, String)> = called.iter().filter(|c| c.0 == slot).collect();
            let text = match mine.first() {
                None => format!("  for {name}: none"),
                Some((_, result, data, state)) => {
                    let times = if mine.len() == 1 { "1 time".to_string() } else { format!("{} times", mine.len()) };
                    format!("  for {name}: {times}, result {} data {} {state}", hex(*result), hex(*data))
                }
            };
            self.lines.push(text);
        }
    }

    fn count(&self, slot: usize) -> usize {
        self.p.board.borrow().seen.iter().filter(|s| s.0 == slot).count()
    }

    /// A call the sender waits in, made again (the other threads looking
    /// meanwhile, those that do) until it has come back: what it returned
    /// and the last error. `free` lets the busy thread look after a
    /// while, as the real one's time of not looking ended. `step`
    /// milliseconds pass after each round, when the threads that look
    /// have answered: a window of one of them never waits longer than a
    /// round, whatever the host does meanwhile (#993).
    fn waited(&mut self, name: &'static str, args: &[u64], free: bool, step: u32) -> (u64, u32) {
        let mut error = 0xDEAD;
        let busy = self.busy;
        let _ = self.p.bytes.write_bytes(RESULT, &0xBADu64.to_le_bytes());
        for round in 0.. {
            self.p.thread = 1;
            self.p.ctx.shared.borrow_mut().last_error = error;
            let value = self.p.api(name, args);
            error = self.p.ctx.shared.borrow().last_error;
            if self.p.ctx.shared.borrow().gui.broadcasts.is_empty() && self.p.ctx.shared.borrow().gui.remote_sends.is_empty() && !self.p.ctx.shared.borrow().gui.sent.iter().any(|s| s.from == 1 && !s.notify && s.callback.is_none()) {
                self.busy = busy;
                return (value, error);
            }
            assert!(round < 2_000, "{name} is still waiting");
            if free && round == 12 {
                self.busy = Busy::Nobody;
                self.hung = false;
            }
            self.others_look();
            crate::win32::clock::pass(u64::from(step));
        }
        unreachable!()
    }

    /// The time that passes each round of a call with the time limit
    /// `ms`: SHORT runs out in one round, LONG never.
    fn step(ms: u32) -> u32 {
        if ms == SHORT {
            SHORT
        } else {
            0
        }
    }

    fn result(&mut self) -> u64 {
        let bytes = self.p.bytes.read_bytes(RESULT, 8).unwrap();
        let result = u64::from_le_bytes(bytes.try_into().unwrap());
        if self.p.ptr == 8 {
            result
        } else {
            result & 0xFFFF_FFFF
        }
    }

    /// sendmsg.c's `bsend`: SendMessage to `to`.
    fn send(&mut self, name: &str, to: u32, shown: &str, after: bool) {
        self.line(format!("{name}: SendMessage({shown})"));
        let (value, error) = self.waited("SendMessageW", &[u64::from(to), u64::from(BMSG), 0, 0], true, 0);
        self.line(format!("{name}: returned {}, error {error}", hex(value)));
        self.line(format!("{name}: as it returned:"));
        self.report();
        if after {
            self.settle(name);
        }
    }

    /// sendmsg.c's `bsettle`: every thread looks, and what came then.
    fn settle(&mut self, name: &str) {
        self.everyone_looks();
        self.line(format!("{name}: after every thread looked:"));
        self.report();
    }

    /// sendmsg.c's `btimed`: SendMessageTimeout to HWND_BROADCAST.
    fn timed(&mut self, name: &str, flags: u32, shown_ms: u32, ms: u32, after: bool) {
        self.line(format!("{name}: SendMessageTimeout(HWND_BROADCAST) {} {shown_ms} ms", flag_names(flags)));
        let free = flags & SMTO_NOTIMEOUTIFNOTHUNG != 0 && !self.hung;
        let (value, error) = self.waited("SendMessageTimeoutW", &[0xFFFF, u64::from(BMSG), 0, 0, u64::from(flags), u64::from(ms), u64::from(RESULT)], free, Self::step(ms));
        let result = self.result();
        self.line(format!("{name}: returned {value}, error {error}, result {}", hex(result)));
        self.line(format!("{name}: as it returned:"));
        self.report();
        if after {
            self.settle(name);
        }
    }

    /// sendmsg.c's `bdirect`: SendMessageTimeout to one window.
    fn direct(&mut self, name: &str, slot: usize, flags: u32, ms: u32) {
        self.line(format!("{name}, to {} alone: SendMessageTimeout {} 300 ms", NAMES[slot], flag_names(flags)));
        let hwnd = self.p.all[slot];
        let (value, error) = self.waited("SendMessageTimeoutW", &[u64::from(hwnd), u64::from(BMSG), 0, 0, u64::from(flags), u64::from(ms), u64::from(RESULT)], false, Self::step(ms));
        let result = self.result();
        self.line(format!("{name}, to {} alone: returned {value}, error {error}, result {}", NAMES[slot], hex(result)));
        self.p.board.borrow_mut().seen.clear();
    }

    /// sendmsg.c's `bunwaited`: SendNotifyMessage (0), SendMessageCallback
    /// (1) or PostMessage (2) to `to`.
    fn unwaited(&mut self, name: &str, kind: u32, to: u32, shown: &str) {
        let high = if self.p.ptr == 8 { 1 << 32 } else { 0 };
        let (window, message) = (u64::from(to), u64::from(BMSG));
        self.p.thread = 1;
        self.p.ctx.shared.borrow_mut().last_error = 0xDEAD;
        let (call, value) = match kind {
            0 => ("SendNotifyMessage", self.p.api("SendNotifyMessageW", &[window, message, 0, 0])),
            1 => ("SendMessageCallback", self.p.api("SendMessageCallbackW", &[window, message, 0, 0, u64::from(CALLBACK), 0x1234 | high])),
            _ => ("PostMessage", self.p.api("PostMessageW", &[window, message, 0, 0])),
        };
        let error = self.p.ctx.shared.borrow().last_error;
        self.line(format!("{name}: {call}({shown})"));
        self.line(format!("{name}: returned {value}, error {error}"));
        let own = self.count(S);
        let called = self.p.board.borrow().called.iter().filter(|c| c.0 == S).count();
        match kind {
            1 => self.line(format!("{name}: as it returned: S {own} times, called back for S {called} times")),
            _ => self.line(format!("{name}: as it returned: S {own} times")),
        }
        // The thread that does not look does so in the end.
        let busy = std::mem::replace(&mut self.busy, Busy::Nobody);
        self.settle(name);
        self.busy = busy;
        if kind == 1 {
            self.line(format!("{name}: the callbacks:"));
            self.report_callbacks();
        }
    }
}

fn flag_names(flags: u32) -> String {
    let mut names = Vec::new();
    for (flag, text) in [(SMTO_BLOCK, "SMTO_BLOCK"), (SMTO_ABORTIFHUNG, "SMTO_ABORTIFHUNG"), (SMTO_NOTIMEOUTIFNOTHUNG, "SMTO_NOTIMEOUTIFNOTHUNG"), (SMTO_ERRORONEXIT, "SMTO_ERRORONEXIT")] {
        if flags & flag != 0 {
            names.push(text);
        }
    }
    if names.is_empty() {
        "SMTO_NORMAL".to_string()
    } else {
        names.join("|")
    }
}

/// The oracle's lines under the heading `section`, as a program of
/// `ptr`-byte pointers printed them: without when each call came back,
/// the order the windows got the message in, and the lines that say that
/// a thread looks again.
fn oracle(section: &str, ptr: u32) -> Vec<String> {
    let lines: Vec<&str> = ORACLE.lines().skip_while(|line| *line != format!("# {section}")).skip(1).take_while(|line| !line.starts_with('#') && *line != "done").collect();
    assert!(!lines.is_empty(), "no section {section:?}");
    lines
        .into_iter()
        .filter(|line| !line.starts_with("  in turn:") && !line.ends_with(": it looks again"))
        .map(|line| {
            let line = if ptr == 4 { line.replace("0x10000", "0x") } else { line.to_string() };
            match line.rsplit_once(", ") {
                Some((before, _when)) if line.contains(": returned ") && line.contains(", error ") && !line.starts_with(' ') => before.to_string(),
                _ => line,
            }
        })
        .collect()
}

fn same(ours: &[String], windows: &[String]) {
    for (index, (ours_line, windows_line)) in ours.iter().zip(windows).enumerate() {
        assert_eq!(ours_line, windows_line, "line {index}: OTW's, then Windows'; all of OTW's: {ours:#?}");
    }
    assert_eq!(ours.len(), windows.len(), "OTW's lines: {ours:#?}\nWindows': {windows:#?}");
}

fn every_thread_looks(ptr: u32) {
    let mut w = World::new(ptr);
    w.send("idle", 0xFFFF, "HWND_BROADCAST", true);
    w.timed("idle", 0, 1000, LONG, true);
    w.timed("idle", 0, 0, 0, true);
    w.timed("idle", SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG | SMTO_ERRORONEXIT, 1000, LONG, true);
    w.unwaited("idle", 0, 0xFFFF, "HWND_BROADCAST");
    w.unwaited("idle", 1, 0xFFFF, "HWND_BROADCAST");
    w.unwaited("idle", 2, 0xFFFF, "HWND_BROADCAST");
    same(&w.lines, &oracle("broadcasts: every thread looks for messages", ptr));

    // (HWND)-1 is HWND_BROADCAST too.
    w.lines.clear();
    w.send("minus one", u32::MAX, "(HWND)-1", true);
    w.unwaited("minus one", 2, u32::MAX, "(HWND)-1");
    same(&w.lines, &oracle("broadcasts: (HWND)-1", ptr));
    let shared = w.p.ctx.shared.borrow();
    assert!(shared.gui.broadcasts.is_empty() && shared.gui.sent.is_empty() && shared.gui.receiving.is_empty());
    drop(shared);
    w.end();
}

/// #871: a broadcast reaches every top-level window (shown or not,
/// enabled or not, popups that have an owner too; no child window and no
/// message-only one), of this process and the others, once, and each
/// window's procedure runs on the window's own thread: as a sent message
/// there (ISMEX_SEND, ISMEX_NOTIFY, ISMEX_CALLBACK), as the thread's own
/// in a window of the sender's thread. SendMessage returns 1,
/// SendMessageTimeout 1 with the last window's answer, SendNotifyMessage
/// and SendMessageCallback 1 before the other threads have the message
/// (the callback once for each window), all four with a last error of 0;
/// PostMessage passes over the popups that have an owner and leaves the
/// last error alone. (SendMessage ran every window's procedure on the
/// sender's thread; other processes' windows got SendNotifyMessage's
/// twice and SendMessageCallback's not at all.)
#[test]
fn a_broadcast_reaches_each_top_level_window_once_on_its_own_thread() {
    every_thread_looks(4);
    every_thread_looks(8);
}

fn a_thread_that_does_not_look(ptr: u32, busy: Busy, name: &str, section: &str) {
    let mut w = World::new(ptr);
    w.busy = busy;
    for flags in [0, SMTO_ABORTIFHUNG] {
        w.timed(name, flags, 300, SHORT, false);
        // (The windows that did not answer in time never get it.)
        w.busy = Busy::Nobody;
        w.settle(name);
        w.busy = busy;
    }
    w.timed(name, SMTO_NOTIMEOUTIFNOTHUNG, 300, SHORT, true);
    w.send(name, 0xFFFF, "HWND_BROADCAST", true);
    for kind in 0..3 {
        w.unwaited(name, kind, 0xFFFF, "HWND_BROADCAST");
    }
    same(&w.lines, &oracle(section, ptr));
    w.end();
}

/// #871: SendMessageTimeout to HWND_BROADCAST gives each window its time
/// limit anew, returns 1 with a last error of 0 whoever answered, and a
/// window that did not answer in time does not get the message later;
/// with SMTO_NOTIMEOUTIFNOTHUNG, and for SendMessage, the call waits for
/// the thread; the ways that do not wait return at once and each window
/// gets the message, once, when its thread looks.
#[test]
fn a_broadcast_waits_for_each_window_as_its_way_of_sending_says() {
    for ptr in [4, 8] {
        a_thread_that_does_not_look(ptr, Busy::Thread, "thread not looking", "broadcasts: the other thread of the sender's process does not look for messages");
        a_thread_that_does_not_look(ptr, Busy::Process, "process not looking", "broadcasts: the other process's thread does not look for messages");
    }
}

fn a_thread_that_is_not_responding(ptr: u32, busy: Busy, name: &str, section: &str) {
    let mut w = World::new(ptr);
    let slot = if busy == Busy::Thread { RV } else { QV };
    let hung = |w: &mut World| {
        w.p.thread = 1;
        let hung = w.p.api("IsHungAppWindow", &[u64::from(w.p.all[slot])]);
        w.line(format!("{name}: IsHungAppWindow={hung}"));
    };
    w.busy = busy;
    w.five_seconds_pass();
    hung(&mut w);
    w.direct(name, slot, SMTO_ABORTIFHUNG, SHORT);
    w.timed(name, SMTO_ABORTIFHUNG, 300, LONG, false);
    w.timed(name, 0, 300, SHORT, false);
    w.timed(name, SMTO_NOTIMEOUTIFNOTHUNG, 300, SHORT, false);
    hung(&mut w);
    w.direct(name, slot, SMTO_NOTIMEOUTIFNOTHUNG, SHORT);
    w.send(name, 0xFFFF, "HWND_BROADCAST", true);
    same(&w.lines, &oracle(section, ptr));
    w.end();
}

/// #871: with SMTO_ABORTIFHUNG a broadcast passes over the windows of a
/// thread that is not responding, at once (also another process's);
/// without it each of them costs the time limit, also with
/// SMTO_NOTIMEOUTIFNOTHUNG; SendMessage waits for the thread.
#[test]
fn a_broadcast_passes_over_a_thread_that_is_not_responding_only_when_told_to() {
    for ptr in [4, 8] {
        a_thread_that_is_not_responding(ptr, Busy::Thread, "thread not responding", "broadcasts: the other thread of the sender's process has not looked for messages for 6 s (of 18 s)");
        a_thread_that_is_not_responding(ptr, Busy::Process, "process not responding", "broadcasts: the other process's thread has not looked for messages for 6 s (of 18 s)");
    }
}

/// #871: which windows a broadcast is for.
#[test]
fn broadcast_windows_are_the_top_level_ones_but_message_only() {
    let mut gui = GuiState::default();
    let window = |hwnd, style, parent, owner| GuestWindow { hwnd, style, parent, owner, ..Default::default() };
    gui.windows.push(window(1, 0, 0, 0));
    gui.windows.push(window(2, WS_CHILD, 1, 0));
    gui.windows.push(window(3, WS_POPUP, 0, 1));
    gui.windows.push(window(4, 0, 0, HWND_MESSAGE));
    gui.windows.push(window(5, WS_POPUP, 0, 0));
    assert_eq!(broadcast_windows(&gui, false), [5, 3, 1], "sent: the topmost first");
    assert_eq!(broadcast_windows(&gui, true), [5, 1], "posted: not the one a window owns");
    assert!(is_broadcast(0xFFFF) && is_broadcast(u32::MAX) && !is_broadcast(0) && !is_broadcast(0xFFFE));
}
