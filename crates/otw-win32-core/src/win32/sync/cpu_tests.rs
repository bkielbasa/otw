//! Tests of threads on CPUs of their own, callbacks, preemption and time slices.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::run_tests::{Flat, Threads};

#[test]
fn a_threads_handles_are_known_without_the_lock_while_it_runs() {
    // #595: TerminateThread finds a thread by its handle before its call
    // waits for the process's lock: each handle to a thread of the
    // process is listed while open and the thread runs.
    let ctx = ApiContext::default();
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    let (worker, other) = (0x5950_0101, 0x5950_0102);
    let handle = new_thread_handle(&ctx, worker);
    let second = new_thread_handle(&ctx, worker);
    let others = new_thread_handle(&ctx, other);
    assert_eq!(crate::kernel::terminate::thread_of_handle(pid, handle), Some(worker));
    assert_eq!(crate::kernel::terminate::thread_of_handle(pid, others), Some(other));
    assert!(close(&ctx, handle));
    assert_eq!(crate::kernel::terminate::thread_of_handle(pid, handle), None, "closed");
    assert_eq!(crate::kernel::terminate::thread_of_handle(pid, second), Some(worker));
    thread_exited(&ctx, worker, 0);
    assert_eq!(crate::kernel::terminate::thread_of_handle(pid, second), None, "its thread ended");
    // A handle made to a thread that ended names none.
    let late = new_thread_handle(&ctx, worker);
    assert_eq!(crate::kernel::terminate::thread_of_handle(pid, late), None);
    crate::kernel::terminate::forget_process(pid);
    assert_eq!(crate::kernel::terminate::thread_of_handle(pid, others), None);
}

/// A thread on a CPU of its own (`OTW_PARALLEL_THREADS=1`).
pub(super) struct Worker(pub(super) Flat);
impl GuestMemory for Worker {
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
}

/// A 32-bit KERNEL32 call made by `memory`'s thread.
fn call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
    let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
}

#[test]
fn a_32_bit_thread_on_a_cpu_of_its_own_keeps_its_own_last_error() {
    // #395: 32-bit Firefox's IPC thread had ReadFile leave
    // ERROR_IO_PENDING; another thread's call, on another CPU, set the
    // one last error the process had before the IPC thread asked for
    // it: it read 0 and closed its pipe ("pipe error: 0").
    let ctx = ApiContext::default();
    let mut ipc = Worker(Flat(vec![0; 0x100], 5, 0));
    let mut other = Worker(Flat(vec![0; 0x100], 6, 0));
    call32(&ctx, &mut ipc, "SetLastError", &[997]);
    call32(&ctx, &mut other, "SetLastError", &[0]);
    assert_eq!(call32(&ctx, &mut ipc, "GetLastError", &[]), 997, "ERROR_IO_PENDING, the IPC thread's own");
    assert_eq!(call32(&ctx, &mut other, "GetLastError", &[]), 0);
    // Threads taking turns keep it as before: one for the thread on
    // the CPU, swapped as threads come off it.
    let ctx = ApiContext::default();
    let mut alone = Flat(vec![0; 0x100], 1, 0);
    call32(&ctx, &mut alone, "SetLastError", &[5]);
    assert_eq!(ctx.shared.borrow().last_error, 5);
    assert_eq!(ctx.shared.borrow().sync.last_error_of(1), 0, "not kept aside while it runs");
}

#[test]
fn a_thread_on_a_cpu_of_its_own_waiting_for_messages_plays_the_script() {
    // #139: with OTW_PARALLEL_THREADS=1, VLC's Qt thread waits for its
    // messages (MsgWaitForMultipleObjectsEx) on a CPU of its own while
    // the first thread waits for it without messages: the script
    // (`t 60; s shot.ppm; q`) must go on from the Qt thread's wait.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().gui.script = Some(["m 10 20", "d"].into_iter().map(String::from).collect());
    let mut worker = Worker(Flat(vec![0; 0x100], 5, 0));
    let _ = wait_for(&ctx, &mut worker, Wait { messages: true, ..Wait::default() }, 0);
    assert!(!ctx.shared.borrow().gui.input.is_empty(), "the script's step came from the worker's wait");
    // A timed step not yet due waits.
    ctx.shared.borrow_mut().gui.script_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
    let left = ctx.shared.borrow().gui.script.as_ref().map(|s| s.len());
    let _ = wait_for(&ctx, &mut worker, Wait { messages: true, ..Wait::default() }, 0);
    assert_eq!(ctx.shared.borrow().gui.script.as_ref().map(|s| s.len()), left);
}

/// The running thread inside a callback the subsystem made (a window
/// procedure, whose caller continues at `levels`): it cannot come off
/// the CPU.
struct InCallback<'a> {
    threads: Threads<'a>,
    levels: Vec<u64>,
}
impl GuestMemory for InCallback<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.threads.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.threads.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.threads.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.threads.current_thread()
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.threads.waiting_threads()
    }
    fn suspend_thread(&mut self) -> bool {
        false
    }
    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        self.threads.run_thread(id)
    }
    fn callback_levels(&self) -> Vec<u64> {
        self.levels.clone()
    }
}

#[test]
fn the_first_thread_spinning_inside_a_callback_lets_the_thread_it_waits_for_run() {
    // The first thread inside a window procedure, spinning on API
    // calls (FlushInstructionCache, as a .NET 8 thread making a
    // hidden window does) until another thread has done something.
    // It cannot come off the CPU, and it runs the others: at its
    // next call once its slice is up, inside a callback as anywhere
    // (#489: the thread it runs cannot keep it from going on).
    let ctx = ApiContext::default();
    let threads = Threads {
        memory: Flat(vec![0; 0x100], 1, 0),
        ctx: &ctx,
        waiting: vec![3],
        run: |_, threads| {
            threads.write_u32(0x40, 1).unwrap();
            ThreadRun::Exited(0)
        },
    };
    let mut spinning = InCallback { threads, levels: vec![0x5440_f9d8] };
    assert!(!preempt(&ctx, &mut spinning), "its slice has just begun");
    assert_eq!(spinning.read_bytes(0x40, 4), Some(vec![0; 4]));
    ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
    assert!(!preempt(&ctx, &mut spinning), "it cannot come off the CPU");
    assert_eq!(spinning.read_bytes(0x40, 4), Some(vec![1, 0, 0, 0]), "thread 3 ran");
}

/// A thread waiting on its own CPU (others run meanwhile): another
/// thread unlocks between the waiter's last look at the word and its
/// park, at the moment the waiter syncs memory before it parks.
struct UnlockBeforePark<'a> {
    memory: Flat,
    ctx: &'a ApiContext,
    /// Wake the address too (WakeByAddressSingle), or only store.
    wake: bool,
    unlocked: bool,
}
impl GuestMemory for UnlockBeforePark<'_> {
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
    fn others_running(&self) -> bool {
        true
    }
    fn sync_memory(&mut self) {
        if !self.unlocked {
            self.unlocked = true;
            // Rust's Mutex::unlock: the word to 0, then wake one.
            self.memory.write_u32(0x48, 0).unwrap();
            if self.wake {
                wake(self.ctx, 0x48u64, false);
            }
        }
    }
}

#[test]
fn a_wake_between_the_last_look_and_the_park_is_not_lost() {
    // #225's suspect: the waiter has compared the word (2, locked with
    // waiters) and is about to sleep when the holder stores 0 and
    // wakes it. The wake comes after the waiter registered its
    // interest, so its park returns at once; it does not sleep out its
    // second-long park.
    let ctx = ApiContext::default();
    let mut memory = UnlockBeforePark { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, wake: true, unlocked: false };
    memory.write_u32(0x48, 2).unwrap();
    let start = std::time::Instant::now();
    assert!(wait_on_address(&ctx, &mut memory, 0x48u64, vec![2, 0, 0, 0], INFINITE));
    assert!(memory.unlocked, "the unlock came between the look and the park");
    assert!(start.elapsed() < std::time::Duration::from_millis(PARK_LIMIT_MS / 2), "woken at once, not after a park: {:?}", start.elapsed());
}

#[test]
fn a_store_between_the_last_look_and_the_park_ends_the_wait_without_a_wake() {
    // A program that changes the word and never wakes (or a wake made
    // where OTW does not see it): the waiter reads the word again
    // after each park, so the wait still ends, after one park at most.
    let ctx = ApiContext::default();
    let mut memory = UnlockBeforePark { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, wake: false, unlocked: false };
    memory.write_u32(0x48, 2).unwrap();
    let start = std::time::Instant::now();
    assert!(wait_on_address(&ctx, &mut memory, 0x48u64, vec![2, 0, 0, 0], INFINITE));
    assert!(start.elapsed() < std::time::Duration::from_millis(PARK_LIMIT_MS * 3 / 2), "{:?}", start.elapsed());
}

#[test]
fn a_thread_run_while_the_first_thread_is_preempted_is_time_sliced_too() {
    // #225: Firefox's first thread, its slice up at an API call, lets
    // thread 2 run nested in that call. Thread 2 spins on
    // `timeGetTime` until the first thread has done something. Its
    // calls must take it off the CPU once its own slice is up, so that
    // the first thread, under it, goes on; else both wait for good.
    let ctx = ApiContext::default();
    let mut threads = Threads {
        memory: Flat(vec![0; 0x100], 1, 0),
        ctx: &ctx,
        waiting: vec![2],
        run: |ctx, threads| {
            let start = std::time::Instant::now();
            // It spins (each pass an API call) until it comes off the
            // CPU, or for a second: no slice is that long.
            while start.elapsed() < std::time::Duration::from_secs(1) {
                if preempt(ctx, threads) {
                    threads.write_u32(0x40, 1).unwrap();
                    return ThreadRun::Waiting;
                }
            }
            threads.write_u32(0x40, 2).unwrap();
            ThreadRun::Waiting
        },
    };
    // The first thread's slice is up.
    ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
    assert!(!preempt(&ctx, &mut threads), "the first thread stays on the CPU");
    assert_eq!(threads.read_bytes(0x40, 4), Some(vec![1, 0, 0, 0]), "thread 2 ran and came off the CPU, not kept it");
    assert!(!ctx.shared.borrow().sync.preempting);
}

#[test]
fn a_thread_run_while_the_first_thread_is_preempted_does_not_preempt_again() {
    // Thread 2, run nested in the first thread's preemption, cannot come
    // off the CPU (inside a callback): it goes on, and does not run the
    // others nested in itself again from inside that preemption.
    let ctx = ApiContext::default();
    let threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![3], run: |_, _| panic!("thread 3 must not run here") };
    let mut spinning = InCallback { threads, levels: vec![] };
    ctx.shared.borrow_mut().sync.preempting = true;
    ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
    assert!(!preempt(&ctx, &mut spinning));
}

/// A thread other than the first, inside a callback (it cannot come
/// off the CPU by making its call again), on a runner that gives it a
/// host stack of its own (#489): `park_thread` gives the CPU up where
/// it is. `meanwhile` stands for what the other threads do before it
/// is run again.
struct Parks<'a> {
    memory: Flat,
    ctx: &'a ApiContext,
    waiting: Vec<u32>,
    parks: u32,
    meanwhile: fn(&ApiContext, &mut Parks<'_>),
}
impl GuestMemory for Parks<'_> {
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
        false
    }
    fn callback_levels(&self) -> Vec<u64> {
        vec![0x5440_f9d8]
    }
    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        panic!("thread {id} run over thread {}, which waits inside a callback", self.memory.1);
    }
    fn park_thread(&mut self) -> bool {
        self.parks += 1;
        let meanwhile = self.meanwhile;
        meanwhile(self.ctx, self);
        true
    }
}

#[test]
fn a_wait_inside_a_callback_parks_where_it_is_and_goes_on_when_its_event_is_set() {
    // #489: thread 2, in a window procedure, waits for an event that
    // only a thread it would have been run over can set. It runs
    // nobody over itself: it parks, with its wait filed where the
    // thread that runs the others looks, and goes on in the same call
    // once the event is set and it is run again.
    let ctx = ApiContext::default();
    let mut parks = Parks {
        memory: Flat(vec![0; 0x100], 2, 0),
        ctx: &ctx,
        waiting: vec![3],
        parks: 0,
        meanwhile: |ctx, parks| {
            let event = parks.read_u32(0x40).unwrap();
            let shared = ctx.shared.borrow();
            let wait = shared.sync.waits.get(&2).expect("its wait is filed while it is parked");
            assert_eq!(wait.handles, [event]);
            drop(shared);
            assert!(!ready(ctx, parks, 2, 0), "not run again before the event is set");
            signal(ctx, event);
            assert!(ready(ctx, parks, 2, 0));
        },
    };
    let event = dispatch(&ctx, &mut parks, "CreateEventA", &[0, 1, 0, 0]).unwrap().value;
    parks.write_u32(0x40, event).unwrap();
    assert_eq!(dispatch(&ctx, &mut parks, "WaitForSingleObject", &[event, u32::MAX]).unwrap().value, 0);
    assert_eq!(parks.parks, 1);
    let shared = ctx.shared.borrow();
    assert!(!shared.sync.waits.contains_key(&2), "the wait is over");
    assert!(!shared.sync.resumed.contains_key(&2) && !shared.sync.remaking.contains(&2), "the same call went on: none is made again");
}

#[test]
fn a_thread_parked_inside_a_callback_parks_again_until_what_it_waits_for_comes() {
    // Run again for another reason (a deadline of another wait, a
    // wake-up that was not for it), it looks, finds nothing and parks
    // again.
    let ctx = ApiContext::default();
    let mut parks = Parks {
        memory: Flat(vec![0; 0x100], 2, 0),
        ctx: &ctx,
        waiting: Vec::new(),
        parks: 0,
        meanwhile: |ctx, parks| {
            if parks.parks == 3 {
                signal(ctx, parks.read_u32(0x40).unwrap());
            }
        },
    };
    let event = dispatch(&ctx, &mut parks, "CreateEventA", &[0, 1, 0, 0]).unwrap().value;
    parks.write_u32(0x40, event).unwrap();
    assert_eq!(dispatch(&ctx, &mut parks, "WaitForSingleObject", &[event, u32::MAX]).unwrap().value, 0);
    assert_eq!(parks.parks, 3);
}

#[test]
fn a_thread_inside_a_callback_gives_the_cpu_up_where_it_is_when_its_slice_is_over_or_it_yields() {
    // #489: its time slice up at an API call, or Sleep(0): it parks
    // (it can go on at once: no wait is filed) and then goes on with
    // the call, which is not made again. The others are run by the
    // thread that gave it the CPU, not over it.
    let ctx = ApiContext::default();
    let mut parks = Parks {
        memory: Flat(vec![0; 0x100], 2, 0),
        ctx: &ctx,
        waiting: vec![3],
        parks: 0,
        meanwhile: |ctx, parks| {
            if parks.parks < 3 {
                assert!(!ctx.shared.borrow().sync.waits.contains_key(&2));
                assert!(ready(ctx, parks, 2, 0), "it goes on in its turn");
            } else {
                // (Looking for threads to run: for a moment.)
                assert!(ctx.shared.borrow().sync.waits[&2].deadline.is_some());
            }
        },
    };
    ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
    assert!(!preempt(&ctx, &mut parks), "the call it is making goes on");
    assert_eq!(parks.parks, 1);
    assert!(!preempt(&ctx, &mut parks), "a new slice began");
    assert_eq!(parks.parks, 1);
    assert_eq!(dispatch(&ctx, &mut parks, "Sleep", &[0]).unwrap().value, 0);
    assert_eq!(parks.parks, 2);
    assert!(ctx.shared.borrow().sync.yielded.is_empty(), "nothing to make again");
    // And where a wait has it look for threads to run meanwhile.
    assert!(run_ready_threads(&ctx, &mut parks));
    assert_eq!(parks.parks, 3);
}

#[test]
fn a_thread_that_ran_its_own_code_for_a_slice_lets_the_others_have_their_turns() {
    use crate::kernel::syscall::SystemCalls;
    // #1107: stopped in its own code after a slice of instructions.
    // The first thread runs the threads that can go on (one whose own
    // slice ends meanwhile does not run threads in its turn).
    let ctx = ApiContext::default();
    let mut threads = Threads {
        memory: Flat(vec![0; 0x100], 1, 0),
        ctx: &ctx,
        waiting: vec![2],
        run: |ctx, threads| {
            assert!(ctx.shared.borrow().sync.preempting);
            SystemCalls::slice_ended(ctx, threads);
            let ran = threads.read_u32(0x40).unwrap();
            threads.write_u32(0x40, ran + 1).unwrap();
            ThreadRun::Waiting
        },
    };
    SystemCalls::slice_ended(&ctx, &mut threads);
    assert_eq!(threads.read_u32(0x40), Some(1), "thread 2 had its turn, once");
    assert!(!ctx.shared.borrow().sync.preempting);
    // A thread on a host stack of its own gives the CPU back where it
    // is; it can go on at once, in its turn.
    let mut parks = Parks {
        memory: Flat(vec![0; 0x100], 2, 0),
        ctx: &ctx,
        waiting: vec![3],
        parks: 0,
        meanwhile: |ctx, parks| {
            assert!(!ctx.shared.borrow().sync.waits.contains_key(&2));
            assert!(ready(ctx, parks, 2, 0));
        },
    };
    SystemCalls::slice_ended(&ctx, &mut parks);
    assert_eq!(parks.parks, 1);
    // Stopped in a callback made while the process's state is in
    // use: nobody else may get at it, so the thread just goes on.
    let in_use = ctx.shared.borrow_mut();
    SystemCalls::slice_ended(&ctx, &mut parks);
    drop(in_use);
    assert_eq!(parks.parks, 1);
}

#[test]
fn a_terminated_thread_parked_inside_a_callback_is_run_to_end_there() {
    // #489: TerminateThread on a thread parked in the middle of a
    // call: its frames are on its host stack, so the runner does not
    // just drop it (`terminate_thread` false). It is run, whatever it
    // waits for, and ends as its call returns.
    struct Parked<'a>(Threads<'a>);
    impl GuestMemory for Parked<'_> {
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
        fn waiting_threads(&self) -> Vec<u32> {
            self.0.waiting_threads()
        }
        fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
            self.0.run_thread(id)
        }
        fn terminate_thread(&mut self, _id: u32) -> bool {
            false
        }
    }
    const THREAD: u32 = 0x4890_0002;
    let ctx = ApiContext::default();
    let mut memory = Parked(Threads {
        memory: Flat(vec![0; 0x100], 1, 0),
        ctx: &ctx,
        waiting: vec![THREAD],
        run: |_, threads| {
            threads.write_u32(0x40, 1).unwrap();
            ThreadRun::Exited(7)
        },
    });
    // It waits for an event nobody sets.
    let event = dispatch(&ctx, &mut memory, "CreateEventA", &[0, 1, 0, 0]).unwrap().value;
    ctx.shared.borrow_mut().sync.waits.insert(THREAD, Wait { handles: vec![event], ..Wait::default() });
    assert!(!run_ready_threads(&ctx, &mut memory), "it waits");
    crate::kernel::terminate::mark(THREAD, 7);
    assert!(run_ready_threads(&ctx, &mut memory));
    crate::kernel::terminate::forget(THREAD);
    assert_eq!(memory.read_bytes(0x40, 1), Some(vec![1]), "it was run");
}

#[test]
fn a_thread_yielding_in_another_threads_preemption_comes_off_the_cpu() {
    // #475: thread-pool threads run in ILSpy's first thread's
    // preemption spun for a lock it held (SwitchToThread, Sleep(0)).
    // Each yield ran the others over itself, so none of them left the
    // host stack and the first thread never went on. Yielding there,
    // the thread comes off the CPU, and the others are not run over it.
    let ctx = ApiContext::default();
    let mut threads = Threads {
        memory: Flat(vec![0; 0x100], 1, 0),
        ctx: &ctx,
        waiting: vec![2, 3],
        run: |ctx, threads| {
            if threads.memory.1 == 2 {
                assert_eq!(dispatch(ctx, threads, "Sleep", &[0]).unwrap().value, 0);
                assert_eq!(threads.read_bytes(0x44, 1), Some(vec![0]), "thread 3 was not run over thread 2");
                // Made again when it next runs: returns.
                assert_eq!(dispatch(ctx, threads, "Sleep", &[0]).unwrap().value, 0);
                assert!(ctx.shared.borrow().sync.yielded.is_empty());
                threads.write_u32(0x40, 1).unwrap();
            } else {
                threads.write_bytes(0x44, &[1]).unwrap();
            }
            ThreadRun::Waiting
        },
    };
    ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
    assert!(!preempt(&ctx, &mut threads));
    assert_eq!(threads.read_bytes(0x40, 1), Some(vec![1]));
    // #478: run from the first thread's wait (no preemption), the
    // same: it comes off the CPU, the others not run over it.
    let ctx = ApiContext::default();
    let mut threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![3], run: |_, threads| {
        threads.write_bytes(0x44, &[1]).unwrap();
        ThreadRun::Waiting
    } };
    assert_eq!(dispatch(&ctx, &mut threads, "Sleep", &[0]).unwrap().value, 0);
    assert_eq!(threads.read_bytes(0x44, 1), Some(vec![0]), "thread 3 was not run over thread 2");
    assert_eq!(ctx.shared.borrow().sync.yielded.iter().copied().collect::<Vec<_>>(), [2]);
    assert_eq!(dispatch(&ctx, &mut threads, "Sleep", &[0]).unwrap().value, 0, "made again: returns");
    assert!(ctx.shared.borrow().sync.yielded.is_empty());
    // The first thread (it cannot come off): the others run.
    threads.memory.1 = 1;
    assert_eq!(dispatch(&ctx, &mut threads, "Sleep", &[0]).unwrap().value, 0);
    assert_eq!(threads.read_bytes(0x44, 1), Some(vec![1]));
    assert!(ctx.shared.borrow().sync.yielded.is_empty());
}

#[test]
fn yielding_inside_a_callback_lets_the_others_run() {
    // Sleep(0) (and SwitchToThread, made as Sleep(0)) or a wait with a
    // timeout, inside a callback: the thread stays on the CPU, the
    // others run nested in it at once.
    for (name, timeout) in [("Sleep", 0u32), ("Sleep", 10), ("WaitForSingleObject", 10)] {
        let ctx = ApiContext::default();
        let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
        let args = if name == "Sleep" { vec![timeout, 0] } else { vec![event, timeout] };
        let threads = Threads {
            memory: Flat(vec![0; 0x100], 2, 0),
            ctx: &ctx,
            waiting: vec![3],
            run: |_, threads| {
                threads.write_u32(0x40, 1).unwrap();
                ThreadRun::Exited(0)
            },
        };
        let mut spinning = InCallback { threads, levels: vec![0x5440_f9d8] };
        dispatch(&ctx, &mut spinning, name, &args).unwrap();
        assert_eq!(spinning.read_bytes(0x40, 4), Some(vec![1, 0, 0, 0]), "{name}{args:?}");
    }
}

/// A host on which a wait's first look takes `.1` milliseconds: the
/// time passes on the test's clock as the wait asks whether the
/// process is ending, before it looks at its deadline.
struct SlowLook<M>(M, u64);
impl<M: GuestMemory> GuestMemory for SlowLook<M> {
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
        self.0.ptr_size()
    }
    fn current_thread(&self) -> u32 {
        self.0.current_thread()
    }
    fn waiting_threads(&self) -> Vec<u32> {
        self.0.waiting_threads()
    }
    fn suspend_thread(&mut self) -> bool {
        self.0.suspend_thread()
    }
    fn run_thread(&mut self, id: u32) -> Option<ThreadRun> {
        self.0.run_thread(id)
    }
    fn callback_levels(&self) -> Vec<u64> {
        self.0.callback_levels()
    }
    fn stopping(&self) -> bool {
        crate::win32::clock::pass(self.1);
        false
    }
}

/// #878: Sleep(10), or a wait of 10 ms, whose first look took more
/// than the 10 ms (a busy host) still lets the others run, as on
/// Windows, where a thread that sleeps gives the CPU up. Inside a
/// callback the others run nested in it; elsewhere the thread comes
/// off the CPU, and is out of time when it is next on. It came back
/// at once, nobody else having run: `yielding_inside_a_callback_lets_
/// the_others_run` failed so in 1 or 2 of 60 runs of all the tests on
/// 64 threads.
#[test]
fn a_wait_whose_first_look_took_all_its_time_still_gives_the_cpu_up() {
    let other = |_: &ApiContext, threads: &mut Threads<'_>| {
        threads.write_u32(0x40, 1).unwrap();
        ThreadRun::Exited(0)
    };
    for name in ["Sleep", "WaitForSingleObject"] {
        let ctx = ApiContext::default();
        let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
        let args = if name == "Sleep" { vec![10, 0] } else { vec![event, 10] };
        let threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![3], run: other };
        let mut slow = SlowLook(InCallback { threads, levels: vec![0x5440_f9d8] }, 50);
        let outcome = dispatch(&ctx, &mut slow, name, &args).unwrap();
        assert_eq!(slow.read_bytes(0x40, 4), Some(vec![1, 0, 0, 0]), "{name}: the other thread ran");
        if name != "Sleep" {
            assert_eq!(outcome.value, WAIT_TIMEOUT);
        }
    }
    // A thread that can come off the CPU does, and its wait made again
    // is out of time.
    let ctx = ApiContext::default();
    let threads = Threads { memory: Flat(vec![0; 0x100], 2, 0), ctx: &ctx, waiting: vec![], run: other };
    let mut slow = SlowLook(threads, 50);
    assert!(matches!(wait(&ctx, &mut slow, Wait::default(), 10), Outcome::Suspended));
    assert!(ctx.shared.borrow().sync.waits.contains_key(&2));
    assert!(matches!(wait(&ctx, &mut slow, Wait::default(), 10), Outcome::Timeout));
    // A look at something (no time to wait) gives nothing up.
    let event = create(&ctx, None, Object::Event { manual: true, signaled: false });
    let spec = Wait { handles: vec![event], ..Wait::default() };
    assert!(matches!(wait(&ctx, &mut slow, spec, 0), Outcome::Timeout));
    assert!(!ctx.shared.borrow().sync.waits.contains_key(&2));
}

/// A thread given its turn when the one before it ran its own code for a
/// whole slice (#1107) has a time slice of its own: its first call does
/// not take the CPU back at once (#1338: under the interpreter a slice of
/// instructions outlasts OTW_SLICE_MS, and a thread that only ever got
/// as far as its first call never started).
#[test]
fn a_thread_given_its_turn_has_a_whole_time_slice() {
    let ctx = ApiContext::default();
    let mut threads = Threads {
        memory: Flat(vec![0; 0x100], 1, 0),
        ctx: &ctx,
        waiting: vec![3],
        run: |ctx, threads| {
            let taken_back = preempt(ctx, threads);
            threads.write_u32(0x40, if taken_back { 2 } else { 1 }).unwrap();
            ThreadRun::Exited(0)
        },
    };
    // The first thread spun through its slice, long ago by the clock.
    ctx.shared.borrow_mut().sync.slice_start = Some(std::time::Instant::now() - time_slice() * 2);
    slice_ended(&ctx, &mut threads);
    assert_eq!(threads.read_bytes(0x40, 4), Some(vec![1, 0, 0, 0]), "thread 3 went on past its call");
}

/// `whole_slice` keeps the running thread on the CPU for its call even when
/// its slice was already used up or `OTW_SLICE_MS` is 0 (#2703, #2777).
#[test]
fn whole_slice_keeps_the_cpu_even_when_the_slice_is_zero() {
    let ctx = ApiContext::default();
    let mut threads = Threads {
        memory: Flat(vec![0; 0x100], 1, 0),
        ctx: &ctx,
        waiting: vec![3],
        run: |_, threads| {
            threads.write_u32(0x40, 1).unwrap();
            ThreadRun::Exited(0)
        },
    };
    use_up_slice(&ctx);
    whole_slice(&ctx);
    assert!(!preempt_after(&ctx, &mut threads, std::time::Duration::ZERO));
    assert_eq!(threads.read_bytes(0x40, 4), Some(vec![0, 0, 0, 0]), "waiting thread did not run before the call");
    use_up_slice(&ctx);
    assert!(!preempt_after(&ctx, &mut threads, std::time::Duration::ZERO));
    assert_eq!(threads.read_bytes(0x40, 4), Some(vec![1, 0, 0, 0]), "used-up slice runs the waiting thread again");
}
