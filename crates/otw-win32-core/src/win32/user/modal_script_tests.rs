//! The headless runner's script (`OTW_INPUT`) goes on while a thread other
//! than the first sits in a modal loop or in GetMessage (#2976).
//!
//! PDFsam (JavaFX) has its windows on a second thread. Its file dialog came
//! up and worked, but the script never took another step: the thread gives
//! its turn away on a host stack of its own, which said "others ran" each
//! time, and the script waited for a moment when nobody could run. No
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

/// PDFsam's case: the file dialog on the second thread, Escape typed.
#[test]
fn a_file_dialog_on_a_second_thread_is_closed_by_the_script() {
    let ctx = scripted(&["w 2", "k 27", "w 1000"]);
    let mut memory = Second::new();
    let request = crate::win32::filedlg::Request { flags: 0x0008_0000, ..Default::default() };
    assert!(crate::win32::filedlg::run(&ctx, &mut memory, &request).is_none(), "cancelled");
    assert!(memory.turns < ENOUGH, "closed by Escape, not stopped");
    assert!(ctx.shared.borrow().gui.windows.is_empty(), "the dialog is gone");
}

/// The same loop under a message box: Enter presses its button.
#[test]
fn a_message_box_on_a_second_thread_is_answered_by_the_script() {
    let ctx = scripted(&["w 2", "k 13", "w 1000"]);
    let mut memory = Second::new();
    let answer = dispatch(&ctx, &mut memory, &crate::kernel::pe::ImportName::ByName("MessageBoxA".into()), &[0, 0, 0, 0], 0).unwrap().value;
    assert_eq!(answer, 1, "IDOK");
    assert!(memory.turns < ENOUGH, "answered, not stopped");
}
