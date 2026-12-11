//! Work split across the processors (#164): `run(parts, job)` calls
//! `job(0)`, `job(1)`, ... `job(parts - 1)`, each once, on the calling
//! thread and on helper threads, and returns when every part is done.
//!
//! The helpers are made once and then wait for work: host threads with
//! `std`, kernel tasks on bare metal (`System::spawn`). One job runs on
//! them at a time; a caller that finds them busy (another thread's job)
//! does its parts itself. A part should be a few milliseconds of work: on
//! bare metal kernel code is not pre-empted, so a helper gives way to
//! other ready tasks (the desktop) between parts.
//!
//! OTW_DRAW_CPUS caps how many processors one job uses (1: the caller
//! alone); it is read once.

use alloc::boxed::Box;
use core::sync::atomic::{AtomicUsize, Ordering};

use super::sync::{Condvar, Mutex};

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

struct State {
    posted: Option<Posted>,
    /// Bumped for each job posted (a helper takes each one once).
    generation: u64,
    /// Helpers that hold the posted job.
    inside: usize,
    /// Parts finished.
    done: usize,
    /// A job is running on the helpers.
    busy: bool,
    /// Helpers made.
    helpers: usize,
    /// A part panicked on a helper (`std`): `run` panics too.
    panicked: bool,
}

static STATE: Mutex<State> = Mutex::new(State { posted: None, generation: 0, inside: 0, done: 0, busy: false, helpers: 0, panicked: false });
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

/// Run `job(i)` for every `i` below `parts`, spread over `threads()`
/// threads; returns when all are done, and whether the helpers took
/// part (false: the caller ran every part itself).
pub fn run(parts: usize, job: &(dyn Fn(usize) + Sync)) -> bool {
    let threads = threads();
    if parts <= 1 || threads <= 1 {
        (0..parts).for_each(job);
        return false;
    }
    let next = AtomicUsize::new(0);
    {
        let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
        // Helpers for this job: made on first use.
        let wanted = threads - 1;
        while state.helpers < wanted {
            if !spawn(Box::new(helper)) {
                break;
            }
            state.helpers += 1;
        }
        if state.busy || state.helpers == 0 {
            // Another thread's job has them (or there are none).
            drop(state);
            (0..parts).for_each(job);
            return false;
        }
        // Safety: the lifetime is erased; `run` does not return until no
        // helper holds the job (`inside` is 0 and it is no longer posted).
        let erased: *const (dyn Fn(usize) + Sync + 'static) = unsafe { core::mem::transmute(job as *const (dyn Fn(usize) + Sync)) };
        state.posted = Some(Posted { job: erased, parts, next: &next });
        state.generation += 1;
        state.done = 0;
        state.busy = true;
        state.panicked = false;
    }
    POSTED.notify_all();
    let mut mine = 0;
    take_parts(job, parts, &next, &mut mine);
    let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
    state.done += mine;
    while state.done < parts || state.inside > 0 {
        state = FINISHED.wait(state).unwrap_or_else(|p| p.into_inner());
    }
    state.posted = None;
    state.busy = false;
    let panicked = core::mem::take(&mut state.panicked);
    drop(state);
    if panicked {
        panic!("a part of a parallel job panicked");
    }
    true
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

/// A helper: waits for a job, takes parts of it, and waits again.
fn helper() {
    let _doing = super::doing("parallel");
    let mut seen = 0u64;
    loop {
        let posted = {
            let mut state = STATE.lock().unwrap_or_else(|p| p.into_inner());
            while state.posted.is_none() || state.generation == seen {
                state = POSTED.wait(state).unwrap_or_else(|p| p.into_inner());
            }
            seen = state.generation;
            state.inside += 1;
            state.posted.unwrap()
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
        state.done += done;
        state.inside -= 1;
        if panicked {
            state.panicked = true;
            // The part that panicked counts as done: `run` must not wait
            // for it for ever.
            state.done += 1;
        }
        drop(state);
        FINISHED.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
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
    fn one_part_or_none_runs_on_the_caller() {
        let me = ::std::thread::current().id();
        let ran = Mutex::new(Vec::new());
        run(1, &|i| ran.lock().unwrap().push((i, ::std::thread::current().id())));
        run(0, &|_| panic!("no parts"));
        assert_eq!(*ran.lock().unwrap(), [(0, me)]);
    }
}
