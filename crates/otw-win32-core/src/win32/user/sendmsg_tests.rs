//! Messages sent between threads, against what Windows does (#847):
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
/// A while that passes, and a time limit that does not.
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
        let outcome = crate::win32::x64::with_whole(&ctx, args, || {
            crate::win32::dispatch_with_memory(&ctx, self, "USER32.dll", ImportName::named(name), &narrow, 0)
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

/// #847: a message from another process is told of as another thread's
/// is (ISMEX_SEND, ISMEX_NOTIFY; a posted one is no sent message), and
/// ReplyMessage answers its sender early.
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
