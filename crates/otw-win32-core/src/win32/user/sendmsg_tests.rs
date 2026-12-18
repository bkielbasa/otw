//! Messages sent between threads, against what Windows does (#846, #847):
//! `testdata/sendmsg-windows.txt` is what scripts/windows-oracle/sendmsg.c
//! printed on Windows Server 2025 (10.0.26100.34034, windows-oracle run
//! 50331415695, the 64-bit build; the 32-bit one printed the same but for
//! the high halves of the results). [`Program`] is that program again, its
//! threads run one at a time by the test: it makes the same calls, prints
//! the same lines, and each test compares a part of the file with them.
//! Where the real program slept, the test lets a few milliseconds pass
//! (the time limits are that much shorter) or says that the receiver is
//! not responding.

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

const ORACLE: &str = include_str!("../testdata/sendmsg-windows.txt");

const WM_APP: u32 = 0x8000;
const M_PROBE: u32 = WM_APP + 10;
const M_REPLY: u32 = WM_APP + 11;
const M_SLOW: u32 = WM_APP + 12;
const M_NEST: u32 = WM_APP + 13;
const M_BACK: u32 = WM_APP + 14;
const M_DESTROY: u32 = WM_APP + 16;

const PROC: u32 = 0x0040_1000;
const CALLBACK: u32 = 0x0040_2000;
/// The sender's thread and window, the receiver's.
const SENDER: u32 = 1;
const RECEIVER: u32 = 2;
const WS: u32 = 0x100;
const WR: u32 = 0x200;
/// Where a thread's `*lpdwResult` and MSG are.
const RESULT: u32 = 0x9000;
const MSG: u32 = 0xA000;
/// A time limit that passes (`PASS` later), and one that does not.
const SHORT: u32 = 5;
const PASS: u64 = 12;
const LONG: u32 = 600_000;

/// What `%#Ix` prints.
fn hex(value: u64) -> String {
    if value == 0 {
        "0".into()
    } else {
        format!("{value:#x}")
    }
}

#[derive(Clone, Copy, Debug)]
struct Call {
    name: &'static str,
    hwnd: u32,
    message: u32,
    wparam: u32,
    /// SendMessageTimeout's flags and milliseconds (None: SendMessage).
    limit: Option<(u32, u32)>,
    begun: bool,
    /// Its lines are not printed.
    quiet: bool,
}

struct Program {
    ctx: ApiContext,
    bytes: Sparse,
    ptr: u32,
    thread: u32,
    lines: Rc<RefCell<Vec<String>>>,
    /// The sender's call in progress.
    pending: Option<Call>,
    /// Each thread's last error (the subsystem keeps one).
    errors: std::collections::BTreeMap<u32, u32>,
    /// The window procedure's window of this program that is "the sender's".
    ws: u32,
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

impl Program {
    fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.x64 = ptr == 8;
            shared.main_thread = SENDER;
            for (hwnd, thread) in [(WS, SENDER), (WR, RECEIVER)] {
                shared.gui.windows.push(GuestWindow { hwnd, thread, wndproc: PROC, ..Default::default() });
            }
        }
        Program { ctx, bytes: Sparse::new(ptr), ptr, thread: SENDER, lines: Rc::default(), pending: None, errors: Default::default(), ws: WS }
    }

    fn high(&self) -> u64 {
        if self.ptr == 8 {
            1 << 32
        } else {
            0
        }
    }

    fn line(&mut self, text: String) {
        self.lines.borrow_mut().push(text);
    }

    /// A USER32 call of the running thread, its arguments and result whole.
    fn api(&mut self, name: &'static str, args: &[u64]) -> u64 {
        let ctx = self.ctx.clone();
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        // (The program's own call, also from inside a call of OTW's.)
        let _program = crate::win32::crt::PathText::code_page(&ctx, self.thread);
        let outcome = crate::win32::x64::with_whole(&ctx, args, || {
            crate::win32::dispatch_forwarded(&ctx, self, "USER32.dll", ImportName::named(name), &narrow, 0)
        });
        // (The newer functions are reached another way.)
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
            PROC => Some(self.procedure(args[0] as u32, args[1] as u32, args[2])),
            CALLBACK => {
                let state = self.state();
                self.line(format!("  callback: message {:#x} data {} result {} {state}", args[1] as u32 - WM_APP, hex(args[2]), hex(args[3])));
                Some(0)
            }
            _ => None,
        }
    }

    /// sendmsg.c's window procedure.
    fn procedure(&mut self, hwnd: u32, message: u32, wparam: u64) -> u64 {
        let who = if hwnd == self.ws { "sender's window" } else { "receiver" };
        let high = self.high();
        match message {
            M_PROBE => {
                let state = self.state();
                self.line(format!("  {who}: M_PROBE {state}"));
                0x1111 | high
            }
            M_REPLY => {
                let state = self.state();
                self.line(format!("  {who}: M_REPLY {state}"));
                let first = self.api("ReplyMessage", &[0x2222 | high]);
                let state = self.state();
                self.line(format!("  {who}: ReplyMessage={first}, then {state}"));
                let second = self.api("ReplyMessage", &[0x3333 | high]);
                let state = self.state();
                self.line(format!("  {who}: second ReplyMessage={second}, then {state}"));
                if wparam == 1 {
                    let back = if self.resume_sender() { "yes" } else { "no" };
                    self.line(format!("  {who}: the sender came back before the procedure returned: {back}"));
                }
                0x4444 | high
            }
            M_SLOW => {
                // (The procedure takes longer than the sender waits.)
                std::thread::sleep(std::time::Duration::from_millis(PASS));
                self.resume_sender();
                let state = self.state();
                self.line(format!("  {who}: M_SLOW's end {state}"));
                let replied = self.api("ReplyMessage", &[0x5555]);
                let state = self.state();
                self.line(format!("  {who}: ReplyMessage={replied}, then {state}"));
                0x6666
            }
            M_NEST => {
                let state = self.state();
                self.line(format!("  {who}: M_NEST {state}"));
                self.line(format!("  {who}: sends itself M_PROBE"));
                self.api("SendMessageW", &[u64::from(hwnd), u64::from(M_PROBE), 0, 0]);
                self.line(format!("  {who}: posts itself M_PROBE and dispatches it"));
                self.api("PostMessageW", &[u64::from(hwnd), u64::from(M_PROBE), 0, 0]);
                let msg = u64::from(MSG + 0x100 * self.thread);
                while self.api("PeekMessageW", &[msg, u64::from(hwnd), u64::from(M_PROBE), u64::from(M_PROBE), 1]) != 0 {
                    self.api("DispatchMessageW", &[msg]);
                }
                let state = self.state();
                self.line(format!("  {who}: M_NEST's end {state}"));
                0x7777
            }
            M_BACK => {
                // To the sender's window, which waits for this very
                // message: it carries it out meanwhile, unless it said
                // SMTO_BLOCK, and then this one's time passes.
                let mut back = Call { name: "", hwnd: self.ws, message: M_PROBE, wparam: 0, limit: Some((0, 40)), begun: false, quiet: true };
                let mut outcome = self.attempt(&mut back);
                if outcome.is_none() {
                    self.resume_sender();
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    outcome = self.attempt(&mut back);
                }
                let (sent, error, result) = outcome.expect("answered or timed out");
                self.line(format!("  {who}: sending back returned {sent}, error {error}, result {}", hex(result.unwrap_or(0xBAD))));
                0x7777
            }
            M_DESTROY => {
                let state = self.state();
                self.line(format!("  {who}: M_DESTROY {state}, destroys its window"));
                self.api("DestroyWindow", &[u64::from(hwnd)]);
                0x8888
            }
            _ => 0,
        }
    }

    /// Whether the running thread's send of `call` is still on its way.
    fn waits(&self, call: &Call) -> bool {
        let shared = self.ctx.shared.borrow();
        let here = shared.gui.sent.iter().any(|s| s.from == self.thread && s.hwnd == call.hwnd && s.message == call.message && !s.notify && s.callback.is_none());
        here || shared.gui.remote_sends.iter().any(|p| p.thread == self.thread && p.hwnd == call.hwnd && p.message == call.message)
    }

    /// Make `call` (again): what it returned, the last error and
    /// `*lpdwResult` (None: untouched), or None while the thread waits.
    fn attempt(&mut self, call: &mut Call) -> Option<(u64, u32, Option<u64>)> {
        let result_at = RESULT + 0x10 * self.thread;
        let thread = self.thread;
        if !call.begun {
            call.begun = true;
            self.errors.insert(thread, 0xDEAD);
            let _ = self.bytes.write_bytes(result_at, &0xBADu64.to_le_bytes());
        }
        self.ctx.shared.borrow_mut().last_error = self.errors[&thread];
        let (hwnd, message, wparam) = (u64::from(call.hwnd), u64::from(call.message), u64::from(call.wparam));
        let returned = match call.limit {
            None => self.api("SendMessageW", &[hwnd, message, wparam, 0]),
            Some((flags, ms)) => self.api("SendMessageTimeoutW", &[hwnd, message, wparam, 0, u64::from(flags), u64::from(ms), u64::from(result_at)]),
        };
        self.thread = thread;
        let error = self.ctx.shared.borrow().last_error;
        self.errors.insert(thread, error);
        if self.waits(call) {
            return None;
        }
        let bytes = self.bytes.read_bytes(result_at, 8).unwrap();
        let result = u64::from_le_bytes(bytes.try_into().unwrap());
        let result = if self.ptr == 8 { result } else { result & 0xFFFF_FFFF };
        Some((returned, error, (result != 0xBAD).then_some(result)))
    }

    fn returned(&mut self, call: &Call, (returned, error, result): (u64, u32, Option<u64>)) {
        if call.quiet {
            return;
        }
        let name = call.name;
        match call.limit {
            None => self.line(format!("{name}: returned {}, error {error}", hex(returned))),
            Some(_) => self.line(format!("{name}: returned {returned}, error {error}, result {}", result.map_or("untouched".into(), hex))),
        }
    }

    /// The sender's call in progress, made again on its thread from
    /// inside the receiver's procedure: whether it came back.
    fn resume_sender(&mut self) -> bool {
        let Some(mut call) = self.pending.take() else { return false };
        let running = std::mem::replace(&mut self.thread, SENDER);
        let outcome = self.attempt(&mut call);
        self.thread = running;
        match outcome {
            Some(outcome) => {
                self.returned(&call, outcome);
                true
            }
            None => {
                self.pending = Some(call);
                false
            }
        }
    }

    /// `thread` looks for messages (PeekMessage and DispatchMessage until
    /// there is none).
    fn looks(&mut self, thread: u32) {
        let running = std::mem::replace(&mut self.thread, thread);
        let msg = u64::from(MSG + 0x100 * thread);
        while self.api("PeekMessageW", &[msg, 0, 0, 0, 1]) != 0 {
            self.api("DispatchMessageW", &[msg]);
        }
        self.thread = running;
    }

    fn header(&mut self, call: &Call, shown_ms: u32) {
        if call.quiet {
            return;
        }
        let name = call.name;
        match call.limit {
            None => self.line(format!("{name}: SendMessage")),
            Some((flags, _)) => {
                let mut names = Vec::new();
                for (flag, text) in [(SMTO_BLOCK, "SMTO_BLOCK"), (SMTO_ABORTIFHUNG, "SMTO_ABORTIFHUNG"), (SMTO_NOTIMEOUTIFNOTHUNG, "SMTO_NOTIMEOUTIFNOTHUNG"), (SMTO_ERRORONEXIT, "SMTO_ERRORONEXIT")] {
                    if flags & flag != 0 {
                        names.push(text);
                    }
                }
                let names = if names.is_empty() { "SMTO_NORMAL".to_string() } else { names.join("|") };
                self.line(format!("{name}: SendMessageTimeout {names} {shown_ms} ms"));
            }
        }
    }

    /// The sender makes `call`; while it waits, `meanwhile` happens (the
    /// receiver looks for messages, time passes, ...), each step followed
    /// by the call made again, until it has come back.
    fn send(&mut self, mut call: Call, shown_ms: u32, meanwhile: &[&dyn Fn(&mut Program)]) {
        self.thread = SENDER;
        self.header(&call, shown_ms);
        let mut outcome = self.attempt(&mut call);
        for step in meanwhile {
            if outcome.is_some() {
                break;
            }
            self.pending = Some(call);
            step(self);
            // (Made again from inside the receiver's procedure, perhaps.)
            let Some(still) = self.pending.take() else { return };
            call = still;
            outcome = self.attempt(&mut call);
        }
        let outcome = outcome.unwrap_or_else(|| panic!("{} is still waiting", call.name));
        self.returned(&call, outcome);
    }

    fn plain(&mut self, name: &'static str, hwnd: u32, message: u32, wparam: u32) {
        let call = Call { name, hwnd, message, wparam, limit: None, begun: false, quiet: false };
        self.send(call, 0, &[&|p: &mut Program| p.looks(RECEIVER)]);
    }

    /// SendMessageTimeout to a receiver that looks for messages.
    fn timed(&mut self, name: &'static str, hwnd: u32, message: u32, wparam: u32, flags: u32, shown_ms: u32) {
        let call = Call { name, hwnd, message, wparam, limit: Some((flags, if shown_ms == 0 { 0 } else { LONG })), begun: false, quiet: false };
        self.send(call, shown_ms, &[&|p: &mut Program| p.looks(RECEIVER)]);
    }

    /// SendMessageTimeout to a receiver that looks for messages only
    /// after the time limit (if any) has passed.
    fn timed_late(&mut self, name: &'static str, message: u32, flags: u32, shown_ms: u32) {
        let call = Call { name, hwnd: WR, message, wparam: 0, limit: Some((flags, if shown_ms == 0 { 0 } else { SHORT })), begun: false, quiet: name.is_empty() };
        self.send(call, shown_ms, &[&|_: &mut Program| std::thread::sleep(std::time::Duration::from_millis(PASS)), &|p: &mut Program| p.looks(RECEIVER)]);
        self.looks(RECEIVER);
    }

    /// The three ways of sending that do not wait.
    fn unwaited(&mut self, name: &'static str, hwnd: u32, message: u32) {
        self.thread = SENDER;
        let (window, number) = (u64::from(hwnd), u64::from(message));
        self.line(format!("{name}: SendNotifyMessage"));
        let sent = self.api("SendNotifyMessageW", &[window, number, 0, 0]);
        self.looks(RECEIVER);
        self.line(format!("{name}: returned {sent}"));
        self.line(format!("{name}: SendMessageCallback"));
        let data = 0x1234 | self.high();
        let sent = self.api("SendMessageCallbackW", &[window, number, 0, 0, u64::from(CALLBACK), data]);
        self.looks(RECEIVER);
        self.line(format!("{name}: returned {sent}; the sender looks for messages"));
        self.looks(SENDER);
        self.line(format!("{name}: PostMessage"));
        let sent = self.api("PostMessageW", &[window, number, 0, 0]);
        self.looks(RECEIVER);
        self.line(format!("{name}: returned {sent}"));
        self.looks(SENDER);
    }

    fn not_responding(&self, hung: bool) {
        self.ctx.shared.borrow().procs.heartbeat.set_unanswered(hung);
    }

    fn lines(&self) -> Vec<String> {
        self.lines.borrow().clone()
    }
}

/// The oracle's lines under the heading `section`, as a program of
/// `ptr`-byte pointers printed them, without when each call came back.
fn oracle(section: &str, ptr: u32) -> Vec<String> {
    let lines: Vec<&str> = ORACLE.lines().skip_while(|line| *line != format!("# {section}")).skip(1).take_while(|line| !line.starts_with('#') && *line != "done").collect();
    assert!(!lines.is_empty(), "no section {section:?}");
    lines
        .into_iter()
        .map(|line| {
            let line = if ptr == 4 { line.replace("0x10000", "0x") } else { line.to_string() };
            match line.rsplit_once(", ") {
                Some((before, _when)) if line.contains(": returned ") && line.contains(", error ") && !line.starts_with(' ') => before.to_string(),
                _ => line,
            }
        })
        .collect()
}

/// The oracle's lines that the sender itself printed.
fn senders(lines: Vec<String>) -> Vec<String> {
    lines.into_iter().filter(|line| !line.starts_with(' ')).collect()
}

fn same(ours: Vec<String>, windows: Vec<String>) {
    for (index, (ours_line, windows_line)) in ours.iter().zip(&windows).enumerate() {
        assert_eq!(ours_line, windows_line, "line {index}: OTW's, then Windows'; all of OTW's: {ours:#?}");
    }
    assert_eq!(ours.len(), windows.len(), "OTW's lines: {ours:#?}\nWindows': {windows:#?}");
}

fn the_senders_own_window(ptr: u32) {
    let mut p = Program::new(ptr);
    p.plain("same thread, M_PROBE", WS, M_PROBE, 0);
    p.timed("same thread, M_PROBE", WS, M_PROBE, 0, 0, 1000);
    p.unwaited("same thread, M_PROBE", WS, M_PROBE);
    p.plain("same thread, M_REPLY", WS, M_REPLY, 0);
    p.unwaited("same thread, M_REPLY", WS, M_REPLY);
    same(p.lines(), oracle("the sender's own window", ptr));
    assert!(p.ctx.shared.borrow().gui.receiving.is_empty());
}

/// #847: a message of the thread's own is no sent message, however it
/// was sent: InSendMessage FALSE, InSendMessageEx ISMEX_NOSEND,
/// ReplyMessage FALSE; SendMessageCallback calls back before it returns.
#[test]
fn a_threads_own_messages_are_not_sent_ones() {
    the_senders_own_window(4);
    the_senders_own_window(8);
}

fn another_threads_window(ptr: u32) {
    let mut p = Program::new(ptr);
    p.plain("another thread, M_PROBE", WR, M_PROBE, 0);
    p.timed("another thread, M_PROBE", WR, M_PROBE, 0, 0, 1000);
    p.timed("another thread, M_PROBE", WR, M_PROBE, 0, 0, 0);
    p.timed("another thread, M_PROBE", WR, M_PROBE, 0, SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG | SMTO_ERRORONEXIT, 1000);
    p.unwaited("another thread, M_PROBE", WR, M_PROBE);
    p.plain("another thread, M_REPLY and wait", WR, M_REPLY, 1);
    p.timed("another thread, M_REPLY and wait", WR, M_REPLY, 1, 0, 2000);
    p.unwaited("another thread, M_REPLY", WR, M_REPLY);
    p.plain("another thread, M_NEST", WR, M_NEST, 0);
    p.line("another thread, M_NEST: SendNotifyMessage".into());
    p.api("SendNotifyMessageW", &[u64::from(WR), u64::from(M_NEST), 0, 0]);
    p.looks(RECEIVER);
    same(p.lines(), oracle("another thread's window, its thread idle", ptr));
    let shared = p.ctx.shared.borrow();
    assert!(shared.gui.receiving.is_empty() && shared.gui.sent.is_empty(), "nothing is left: {:?}", shared.gui.sent);
}

/// #847: InSendMessage, InSendMessageEx and ReplyMessage inside a message
/// from another thread, each way it can be sent: ISMEX_SEND, ISMEX_NOTIFY
/// and ISMEX_CALLBACK, ISMEX_REPLIED once replied; ReplyMessage hands the
/// sender (or its callback) its value at once, the procedure going on
/// and its own result dropped; a second reply is refused; a notify
/// message has nobody to answer and says TRUE each time; messages nested
/// in a sent one see the sent one's answer. A 64-bit program's results
/// cross whole. (OTW answered 0 to all three functions, and had no
/// ReplyMessage; SendNotifyMessage waited as SendMessage does.)
#[test]
fn a_procedure_is_told_how_another_threads_message_was_sent_and_may_reply_early() {
    another_threads_window(4);
    another_threads_window(8);
}

fn sending_back(ptr: u32) {
    let mut p = Program::new(ptr);
    p.plain("sending back", WR, M_BACK, 0);
    p.timed("sending back", WR, M_BACK, 0, 0, 3000);
    p.timed("sending back", WR, M_BACK, 0, SMTO_BLOCK, 3000);
    p.line("sending back: the sender looks for messages".into());
    p.looks(SENDER);
    same(p.lines(), oracle("the receiver sends back to the sender's window while the sender waits", ptr));
    assert!(p.ctx.shared.borrow().gui.sent.is_empty());
}

/// #846: a waiting sender carries out what is sent to its own windows,
/// but not with SMTO_BLOCK: the message sent back then runs out of time
/// and is taken back (the sender does not get it later either).
#[test]
fn smto_block_keeps_other_threads_messages_from_the_waiting_sender() {
    sending_back(4);
    sending_back(8);
}

fn a_receiver_that_does_not_look(ptr: u32) {
    let mut p = Program::new(ptr);
    for flags in [0, SMTO_BLOCK, SMTO_ABORTIFHUNG, SMTO_NOTIMEOUTIFNOTHUNG, SMTO_ERRORONEXIT] {
        p.timed_late("not looking", M_PROBE, flags, 300);
        p.line("not looking: the receiver looks again".into());
    }
    p.timed_late("not looking", M_PROBE, 0, 0);
    p.line("not looking: the receiver looks again".into());
    p.timed_late("not looking", M_REPLY, 0, 300);
    p.line("not looking: the receiver looks again".into());
    p.line("not looking: SendMessageTimeout twice, 300 ms each, then SendNotifyMessage and PostMessage".into());
    for message in [M_PROBE, M_SLOW] {
        let call = Call { name: "", hwnd: WR, message, wparam: 0, limit: Some((0, SHORT)), begun: false, quiet: true };
        p.send(call, 300, &[&|_: &mut Program| std::thread::sleep(std::time::Duration::from_millis(PASS))]);
    }
    p.api("SendNotifyMessageW", &[u64::from(WR), u64::from(M_PROBE), 0, 0]);
    p.api("PostMessageW", &[u64::from(WR), u64::from(M_PROBE), 0, 0]);
    p.looks(RECEIVER);
    p.line("not looking: the receiver looks again".into());
    same(p.lines(), oracle("the receiver does not look for messages for 1500 ms", ptr));
    assert!(p.ctx.shared.borrow().gui.sent.is_empty());

    // The same when the receiver is inside a window procedure meanwhile.
    let mut p = Program::new(ptr);
    p.timed_late("busy procedure", M_PROBE, 0, 300);
    p.timed_late("busy procedure", M_PROBE, SMTO_NOTIMEOUTIFNOTHUNG, 300);
    same(p.lines(), oracle("the receiver is busy inside a window procedure for 1500 ms", ptr));
}

/// #846: SendMessageTimeout to a window whose thread does not look for
/// messages in time gives 0, ERROR_TIMEOUT and a result of 0, with any
/// flag but SMTO_NOTIMEOUTIFNOTHUNG, and the message is taken back: the
/// receiver never gets it. A limit of 0 is no limit, and so is any limit
/// with SMTO_NOTIMEOUTIFNOTHUNG while the thread responds (the answer
/// then comes with ERROR_TIMEOUT left behind). OTW waited as SendMessage
/// does, answered 1 whatever happened, and after 5 s the sender carried
/// the message out itself.
#[test]
fn send_message_timeout_gives_up_on_a_thread_that_does_not_look_and_takes_its_message_back() {
    a_receiver_that_does_not_look(4);
    a_receiver_that_does_not_look(8);
}

fn a_slow_procedure(ptr: u32) {
    let mut p = Program::new(ptr);
    let call = Call { name: "slow procedure", hwnd: WR, message: M_SLOW, wparam: 1500, limit: Some((0, SHORT)), begun: false, quiet: false };
    p.send(call, 300, &[&|p: &mut Program| p.looks(RECEIVER)]);
    let call = Call { limit: Some((SMTO_NOTIMEOUTIFNOTHUNG, SHORT)), ..call };
    p.send(call, 300, &[&|p: &mut Program| p.looks(RECEIVER)]);
    same(p.lines(), oracle("the receiver takes the message and its procedure takes 1500 ms", ptr));
    let shared = p.ctx.shared.borrow();
    assert!(shared.gui.receiving.is_empty() && shared.gui.sent.is_empty());
}

/// #846: a message its receiver has begun goes on when the sender's time
/// is up; its procedure then sees ISMEX_REPLIED, its ReplyMessage is
/// refused and its result goes nowhere.
#[test]
fn a_message_being_carried_out_goes_on_after_its_sender_gave_up() {
    a_slow_procedure(4);
    a_slow_procedure(8);
}

fn a_thread_that_does_not_respond(ptr: u32) {
    let hung = |p: &mut Program, name: &'static str| {
        let hung = p.api("IsHungAppWindow", &[u64::from(WR)]);
        p.line(format!("{name}: IsHungAppWindow={hung}"));
    };
    // Waiting in GetMessage is responding, however long.
    let mut p = Program::new(ptr);
    p.looks(RECEIVER);
    crate::win32::procs::waits(&p.ctx, RECEIVER);
    hung(&mut p, "idle 6 s");
    p.timed("idle 6 s", WR, M_PROBE, 0, SMTO_ABORTIFHUNG, 1000);
    same(p.lines(), oracle("the receiver idle (in GetMessage) for 6 s", ptr));

    let mut p = Program::new(ptr);
    p.not_responding(true);
    hung(&mut p, "not responding");
    p.timed_late("not responding", M_PROBE, SMTO_ABORTIFHUNG, 1000);
    p.timed_late("not responding", M_PROBE, 0, 300);
    p.timed_late("not responding", M_PROBE, SMTO_NOTIMEOUTIFNOTHUNG, 300);
    p.timed_late("not responding", M_PROBE, SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG, 300);
    p.timed_late("not responding", M_PROBE, SMTO_ABORTIFHUNG, 0);
    p.not_responding(false);
    p.looks(RECEIVER);
    p.line("not responding: the receiver looks again".into());
    same(p.lines(), oracle("the receiver has not looked for messages for 6 s (of 10 s)", ptr));

    // SMTO_NOTIMEOUTIFNOTHUNG waits past its limit until the thread stops
    // responding; SMTO_ABORTIFHUNG asks only as the message is sent.
    let mut p = Program::new(ptr);
    let pass: &dyn Fn(&mut Program) = &|_: &mut Program| std::thread::sleep(std::time::Duration::from_millis(PASS));
    let stops: &dyn Fn(&mut Program) = &|p: &mut Program| p.not_responding(true);
    let call = Call { name: "stops responding", hwnd: WR, message: M_PROBE, wparam: 0, limit: Some((SMTO_NOTIMEOUTIFNOTHUNG, SHORT)), begun: false, quiet: false };
    p.send(call, 300, &[pass, stops]);
    p.not_responding(false);
    p.looks(RECEIVER);
    p.line("stops responding: the receiver looks again".into());
    let call = Call { limit: Some((SMTO_ABORTIFHUNG, 60)), ..call };
    p.send(call, 7000, &[stops, &|_: &mut Program| std::thread::sleep(std::time::Duration::from_millis(90))]);
    p.not_responding(false);
    p.looks(RECEIVER);
    p.line("stops responding: the receiver looks again".into());
    same(p.lines(), oracle("the receiver stops looking for 9 s as the message is sent", ptr));

    let mut p = Program::new(ptr);
    p.not_responding(true);
    hung(&mut p, "procedure not responding");
    p.timed_late("procedure not responding", M_PROBE, SMTO_ABORTIFHUNG, 1000);
    same(p.lines(), oracle("the receiver busy inside a window procedure for 6 s (of 8 s)", ptr));
}

/// #846: SMTO_ABORTIFHUNG gives 0 at once, the last error left as it
/// was, for a thread that is not responding as the message is sent (and
/// only then; a thread waiting in GetMessage responds);
/// SMTO_NOTIMEOUTIFNOTHUNG's wait ends when the thread stops responding.
#[test]
fn smto_abortifhung_and_notimeoutifnothung_ask_whether_the_thread_responds() {
    a_thread_that_does_not_respond(4);
    a_thread_that_does_not_respond(8);
}

fn a_receiver_that_goes(ptr: u32) {
    let mut windows = senders(oracle("the receiver's procedure destroys its window, or its thread leaves inside it", ptr));
    // (SendMessage to a window that is no more does not set
    // ERROR_INVALID_WINDOW_HANDLE yet: #855.)
    assert_eq!(windows[3..5], ["destroyed: SendMessage", "destroyed: returned 0, error 1400"]);
    windows.drain(3..5);
    let mut p = Program::new(ptr);
    p.plain("destroys", WR, M_DESTROY, 0);
    let there = p.api("IsWindow", &[u64::from(WR)]);
    p.line(format!("destroys: IsWindow={there}"));
    // #855: no such window, ERROR_INVALID_WINDOW_HANDLE from both.
    p.plain("destroyed", WR, M_PROBE, 0);
    p.timed("destroyed", WR, M_PROBE, 0, 0, 1000);
    let mut ours = senders(p.lines());
    // Its thread leaves inside the procedure (ExitThread): the message
    // was begun and is never answered. (Windows destroys the windows of a
    // thread that ends; OTW does not yet, #856: the test takes it away.)
    let ended = |p: &mut Program| {
        crate::win32::sync::new_thread_handle(&p.ctx, RECEIVER);
        crate::win32::sync::thread_exited(&p.ctx, RECEIVER, 3);
    };
    let gone = |p: &mut Program| {
        let mut shared = p.ctx.shared.borrow_mut();
        shared.gui.windows.retain(|w| w.hwnd != WR);
    };
    let limits = [None, Some((0, LONG)), Some((SMTO_ERRORONEXIT, LONG))];
    for limit in limits {
        let mut p = Program::new(ptr);
        let call = Call { name: "leaves inside", hwnd: WR, message: M_PROBE, wparam: 0, limit, begun: false, quiet: false };
        p.send(call, 3000, &[&|p: &mut Program| {
            p.ctx.shared.borrow_mut().gui.sent[0].taken = true;
            ended(p);
            gone(p);
        }]);
        let there = p.api("IsWindow", &[u64::from(WR)]);
        p.line(format!("leaves inside: IsWindow={there}"));
        ours.extend(senders(p.lines()));
    }
    same(ours, windows);

    // It leaves (its windows go with it), or destroys its window, with
    // the message not begun.
    let windows = senders(oracle("the receiver leaves, or destroys its window, 800 ms later without looking for messages", ptr));
    let mut ours = Vec::new();
    for name in ["leaves", "destroys unlooked"] {
        for limit in limits {
            let mut p = Program::new(ptr);
            let call = Call { name, hwnd: WR, message: M_PROBE, wparam: 0, limit, begun: false, quiet: false };
            p.send(call, 3000, &[&|p: &mut Program| {
                if name == "leaves" {
                    ended(p);
                }
                gone(p);
            }]);
            let there = p.api("IsWindow", &[u64::from(WR)]);
            p.line(format!("{name}: IsWindow={there}"));
            assert!(p.ctx.shared.borrow().gui.sent.is_empty());
            ours.extend(senders(p.lines()));
        }
    }
    same(ours, windows);
}

/// #846: when the window or its thread goes while the sender waits,
/// SendMessage gives 0, SendMessageTimeout 1 with a result of 0, and
/// with SMTO_ERRORONEXIT 0 and ERROR_INVALID_WINDOW_HANDLE; a window
/// that is no more: 0 and ERROR_INVALID_WINDOW_HANDLE from both. (A
/// thread leaving inside the procedure left OTW's sender waiting for
/// good.)
#[test]
fn a_sender_is_let_go_when_the_window_or_its_thread_goes() {
    a_receiver_that_goes(4);
    a_receiver_that_goes(8);
}

/// #847, #846: a message from another process is told of as another
/// thread's is (ISMEX_SEND, ISMEX_NOTIFY; a posted one is no sent
/// message), ReplyMessage answers its sender early, and one whose
/// sender's time ran out before the receiver began it is not delivered.
#[test]
fn another_processs_messages_are_told_of_and_replied_to_as_another_threads() {
    use crate::win32::kobj;
    let (receiver_pid, sender_pid) = kobj::with(|k| (k.new_pid(1, false), k.new_pid(1, false)));
    let hwnd = kobj::window_slot(receiver_pid) << kobj::HWND_SLOT_SHIFT | 0x1000;
    // The receiving process: its window on thread RECEIVER.
    let mut receiver = Program::new(4);
    {
        let mut shared = receiver.ctx.shared.borrow_mut();
        shared.pid = receiver_pid;
        shared.gui.windows.retain(|w| w.hwnd == WS);
        shared.gui.windows.push(GuestWindow { hwnd, thread: RECEIVER, wndproc: PROC, ..Default::default() });
    }
    kobj::with(|k| k.add_window(hwnd, receiver_pid));
    // The sending one: no window of its own.
    let mut sender = Program::new(4);
    sender.ctx.shared.borrow_mut().pid = sender_pid;
    sender.ctx.shared.borrow_mut().gui.windows.clear();
    sender.lines = receiver.lines.clone();
    let receiver = RefCell::new(&mut receiver);
    let looks: &dyn Fn(&mut Program) = &|_: &mut Program| receiver.borrow_mut().looks(RECEIVER);
    let call = |name: &'static str, message: u32, limit: Option<(u32, u32)>| Call { name, hwnd, message, wparam: 0, limit, begun: false, quiet: false };

    sender.send(call("another process, M_PROBE", M_PROBE, None), 0, &[looks]);
    sender.send(call("another process, M_PROBE", M_PROBE, Some((0, LONG))), 2000, &[looks]);
    sender.line("another process, M_PROBE: SendNotifyMessage".into());
    let sent = sender.api("SendNotifyMessageW", &[u64::from(hwnd), u64::from(M_PROBE), 0, 0]);
    looks(&mut sender);
    sender.line(format!("another process, M_PROBE: returned {sent}"));
    sender.line("another process, M_PROBE: PostMessage".into());
    let sent = sender.api("PostMessageW", &[u64::from(hwnd), u64::from(M_PROBE), 0, 0]);
    looks(&mut sender);
    sender.line(format!("another process, M_PROBE: returned {sent}"));
    sender.send(call("another process, M_REPLY", M_REPLY, None), 0, &[looks]);
    sender.line("another process, M_REPLY: SendNotifyMessage".into());
    let sent = sender.api("SendNotifyMessageW", &[u64::from(hwnd), u64::from(M_REPLY), 0, 0]);
    looks(&mut sender);
    sender.line(format!("another process, M_REPLY: returned {sent}"));
    sender.send(call("another process, M_NEST", M_NEST, None), 0, &[looks]);

    // Windows' lines, less the SendMessageCallback cases (OTW has none to
    // another process's window, and the results cross as 32 bits: #857).
    let mut windows = Vec::new();
    let mut callback = false;
    for line in oracle("from another process", 4) {
        if !line.starts_with(' ') && line.ends_with(": SendMessageCallback") {
            callback = true;
        } else if !line.starts_with(' ') && !line.contains(": returned ") {
            callback = false;
        }
        if !callback {
            windows.push(line);
        }
    }
    same(sender.lines(), windows);

    // #846: a time limit of 0 is none; one that passes takes the message
    // back, also when the receiving process has it in hand already.
    let before = sender.lines().len();
    let pass: &dyn Fn(&mut Program) = &|_: &mut Program| std::thread::sleep(std::time::Duration::from_millis(PASS));
    let taken_in: &dyn Fn(&mut Program) = &|_: &mut Program| {
        let receiver = receiver.borrow();
        crate::win32::xmsg::take(&receiver.ctx);
        assert_eq!(receiver.ctx.shared.borrow().gui.sent.len(), 1, "in the receiving process's hands");
    };
    sender.send(call("no limit", M_PROBE, Some((0, 0))), 0, &[pass, looks]);
    sender.send(call("a limit", M_PROBE, Some((0, SHORT))), 300, &[taken_in, pass]);
    looks(&mut sender);
    assert_eq!(
        sender.lines()[before..],
        [
            "no limit: SendMessageTimeout SMTO_NORMAL 0 ms",
            "  receiver: M_PROBE InSendMessage=1 InSendMessageEx=0x1",
            "no limit: returned 1, error 57005, result 0x1111",
            "a limit: SendMessageTimeout SMTO_NORMAL 300 ms",
            "a limit: returned 0, error 1460, result 0",
        ]
    );
    assert!(receiver.borrow().ctx.shared.borrow().gui.receiving.is_empty());
    kobj::with(|k| {
        k.end(receiver_pid, 0);
        k.end(sender_pid, 0);
    });
}

/// SendMessage itself (not SendMessageTimeout) keeps OTW's own rule, which
/// is not Windows' (sendmsg.c: a SendMessage to a thread that does not
/// look for 7 s comes back after 7 s with the procedure's result): while
/// the receiver has not begun the message the sender waits, however much
/// of a SendMessageTimeout's limit that would be, and after
/// SEND_PATIENCE_MS it carries the message out itself.
#[test]
fn send_message_still_waits_and_then_delivers_itself() {
    let mut p = Program::new(4);
    let mut call = Call { name: "plain", hwnd: WR, message: M_PROBE, wparam: 0, limit: None, begun: false, quiet: false };
    assert_eq!(p.attempt(&mut call), None);
    std::thread::sleep(std::time::Duration::from_millis(PASS));
    assert_eq!(p.attempt(&mut call), None, "no time limit");
    assert!(p.lines().is_empty());
    // Its patience over.
    TEST_PATIENCE.with(|patience| patience.set(PASS));
    assert_eq!(p.attempt(&mut call), Some((0x1111, 0xDEAD, None)));
    assert_eq!(p.lines(), ["  receiver: M_PROBE InSendMessage=0 InSendMessageEx=0"], "on the sender's thread: no sent message");
    assert!(p.ctx.shared.borrow().gui.sent.is_empty());
}
