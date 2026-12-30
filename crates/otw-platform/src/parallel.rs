//! Work split across the processors (#164): `run(parts, job)` calls
//! `job(0)`, `job(1)`, ... `job(parts - 1)`, each once, on the calling
//! thread and on helper threads, and returns when every part is done.
//!
//! The helpers are made once and then wait for work: host threads with
//! `std`, kernel tasks on bare metal (`System::spawn`). Several jobs may
//! be posted at once (from different threads): a helper takes parts of
//! the oldest job that still has parts nobody took, and when that one has
//! none left, of the next. A caller always takes parts of its own job too.
//! (Until #289 a caller that found the helpers on another thread's job did
//! all its parts alone: a 512x512 WebRender draw that came while the
//! desktop copied a frame ran on one processor for its whole length.) A
//! part should be a few milliseconds of work: on bare metal kernel code
//! is not pre-empted, so a helper gives way to other ready tasks (the
//! desktop) between parts.
//!
//! OTW_DRAW_CPUS caps how many processors one job uses (1: the caller
//! alone); it is read once.

use crate::boxed::Box;
use crate::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use super::sync::{Condvar, Mutex};

mod spell;
pub use spell::{Spell, SPELL_US};

/// The most helpers made.
const MOST: usize = 31;

/// A job as the helpers see it: its parts, the next one not taken, and
/// `job` with its lifetime erased (`run` keeps it alive until no helper
/// holds it).
#[derive(Clone, Copy)]
struct Posted {
    job: *const (dyn Fn(usize) + Sync + 'static),
    parts: usize,
    next: *const AtomicUsize,
}

// Only shared while `run` waits for the helpers (see `run`).
unsafe impl Send for Posted {}

impl Posted {
    /// Whether some part is not taken yet.
    fn has_parts(&self) -> bool {
        // Safety: a posted job's counter lives until `run` removes it.
        unsafe { (*self.next).load(Ordering::Relaxed) < self.parts }
    }
}

/// A job posted by a `run` under way.
struct Slot {
    id: u64,
    posted: Posted,
    /// Helpers that hold the job.
    inside: usize,
    /// Parts finished.
    done: usize,
    /// A part panicked on a helper (`std`): `run` panics too.
    panicked: bool,
}

struct State {
    /// The jobs under way, oldest first.
    jobs: Vec<Slot>,
    /// The last job's id.
    last: u64,
    /// Helpers made.
    helpers: usize,
}

static STATE: Mutex<State> = Mutex::new(State { jobs: Vec::new(), last: 0, helpers: 0 });
/// A job was posted.
static POSTED: Condvar = Condvar::new();
/// A helper finished parts or let a job go.
static FINISHED: Condvar = Condvar::new();

/// How many threads (the caller included) one job runs on.
pub fn threads() -> usize {
    static THREADS: AtomicUsize = AtomicUsize::new(0);
    let known = THREADS.load(Ordering::Relaxed);
    if known != 0 {
        return known;
    }
    let cpus = processors();
    let capped = super::env::var("OTW_DRAW_CPUS").ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|&n| n >= 1).map_or(cpus, |n| n.min(cpus));
    let threads = capped.clamp(1, MOST + 1);
    THREADS.store(threads, Ordering::Relaxed);
    threads
}

fn processors() -> usize {
    #[cfg(feature = "std")]
    return ::std::thread::available_parallelism().map_or(1, |n| n.get());
    #[cfg(not(feature = "std"))]
    return super::bare::system().cpu_count().max(1);
}

/// Make a helper thread running `f`; false if the system cannot.
fn spawn(f: Box<dyn FnOnce() + Send + 'static>) -> bool {
    #[cfg(feature = "std")]
    return ::std::thread::Builder::new().name("otw parallel".into()).spawn(f).is_ok();
    #[cfg(not(feature = "std"))]
    return super::bare::system().spawn(f);
}

/// Run `f` on a thread of its own and go on without waiting for it (a
/// check that may take seconds, such as the connectivity probe); false
/// if the system has no thread to give.
pub fn detach(f: Box<dyn FnOnce() + Send + 'static>) -> bool {
    #[cfg(feature = "std")]
    return ::std::thread::Builder::new().name("otw detached".into()).spawn(f).is_ok();
    #[cfg(not(feature = "std"))]
    return super::bare::system().spawn(f);
}

/// Run `job(i)` for every `i` below `parts`, spread over `threads()`
/// threads; returns when all are done, and whether the job was posted to
/// the helpers (false: the caller ran every part itself, for one part,
/// one processor or no helpers).
pub fn run(parts: usize, job: &(dyn Fn(usize) + Sync)) -> bool {
    let threads = threads();
    if parts <= 1 || threads <= 1 {
        (0..parts).for_each(job);
        return false;
    }
    let next = AtomicUsize::new(0);
    let id = {
        let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
        // Helpers: made on first use.
        let wanted = threads - 1;
        while state.helpers < wanted {
            if !spawn(Box::new(helper)) {
                break;
            }
            state.helpers += 1;
        }
        if state.helpers == 0 {
            drop(state);
            (0..parts).for_each(job);
            return false;
        }
        // Safety: the lifetime is erased; `run` does not return until no
        // helper holds the job (`inside` is 0) and it is removed.
        let erased: *const (dyn Fn(usize) + Sync + 'static) = unsafe { core::mem::transmute(job as *const (dyn Fn(usize) + Sync)) };
        state.last += 1;
        let id = state.last;
        state.jobs.push(Slot { id, posted: Posted { job: erased, parts, next: &next }, inside: 0, done: 0, panicked: false });
        id
    };
    // Until the job is removed, helpers may use what lives on this
    // thread's stack (the job, its counter): counted as a lock held, so
    // the kernel neither gives this thread up nor stops it after a wait
    // (#349, #371), which would free its stack under the helpers.
    let shared = SharedStack::new();
    POSTED.notify_all();
    let mut mine = 0;
    take_parts(job, parts, &next, &mut mine);
    let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
    let at = |state: &State| state.jobs.iter().position(|s| s.id == id).expect("a posted job stays until its run removes it");
    let mut i = at(&state);
    state.jobs[i].done += mine;
    while state.jobs[i].done < parts || state.jobs[i].inside > 0 {
        state = FINISHED.wait(state).unwrap_or_else(|p| p.into_inner());
        i = at(&state);
    }
    let slot = state.jobs.remove(i);
    drop(state);
    drop(shared);
    if slot.panicked {
        panic!("a part of a parallel job panicked");
    }
    true
}

/// While it lives, the calling thread counts one lock more (the
/// kernel's per-thread count, `System::note_lock`; on a host
/// `sync::locks_held`): others use something on its stack.
struct SharedStack(());

impl SharedStack {
    fn new() -> Self {
        #[cfg(feature = "std")]
        super::host_sync::note_held(true);
        #[cfg(not(feature = "std"))]
        super::bare::system().note_lock(true);
        Self(())
    }
}

impl Drop for SharedStack {
    fn drop(&mut self) {
        #[cfg(feature = "std")]
        super::host_sync::note_held(false);
        #[cfg(not(feature = "std"))]
        super::bare::system().note_lock(false);
    }
}

/// Take parts of a job until none is left, counting them into `done`
/// (so a panic leaves the parts done before it counted).
fn take_parts(job: &(dyn Fn(usize) + Sync), parts: usize, next: &AtomicUsize, done: &mut usize) {
    loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= parts {
            return;
        }
        job(i);
        *done += 1;
        // Kernel code is not pre-empted on bare metal: let what else is
        // ready (the desktop) have the processor between parts.
        #[cfg(not(feature = "std"))]
        super::bare::system().yield_now();
    }
}

/// A helper: waits for a job with parts nobody took, takes them, and
/// looks again.
fn helper() {
    let _doing = super::doing("parallel");
    loop {
        let (id, posted) = {
            let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
            let found = loop {
                if let Some(slot) = state.jobs.iter_mut().find(|s| s.posted.has_parts()) {
                    slot.inside += 1;
                    break (slot.id, slot.posted);
                }
                state = POSTED.wait(state).unwrap_or_else(|p| p.into_inner());
            };
            found
        };
        // Safety: `run` keeps the job and its counter alive while
        // `inside` counts this helper.
        let (job, next) = unsafe { (&*posted.job, &*posted.next) };
        let mut done = 0;
        #[cfg(feature = "std")]
        let panicked = ::std::panic::catch_unwind(::std::panic::AssertUnwindSafe(|| take_parts(job, posted.parts, next, &mut done))).is_err();
        #[cfg(not(feature = "std"))]
        let panicked = {
            take_parts(job, posted.parts, next, &mut done);
            false
        };
        let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(slot) = state.jobs.iter_mut().find(|s| s.id == id) {
            slot.done += done;
            slot.inside -= 1;
            if panicked {
                slot.panicked = true;
                // The part that panicked counts as done: `run` must not
                // wait for it for ever.
                slot.done += 1;
            }
        }
        drop(state);
        FINISHED.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vec::Vec;
    use core::sync::atomic::AtomicU32;

    #[test]
    fn every_part_runs_once() {
        let counts: Vec<AtomicU32> = (0..100).map(|_| AtomicU32::new(0)).collect();
        run(counts.len(), &|i| {
            counts[i].fetch_add(1, Ordering::Relaxed);
        });
        assert!(counts.iter().all(|c| c.load(Ordering::Relaxed) == 1));
    }

    #[test]
    fn parts_run_on_several_threads_at_once() {
        if threads() < 2 {
            return;
        }
        // Each part waits (a while at most) until another part is running
        // at the same time: only possible on two threads or more. (Other
        // tests' jobs may have the helpers: then this one runs on the
        // caller alone, and is tried again.)
        let mut together = 0;
        for _ in 0..50 {
            let running = AtomicU32::new(0);
            let seen = AtomicU32::new(0);
            run(threads() * 2, &|_| {
                running.fetch_add(1, Ordering::SeqCst);
                let started = ::std::time::Instant::now();
                while started.elapsed() < ::std::time::Duration::from_millis(100) {
                    if running.load(Ordering::SeqCst) > 1 {
                        seen.fetch_add(1, Ordering::SeqCst);
                        break;
                    }
                    ::std::thread::yield_now();
                }
                ::std::thread::sleep(::std::time::Duration::from_millis(2));
                running.fetch_sub(1, Ordering::SeqCst);
            });
            together = seen.load(Ordering::SeqCst);
            if together > 0 {
                break;
            }
            ::std::thread::sleep(::std::time::Duration::from_millis(20));
        }
        assert!(together > 0, "no two parts ran at once");
    }

    #[test]
    fn jobs_from_several_threads_at_once_all_finish() {
        // One job has the helpers at a time; the others run their parts
        // themselves. Every part of every job runs once.
        let handles: Vec<_> = (0..6)
            .map(|_| {
                ::std::thread::spawn(|| {
                    for round in 0..20usize {
                        let counts: Vec<AtomicU32> = (0..(7 + round)).map(|_| AtomicU32::new(0)).collect();
                        run(counts.len(), &|i| {
                            counts[i].fetch_add(1, Ordering::Relaxed);
                        });
                        assert!(counts.iter().all(|c| c.load(Ordering::Relaxed) == 1));
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    }

    #[test]
    fn a_job_returns_only_when_its_parts_are_done() {
        // A part still running on a helper when the caller's are done:
        // `run` waits for it (the job borrows the caller's stack).
        let finished = AtomicU32::new(0);
        run(4, &|i| {
            if i != 0 {
                ::std::thread::sleep(::std::time::Duration::from_millis(30));
            }
            finished.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(finished.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn a_job_posted_while_the_helpers_are_on_another_still_gets_them() {
        // #289: a long job from one thread holds the helpers; a job from a
        // second thread, posted meanwhile, used to run on that thread
        // alone. Now the helpers come over once the first job's parts are
        // all taken, so its parts run on several threads.
        if threads() < 2 {
            return;
        }
        let mut threads_seen = 0;
        for _ in 0..20 {
            let first_started = core::sync::atomic::AtomicBool::new(false);
            let ids = Mutex::new(Vec::new());
            ::std::thread::scope(|scope| {
                scope.spawn(|| {
                    run(threads(), &|_| {
                        first_started.store(true, Ordering::SeqCst);
                        ::std::thread::sleep(::std::time::Duration::from_millis(150));
                    });
                });
                while !first_started.load(Ordering::SeqCst) {
                    ::std::thread::yield_now();
                }
                let shared = run(threads() * 8, &|_| {
                    ids.lock().unwrap().push(::std::thread::current().id());
                    ::std::thread::sleep(::std::time::Duration::from_millis(40));
                });
                assert!(shared, "the job was not posted to the helpers");
            });
            let mut ids = ids.into_inner().unwrap();
            ids.sort_by_key(|id| crate::format!("{id:?}"));
            ids.dedup();
            threads_seen = ids.len();
            if threads_seen > 1 {
                break;
            }
        }
        assert!(threads_seen > 1, "the second job ran on one thread alone");
    }

    #[test]
    fn a_posted_job_counts_as_a_lock_its_caller_holds() {
        // #371: while helpers may use the job on the caller's stack, the
        // caller is not stopped or given up (`kernel::contain`).
        let before = crate::sync::locks_held();
        let caller = ::std::thread::current().id();
        let (on_caller, counted) = (AtomicU32::new(0), AtomicU32::new(0));
        let posted = run(threads().max(2) * 4, &|_| {
            if ::std::thread::current().id() == caller {
                on_caller.fetch_add(1, Ordering::Relaxed);
                if crate::sync::locks_held() > before {
                    counted.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        if posted {
            assert_eq!(counted.load(Ordering::Relaxed), on_caller.load(Ordering::Relaxed), "counted on the caller while its job is posted");
        }
        assert_eq!(crate::sync::locks_held(), before, "and no more once it is done");
    }

    #[test]
    fn one_part_or_none_runs_on_the_caller() {
        let me = ::std::thread::current().id();
        let ran = Mutex::new(Vec::new());
        run(1, &|i| ran.lock().unwrap().push((i, ::std::thread::current().id())));
        run(0, &|_| panic!("no parts"));
        assert_eq!(*ran.lock().unwrap(), [(0, me)]);
    }
}
