//! What signals an object releases the threads asleep on CPUs of their own
//! for it, though it is unset or taken again before they look (#2632):
//! done from inside the wait's sleep, by another thread of the program or
//! by another process (`Queues`: no slow look, sleeps counted, not timed).
//! And with threads that run at once, each thing signalled is had by one
//! wait, whatever else ends the waits meanwhile.

use super::*;
use crate::kernel::lock::{BigLock, Hold};
use ::std::sync::Arc;

/// An object, and what signals it and at once takes that back.
#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    ManualReset,
    AutoReset,
    Semaphore,
    Mutex,
    Timer,
}

impl What {
    fn object(self) -> Object {
        match self {
            What::ManualReset => Object::Event { manual: true, signaled: false },
            What::AutoReset => Object::Event { manual: false, signaled: false },
            What::Semaphore => Object::Semaphore { count: 0, max: 1 },
            What::Mutex => Object::Mutex { owner: OTHER, count: 1, abandoned: false },
            What::Timer => Object::Timer { manual: false, due: None, period: 0 },
        }
    }

    /// By thread `OTHER` of `ctx`'s process, through its `handle`.
    fn signalled_and_taken_back(self, ctx: &ApiContext, handle: u32) {
        let taken = |ctx: &ApiContext| other(ctx, "WaitForSingleObject", &[handle, 0]) == 0;
        match self {
            What::ManualReset | What::AutoReset => {
                assert_eq!(other(ctx, "SetEvent", &[handle]), 1);
                assert_eq!(other(ctx, "ResetEvent", &[handle]), 1);
            }
            What::Semaphore => {
                assert_eq!(other(ctx, "ReleaseSemaphore", &[handle, 1, 0]), 1);
                assert!(!taken(ctx), "{self:?}: the waiter's");
            }
            What::Mutex => {
                assert_eq!(other(ctx, "ReleaseMutex", &[handle]), 1);
                assert!(!taken(ctx), "{self:?}: the waiter's");
            }
            What::Timer => {
                assert!(set_timer(ctx, handle, 0, 0));
                assert!(set_timer(ctx, handle, 3_600_000, 0));
            }
        }
    }
}

#[test]
fn what_is_signalled_and_taken_back_at_once_ends_the_sleep_of_its_waiter() {
    for ptr in [4, 8] {
        for whose in [Whose::Own, Whose::Shared, Whose::Others] {
            for what in [What::ManualReset, What::AutoReset, What::Semaphore, What::Mutex, What::Timer] {
                for name in WAITS {
                    let (first, again) = on_a_thread("a signalled object", move || {
                        let ctx = sized(ptr);
                        let (theirs, called) = (sized(ptr), format!("settle2632-{}", ctx.shared.borrow().pid));
                        let pids = [ctx.shared.borrow().pid, theirs.shared.borrow().pid];
                        let called = (whose != Whose::Own).then_some(called);
                        // (A mutex is its maker's: the one that lets it go.)
                        let theirs_first = (whose == Whose::Others).then(|| create(&theirs, called.clone(), what.object()));
                        let handle = create(&ctx, called, what.object());
                        let act = move |ctx: &ApiContext| match theirs_first {
                            Some(handle) => what.signalled_and_taken_back(&theirs, handle),
                            None => what.signalled_and_taken_back(ctx, handle),
                        };
                        let first = asleep(&ctx, ptr, (name, &arguments(name, handle)), &[handle], act);
                        let again = other(&ctx, "WaitForSingleObject", &[handle, 0]);
                        pids.into_iter().for_each(ends);
                        (first, again)
                    });
                    let case = format!("{name}, {ptr}-byte pointers, {whose:?}, {what:?}");
                    assert_eq!(first, (0, (1, 0)), "{case}: released, by the one wake");
                    assert_eq!(again, TIMEOUT, "{case}: nothing is left");
                }
            }
        }
    }
}

/// The thread's state goes to a host thread of its own, and is touched
/// (and dropped) only with the process's lock held.
struct Program(ApiContext, Arc<BigLock>);
// SAFETY: see above.
unsafe impl Send for Program {}

impl Program {
    /// Another thread's hold on it.
    fn another(&self) -> Program {
        let _hold = Hold::new(&self.1);
        Program(self.0.clone(), self.1.clone())
    }

    fn call(&self, thread: u32, name: &str, args: &[u32]) -> u32 {
        let _hold = Hold::new(&self.1);
        dispatch(&self.0, &mut OnItsCpu(thread), name, args).expect("a call").value
    }

    fn ends(self) {
        let Program(ctx, lock) = self;
        let _hold = Hold::new(&lock);
        drop(ctx);
    }
}

/// A thread on a CPU of its own.
struct OnItsCpu(u32);

impl GuestMemory for OnItsCpu {
    fn read_bytes(&mut self, _: u32, _: usize) -> Option<Vec<u8>> {
        None
    }
    fn write_bytes(&mut self, _: u32, _: &[u8]) -> Option<()> {
        None
    }
    fn write_u32(&mut self, _: u32, _: u32) -> Option<()> {
        None
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn current_thread(&self) -> u32 {
        self.0
    }
    fn is_worker(&self) -> bool {
        true
    }
    fn others_running(&self) -> bool {
        true
    }
}

/// Three threads wait for a semaphore again and again, with a millisecond
/// at most each time, while two release it, one of them trying to take
/// back what it gave: whatever the waits end by, and in whatever order the
/// threads run, each count given is had once.
#[test]
fn nothing_signalled_is_lost_or_had_twice_as_waits_time_out() {
    const RELEASES: u32 = 400;
    for shared in [false, true] {
        let ctx = sized(8);
        let pid = ctx.shared.borrow().pid;
        let semaphore = create(&ctx, None, Object::Semaphore { count: 0, max: 2 * RELEASES });
        let stop = create(&ctx, None, Object::Event { manual: true, signaled: false });
        if shared {
            assert!(share(&ctx, semaphore));
        }
        let program = Program(ctx, BigLock::new());
        let waiters: Vec<_> = (0..3u32)
            .map(|number| {
                let program = program.another();
                ::std::thread::spawn(move || {
                    let mut had = 0;
                    while program.call(100 + number, "WaitForSingleObject", &[stop, 0]) != 0 {
                        had += u32::from(program.call(100 + number, "WaitForSingleObject", &[semaphore, 1]) == 0);
                    }
                    program.ends();
                    had
                })
            })
            .collect();
        let releasers: Vec<_> = (0..2u32)
            .map(|number| {
                let program = program.another();
                ::std::thread::spawn(move || {
                    let mut had = 0;
                    for _ in 0..RELEASES {
                        assert_eq!(program.call(200 + number, "ReleaseSemaphore", &[semaphore, 1, 0]), 1);
                        if number == 0 {
                            had += u32::from(program.call(200, "WaitForSingleObject", &[semaphore, 0]) == 0);
                        }
                    }
                    program.ends();
                    had
                })
            })
            .collect();
        let mut had: u32 = releasers.into_iter().map(|thread| thread.join().unwrap()).sum();
        assert_eq!(program.call(1, "SetEvent", &[stop]), 1);
        had += waiters.into_iter().map(|thread| thread.join().unwrap()).sum::<u32>();
        while program.call(1, "WaitForSingleObject", &[semaphore, 0]) == 0 {
            had += 1;
        }
        assert_eq!(had, 2 * RELEASES, "shared {shared}");
        program.ends();
        ends(pid);
    }
}
