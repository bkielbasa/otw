//! Tests of sleeps, deadlines and waits for messages parked on the desktop.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::run_tests::Flat;

/// A thread of a program on the bare-metal desktop: on a CPU of its
/// own, its waits for messages park (`parks_for_messages`). Counts how
/// often its wait asked whether to stop (twice each look).
struct OnDesktop(Flat, core::cell::Cell<u32>);
impl GuestMemory for OnDesktop {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.0.1
    }
    fn is_worker(&self) -> bool {
        true
    }
    fn others_running(&self) -> bool {
        true
    }
    fn has_host(&self) -> bool {
        true
    }
    fn parks_for_messages(&self) -> bool {
        true
    }
    fn pump(&mut self, _block: bool) {
        panic!("a wait for messages pumped (each pump took the process's lock back: #176)");
    }
    fn stopping(&self) -> bool {
        self.1.set(self.1.get() + 1);
        false
    }
}

fn on_desktop() -> OnDesktop {
    OnDesktop(Flat(vec![0; 0x100], 5, 0), core::cell::Cell::new(0))
}

/// How often a wait asks `stopping` in `ms` when nothing wakes it:
/// twice a look, a look each `MESSAGE_PARK_LIMIT_MS`, and a few more
/// for the timer's rounding. (Looking every millisecond, as it did, it
/// asked 200 times in 100 ms.)
fn unwoken_looks(ms: u64) -> u32 {
    2 * (ms / MESSAGE_PARK_LIMIT_MS) as u32 + 6
}

#[test]
fn a_wait_for_messages_on_the_desktop_sleeps_rather_than_looking_every_millisecond() {
    // VLC's Qt thread waits in MsgWaitForMultipleObjectsEx. On bare
    // metal the wait slept 1 ms and took the process's lock back to
    // look again, a thousand times a second, and VLC's decoder threads
    // queued behind it for the lock (#176). It now parks, woken by
    // what brings messages, and looks again every 10 ms at most.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut thread = on_desktop();
    let began = std::time::Instant::now();
    let outcome = wait_for(&ctx, &mut thread, Wait { messages: true, ..Wait::default() }, 100);
    assert!(matches!(outcome, Outcome::Timeout));
    assert!(began.elapsed() >= std::time::Duration::from_millis(100));
    // Looking every millisecond asked 200 times. A parked wait asks
    // about unwoken_looks(100) = 26 times; the bound sits between the
    // two, so a loaded host (mini2 at load 25 looked more often, #228)
    // still passes and the old polling still fails.
    assert!(thread.1.get() < 100, "looked {} times in 100 ms", thread.1.get());
}

/// Spin until the clock is `from_us`..`from_us + 100` microseconds
/// into a millisecond.
fn into_a_millisecond(from_us: u64) {
    while !(from_us..from_us + 100).contains(&(crate::win32::clock::uptime_us() % 1000)) {}
}

/// The main thread alone in its process (no other thread, none
/// running): what made Sleep's old 50 ms shortcut.
fn lone_main_thread() -> (ApiContext, Flat) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().main_thread = 1;
    let memory = Flat(vec![0; 0x100], 1, 0);
    assert!(alone(&memory) && is_main_thread(&ctx, memory.current_thread()));
    (ctx, memory)
}

/// #472, #563: a call looping on `Sleep` while its process ends (each
/// wait returns at once) gives the process's lock up each time round:
/// another thread waiting for it (the one ending the process, the
/// desktop) has it in the end.
#[test]
fn a_sleep_while_its_process_ends_gives_the_lock_up() {
    struct Ending(Flat);
    impl GuestMemory for Ending {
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
            self.0.current_thread()
        }
        fn stopping(&self) -> bool {
            true
        }
    }
    let (ctx, memory) = lone_main_thread();
    let mut memory = Ending(memory);
    let lock = crate::kernel::lock::BigLock::new();
    let _hold = crate::kernel::lock::Hold::new(&lock);
    let (had, got) = std::sync::mpsc::channel();
    let other = lock.clone();
    let waiting = std::thread::spawn(move || {
        other.acquire();
        other.release();
        had.send(()).unwrap();
    });
    let began = std::time::Instant::now();
    let mut rounds = 0u32;
    while got.try_recv().is_err() {
        assert!(began.elapsed() < std::time::Duration::from_secs(20), "the lock was never given up ({rounds} sleeps)");
        assert_eq!(dispatch(&ctx, &mut memory, "Sleep", &[1000, 0]).unwrap().value, 0);
        rounds += 1;
    }
    assert!(began.elapsed() < std::time::Duration::from_secs(20), "each sleep returned at once");
    waiting.join().unwrap();
    assert!(lock.held(), "the call has its lock back");
}

/// A runner's memory that ends the process as ExitProcess would when
/// asked (`end_process`): its calls give way from then on.
struct EndedByAnother {
    memory: Flat,
    ended: Option<u32>,
}
impl GuestMemory for EndedByAnother {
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
        self.memory.current_thread()
    }
    fn end_process(&mut self, code: u32) -> bool {
        self.ended.get_or_insert(code);
        true
    }
    fn stopping(&self) -> bool {
        self.ended.is_some()
    }
}

#[test]
fn a_process_ended_while_it_waits_ends_as_with_exit_process() {
    // #770: another process ends this one (TerminateProcess) while its
    // thread waits for an event nobody sets, sleeps for good or waits
    // for messages. The wait returns, and the process ends as the call
    // returns, as with ExitProcess, with the code it was ended with:
    // its runner unwinds and lets it go (its VM dropped). (On the
    // Linux runner the wait used to let it go and then park the
    // thread for good, VM and all.) A second TerminateProcess is
    // harmless: the first code stands.
    for case in ["event", "sleep", "messages"] {
        let (ctx, memory) = lone_main_thread();
        let mut memory = EndedByAnother { memory, ended: None };
        let pid = ctx.shared.borrow().pid;
        let event = dispatch(&ctx, &mut memory, "CreateEventW", &[0, 1, 0, 0]).unwrap().value;
        assert!(crate::win32::procs::terminate(pid, 42), "{case}");
        let began = std::time::Instant::now();
        match case {
            "event" => assert_eq!(dispatch(&ctx, &mut memory, "WaitForSingleObject", &[event, INFINITE]).unwrap().value, WAIT_TIMEOUT),
            "sleep" => {
                dispatch(&ctx, &mut memory, "Sleep", &[INFINITE, 0]).unwrap();
            }
            _ => {
                let messages = Wait { messages: true, timeout: INFINITE, ..Wait::default() };
                assert!(matches!(wait(&ctx, &mut memory, messages, INFINITE), Outcome::Timeout), "{case}");
            }
        }
        assert!(began.elapsed() < std::time::Duration::from_secs(5), "{case}: the wait returned at once");
        assert_eq!(memory.ended, Some(42), "{case}: the process ends as the call returns, with the code it was ended with");
        assert!(!crate::win32::kobj::with(|k| k.processes[&pid].released), "{case}: its runner lets it go as it unwinds, not the wait");
        assert!(!crate::win32::procs::terminate(pid, 43), "{case}: a second TerminateProcess ends nothing");
        assert_eq!(crate::win32::kobj::exit_code(pid), Some(42), "{case}");
        assert_eq!(ended_by_another(&ctx), Some(42), "{case}");
    }
}

#[test]
fn a_call_another_process_ended_the_process_in_ends_it_as_it_returns() {
    // #770: whatever the call (one that does not wait), once another
    // process ended this one it ends as the call returns, before the
    // program's code runs again; one not ended goes on.
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let (ctx, memory) = lone_main_thread();
    let mut memory = EndedByAnother { memory, ended: None };
    let call = |memory: &mut EndedByAnother| SystemCalls::call(&ctx, memory, "KERNEL32.dll", &ImportName::ByName("GetTickCount".into()), &Args::narrow(&[]), 0);
    assert!(call(&mut memory).is_some());
    assert_eq!(memory.ended, None, "not ended: it goes on");
    assert_eq!(ended_by_another(&ctx), None);
    let pid = ctx.shared.borrow().pid;
    assert!(crate::win32::procs::terminate(pid, 7));
    call(&mut memory);
    assert_eq!(memory.ended, Some(7), "ended as the call returns");
    // Running its own code, it ends where its CPU is taken back.
    assert_eq!(SystemCalls::interrupted(&ctx, &mut memory), Some(7));
}

#[test]
fn sleep_alone_in_its_process_lasts_the_time_asked() {
    // #448: the lone main thread slept at most 50 ms whatever it asked,
    // so cmd's `timeout /t 45` (Sleep(1000) a second) was over in about
    // 2 s. The time passes on GetTickCount's clock too.
    for name in ["Sleep", "SleepEx"] {
        let (ctx, mut memory) = lone_main_thread();
        let ticks = ctx.shared.borrow().ticks();
        let began = std::time::Instant::now();
        assert_eq!(dispatch(&ctx, &mut memory, name, &[150, 0]).unwrap().value, 0);
        let took = began.elapsed();
        assert!(took >= std::time::Duration::from_millis(150), "{name}: {took:?}");
        assert!(took < std::time::Duration::from_secs(5), "{name}: {took:?}");
        assert!(ctx.shared.borrow().ticks() - ticks >= 150, "{name}: GetTickCount went on as long");
    }
}

#[test]
fn kernel32s_sleep_lasts_the_time_asked_too() {
    // The other Sleep (kernel32's table) had the same 50 ms cap (#448).
    let (ctx, mut memory) = lone_main_thread();
    let began = std::time::Instant::now();
    assert_eq!(crate::win32::kernel32::dispatch(&ctx, &mut memory, "Sleep", &[120]).unwrap().value, 0);
    assert!(began.elapsed() >= std::time::Duration::from_millis(120), "{:?}", began.elapsed());
}

#[test]
fn a_pause_alone_lasts_the_time_asked() {
    // The subsystem's own waits (the service dispatcher's) went the
    // same way as Sleep alone (#448).
    let (ctx, mut memory) = lone_main_thread();
    let began = std::time::Instant::now();
    assert!(pause(&ctx, &mut memory, 120));
    assert!(began.elapsed() >= std::time::Duration::from_millis(120), "{:?}", began.elapsed());
}

#[test]
fn a_deadline_counts_from_the_next_whole_millisecond() {
    // The tick count drops the part of a millisecond already gone:
    // `ticks() + ms` came up to 1 ms before `ms` had passed (#221).
    for from in [0, 500, 900] {
        into_a_millisecond(from);
        let now = crate::win32::clock::uptime_us();
        let deadline = deadline_after(100);
        assert!(deadline * 1000 >= now + 100_000, "{from} us into a millisecond: deadline {deadline} ms, now {now} us");
        assert!(deadline * 1000 < now + 102_000);
    }
}

#[test]
fn a_wait_made_late_in_a_millisecond_lasts_its_whole_timeout() {
    // A wait made 0.9 ms into a millisecond, its deadline counted from
    // the tick count, timed out after 99.1 ms plus the parks' overshoot:
    // the test above failed whenever other tests had started the clock
    // and the wait began late in a millisecond (#221). Alone it began
    // at the clock's start, 0 us in, and passed.
    for from in [100, 500, 900] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut thread = on_desktop();
        into_a_millisecond(from);
        let began = std::time::Instant::now();
        let outcome = wait_for(&ctx, &mut thread, Wait { messages: true, ..Wait::default() }, 30);
        assert!(matches!(outcome, Outcome::Timeout));
        let took = began.elapsed();
        assert!(took >= std::time::Duration::from_millis(30), "{from} us into a millisecond: took {took:?}");
    }
}

#[test]
fn a_parked_wait_for_messages_wakes_for_its_window_timer() {
    // A timer's WM_TIMER is a message the wait is for: it sleeps until
    // the timer is due, not past it.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let due = ctx.shared.borrow().ticks() + 25;
    ctx.shared.borrow_mut().gui.timers.push(crate::win32::GuestTimer { hwnd: 0, thread: 5, id: 1, interval: 25, proc_va: 0, due });
    let mut thread = on_desktop();
    let began = std::time::Instant::now();
    let outcome = wait_for(&ctx, &mut thread, Wait { messages: true, ..Wait::default() }, 1000);
    assert!(matches!(outcome, Outcome::Signaled(0)), "a message (one past no handles)");
    let took = began.elapsed();
    assert!(took >= std::time::Duration::from_millis(20) && took < std::time::Duration::from_millis(500), "{took:?}");
}

#[test]
fn a_parked_wait_for_messages_sleeps_until_the_next_timer_at_most() {
    let mut gui = crate::win32::GuiState::default();
    assert_eq!(message_park_ms(&gui, &Wait::default(), 5, 1000), MESSAGE_PARK_LIMIT_MS);
    gui.timers.push(crate::win32::GuestTimer { hwnd: 0, thread: 5, id: 1, interval: 3, proc_va: 0, due: 1003 });
    assert_eq!(message_park_ms(&gui, &Wait::default(), 5, 1000), 3);
    // Another thread's timer is not this wait's.
    assert_eq!(message_park_ms(&gui, &Wait::default(), 6, 1000), MESSAGE_PARK_LIMIT_MS);
    // Overdue: no sleep.
    assert_eq!(message_park_ms(&gui, &Wait::default(), 5, 1010), 0);
}

#[test]
fn get_message_on_the_desktop_parks_until_its_timer_without_pumping() {
    // VLC's Qt thread idles in GetMessageW. Its idle round pumped
    // (slept 1 ms) and then slept up to 10 ms more, all with vlc.exe's
    // lock held: 60-70% of the time, while the decoder threads queued
    // for the lock (#176). On the desktop it parks without the lock
    // (the memory panics if pumped) and returns the timer's WM_TIMER
    // when it is due.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let due = ctx.shared.borrow().ticks() + 25;
    ctx.shared.borrow_mut().gui.timers.push(crate::win32::GuestTimer { hwnd: 0, thread: 5, id: 7, interval: 25, proc_va: 0, due });
    let mut thread = on_desktop();
    let began = std::time::Instant::now();
    let message = crate::win32::user::fetch_message(&ctx, &mut thread, 0, 0, 0, true, true).expect("a message");
    let took = began.elapsed();
    assert_eq!((message.message, message.wparam), (0x0113, 7), "WM_TIMER of timer 7");
    assert!(took >= std::time::Duration::from_millis(20) && took < std::time::Duration::from_millis(500), "{took:?}");
    assert!(thread.1.get() <= unwoken_looks(took.as_millis() as u64), "looked {} times in {took:?}", thread.1.get());
}

/// #440: .NET's SystemEvents thread waits in GetMessageW for its one
/// window (the broadcast window). With a message for another window
/// of the program waiting (a window gone, which every thread's loop
/// may take), the park looked at all the thread's messages, found
/// one, returned at once, and GetMessage, whose filter left that
/// message, looked again: for good, holding the process's lock, so no
/// other thread of the program made a call again and the WinForms
/// program never ended once its form closed. It now parks, giving the
/// lock up, until something the call takes comes (here its window's
/// timer), and leaves the other message where it is.
#[test]
fn get_message_for_one_window_parks_while_another_windows_message_waits() {
    const MINE: u32 = 0x0001_0500;
    const GONE: u32 = 0x0001_0900;
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let left = crate::win32::GuestMessage { hwnd: GONE, message: 0x0401, wparam: 1, lparam: 2 };
    ctx.shared.borrow_mut().gui.posted.push_back(left);
    // (GetMessage waits a quarter of a second: with 40 ms, the other
    // thread below, kept off the CPU by 64 test threads on 20 cores,
    // now and then asked for the lock only after the wait, 1 run of
    // all the tests in 100, #878.)
    const WAIT_MS: u64 = 250;
    let due = ctx.shared.borrow().ticks() + WAIT_MS;
    // A timer of another window, overdue, and one of the window the
    // call is for.
    ctx.shared.borrow_mut().gui.timers.push(crate::win32::GuestTimer { hwnd: GONE, thread: 5, id: 3, interval: 1, proc_va: 0, due: 0 });
    ctx.shared.borrow_mut().gui.timers.push(crate::win32::GuestTimer { hwnd: MINE, thread: 5, id: 7, interval: WAIT_MS as u32, proc_va: 0, due });
    let returned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut thread = on_desktop();
    let (lock, hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "GetMessageW");
    let other = {
        let returned = returned.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(5));
            // Another thread's call, while GetMessage waits.
            lock.acquire();
            let after = returned.load(std::sync::atomic::Ordering::SeqCst);
            lock.release();
            after
        })
    };
    let began = std::time::Instant::now();
    let message = crate::win32::user::fetch_message(&ctx, &mut thread, MINE, 0, 0, true, true).expect("a message");
    let took = began.elapsed();
    returned.store(true, std::sync::atomic::Ordering::SeqCst);
    drop(hold);
    assert_eq!((message.hwnd, message.message, message.wparam), (MINE, 0x0113, 7), "WM_TIMER of its window's timer");
    assert!(!other.join().unwrap(), "another thread got the lock while GetMessage waited");
    assert!(thread.1.get() <= unwoken_looks(took.as_millis() as u64), "looked {} times in {took:?}", thread.1.get());
    assert_eq!(ctx.shared.borrow().gui.posted.front(), Some(&left), "the other window's message stays");
}

#[test]
fn what_a_get_message_filter_leaves_does_not_count_as_waiting() {
    use crate::win32::user::{messages_for, messages_for_filter, next_timer_due_for, MessageFilter};
    let mut gui = crate::win32::GuiState::default();
    let mine = MessageFilter { hwnd: 0x500, min: 0, max: 0 };
    let any = MessageFilter::default();
    // A message for a window gone: any loop of the thread's takes it,
    // GetMessage for window 0x500 does not.
    gui.posted.push_back(crate::win32::GuestMessage { hwnd: 0x900, message: 0x0401, wparam: 0, lparam: 0 });
    assert!(messages_for(&gui, 1000, 5));
    assert!(messages_for_filter(&gui, 1000, 5, any));
    assert!(!messages_for_filter(&gui, 1000, 5, mine));
    // Nor a range that leaves it out.
    assert!(!messages_for_filter(&gui, 1000, 5, MessageFilter { hwnd: 0, min: 0x0100, max: 0x0109 }));
    assert!(messages_for_filter(&gui, 1000, 5, MessageFilter { hwnd: 0, min: 0x0400, max: 0x0401 }));
    // Another window's timer, overdue: not this call's, and not what
    // it sleeps until either.
    gui.posted.clear();
    gui.timers.push(crate::win32::GuestTimer { hwnd: 0x900, thread: 5, id: 1, interval: 1, proc_va: 0, due: 900 });
    assert!(messages_for(&gui, 1000, 5));
    assert!(!messages_for_filter(&gui, 1000, 5, mine));
    assert_eq!(next_timer_due_for(&gui, 5, mine), None);
    assert_eq!(next_timer_due_for(&gui, 5, any), Some(900));
    gui.timers.push(crate::win32::GuestTimer { hwnd: 0x500, thread: 5, id: 2, interval: 1, proc_va: 0, due: 1005 });
    assert_eq!(next_timer_due_for(&gui, 5, mine), Some(1005));
    assert!(!messages_for_filter(&gui, 1000, 5, mine));
    assert!(messages_for_filter(&gui, 1005, 5, mine));
    // Not for a range without WM_TIMER.
    assert!(!messages_for_filter(&gui, 1005, 5, MessageFilter { hwnd: 0x500, min: 0x0100, max: 0x0109 }));
    // WM_QUIT ends any GetMessage.
    gui.timers.clear();
    gui.quit = true;
    assert!(messages_for_filter(&gui, 1000, 5, mine));
}

/// A thread of a program on a host whose pump returns at once (the X11
/// desktop's, or the headless runner's): its waits for messages do not
/// park. Says when it was first pumped; its timer comes due only once
/// another thread had the lock (`had_lock`), so that whether that thread
/// got it while GetMessage idled is decided by the lock alone, not by
/// whether it was on a CPU before a timer of a few milliseconds came due
/// (#2108). (Ten seconds without: GetMessage kept the lock; the timer
/// comes, and the test fails rather than hangs.)
struct QuickPump {
    flat: Flat,
    pumped: std::sync::Arc<std::sync::atomic::AtomicBool>,
    had_lock: std::sync::Arc<std::sync::atomic::AtomicBool>,
    shared: std::rc::Rc<core::cell::RefCell<crate::win32::SharedState>>,
    timer: Option<crate::win32::GuestTimer>,
    since: std::time::Instant,
}
impl GuestMemory for QuickPump {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.flat.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.flat.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.flat.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.flat.1
    }
    fn has_host(&self) -> bool {
        true
    }
    fn pump(&mut self, _block: bool) {
        use std::sync::atomic::Ordering::SeqCst;
        self.pumped.store(true, SeqCst);
        if self.had_lock.load(SeqCst) || self.since.elapsed() > std::time::Duration::from_secs(10) {
            if let Some(mut timer) = self.timer.take() {
                let mut shared = self.shared.borrow_mut();
                timer.due = shared.ticks();
                shared.gui.timers.push(timer);
            }
        }
    }
}

#[test]
fn get_message_idles_without_the_lock_where_waits_do_not_park() {
    // Where a wait for messages does not park, GetMessage's idle round
    // pumps and then sleeps until its next timer (10 ms at most), so
    // that it does not spin beside a pump that returns at once. That
    // sleep held the process's lock: every other thread's call waited
    // for it (#204). Another thread now gets the lock while it sleeps,
    // before GetMessage returns the timer's WM_TIMER.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    // Nothing waits to be shown (the host's pump shows what was drawn).
    ctx.shared.borrow_mut().gui.take_dirty();
    let timer = crate::win32::GuestTimer { hwnd: 0, thread: 5, id: 9, interval: 40, proc_va: 0, due: 0 };
    let pumped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let had_lock = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let returned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut thread = QuickPump { flat: Flat(vec![0; 0x100], 5, 0), pumped: pumped.clone(), had_lock: had_lock.clone(), shared: ctx.shared.clone(), timer: Some(timer), since: std::time::Instant::now() };
    let (lock, hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "GetMessageW");
    let other = {
        let returned = returned.clone();
        std::thread::spawn(move || {
            while !pumped.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::yield_now();
            }
            // A decoder thread's malloc, while GetMessage idles.
            lock.acquire();
            let after = returned.load(std::sync::atomic::Ordering::SeqCst);
            had_lock.store(true, std::sync::atomic::Ordering::SeqCst);
            lock.release();
            after
        })
    };
    let message = crate::win32::user::fetch_message(&ctx, &mut thread, 0, 0, 0, true, true).expect("a message");
    returned.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(crate::kernel::lock::holding(), "GetMessage returns with the lock");
    drop(hold);
    assert!(!other.join().unwrap(), "the other thread got the lock only after GetMessage returned");
    assert_eq!((message.message, message.wparam), (0x0113, 9), "WM_TIMER of timer 9");
}

/// A thread on the desktop (as `OnDesktop`) that another thread wakes for
/// messages at each look of its wait: where the wait asks whether to
/// stop, its interest registered and the park still to come. One wake at
/// a time: the next is made once a park ended by the last. The wait is
/// told to stop after `wakes` of them, or once a park ran out.
struct WokenAtEachLook {
    thread: OnDesktop,
    pid: u32,
    wakes: u32,
    /// The wakes made, and this thread's parks (ended by a wake, run
    /// out) before the first.
    made: core::cell::Cell<u32>,
    before: (u32, u32),
}
impl WokenAtEachLook {
    /// The parks of the wait a wake ended, and those that ran out.
    fn parks(&self) -> (u32, u32) {
        let (by_wake, ran_out) = crate::win32::kobj::parks_of_this_thread();
        (by_wake - self.before.0, ran_out - self.before.1)
    }
}
impl GuestMemory for WokenAtEachLook {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.thread.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.thread.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.thread.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.thread.current_thread()
    }
    fn is_worker(&self) -> bool {
        true
    }
    fn others_running(&self) -> bool {
        true
    }
    fn has_host(&self) -> bool {
        true
    }
    fn parks_for_messages(&self) -> bool {
        true
    }
    fn pump(&mut self, block: bool) {
        self.thread.pump(block)
    }
    fn stopping(&self) -> bool {
        let (by_wake, ran_out) = self.parks();
        if ran_out > 0 || by_wake == self.wakes {
            return true;
        }
        if by_wake == self.made.get() {
            // As the desktop does from its own thread.
            let pid = self.pid;
            std::thread::spawn(move || crate::win32::kobj::wake(pid, crate::win32::kobj::KEY_MESSAGES)).join().unwrap();
            self.made.set(self.made.get() + 1);
        }
        false
    }
}

#[test]
fn a_parked_wait_for_messages_is_woken_for_them() {
    // The desktop gives a program input and wakes its threads waiting
    // for messages (`kobj::wake(pid, KEY_MESSAGES)`): a parked wait
    // looks again at once. The wait has no timeout and no message ever
    // comes, so it parks `MESSAGE_PARK_LIMIT_MS` at a time unless woken.
    // It is woken in step with its looks, twenty times, and each of its
    // parks is ended by one of the wakes; none runs out. (Nothing here
    // is measured against the clock: counting looks in 300 ms failed on
    // a CI runner that gave the test's threads too little time, #1131.)
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let pid = ctx.shared.borrow().pid;
    let mut thread = WokenAtEachLook {
        thread: on_desktop(),
        pid,
        wakes: 20,
        made: core::cell::Cell::new(0),
        before: crate::win32::kobj::parks_of_this_thread(),
    };
    let outcome = wait_for(&ctx, &mut thread, Wait { messages: true, ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Timeout), "the wait gave way when told to stop");
    assert_eq!((thread.made.get(), thread.parks()), (20, (20, 0)), "wakes made, (parks a wake ended, parks that ran out)");
}

#[test]
fn a_wake_for_another_process_leaves_a_wait_for_messages_parked() {
    // The other side of the test above, and what shows it can fail: the
    // wakes go to another process's waits for messages, the wait's first
    // park runs out, and no park is ended by a wake.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut thread = WokenAtEachLook {
        thread: on_desktop(),
        pid: crate::win32::tid::next_id(),
        wakes: 20,
        made: core::cell::Cell::new(0),
        before: crate::win32::kobj::parks_of_this_thread(),
    };
    let outcome = wait_for(&ctx, &mut thread, Wait { messages: true, ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Timeout));
    assert_eq!((thread.made.get(), thread.parks()), (1, (0, 1)), "wakes made, (parks a wake ended, parks that ran out)");
}
