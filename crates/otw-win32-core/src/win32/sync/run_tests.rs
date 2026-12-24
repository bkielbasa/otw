//! Tests of a wait's keys, thread names and threads coming off the CPU to wait.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

/// #255: Firefox names its threads (SetThreadDescription); the wait
/// logs say "Compositor" and "Renderer" rather than bare numbers.
#[test]
fn a_wait_s_keys_stay_on_the_stack_until_they_do_not_fit() {
    // #394: the keys a wait registers were a list on the heap per wait.
    let (mut inline, mut spilled) = ([0u64; 16], Vec::new());
    let (keys, made) = crate::kernel::sized::TestHeap::counted(|| {
        let mut keys = KeyList { inline: &mut inline, len: 0, spilled: &mut spilled };
        (1..=16).for_each(|k| keys.push(k));
        keys.done().to_owned()
    });
    assert_eq!(keys, (1..=16).collect::<Vec<u64>>());
    assert_eq!(made, 1, "only the copy the test made");
    let (mut inline, mut spilled) = ([0u64; 16], Vec::new());
    let mut keys = KeyList { inline: &mut inline, len: 0, spilled: &mut spilled };
    (1..=20).for_each(|k| keys.push(k));
    assert_eq!(keys.done(), (1..=20).collect::<Vec<u64>>().as_slice(), "a 17th key moves them all to the heap, in order");
}

#[test]
fn named_threads_are_logged_with_their_names() {
    assert_eq!(thread_label(0x7_0255), "459349");
    set_thread_name(0x7_0255, "Compositor".into());
    assert_eq!(thread_label(0x7_0255), "459349 \"Compositor\"");
}

/// A 64-bit process's memory, as thread `.1` sees it (TEB at `.2`).
pub(super) struct Flat(pub(super) Vec<u8>, pub(super) u32, pub(super) u32);
impl GuestMemory for Flat {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.1
    }
    fn current_tib(&self) -> u32 {
        self.2
    }
}

/// Threads taking turns on one CPU: thread `current` makes calls,
/// `waiting` are off the CPU, and running one of them does `run`.
pub(super) struct Threads<'a> {
    pub(super) memory: Flat,
    pub(super) ctx: &'a ApiContext,
    pub(super) waiting: Vec<u32>,
    pub(super) run: fn(&ApiContext, &mut Threads<'_>) -> ThreadRun,
}
impl GuestMemory for Threads<'_> {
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
        self.memory.1
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.waiting.clone()
    }
    fn suspend_thread(&mut self) -> bool {
        self.memory.1 != 1
    }
    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        let caller = std::mem::replace(&mut self.memory.1, id);
        let run = self.run;
        let outcome = run(self.ctx, self);
        self.memory.1 = caller;
        Some(outcome)
    }
}

/// Thread 2 waits (WaitOnAddress) until the word at 0x40 is no longer
/// 2, coming off the CPU.
pub(super) fn waiting_on_address(ctx: &ApiContext, run: fn(&ApiContext, &mut Threads<'_>) -> ThreadRun) -> Threads<'_> {
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx, waiting: vec![2], run };
    threads.write_u32(0x40, 2).unwrap();
    assert!(wait_on_address(ctx, &mut threads, 0x40u64, vec![2, 0, 0, 0], 60_000));
    assert!(ctx.shared.borrow().sync.waits.contains_key(&2));
    threads.memory.1 = 1;
    threads
}

#[test]
fn threads_that_go_on_no_longer_wait() {
    let ctx = ApiContext::default();
    // The word changes: thread 2 goes on (its WaitOnAddress, made again,
    // sees the new value in the program's own code) and then comes off
    // the CPU without a wait of the subsystem's (in `select`, say).
    let mut threads = waiting_on_address(&ctx, |_, _| ThreadRun::Waiting);
    threads.write_u32(0x40, 3).unwrap();
    assert!(run_ready_threads(&ctx, &mut threads));
    // Its old wait does not decide when it goes on next.
    let shared = ctx.shared.borrow();
    assert!(!shared.sync.waits.contains_key(&2));
    assert!(!shared.sync.resumed.contains_key(&2));
}

#[test]
fn wait_message_on_a_second_thread_takes_it_off_the_cpu() {
    // NSIS's Banner plug-in: its thread waits for messages
    // (WaitMessage) while the installer's thread, under it, goes on.
    // It comes off the CPU, waiting for messages, rather than holding
    // the CPU the first thread needs.
    let ctx = ApiContext::default();
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![], run: |_, _| ThreadRun::Waiting };
    let name = crate::kernel::pe::ImportName::ByName("WaitMessage".into());
    let outcome = crate::win32::user::dispatch(&ctx, &mut threads, &name, &[], 0).unwrap();
    assert_eq!(outcome.value, 1);
    let wait = ctx.shared.borrow().sync.waits.get(&2).cloned().expect("thread 2 waits");
    assert!(wait.messages && wait.timeout == INFINITE, "{wait:?}");
}

#[test]
fn a_wait_of_no_time_has_its_deadline_reached_already() {
    // #412: counted from the next whole millisecond, a zero timeout's
    // deadline was ahead of the tick count nearly always, and the wait
    // went round once more (Qt's poll found its 10 ms timer due again
    // every time). A wait of a millisecond or more still lasts it.
    for _ in 0..1000 {
        assert!(deadline_after(0) <= crate::win32::clock::uptime_ms());
        assert!(deadline_after(1) > crate::win32::clock::uptime_ms());
    }
}

#[test]
fn a_wait_of_no_time_for_messages_runs_no_other_thread() {
    // MsgWaitForMultipleObjectsEx(0, NULL, 0, ..): one look, nothing
    // there, WAIT_TIMEOUT. Another thread ready to run does not run
    // first (it used to, and the poll took as long as that thread).
    let ctx = ApiContext::default();
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 1, 0), ctx: &ctx, waiting: vec![2], run: |ctx, _| {
        ctx.shared.borrow_mut().gui.idle_exits = 99;
        ThreadRun::Waiting
    } };
    for _ in 0..100 {
        assert!(matches!(wait(&ctx, &mut threads, Wait { messages: true, ..Wait::default() }, 0), Outcome::Timeout));
    }
    assert_eq!(ctx.shared.borrow().gui.idle_exits, 0, "thread 2 did not run");
}

/// A 64-bit program's thread 1 with a window shown, its script played
/// to the end, run with `OTW_IDLE_EXIT=limit`.
fn idle_qt_program(limit: u32) -> ApiContext {
    let ctx = ApiContext::default();
    let mut shared = ctx.shared.borrow_mut();
    shared.x64 = true;
    shared.gui.idle_limit = Some(Some(limit));
    shared.gui.script = Some(Default::default());
    shared.gui.windows.push(crate::win32::GuestWindow { hwnd: 0x100c, thread: 1, visible: true, ..Default::default() });
    drop(shared);
    ctx
}

/// Qt's wait once it has nothing to do:
/// MsgWaitForMultipleObjectsEx(0, NULL, INFINITE, QS_ALLINPUT,
/// MWMO_ALERTABLE | MWMO_INPUTAVAILABLE).
fn qt_wait(ctx: &ApiContext, memory: &mut Flat) -> ApiOutcome {
    dispatch(ctx, memory, "MsgWaitForMultipleObjectsEx", &[0, 0, INFINITE, 0x1CFF, 6]).unwrap()
}

#[test]
fn an_idle_qt_program_is_told_to_quit_and_then_ended() {
    // #412: NotepadNext left open after its script ran on for good
    // under OTW_IDLE_EXIT, waiting in MsgWaitForMultipleObjectsEx.
    let ctx = idle_qt_program(3);
    let mut memory = Flat(vec![0; 0x100], 1, 0);
    // Idle the rounds asked for: the wait ends with a message there,
    // WM_QUIT for this thread (Qt quits: closes its windows).
    let outcome = qt_wait(&ctx, &mut memory);
    assert_eq!((outcome.value, outcome.exit_code), (WAIT_OBJECT_0, None));
    {
        let mut shared = ctx.shared.borrow_mut();
        assert!(shared.gui.quit && shared.gui.quit_thread == 1 && shared.gui.quit_code == 0);
        assert_eq!((shared.gui.idle_exits, shared.gui.wait_idle_rounds), (1, 0));
        // Taken (a window with unsaved changes refused to close).
        shared.gui.quit = false;
    }
    assert_eq!(qt_wait(&ctx, &mut memory).exit_code, None);
    ctx.shared.borrow_mut().gui.quit = false;
    // Idle on once more: the process ends, as GetMessage's idle exit
    // ends a loop that ignores WM_QUIT.
    assert_eq!(qt_wait(&ctx, &mut memory).exit_code, Some(0));
    assert_eq!(ctx.shared.borrow().gui.idle_exits, 3);
}

#[test]
fn an_idle_wait_with_the_program_busy_elsewhere_is_not_idle() {
    // Another thread of the program that runs meanwhile (VLC's
    // decoders, Firefox loading) makes the program not idle: the
    // rounds counted so far are forgotten.
    let ctx = idle_qt_program(1000);
    ctx.shared.borrow_mut().gui.wait_idle_rounds = 999;
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 1, 0), ctx: &ctx, waiting: vec![2], run: |ctx, _| {
        // It posts the waiting thread a message, and waits.
        ctx.shared.borrow_mut().gui.thread_posted.push_back((1, crate::win32::GuestMessage { hwnd: 0, message: 0x8001, wparam: 0, lparam: 0 }));
        ThreadRun::Waiting
    } };
    ctx.shared.borrow_mut().sync.waits.insert(2, Wait { deadline: Some(0), ..Wait::default() });
    assert!(matches!(wait(&ctx, &mut threads, Wait { messages: true, ..Wait::default() }, INFINITE), Outcome::Signaled(0)));
    let shared = ctx.shared.borrow();
    assert_eq!((shared.gui.wait_idle_rounds, shared.gui.idle_exits), (0, 0));
    assert!(!shared.gui.quit);
}

#[test]
fn a_due_script_step_wakes_a_thread_off_the_cpu_for_its_messages() {
    // #126: VLC's Qt thread is off the CPU in MsgWaitForMultipleObjectsEx
    // (INFINITE) while the first thread waits for it. A timed step of
    // the headless script (`t n`) brings no message, so the steps after
    // it come when the thread is looked at, as a waiting thread would
    // feed them.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 1, 0), ctx: &ctx, waiting: vec![2], run: |_, _| ThreadRun::Waiting };
    ctx.shared.borrow_mut().sync.waits.insert(2, Wait { messages: true, timeout: INFINITE, ..Wait::default() });
    {
        let mut shared = ctx.shared.borrow_mut();
        shared.gui.script = Some(["m 10 20", "d"].into_iter().map(String::from).collect());
        shared.gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
    }
    let now = ctx.shared.borrow().ticks();
    // Not yet due: nothing for it.
    assert!(!ready(&ctx, &mut threads, 2, now));
    assert_eq!(ctx.shared.borrow().gui.script.as_ref().map(|s| s.len()), Some(2));
    // Due: the steps come, the mouse moves, and it goes on.
    ctx.shared.borrow_mut().gui.script_until = None;
    assert!(ready(&ctx, &mut threads, 2, now));
    assert!(!ctx.shared.borrow().gui.input.is_empty());
}
