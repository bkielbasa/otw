//! Tests of endless waits of a thread alone in its process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::run_tests::Flat;
use super::cpu_tests::Worker;
use super::thread_tests::{alice, two_processes};
use super::named_tests::b_main_of;

/// Thread 2 run nested inside a call of thread 1 (its Sleep, say), at
/// a callback level: it cannot come off the CPU, nothing else is off
/// it, and thread 1, under it on the host stack, goes on only once it
/// returns. The process stops after `stop_after` (so a wait that never
/// ends returns).
pub(super) struct Nested {
    pub(super) memory: Flat,
    beneath: Vec<u32>,
    stop_after: std::time::Instant,
    /// Done at each look (something outside the process).
    pub(super) meanwhile: Option<Box<dyn Fn()>>,
}
impl GuestMemory for Nested {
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
    fn threads_beneath(&self) -> Vec<u32> {
        self.beneath.clone()
    }
    fn suspend_thread(&mut self) -> bool {
        false
    }
    fn callback_levels(&self) -> Vec<u64> {
        vec![0x1003_ff54]
    }
    fn stopping(&self) -> bool {
        if let Some(meanwhile) = &self.meanwhile {
            meanwhile();
        }
        std::time::Instant::now() >= self.stop_after
    }
}

pub(super) fn nested(beneath: Vec<u32>) -> Nested {
    let stop_after = std::time::Instant::now() + std::time::Duration::from_millis(200);
    Nested { memory: Flat(vec![0; 0x100], 2, 0), beneath, stop_after, meanwhile: None }
}

#[test]
fn a_thread_with_threads_beneath_it_is_not_alone() {
    assert!(alone(&nested(Vec::new())));
    assert!(!alone(&nested(vec![1])));
}

#[test]
fn an_endless_wait_with_its_setter_beneath_on_the_host_stack_does_not_succeed() {
    // #274 (CTRLC.EXE mode 4 before #245): the console handler thread,
    // nested inside the main thread's Sleep at a callback level, waits
    // for an event the main thread sets after the Sleep. It cannot
    // come off the CPU, nothing is off it: "nothing else can run", and
    // the wait returned WAIT_OBJECT_0 at once with the event unset.
    // The main thread, under it, still could set it: no success.
    let ctx = ApiContext::default();
    let event = create(&ctx, None, Object::Event { manual: false, signaled: false });
    let mut memory = nested(vec![1]);
    let start = std::time::Instant::now();
    let outcome = wait(&ctx, &mut memory, Wait { handles: vec![event], ..Wait::default() }, INFINITE);
    assert!(!matches!(outcome, Outcome::Signaled(_)), "it succeeded with nothing set");
    assert!(start.elapsed() >= std::time::Duration::from_millis(200), "it waited on until the process stopped");
}

#[test]
fn an_endless_wait_with_its_setter_beneath_ends_when_something_else_sets_it() {
    // Waiting on, it still looks: an event set meanwhile (by another
    // process, or the sound) ends it.
    let ctx = ApiContext::default();
    let event = create(&ctx, None, Object::Event { manual: false, signaled: false });
    let mut memory = nested(vec![1]);
    memory.stop_after += std::time::Duration::from_secs(10);
    let shared = ctx.shared.clone();
    let set_at = std::time::Instant::now() + std::time::Duration::from_millis(50);
    memory.meanwhile = Some(Box::new(move || {
        if std::time::Instant::now() >= set_at {
            if let Some(Object::Event { signaled, .. }) = shared.borrow_mut().sync.objects.get_mut(&event) {
                *signaled = true;
            }
        }
    }));
    let start = std::time::Instant::now();
    let outcome = wait(&ctx, &mut memory, Wait { handles: vec![event], ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Signaled(0)));
    assert!(start.elapsed() >= std::time::Duration::from_millis(50), "not before it was set");
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
}

/// A thread on a CPU of its own that notes whether the process's lock
/// is held each time it applies other CPUs' memory changes.
struct Catching(Worker, Vec<bool>);
impl GuestMemory for Catching {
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
        self.0.current_thread()
    }
    fn is_worker(&self) -> bool {
        true
    }
    fn others_running(&self) -> bool {
        true
    }
    fn sync_memory(&mut self) {
        self.1.push(crate::kernel::lock::holding());
    }
}

#[test]
fn a_waiting_thread_catches_up_on_memory_changes_without_the_lock() {
    // #491: with a CPU per thread (OTW_PARALLEL_THREADS=1) each
    // waiting thread applied the views mapped while it waited right
    // after it took the lock back, under it; ILSpy's UI thread waited
    // minutes for the lock. It catches up while it parks.
    let ctx = ApiContext::default();
    let event = create(&ctx, None, Object::Event { manual: false, signaled: false });
    let mut memory = Catching(Worker(Flat(vec![0; 0x100], 5, 0)), Vec::new());
    let (_lock, hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "WaitForSingleObject");
    let outcome = wait(&ctx, &mut memory, Wait { handles: vec![event], ..Wait::default() }, 30);
    assert!(matches!(outcome, Outcome::Timeout));
    assert!(crate::kernel::lock::holding(), "the wait returns with the lock");
    drop(hold);
    assert!(!memory.1.is_empty(), "it caught up while it waited");
    assert!(memory.1.iter().all(|&held| !held), "never under the lock: {:?}", memory.1);
}

#[test]
fn an_endless_wait_of_a_thread_truly_alone_waits_until_its_process_stops() {
    // #1468: nothing in the process can set it, yet it waits, as on
    // Windows (another process may open this one later, pull the event
    // and set it). It "succeeded" at once (#274/#281's rule, from the
    // single-threaded VM). Here the process stops after 200 ms.
    let ctx = ApiContext::default();
    let event = create(&ctx, None, Object::Event { manual: false, signaled: false });
    let mut memory = nested(Vec::new());
    let start = std::time::Instant::now();
    let outcome = wait(&ctx, &mut memory, Wait { handles: vec![event], ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Timeout), "{outcome:?}: it ended with nothing set");
    assert!(start.elapsed() >= std::time::Duration::from_millis(150), "it ended after {:?}", start.elapsed());
    assert!(!signaled(&ctx.shared.borrow().sync, event, 2), "the event is still unset");
}

#[test]
fn a_lone_threads_endless_wait_ends_when_something_outside_sets_its_own_event() {
    // #1468: what sets it was nothing OTW knew of when the wait began.
    let ctx = ApiContext::default();
    let event = create(&ctx, None, Object::Event { manual: false, signaled: false });
    let setter = ctx.clone();
    let after = std::time::Duration::from_millis(50);
    let at = std::time::Instant::now() + after;
    let mut memory = nested(Vec::new());
    memory.stop_after += std::time::Duration::from_secs(10);
    memory.meanwhile = Some(Box::new(move || {
        if std::time::Instant::now() >= at {
            signal(&setter, event);
        }
    }));
    let start = std::time::Instant::now();
    let outcome = wait(&ctx, &mut memory, Wait { handles: vec![event], ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Signaled(0)), "{outcome:?}");
    assert!(start.elapsed() >= after, "it ended at once, with nothing set");
}

/// Thread `thread`, alone in its process (nothing off the CPU, nothing
/// under it), whose process stops after 10 s; `meanwhile` is done at
/// each look once `after` has passed. A thread that waits on objects
/// the processes share (the kernel objects, `kobj`) is one the test
/// was given (`two_processes`): thread ids are system-wide there, and
/// a mutex a literal id like 2 took was abandoned whenever another
/// test's thread 2 ended (#354).
pub(super) fn alone_with(thread: u32, after: std::time::Duration, meanwhile: impl Fn() + 'static) -> Nested {
    let mut memory = nested(Vec::new());
    memory.memory.1 = thread;
    memory.stop_after += std::time::Duration::from_secs(10);
    let at = std::time::Instant::now() + after;
    memory.meanwhile = Some(Box::new(move || {
        if std::time::Instant::now() >= at {
            meanwhile();
        }
    }));
    assert!(alone(&memory));
    memory
}

/// An endless wait of a thread alone in its process on `handles`,
/// which `outside` sets after 50 ms: it waits for it (#281).
fn waits_for_what_comes_from_outside(ctx: &ApiContext, handles: Vec<u32>, outside: impl Fn() + 'static) {
    let after = std::time::Duration::from_millis(50);
    let mut memory = alone_with(b_main_of(ctx), after, outside);
    let start = std::time::Instant::now();
    let outcome = wait(ctx, &mut memory, Wait { handles, ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Signaled(0)));
    assert!(start.elapsed() >= after, "it succeeded at once, with nothing set");
    assert!(start.elapsed() < std::time::Duration::from_secs(5), "it was not woken");
}

#[test]
fn a_lone_threads_endless_wait_on_an_event_another_process_shares_waits_for_it() {
    // #281: process B's only thread waits for good on an event process
    // A shared with it (DuplicateHandle, as the NSIS UAC plug-in's two
    // installers do). "Nothing else can run" in B, but A may still set
    // it: it got WAIT_OBJECT_0 at once, with the event unset.
    let ((a, _), (b, _, _)) = two_processes(alice());
    let (a_pid, b_pid) = (a.shared.borrow().pid, b.shared.borrow().pid);
    let event = create(&a, None, Object::Event { manual: false, signaled: false });
    assert!(share(&a, event));
    let theirs = crate::win32::kobj::with(|k| k.duplicate(a_pid, event, b_pid, None)).unwrap();
    waits_for_what_comes_from_outside(&b, vec![theirs], move || {
        crate::win32::kobj::with(|k| k.set_event(a_pid, event, true));
    });
    // The wait took the auto-reset event.
    assert_eq!(crate::win32::kobj::with(|k| k.event_signaled(a_pid, event, false)), Some(false));
}

#[test]
fn a_lone_threads_endless_wait_on_a_completion_port_waits_for_its_job() {
    // A process waits on its job's completion port (as
    // GetQueuedCompletionStatus does) for the process it started to
    // end: the packet comes from outside, when the other ends.
    let ((a, _), (b, _, _)) = two_processes(alice());
    let (a_pid, b_pid) = (a.shared.borrow().pid, b.shared.borrow().pid);
    let port = create(&a, None, Object::Event { manual: true, signaled: false });
    a.shared.borrow_mut().nt.ports.insert(port, Default::default());
    crate::win32::kobj::with(|k| {
        let job = k.new_job(a_pid).unwrap();
        k.job(a_pid, job).unwrap().port = Some((a_pid, port, 7));
        k.assign(a_pid, job, b_pid);
    });
    // (JOB_MSG_NEW_PROCESS: taken.)
    assert_eq!(crate::win32::kobj::take_packets(a_pid).len(), 1);
    waits_for_what_comes_from_outside(&a, vec![port], move || {
        crate::win32::kobj::end(b_pid, 0);
    });
    let messages: Vec<u32> = a.shared.borrow().nt.ports[&port].iter().map(|p| p.0).collect();
    assert_eq!(messages, vec![crate::win32::kobj::JOB_MSG_EXIT_PROCESS, crate::win32::kobj::JOB_MSG_ACTIVE_PROCESS_ZERO]);
}

#[test]
fn a_lone_threads_endless_wait_on_another_processs_thread_waits_for_its_end() {
    // CreateRemoteThread, then WaitForSingleObject(INFINITE) on it: the
    // thread runs in the other process.
    let ((a, _), (_b, _, b_worker)) = two_processes(alice());
    let b_pid = crate::win32::tid::process_of(b_worker).unwrap();
    let handle = create(&a, None, Object::RemoteThread { id: b_worker, pid: b_pid });
    waits_for_what_comes_from_outside(&a, vec![handle], move || crate::win32::tid::thread_ended(b_worker));
}

#[test]
fn a_lone_threads_endless_wait_on_a_set_timer_waits_until_it_is_due() {
    // Nothing sets a waitable timer that is set but time: it ended at
    // once, long before its due time.
    let ctx = ApiContext::default();
    let timer = create_timer(&ctx, false, None, false);
    assert!(set_timer(&ctx, timer, 100, 0));
    let mut memory = alone_with(2, std::time::Duration::ZERO, || {});
    let start = std::time::Instant::now();
    let outcome = wait(&ctx, &mut memory, Wait { handles: vec![timer], ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Signaled(0)));
    assert!(start.elapsed() >= std::time::Duration::from_millis(90), "ended after {:?}", start.elapsed());
    // (A timer never set waits too, until the process stops: #1468.)
    let unset = create_timer(&ctx, false, None, false);
    let mut memory = nested(Vec::new());
    assert!(matches!(wait(&ctx, &mut memory, Wait { handles: vec![unset], ..Wait::default() }, INFINITE), Outcome::Timeout));
}

#[test]
fn a_started_program_that_ends_after_the_waits_look_ends_it_without_a_sleep() {
    // #1468: a lone thread's endless wait on a program it started (spawn,
    // system): the program ends after the wait looked at its state, and
    // `run_ready_threads` notes the end. The wait looks again at once and
    // ends; it does not sleep first, and it does not need #274's "nothing
    // else can run" answer (which ended it here, by chance rightly).
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let process = create(&ctx, None, Object::Process { pid, exit: None, thread: None });
    let mut memory = nested(Vec::new());
    memory.stop_after += std::time::Duration::from_secs(10);
    // (Done at the wait's first `stopping`: after it noted the programs'
    // ends, before it looks at the state.)
    let ended = std::cell::Cell::new(false);
    memory.meanwhile = Some(Box::new(move || {
        if !ended.replace(true) {
            crate::win32::kobj::end(pid, 7);
        }
    }));
    let parks = crate::win32::kobj::parks_of_this_thread();
    let outcome = wait(&ctx, &mut memory, Wait { handles: vec![process], ..Wait::default() }, INFINITE);
    assert!(matches!(outcome, Outcome::Signaled(0)), "{outcome:?}");
    assert_eq!(crate::win32::kobj::parks_of_this_thread(), parks, "it slept before it saw the end");
    assert!(matches!(ctx.shared.borrow().sync.objects.get(&process), Some(Object::Process { exit: Some(7), .. })));
}

#[test]
fn a_get_queued_completion_status_under_way_fails_with_abandoned_wait_when_its_port_is_closed() {
    // Microsoft's GetQueuedCompletionStatus page (Remarks): a call that
    // waits when its port's handle is closed returns FALSE with
    // *lpOverlapped NULL and ERROR_ABANDONED_WAIT_0 (#1490). The port's
    // queue then goes with the wait, and its value comes back.
    //
    // Closed as the wait goes to sleep (`sync_memory`), on a thread whose
    // sleeps take no slow look (#3035): only the close's wake ends it.
    struct InSleep {
        memory: Flat,
        in_sleep: Option<Box<dyn FnOnce()>>,
    }
    impl GuestMemory for InSleep {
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
        fn threads_beneath(&self) -> Vec<u32> {
            vec![1]
        }
        fn suspend_thread(&mut self) -> bool {
            false
        }
        fn callback_levels(&self) -> Vec<u64> {
            vec![0x1003_ff54]
        }
        fn sync_memory(&mut self) {
            if let Some(in_sleep) = self.in_sleep.take() {
                in_sleep();
            }
        }
    }

    use ::std::sync::mpsc::{channel, RecvTimeoutError};
    let (tx, rx) = channel();
    let handle = ::std::thread::spawn(move || {
        idle::no_slow_look_on_this_thread();
        let ctx = ApiContext::default();
        let thread = crate::win32::tid::new_thread(ctx.shared.borrow().pid);
        let mut memory = InSleep { memory: Flat(vec![0; 0x100], thread, 0), in_sleep: None };
        let port = crate::win32::nt::call(&ctx, &mut memory, "CreateIoCompletionPort", &[u64::from(u32::MAX), 0, 0, 0]).unwrap().value as u32;
        assert!(ctx.shared.borrow().nt.ports.contains_key(&port));
        let closer = ctx.clone();
        let closed = std::rc::Rc::new(std::cell::Cell::new(false));
        let done = closed.clone();
        memory.in_sleep = Some(Box::new(move || {
            assert!(close(&closer, port));
            assert!(closer.shared.borrow().nt.ports.contains_key(&port), "held while the wait is under way");
            done.set(true);
        }));
        memory.memory.write_u32(0x30, 0x7777).unwrap();
        let before = crate::win32::kobj::parks_of_this_thread();
        let got = crate::win32::nt::call(&ctx, &mut memory, "GetQueuedCompletionStatus", &[u64::from(port), 0x10, 0x20, 0x30, u64::from(INFINITE)]).unwrap();
        let after = crate::win32::kobj::parks_of_this_thread();
        assert!(closed.get());
        assert_eq!((after.0 - before.0, after.1 - before.1), (1, 0), "it was not woken");
        assert_eq!(got.value, 0);
        assert_eq!(ctx.shared.borrow().last_error, crate::win32::nt::ERROR_ABANDONED_WAIT_0);
        assert_eq!(memory.memory.read_u32(0x30), Some(0), "*lpOverlapped NULL");
        assert!(!ctx.shared.borrow().nt.ports.contains_key(&port), "nothing holds it once the wait ended");
        assert!(ctx.shared.borrow().kernel_handles.is_back(port));
        let _ = tx.send(());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(10)) {
        Ok(()) => handle.join().unwrap(),
        Err(RecvTimeoutError::Disconnected) => ::std::panic::resume_unwind(handle.join().unwrap_err()),
        Err(RecvTimeoutError::Timeout) => panic!("it was not woken"),
    }
}
