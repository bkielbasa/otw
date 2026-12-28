//! #2497: MsgWaitForMultipleObjects(Ex) ends for the input its wake mask
//! names and for no other, new or with MWMO_INPUTAVAILABLE any waiting,
//! as Windows answered (scripts/windows-oracle/mwmo2497.c, run
//! 52338709282; testdata/mwmo2497-windows.txt): every kept line, in a
//! 64-bit and a 32-bit process, the calls made as programs make them. No
//! wait takes time; a timer's periods pass by hand.
//!
//! The `asleep` lines (a thread that sleeps in the wait) are replayed by
//! `sync/mask_wake_tests.rs`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::{call32, x64, x86, Sparse};
use crate::win32::{GuestWindow, RawInput, SentMessage};

const ORACLE: &str = include_str!("../testdata/mwmo2497-windows.txt");
const U32: &str = "USER32.dll";
const K32: &str = "KERNEL32.dll";
const HWND: u32 = 0x10;
const MSG_VA: u32 = 0x2_0000;
const HANDLES: u32 = 0x3_0000;
/// Every QS_* bit GetQueueStatus takes.
const ALL: u32 = 0x1DFF;
const WM_APP: u32 = 0x8000;
const NEVER: u32 = 0x12345;
const INPUTAVAILABLE: u32 = 4;

/// Lines OTW does not follow (`queuestatus`: "Not as Windows"): after
/// WM_QUIT was taken QS_POSTMESSAGE still shows there until a look finds
/// nothing; a due timer's WM_TIMER looked at and left is a posted message
/// there. The waits themselves answer as these lines say.
const NOT_AS_WINDOWS: [&str; 2] = ["rwwsw quit ", "pwas timer "];

struct Program {
    ctx: ApiContext,
    m: Sparse,
    sent: u64,
}

impl Program {
    fn new((ctx, m): (ApiContext, Sparse)) -> Self {
        let thread = m.current_thread();
        {
            let mut shared = ctx.shared.borrow_mut();
            let window = GuestWindow { hwnd: HWND, thread, style: WS_POPUP | WS_VISIBLE, visible: true, x: 100, y: 100, width: 300, height: 200, ..Default::default() };
            shared.gui.windows.push(window);
            shared.gui.active_hwnd = HWND;
            shared.gui.focus_hwnd = HWND;
            // (Its mouse messages are the client area's: there is no
            // window procedure here to answer WM_NCHITTEST.)
            shared.gui.capture = HWND;
        }
        Program { ctx, m, sent: 0 }
    }

    fn wide(&self) -> bool {
        self.m.1 == 8
    }

    fn api(&mut self, dll: &str, name: &str, args: &[u32]) -> u32 {
        if self.wide() {
            let wide = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
            crate::win32::x64::call(&self.ctx, &mut self.m, dll, &crate::kernel::pe::ImportName::ByName(name.into()), &wide, 0).unwrap_or_else(|| panic!("{name} (64-bit)")).value
        } else {
            call32(&self.ctx, &mut self.m, dll, name, args) as u32
        }
    }

    /// MsgWaitForMultipleObjectsEx (`ex`) or MsgWaitForMultipleObjects,
    /// whose fWaitAll `flags` is, with no time.
    fn wait(&mut self, ex: bool, count: u32, handles: u32, mask: u32, flags: u32) -> u32 {
        if ex {
            self.api(U32, "MsgWaitForMultipleObjectsEx", &[count, handles, 0, mask, flags])
        } else {
            self.api(U32, "MsgWaitForMultipleObjects", &[count, handles, flags, 0, mask])
        }
    }

    /// PeekMessageW: the number of the message handed out, 0 for none.
    fn peek(&mut self, hwnd: u32, min: u32, max: u32, flags: u32) -> u32 {
        if self.api(U32, "PeekMessageW", &[MSG_VA, hwnd, min, max, flags]) == 0 {
            return 0;
        }
        self.message()
    }

    fn message(&mut self) -> u32 {
        let at = MSG_VA + if self.wide() { 8 } else { 4 };
        self.m.read_u32(at).unwrap()
    }

    fn input(&mut self, event: RawInput) {
        self.ctx.shared.borrow_mut().gui.input.push_back(event);
    }

    /// One kind of input, as the probe makes it.
    fn make(&mut self, kind: &str) {
        let thread = self.m.current_thread();
        match kind {
            "none" => {}
            "post" => assert_eq!(self.api(U32, "PostMessageW", &[HWND, WM_APP, 0, 0]), 1),
            "oldpost" => {
                self.make("post");
                self.api(U32, "GetQueueStatus", &[ALL]);
            }
            "thread" => assert_eq!(self.api(U32, "PostThreadMessageW", &[thread, WM_APP + 2, 0, 0]), 1),
            "hotkey" => assert_eq!(self.api(U32, "PostMessageW", &[HWND, crate::win32::hotkey::WM_HOTKEY, 1, 0]), 1),
            "raw" => assert_eq!(self.api(U32, "PostMessageW", &[HWND, crate::win32::rawinput::WM_INPUT, 0, 0]), 1),
            "quit" => {
                self.api(U32, "PostQuitMessage", &[0]);
            }
            "notify" => {
                self.sent += 1;
                let message = SentMessage { id: self.sent, from: crate::win32::tid::next_id(), to: thread, hwnd: HWND, message: WM_APP + 7, wide: true, notify: true, ..Default::default() };
                self.ctx.shared.borrow_mut().gui.sent.push(message);
            }
            "paint" => {
                self.api(U32, "InvalidateRect", &[HWND, 0, 0]);
            }
            "timer" => {
                assert_ne!(self.api(U32, "SetTimer", &[HWND, 1, 1_000_000, 0]), 0);
                self.ctx.shared.borrow_mut().gui.timers.iter_mut().for_each(|t| t.due = 0);
            }
            "key" => self.input(RawInput::Key { vk: 0x41, down: true, ch: Some(0x61), origin: None, given: None }),
            "move" => self.input(RawInput::Move { x: 250, y: 200 }),
            "button" => self.input(RawInput::Button { x: 250, y: 200, button: 0, down: true }),
            other => panic!("input {other}"),
        }
    }

    /// Nothing waits, nothing is new.
    fn drain(&mut self) {
        {
            let mut shared = self.ctx.shared.borrow_mut();
            let gui = &mut shared.gui;
            gui.posted.clear();
            gui.thread_posted.clear();
            gui.queue.clear();
            gui.input.clear();
            gui.sent.clear();
            gui.timers.clear();
            gui.pending_chars.clear();
            gui.quit = false;
        }
        self.api(U32, "ValidateRect", &[HWND, 0]);
        assert_eq!(self.peek(0, 0, 0, 1), 0);
        assert_eq!(self.api(U32, "GetQueueStatus", &[ALL]), 0);
    }

    /// The probe's script line for one mask: its answers.
    fn script(&mut self, script: &str, kind: &str, mask: u32) -> String {
        self.drain();
        let start = self.sent;
        // (The messages sent to it and carried out.)
        let got = |p: &Program| p.sent - start - p.ctx.shared.borrow().gui.sent.len() as u64;
        self.make(kind);
        let mut out = String::from("=");
        let mut before = None;
        for op in script.chars() {
            let answer = match op {
                'w' => self.wait(true, 0, 0, mask, 0).to_string(),
                'a' => self.wait(true, 0, 0, mask, INPUTAVAILABLE).to_string(),
                's' => {
                    before = before.or(Some(got(self)));
                    format!("{:08X}", self.api(U32, "GetQueueStatus", &[ALL]))
                }
                'p' => format!("{:X}", self.peek(0, 0, 0, 0)),
                'l' => format!("{:X}", self.peek(0, WM_APP + 5, WM_APP + 5, 0)),
                'k' => format!("{:X}", self.peek(0, 0x0100, 0x0109, 0)),
                'y' => format!("{:X}", self.peek(0, 0, 0, 0x1C07 << 16)),
                'z' => format!("{:X}", self.peek(0, 0, 0, 0x0098 << 16)),
                'h' => format!("{:X}", self.peek(HWND, 0, 0, 0)),
                'r' => format!("{:X}", self.peek(0, 0, 0, 1)),
                'g' => {
                    self.api(U32, "GetMessageW", &[MSG_VA, 0, 0, 0]);
                    format!("{:X}", self.message())
                }
                't' => self.api(U32, "TranslateMessage", &[MSG_VA]).to_string(),
                'v' => self.api(U32, "ValidateRect", &[HWND, 0]).to_string(),
                'm' => {
                    if kind == "timer" {
                        // Its next period passes (one not taken is due
                        // still).
                        let mut shared = self.ctx.shared.borrow_mut();
                        let now = shared.ticks();
                        shared.gui.timers.iter_mut().for_each(|t| t.due = t.due.min(now).max(u64::from(t.due > now)));
                    } else {
                        self.make(kind);
                    }
                    continue;
                }
                other => panic!("script letter {other}"),
            };
            out += &format!(" {answer}");
        }
        format!("{out} got={}/{}", before.unwrap(), got(self))
    }

    fn event(&mut self, manual: bool, set: bool) -> u32 {
        self.api(K32, "CreateEventW", &[0, u32::from(manual), u32::from(set), 0])
    }

    fn put(&mut self, handles: &[u32]) {
        let size = self.m.1;
        for (i, &handle) in handles.iter().enumerate() {
            self.m.write_bytes(HANDLES + i as u32 * size, &u64::from(handle).to_le_bytes()[..size as usize]).unwrap();
        }
    }

    fn answer(&mut self, r: u32) -> String {
        let error = if r == u32::MAX { self.ctx.shared.borrow().last_error } else { 0 };
        format!("{r} err={error}")
    }

    /// An `objects` line for one FLAGS/MASK.
    fn objects(&mut self, ex: bool, flags: u32, mask: u32, handles: &str, input: &str, apcs: u32) -> String {
        self.drain();
        let events: Vec<u32> = handles.chars().filter(|&c| c != '-').map(|c| self.event(c != 'A', c != 'u')).collect();
        self.put(&events);
        self.make(input);
        for _ in 0..apcs {
            assert_eq!(self.api(K32, "QueueUserAPC", &[0x40_1000, 0xFFFF_FFFE, 0]), 1);
        }
        let waiting = self.ctx.shared.borrow().gui.sent.len();
        let r = self.wait(ex, events.len() as u32, HANDLES, mask, flags);
        let answer = self.answer(r);
        let got = waiting - self.ctx.shared.borrow().gui.sent.len();
        // (Those not called yet end this one: all ran, or none.)
        let ran = if self.api(K32, "SleepEx", &[0, 1]) == 0 { apcs } else { 0 };
        let mut left = String::new();
        for &event in &events {
            left.push(if self.api(K32, "WaitForSingleObject", &[event, 0]) == 0 { 's' } else { 'u' });
            self.api(K32, "CloseHandle", &[event]);
        }
        let left = if events.is_empty() { "-" } else { &left };
        format!("-> {answer} left={left} ran={ran} got={got}")
    }

    /// A `refused` line: `FORM what`.
    fn refused(&mut self, line: &str, events: &[u32], set: u32) -> String {
        self.drain();
        let mut words: Vec<&str> = line.split(' ').collect();
        let ex = words.remove(0) == "ex";
        // (The probe posted one for `count=0 array` too.)
        if words.last() == Some(&"post") {
            words.pop();
            self.make("post");
        } else if words.last() == Some(&"array") {
            self.make("post");
        }
        self.put(events);
        let (mut count, mut array, mut mask, mut flags) = (0, HANDLES, 0x1CFF, 0);
        for word in words {
            match word.split_once('=').unwrap_or((word, "")) {
                ("count", n) => count = n.parse().unwrap(),
                ("mask", bits) => mask = u32::from_str_radix(bits, 16).unwrap(),
                ("flags", bits) => flags = u32::from_str_radix(bits, 16).unwrap(),
                ("waitall", n) => flags = n.parse().unwrap(),
                ("handles", names) => {
                    let handles: Vec<u32> = names
                        .split(',')
                        .map(|name| match name {
                            "set" | "set-again" => set,
                            "unset" | "unset-again" => events[0],
                            "bad" => NEVER,
                            "null" => 0,
                            other => panic!("handle {other}"),
                        })
                        .collect();
                    count = handles.len() as u32;
                    self.put(&handles);
                }
                ("all", _) => flags = 1,
                ("any" | "array", _) => {}
                ("no-array", _) => array = 0,
                other => panic!("{other:?}"),
            }
        }
        let r = self.wait(ex, count, array, mask, flags);
        format!("-> {}", self.answer(r))
    }
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap()
}

/// The kept lines that `take` replays, in both kinds of process.
fn replay(count: usize, take: impl Fn(&str) -> bool, run: impl Fn(&mut Program, &str)) {
    for process in [x64(), x86()] {
        let mut program = Program::new(process);
        let lines: Vec<&str> = ORACLE.lines().filter(|line| !line.starts_with('#') && take(line)).collect();
        assert_eq!(lines.len(), count, "the lines replayed");
        for line in lines {
            run(&mut program, line);
        }
    }
}

fn is_script(line: &str) -> bool {
    !["objects ", "refused ", "asleep "].iter().any(|start| line.starts_with(start))
}

#[test]
fn a_wait_ends_for_the_new_input_its_mask_names_as_windows() {
    replay(100, |line| is_script(line) && !NOT_AS_WINDOWS.iter().any(|start| line.starts_with(start)), |program, line| {
        let (head, answers) = line.split_once(" =").unwrap();
        let words: Vec<&str> = head.split(' ').collect();
        for mask in words[2].split(',') {
            let ours = program.script(words[0], words[1], hex(mask));
            assert_eq!(ours, format!("={answers}"), "{} {} {mask}, 64-bit {}", words[0], words[1], program.wide());
        }
    });
    assert_eq!(ORACLE.lines().filter(|line| NOT_AS_WINDOWS.iter().any(|start| line.starts_with(start))).count(), 2);
}

#[test]
fn a_wait_looks_at_its_input_its_handles_and_its_calls_in_windows_order() {
    replay(42, |line| line.starts_with("objects "), |program, line| {
        let (head, answer) = line.split_once(" -> ").unwrap();
        let words: Vec<&str> = head.split(' ').collect();
        let field = |at: usize| words[at].split_once('=').unwrap().1;
        assert_eq!(field(2), "0");
        for case in words[6].split(',') {
            let (flags, mask) = case.split_once('/').unwrap();
            let ours = program.objects(words[1] == "ex", hex(flags), hex(mask), field(3), field(4), field(5).parse().unwrap());
            assert_eq!(ours, format!("-> {answer}"), "{} {case}, 64-bit {}", words[1..6].join(" "), program.wide());
        }
    });
}

#[test]
fn a_wait_is_refused_for_what_windows_refuses_after_its_input() {
    for process in [x64(), x86()] {
        let mut program = Program::new(process);
        let events: Vec<u32> = (0..64).map(|_| program.event(true, false)).collect();
        let set = program.event(true, true);
        let mut lines = 0;
        for line in ORACLE.lines().filter_map(|line| line.strip_prefix("refused ")) {
            let (what, answer) = line.split_once(" -> ").unwrap();
            assert_eq!(program.refused(what, &events, set), format!("-> {answer}"), "{what}, 64-bit {}", program.wide());
            lines += 1;
        }
        assert_eq!(lines, 31, "the lines replayed");
    }
}

/// A message of the program's own put back in front (a key's character,
/// WM_QUIT handed back by a drag) is new though it is taken before all.
#[test]
fn a_message_put_in_front_ends_a_wait() {
    for process in [x64(), x86()] {
        let mut program = Program::new(process);
        program.drain();
        program.ctx.shared.borrow_mut().gui.posted.push_front(crate::win32::GuestMessage { hwnd: HWND, message: 0x0102, wparam: 0x61, lparam: 0 });
        assert_eq!(program.wait(true, 0, 0, 0x4FF, 0), 0);
        assert_eq!(program.peek(0, 0, 0, 0), 0x0102);
        assert_eq!(program.wait(true, 0, 0, 0x4FF, 0), 0x102, "looked at");
    }
}

/// A message sent to the thread for each it carried out in a call of its
/// own, with no look in between: each ends the wait.
#[test]
fn each_message_sent_ends_a_wait_with_no_look_between() {
    let mut program = Program::new(x64());
    program.drain();
    for _ in 0..3 {
        program.make("notify");
        program.api(U32, "GetQueueStatus", &[ALL]);
        assert_eq!(program.wait(true, 0, 0, 0x40, 0), 0x102, "seen");
        program.ctx.shared.borrow_mut().gui.sent.clear();
        program.make("notify");
        assert_eq!(program.wait(true, 0, 0, 0x40, 0), 0);
        program.ctx.shared.borrow_mut().gui.sent.clear();
    }
}
