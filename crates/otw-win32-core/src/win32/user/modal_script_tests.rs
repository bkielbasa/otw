//! The headless runner's script (`OTW_INPUT`) goes on while a thread other
//! than the first sits in a modal loop or in GetMessage (#2976, #2998).
//!
//! PDFsam (JavaFX) has its windows on a second thread. Its file dialog came
//! up and worked, but the script never took another step: the thread gives
//! its turn away on a host stack of its own, which said "others ran" each
//! time, and the script waited for a moment when nobody could run. With
//! `OTW_PARALLEL_THREADS=1` the second thread is a worker instead, and
//! `fetch_message` only let the first thread feed the script (#2998). No
//! clock: the thread is stopped after a number of turns, so a script that
//! stands still fails the test rather than hanging it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::message_tests::Sparse;
use super::*;
use crate::win32::GuestWindow;

/// Turns after which the thread is told to stop.
const ENOUGH: u32 = 200;

/// The second thread, with a host stack of its own: it can always give its
/// turn away. With `host`, a display is attached (no script).
struct Second {
    memory: Sparse,
    turns: u32,
    host: bool,
}

impl Second {
    fn new() -> Self {
        Second { memory: Sparse(Default::default(), 2), turns: 0, host: false }
    }
}

impl GuestMemory for Second {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn current_thread(&self) -> u32 {
        2
    }
    fn has_host(&self) -> bool {
        self.host
    }
    fn stopping(&self) -> bool {
        self.turns >= ENOUGH
    }
    fn park_thread(&mut self) -> bool {
        self.turns += 1;
        true
    }
}

/// A process with the built-in window procedures and `steps` as its script.
fn scripted(steps: &[&str]) -> ApiContext {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.screen = (1024, 768);
        shared.gui.idle_limit = Some(Some(u32::MAX));
        shared.gui.script = Some(steps.iter().map(|s| s.to_string()).collect());
    }
    ctx
}

fn steps_left(ctx: &ApiContext) -> usize {
    ctx.shared.borrow().gui.script.as_ref().map_or(0, |s| s.len())
}

const WINDOW: u32 = 0x40;

/// `ctx` with a window of the second thread that has the focus.
fn with_window(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.windows.push(GuestWindow { hwnd: WINDOW, thread: 2, width: 100, height: 100, visible: true, ..Default::default() });
    shared.gui.active_hwnd = WINDOW;
    shared.gui.focus_hwnd = WINDOW;
}

/// The loop every modal dialog of OTW's sits in (`fetch_message`).
#[test]
fn a_second_thread_waiting_for_messages_takes_the_scripts_next_step() {
    let ctx = scripted(&["w 2", "k 65"]);
    with_window(&ctx);
    let mut memory = Second::new();
    let message = fetch_message(&ctx, &mut memory, 0, WM_KEYDOWN, WM_KEYDOWN, true, true).unwrap();
    assert_eq!((message.hwnd, message.message, message.wparam), (WINDOW, WM_KEYDOWN, 65), "after {} turns", memory.turns);
    assert_eq!(steps_left(&ctx), 0);
}

/// WaitMessage has a loop of its own.
#[test]
fn a_second_thread_in_wait_message_takes_the_scripts_next_step() {
    let ctx = scripted(&["k 65"]);
    with_window(&ctx);
    let mut memory = Second::new();
    dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("WaitMessage".into()), &[], 0).unwrap();
    assert!(memory.turns < ENOUGH, "it was woken, not stopped");
    assert_eq!(steps_left(&ctx), 0);
}

/// A timed step keeps its time: nothing is taken before it is over.
#[test]
fn a_timed_step_is_not_cut_short() {
    let ctx = scripted(&["k 65"]);
    with_window(&ctx);
    ctx.shared.borrow_mut().gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
    let mut memory = Second::new();
    let message = fetch_message(&ctx, &mut memory, 0, WM_KEYDOWN, WM_KEYDOWN, true, true).unwrap();
    assert_eq!((message.message, memory.turns), (WM_QUIT, ENOUGH), "stopped, with no key");
    assert_eq!(steps_left(&ctx), 1);
}

/// With a display the input is the user's.
#[test]
fn with_a_host_no_script_is_taken() {
    let ctx = scripted(&["k 65"]);
    with_window(&ctx);
    let mut memory = Second { host: true, ..Second::new() };
    assert!(run_others_or_script(&ctx, &mut memory));
    assert_eq!(steps_left(&ctx), 1);
}

const FIRST_WINDOW: u32 = 0x30;

/// A thread of a `OTW_PARALLEL_THREADS=1` process: `worker` is false for the
/// first thread (1), true for any other (2). Each blocking `pump(true)` is
/// one idle round with the process's lock let go (`meanwhile` runs there).
struct Parallel<'a> {
    memory: Sparse,
    worker: bool,
    host: bool,
    pumps: u32,
    limit: u32,
    looks: core::cell::Cell<u32>,
    meanwhile: Option<&'a mut dyn FnMut()>,
}

impl<'a> Parallel<'a> {
    fn worker() -> Self {
        Self { memory: Sparse(Default::default(), 2), worker: true, host: false, pumps: 0, limit: ENOUGH, looks: core::cell::Cell::new(0), meanwhile: None }
    }

    fn first() -> Self {
        Self { memory: Sparse(Default::default(), 1), worker: false, host: false, pumps: 0, limit: ENOUGH, looks: core::cell::Cell::new(0), meanwhile: None }
    }
}

impl GuestMemory for Parallel<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn current_thread(&self) -> u32 {
        self.memory.1
    }
    fn is_worker(&self) -> bool {
        self.worker
    }
    fn others_running(&self) -> bool {
        true
    }
    fn has_host(&self) -> bool {
        self.host
    }
    fn stopping(&self) -> bool {
        let looks = self.looks.get() + 1;
        self.looks.set(looks);
        self.pumps >= self.limit || looks > ENOUGH * 2
    }
    fn pump(&mut self, block: bool) {
        if block {
            self.pumps += 1;
            if let Some(meanwhile) = self.meanwhile.as_deref_mut() {
                meanwhile();
            }
        }
    }
}

/// One idle round of `thread` (`worker`: thread 2, else thread 1) waiting in
/// `fetch_message` for `hwnd` with nothing arriving for `hwnd`.
fn one_idle_look(ctx: &ApiContext, worker: bool, hwnd: u32) {
    let mut m = if worker { Parallel::worker() } else { Parallel::first() };
    m.limit = 1;
    let got = fetch_message(ctx, &mut m, hwnd, 0, 0, true, true).unwrap();
    assert_eq!(got.message, WM_QUIT, "stopped after its one idle round");
}

/// #2998: with `OTW_PARALLEL_THREADS=1` the second thread is a worker, not
/// parked on a host stack; its modal loop (`fetch_message`) still feeds the
/// script when the first thread waits for something other than messages.
#[test]
fn a_worker_waiting_for_messages_takes_the_scripts_next_step() {
    let ctx = scripted(&["w 2", "k 65"]);
    with_window(&ctx);
    let mut worker = Parallel::worker();
    let message = fetch_message(&ctx, &mut worker, 0, WM_KEYDOWN, WM_KEYDOWN, true, true).unwrap();
    assert_eq!((message.hwnd, message.message, message.wparam), (WINDOW, WM_KEYDOWN, 65), "after {} pumps", worker.pumps);
    assert_eq!(worker.pumps, 3, "w 2 waited its rounds before k 65");
    assert_eq!(steps_left(&ctx), 0);
}

#[test]
fn a_worker_in_wait_message_takes_the_scripts_next_step() {
    let ctx = scripted(&["k 65"]);
    with_window(&ctx);
    let mut worker = Parallel::worker();
    dispatch(&ctx, &mut worker, &crate::kernel::pe::ImportName::ByName("WaitMessage".into()), &[], 0).unwrap();
    assert!(worker.pumps < ENOUGH, "woken, not stopped");
    assert_eq!(steps_left(&ctx), 0);
}

#[test]
fn a_worker_does_not_cut_a_timed_step_short_or_feed_with_a_host() {
    let ctx = scripted(&["k 65"]);
    with_window(&ctx);
    ctx.shared.borrow_mut().gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
    let mut worker = Parallel::worker();
    let message = fetch_message(&ctx, &mut worker, 0, WM_KEYDOWN, WM_KEYDOWN, true, true).unwrap();
    assert_eq!((message.message, worker.pumps), (WM_QUIT, ENOUGH));
    assert_eq!(steps_left(&ctx), 1);

    let ctx = scripted(&["k 65"]);
    with_window(&ctx);
    let mut hosted = Parallel { host: true, limit: 3, ..Parallel::worker() };
    let message = fetch_message(&ctx, &mut hosted, 0, WM_KEYDOWN, WM_KEYDOWN, true, true).unwrap();
    assert_eq!(message.message, WM_QUIT);
    assert_eq!(steps_left(&ctx), 1);
}

/// #2998: when the first thread feeds the script on its own window while a
/// worker also waits in GetMessage (such as .NET's SystemEvents thread), the
/// worker neither double-steps `w` nor feeds the next step while the first
/// thread is out handling a message.
#[test]
fn a_worker_does_not_run_ahead_when_the_first_thread_feeds_the_script() {
    let ctx = scripted(&["w 3", "k 65", "k 66"]);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(GuestWindow { hwnd: FIRST_WINDOW, thread: 1, width: 100, height: 100, visible: true, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: WINDOW, thread: 2, width: 10, height: 10, ..Default::default() });
        shared.gui.active_hwnd = FIRST_WINDOW;
        shared.gui.focus_hwnd = FIRST_WINDOW;
    }
    let mut worker_round = || one_idle_look(&ctx, true, WINDOW);
    let mut first = Parallel { meanwhile: Some(&mut worker_round), ..Parallel::first() };
    let first_key = fetch_message(&ctx, &mut first, 0, WM_KEYDOWN, WM_KEYDOWN, true, true).unwrap();
    assert_eq!((first_key.hwnd, first_key.message, first_key.wparam), (FIRST_WINDOW, WM_KEYDOWN, 65));
    assert_eq!(first.pumps, 4, "only the first thread counted down w 3");
    assert_eq!(steps_left(&ctx), 1, "k 66 waits");
    drop(first);

    // While the first thread handles k 65 outside fetch_message, the worker's
    // GetMessage rounds do not advance the script.
    for _ in 0..5 {
        one_idle_look(&ctx, true, WINDOW);
    }
    assert_eq!(steps_left(&ctx), 1, "the worker did not feed k 66 while the first thread was busy");

    let mut first = Parallel::first();
    let up = fetch_message(&ctx, &mut first, 0, WM_KEYUP, WM_KEYUP, true, true).unwrap();
    assert_eq!((up.hwnd, up.wparam), (FIRST_WINDOW, 65));
    let second_key = fetch_message(&ctx, &mut first, 0, WM_KEYDOWN, WM_KEYDOWN, true, true).unwrap();
    assert_eq!((second_key.hwnd, second_key.message, second_key.wparam), (FIRST_WINDOW, WM_KEYDOWN, 66));
    assert_eq!(steps_left(&ctx), 0);
}

/// #2998: when a worker opens a modal dialog (owns the active window) while
/// the first thread also sits in GetMessage for its own window, only the
/// dialog's worker feeds the script; the first thread neither drains the
/// script in one call nor double-steps `w`.
#[test]
fn the_first_thread_does_not_run_ahead_of_a_workers_modal_dialog() {
    let ctx = scripted(&["w 3", "k 65", "k 66"]);
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.windows.push(GuestWindow { hwnd: FIRST_WINDOW, thread: 1, width: 100, height: 100, visible: true, disabled: true, ..Default::default() });
        shared.gui.windows.push(GuestWindow { hwnd: WINDOW, thread: 2, owner: FIRST_WINDOW, width: 80, height: 60, visible: true, ..Default::default() });
        shared.gui.active_hwnd = WINDOW;
        shared.gui.focus_hwnd = WINDOW;
    }
    let mut first_round = || one_idle_look(&ctx, false, FIRST_WINDOW);
    let mut worker = Parallel { meanwhile: Some(&mut first_round), ..Parallel::worker() };
    let first_key = fetch_message(&ctx, &mut worker, 0, WM_KEYDOWN, WM_KEYDOWN, true, true).unwrap();
    assert_eq!((first_key.hwnd, first_key.message, first_key.wparam), (WINDOW, WM_KEYDOWN, 65));
    assert_eq!(worker.pumps, 4, "only the dialog's worker counted down w 3");
    assert_eq!(steps_left(&ctx), 1, "k 66 was not eaten ahead by the first thread");
    drop(worker);

    // While the dialog's procedure handles k 65, the first thread's idle
    // GetMessage rounds do not feed k 66.
    for _ in 0..5 {
        one_idle_look(&ctx, false, FIRST_WINDOW);
    }
    assert_eq!(steps_left(&ctx), 1);

    let mut worker = Parallel::worker();
    let up = fetch_message(&ctx, &mut worker, 0, WM_KEYUP, WM_KEYUP, true, true).unwrap();
    assert_eq!((up.hwnd, up.wparam), (WINDOW, 65));
    let second_key = fetch_message(&ctx, &mut worker, 0, WM_KEYDOWN, WM_KEYDOWN, true, true).unwrap();
    assert_eq!((second_key.hwnd, second_key.message, second_key.wparam), (WINDOW, WM_KEYDOWN, 66));
    assert_eq!(steps_left(&ctx), 0);
}

/// Once the first thread leaves its message loop to wait on a non-message
/// object, a worker waiting for messages takes over feeding the script even
/// without an active window of its own yet.
#[test]
fn a_worker_takes_over_once_the_first_thread_waits_without_messages() {
    let ctx = scripted(&["w 1", "s"]);
    // First thread pumped messages earlier (no windows yet).
    one_idle_look(&ctx, false, 0);
    assert_eq!(steps_left(&ctx), 1, "the first thread took w 1");

    // Now the first thread blocks on an unsignalled event (not messages).
    struct StopsOnPark(Parallel<'static>, core::cell::Cell<u32>);
    impl GuestMemory for StopsOnPark {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn current_thread(&self) -> u32 {
            1
        }
        fn others_running(&self) -> bool {
            true
        }
        fn stopping(&self) -> bool {
            let n = self.1.get() + 1;
            self.1.set(n);
            n >= 2
        }
    }
    let mut first = StopsOnPark(Parallel::first(), core::cell::Cell::new(0));
    let event = crate::win32::sync::dispatch(&ctx, &mut first, "CreateEventA", &[0, 1, 0, 0]).unwrap().value;
    let _ = crate::win32::sync::dispatch(&ctx, &mut first, "WaitForSingleObject", &[event, u32::MAX]).unwrap();

    // A worker waiting in fetch_message now finishes `w 1` and feeds `s`.
    let mut worker = Parallel { limit: 2, ..Parallel::worker() };
    let got = fetch_message(&ctx, &mut worker, 0, 0, 0, true, true).unwrap();
    assert_eq!(got.message, WM_QUIT);
    assert_eq!(steps_left(&ctx), 0, "the worker took over once the first thread waited on an event");

    // And likewise if the first thread exits (`ExitThread`).
    let ctx = scripted(&["s", "s"]);
    one_idle_look(&ctx, false, 0);
    assert_eq!(steps_left(&ctx), 1);
    thread_ended(&ctx, 1);
    one_idle_look(&ctx, true, 0);
    assert_eq!(steps_left(&ctx), 0, "the worker took over once the first thread ended");
}

/// A 64-bit first thread waiting in `MsgWaitForMultipleObjectsEx` counts as
/// feeding the script too: a background worker in `GetMessage` does not run
/// ahead of it, while a modal dialog on a worker still owns the script.
#[test]
fn msg_wait_and_fetch_message_share_one_script_feeder() {
    let ctx = scripted(&["s", "s"]);
    ctx.shared.borrow_mut().x64 = true;
    let mut first = Parallel::first();
    let _ = crate::win32::sync::dispatch(&ctx, &mut first, "MsgWaitForMultipleObjectsEx", &[0, 0, 0, 0x4FF, 0]).unwrap();
    assert_eq!(steps_left(&ctx), 1, "MsgWait fed the first step");
    // A background worker in GetMessage (no active window of its own) leaves
    // the second step to the first thread.
    one_idle_look(&ctx, true, 0);
    assert_eq!(steps_left(&ctx), 1, "the worker did not run ahead of MsgWait");

    // Once a worker opens an active dialog in fetch_message, MsgWait on the
    // first thread yields the script to that dialog's worker.
    with_window(&ctx);
    one_idle_look(&ctx, true, WINDOW);
    assert_eq!(steps_left(&ctx), 0, "the dialog's worker took the step");
    ctx.shared.borrow_mut().gui.script = Some(["s"].into_iter().map(String::from).collect());
    let _ = crate::win32::sync::dispatch(&ctx, &mut first, "MsgWaitForMultipleObjectsEx", &[0, 0, 0, 0x4FF, 0]).unwrap();
    assert_eq!(steps_left(&ctx), 1, "MsgWait on the first thread did not feed behind the worker's dialog");
}
