//! #2204: GetQueueStatus and GetInputState answer what waits in the
//! thread's queue and what came since it last looked, as Windows
//! answered (scripts/windows-oracle/qs2204.c, run 51818199090, Server
//! 2025; the x86 run's lines are kept, the x64 run's are the same but
//! for a message Windows' own machinery sent in one step).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::queuestatus::{QS_ALLPOSTMESSAGE, QS_KEY, QS_MOUSEBUTTON, QS_POSTMESSAGE, QS_SENDMESSAGE};
use crate::win32::nt6::testing::{call32, x64, x86, Sparse};
use crate::win32::{GuestMessage, GuestWindow, RawInput, SentMessage};

/// A 32-bit and a 64-bit process.
fn both() -> [(ApiContext, Sparse); 2] {
    [x86(), x64()]
}

/// `dll!name` called as the process's program calls it (its import's
/// way in): what it gave (the low half for a 64-bit one).
fn api(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u32 {
    if m.1 == 8 {
        let wide = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        crate::win32::x64::call(ctx, m, dll, &crate::kernel::pe::ImportName::ByName(name.into()), &wide, 0).unwrap_or_else(|| panic!("{name} (64-bit)")).value
    } else {
        call32(ctx, m, dll, name, args) as u32
    }
}

const ORACLE: &str = include_str!("../testdata/qs2204-windows.txt");

const WM_APP: u32 = 0x8000;
const QS_ALLINPUT: u32 = 0x1CFF;
const QS_INPUT: u32 = 0x1C07;
const HWND: u32 = 0x10;
const MSG_VA: u32 = 0x2_0000;

/// The probe's steps done here, printing its lines.
struct Probe {
    ctx: ApiContext,
    m: Sparse,
    lines: Vec<String>,
}

impl Probe {
    fn new((ctx, m): (ApiContext, Sparse)) -> Self {
        let thread = m.current_thread();
        ctx.shared.borrow_mut().gui.windows.push(GuestWindow {
            hwnd: HWND,
            thread,
            class: "qs2204".into(),
            style: WS_POPUP | WS_VISIBLE,
            visible: true,
            x: 100,
            y: 100,
            width: 300,
            height: 200,
            ..Default::default()
        });
        Probe { ctx, m, lines: Vec::new() }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        api(&self.ctx, &mut self.m, "USER32.dll", name, args)
    }

    fn qs(&mut self, step: &str, flags: u32) {
        let s = self.call("GetQueueStatus", &[flags]);
        self.lines.push(format!("{step} flags=0x{flags:04X} -> hi=0x{:04X} lo=0x{:04X}", s >> 16, s & 0xFFFF));
    }

    fn input_state(&mut self, step: &str) {
        let state = self.call("GetInputState", &[]);
        self.lines.push(format!("{step} {state}"));
    }

    /// PeekMessageW: the message taken, if any.
    fn peek(&mut self, min: u32, max: u32, remove: bool) -> Option<u32> {
        let got = self.call("PeekMessageW", &[MSG_VA, 0, min, max, u32::from(remove)]);
        let at = MSG_VA + if self.m.1 == 8 { 8 } else { 4 };
        (got != 0).then(|| self.m.read_u32(at).unwrap())
    }

    fn post(&mut self, message: u32) {
        assert_eq!(self.call("PostMessageW", &[HWND, message, 0, 0]), 1);
    }

    fn input(&mut self, event: RawInput) {
        self.ctx.shared.borrow_mut().gui.input.push_back(event);
    }

    /// The probe's drain: everything taken away, a PeekMessage that finds
    /// nothing and a GetQueueStatus.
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
        }
        self.call("ValidateRect", &[HWND, 0]);
        assert_eq!(self.peek(0, 0, true), None);
        self.call("GetQueueStatus", &[QS_ALLINPUT]);
    }

    /// qs2204.c's main, step by step.
    fn run(mut self) -> Vec<String> {
        let thread = self.m.current_thread();
        let button = |down| RawInput::Button { x: 250, y: 200, button: 0, down };
        let key = |down| RawInput::Key { vk: 0x41, down, ch: None, origin: None, given: None };
        self.drain();
        self.qs("empty", QS_ALLINPUT);

        self.post(WM_APP);
        self.qs("posted", QS_ALLINPUT);
        self.qs("posted-again", QS_ALLINPUT);
        self.qs("posted-key-only", QS_KEY);
        self.qs("posted-postmessage-only", QS_POSTMESSAGE);
        assert_eq!(self.peek(0, 0, false), Some(WM_APP));
        self.qs("posted-after-peek-noremove", QS_ALLINPUT);
        self.post(WM_APP + 1);
        self.qs("posted-second", QS_ALLINPUT);
        assert_eq!(self.peek(0, 0, true), Some(WM_APP));
        self.qs("posted-after-one-removed", QS_ALLINPUT);
        assert_eq!(self.peek(0, 0, true), Some(WM_APP + 1));
        self.qs("posted-after-both-removed", QS_ALLINPUT);
        self.drain();

        self.post(WM_APP);
        assert_eq!(self.peek(WM_APP + 5, WM_APP + 5, false), None);
        self.qs("posted-after-peek-other-range", QS_ALLINPUT);
        self.drain();

        self.ctx.shared.borrow_mut().gui.thread_posted.push_back((thread, GuestMessage { hwnd: 0, message: WM_APP + 2, wparam: 0, lparam: 0 }));
        self.qs("thread-posted", QS_ALLINPUT);
        self.qs("thread-posted-allpost", QS_ALLPOSTMESSAGE);
        self.drain();

        self.call("InvalidateRect", &[HWND, 0, 0]);
        self.qs("paint", QS_ALLINPUT);
        self.qs("paint-again", QS_ALLINPUT);
        self.call("ValidateRect", &[HWND, 0]);
        self.qs("paint-validated", QS_ALLINPUT);
        self.drain();

        // (A timer due in a long while; then, as if that while had gone
        // by, due now: no clock.)
        assert_ne!(self.call("SetTimer", &[HWND, 1, 1_000_000, 0]), 0);
        self.qs("timer-set", QS_ALLINPUT);
        self.ctx.shared.borrow_mut().gui.timers.iter_mut().for_each(|t| t.due = 0);
        self.qs("timer-due", QS_ALLINPUT);
        self.drain();

        self.input(RawInput::Move { x: 250, y: 200 });
        self.qs("mouse-move", QS_ALLINPUT);
        self.input_state("mouse-move-input-state");
        self.qs("mouse-move-again", QS_ALLINPUT);
        self.qs("mouse-move-input-only", QS_INPUT);
        self.qs("mouse-move-button-only", QS_MOUSEBUTTON);
        self.drain();

        self.input(button(true));
        self.input_state("button-down-input-state");
        self.qs("button-down", QS_ALLINPUT);
        self.input(button(false));
        self.qs("button-up", QS_ALLINPUT);
        // The two presses made messages of (here a look does that; on
        // Windows the raw input thread had), taken one by one.
        {
            let mut shared = self.ctx.shared.borrow_mut();
            shared.gui.input.clear();
            for message in [0x0201, 0x0202] {
                shared.gui.queue.push_back(GuestMessage { hwnd: HWND, message, wparam: 0, lparam: 0x0064_0096 });
            }
        }
        while let Some(message) = self.peek(0x0200, 0x020E, true) {
            self.lines.push(format!("button-message 0x{message:04X}"));
            self.qs("button-after-one", QS_ALLINPUT);
        }
        self.drain();

        self.input(key(true));
        self.input_state("key-input-state");
        self.qs("key-down", QS_ALLINPUT);
        self.input(key(false));
        self.qs("key-up", QS_ALLINPUT);
        self.drain();
        self.input_state("empty-input-state");

        let from = crate::win32::tid::next_id();
        self.ctx.shared.borrow_mut().gui.sent.push(SentMessage { id: 1, from, to: thread, hwnd: HWND, message: WM_APP + 7, wide: true, ..Default::default() });
        self.qs("sent", QS_ALLINPUT);
        self.qs("sent-sendmessage-only", QS_SENDMESSAGE);
        self.drain();
        self.qs("end", QS_ALLINPUT);
        self.lines
    }
}

/// Every line of the probe's but one: after KillTimer of a due timer
/// Windows still answers QS_TIMER until the next look, OTW no longer.
///
/// The QS_POSTMESSAGE (0008) of two lines, a due timer and a sent
/// message, was a message the system had posted to that window meanwhile:
/// asked with nothing else about, Windows answers QS_TIMER and
/// QS_SENDMESSAGE alone (mwmo2497.c, `testdata/mwmo2497-windows.txt`:
/// 00100010, 00400040).
#[test]
fn get_queue_status_answers_the_kinds_waiting_and_new_as_windows() {
    let alone = |line: &str| match line {
        "timer-due flags=0x1CFF -> hi=0x0018 lo=0x0018" => "timer-due flags=0x1CFF -> hi=0x0010 lo=0x0010".to_string(),
        "sent flags=0x1CFF -> hi=0x0048 lo=0x0048" => "sent flags=0x1CFF -> hi=0x0040 lo=0x0040".to_string(),
        line => line.to_string(),
    };
    let expected: Vec<String> = ORACLE.lines().filter(|line| !line.starts_with("timer-killed ")).map(alone).collect();
    for process in both() {
        let x64 = process.1 .1 == 8;
        let lines = Probe::new(process).run();
        assert_eq!(lines, expected, "64-bit {x64}");
    }
}

/// GTK 3's event source (GDK) takes its window messages only while
/// GetQueueStatus(QS_ALLINPUT) is not 0: a click not yet made a message
/// of shows, and a GetMessage or PeekMessage takes it.
#[test]
fn a_click_still_raw_shows_in_the_queue_status_until_taken() {
    for process in both() {
        let mut probe = Probe::new(process);
        probe.drain();
        probe.input(RawInput::Button { x: 250, y: 200, button: 0, down: true });
        let s = probe.call("GetQueueStatus", &[QS_ALLINPUT]);
        assert_eq!(s, QS_MOUSEBUTTON << 16 | QS_MOUSEBUTTON);
        assert_eq!(probe.call("GetInputState", &[]), 1);
        probe.ctx.shared.borrow_mut().gui.input.clear();
        assert_eq!(probe.call("GetQueueStatus", &[QS_ALLINPUT]), 0);
    }
}
