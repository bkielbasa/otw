//! The subsystem lock of a process whose threads run on several host
//! threads at once.
//!
//! Guest code runs without it; everything else — system calls, faults,
//! the subsystem's state — runs with it, so the subsystem itself stays
//! single-threaded. A host thread takes it on entering the system from
//! guest code and gives it up when it returns to guest code, when it runs
//! guest code on the subsystem's behalf (a callback), and while it sleeps.
//!
//! It is re-entrant: a host thread counts its holds. Each host thread
//! knows the innermost process lock it holds (a program started inside
//! another's call runs on its parent's host thread with a lock of its own).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    cell::RefCell,
    sync::{Arc, Condvar, Mutex},
    thread::ThreadId,
};

#[derive(Default)]
struct Owner {
    thread: Option<ThreadId>,
    depth: usize,
    /// When the owner took it (OTW_TRACE_LOCK).
    since: Option<std::time::Instant>,
    /// The owner's name (OTW_TRACE_LOCK).
    name: String,
    /// Threads waiting for it (a release wakes one only then).
    waiting: usize,
    /// Of those, the ones that go first (`acquire_urgent`: the desktop,
    /// which the user waits on): while one waits, no other thread takes
    /// the lock, however often the program's own threads come back for it.
    urgent: usize,
}

#[derive(Default)]
pub struct BigLock {
    owner: Mutex<Owner>,
    free: Condvar,
    /// Whether some thread holds it (what spinning threads look at,
    /// without taking `owner`).
    busy: std::sync::atomic::AtomicBool,
    /// What tells whether the process's state is in use (it must not be
    /// when the lock is given up): a function and its argument.
    in_use: std::sync::OnceLock<(fn(usize) -> bool, usize)>,
    /// What the holder is doing (a `&'static str`'s address, 0: not
    /// said), for OTW_TRACE_LONG_WAITS.
    doing: std::sync::atomic::AtomicUsize,
    /// Where the holder took it (a `&'static Location`'s address).
    taken_at: std::sync::atomic::AtomicUsize,
}

/// OTW_TRACE_LONG_WAITS: log waits at least this many milliseconds long.
pub fn long_wait_threshold() -> Option<u64> {
    static THRESHOLD: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *THRESHOLD.get_or_init(|| std::env::var("OTW_TRACE_LONG_WAITS").ok().and_then(|v| v.parse().ok()))
}

fn trace_lock() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_TRACE_LOCK").is_some())
}

thread_local! {
    /// Time holding the lock: total, longest since the last report, last
    /// report.
    static HELD: RefCell<(std::time::Duration, std::time::Duration, std::time::Instant)> = RefCell::new((std::time::Duration::ZERO, std::time::Duration::ZERO, std::time::Instant::now()));
    /// Contended acquisitions: count, total wait, last report.
    static WAITED: RefCell<(u64, std::time::Duration, std::time::Instant)> = RefCell::new((0, std::time::Duration::ZERO, std::time::Instant::now()));
    /// The processes this host thread is in the system for (entered with
    /// a `Hold`), innermost last: the one whose waits give up its lock.
    static ACTIVE: RefCell<Vec<Arc<BigLock>>> = const { RefCell::new(Vec::new()) };
}

impl BigLock {
    pub fn new() -> Arc<Self> {
        let lock = Arc::new(Self::default());
        if std::env::var_os("OTW_TRACE_LOCK").is_some() {
            static LOCKS: Mutex<Vec<std::sync::Weak<BigLock>>> = Mutex::new(Vec::new());
            static WATCH: std::sync::Once = std::sync::Once::new();
            LOCKS.lock().unwrap_or_else(|p| p.into_inner()).push(Arc::downgrade(&lock));
            WATCH.call_once(|| {
                std::thread::spawn(|| loop {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    for lock in LOCKS.lock().unwrap_or_else(|p| p.into_inner()).iter().filter_map(std::sync::Weak::upgrade) {
                        let owner = lock.owner.lock().unwrap_or_else(|p| p.into_inner());
                        eprintln!("[lock] {:p}: held by {:?} ({}) depth {}", Arc::as_ptr(&lock), owner.thread, owner.name, owner.depth);
                    }
                });
            });
        }
        lock
    }

    /// Take the lock (again, if this host thread holds it).
    #[track_caller]
    pub fn acquire(self: &Arc<Self>) {
        self.acquire_as(false);
    }

    /// Take the lock before any thread that is not urgent itself: for the
    /// desktop, which must not wait behind a busy program's threads (they
    /// take the lock again and again; one waking up to take it would find
    /// it taken once more, for seconds).
    #[track_caller]
    pub fn acquire_urgent(self: &Arc<Self>) {
        self.acquire_as(true);
    }

    #[track_caller]
    fn acquire_as(self: &Arc<Self>, urgent: bool) {
        let me = std::thread::current().id();
        // Briefly spin before sleeping: the lock is held for short spells
        // (a system call), and waking a sleeper costs more.
        for _ in 0..100 {
            if !self.busy.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            std::hint::spin_loop();
        }
        let mut owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
        // Taken by another thread, or left for an urgent one (a thread
        // holding it already takes it again in any case).
        let blocked = |owner: &Owner| match owner.thread {
            Some(t) => t != me,
            None => !urgent && owner.urgent > 0,
        };
        if blocked(&owner) {
            let started = std::time::Instant::now();
            let holder = self.doing.load(std::sync::atomic::Ordering::Relaxed);
            let taken_at = self.taken_at.load(std::sync::atomic::Ordering::Relaxed);
            owner.waiting += 1;
            owner.urgent += usize::from(urgent);
            while blocked(&owner) {
                owner = self.free.wait(owner).unwrap_or_else(|p| p.into_inner());
            }
            owner.waiting -= 1;
            owner.urgent -= usize::from(urgent);
            if let Some(threshold) = long_wait_threshold() {
                let ms = started.elapsed().as_millis() as u64;
                if ms >= threshold {
                    let what = if holder == 0 { "?" } else { unsafe { *(holder as *const &'static str) } };
                    let at = if taken_at == 0 { None } else { Some(unsafe { &*(taken_at as *const core::panic::Location<'static>) }) };
                    eprintln!("[lock] {:?} {:p}: a thread waited {ms} ms for it, held by one that took it at {at:?} (in {what})", std::time::Instant::now(), Arc::as_ptr(self));
                }
            }
            if trace_lock() {
                WAITED.with(|w| {
                    let mut w = w.borrow_mut();
                    w.0 += 1;
                    w.1 += started.elapsed();
                    if w.2.elapsed() >= std::time::Duration::from_secs(10) {
                        eprintln!("[lock] {}: waited {} times, {:.2?} in all", std::thread::current().name().unwrap_or("?"), w.0, w.1);
                        w.2 = std::time::Instant::now();
                    }
                });
            }
        }
        if owner.thread.is_none() && std::env::var_os("OTW_TRACE_LOCK").is_some() {
            owner.name = std::thread::current().name().unwrap_or("?").to_string();
        }
        if owner.thread.is_none() && trace_lock() {
            owner.since = Some(std::time::Instant::now());
        }
        if owner.thread.is_none() && long_wait_threshold().is_some() {
            let at: &'static core::panic::Location<'static> = core::panic::Location::caller();
            self.taken_at.store(at as *const _ as usize, std::sync::atomic::Ordering::Relaxed);
            self.doing.store(0, std::sync::atomic::Ordering::Relaxed);
        }
        owner.thread = Some(me);
        self.busy.store(true, std::sync::atomic::Ordering::Relaxed);
        owner.depth += 1;
    }

    /// Give up one hold.
    pub fn release(self: &Arc<Self>) {
        let mut owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
        if owner.thread != Some(std::thread::current().id()) || owner.depth == 0 {
            return;
        }
        owner.depth -= 1;
        if owner.depth == 0 {
            owner.thread = None;
            self.busy.store(false, std::sync::atomic::Ordering::Relaxed);
            if let Some(since) = owner.since.take() {
                let held = since.elapsed();
                HELD.with(|h| {
                    let mut h = h.borrow_mut();
                    h.0 += held;
                    h.1 = h.1.max(held);
                    if h.2.elapsed() >= std::time::Duration::from_secs(10) {
                        eprintln!("[lock] {}: held {:.2?} in all, longest {:.2?}", std::thread::current().name().unwrap_or("?"), h.0, h.1);
                        h.2 = std::time::Instant::now();
                        h.1 = std::time::Duration::ZERO;
                    }
                });
            }
            if owner.urgent > 0 {
                // The one woken must be the urgent one.
                self.free.notify_all();
            } else if owner.waiting > 0 {
                self.free.notify_one();
            }
        }
    }

    /// Whether this host thread holds it (what everything touching the
    /// process's state — not thread-safe — must check first).
    pub fn held(&self) -> bool {
        let owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
        owner.thread == Some(std::thread::current().id()) && owner.depth > 0
    }

    /// Say what the holder does now (`name` must live for good: a
    /// `&'static &'static str`), for the long-wait log.
    pub fn note_doing(&self, name: &'static &'static str) {
        self.doing.store(name as *const &'static str as usize, std::sync::atomic::Ordering::Relaxed);
    }

    /// Name a check that the process's state is not in use, made whenever
    /// the lock is given up (a use then races with other threads').
    pub fn set_in_use_check(&self, check: fn(usize) -> bool, argument: usize) {
        let _ = self.in_use.set((check, argument));
    }

    #[track_caller]
    fn check_not_in_use(&self) {
        if let Some(&(check, argument)) = self.in_use.get() {
            if check(argument) {
                let at = core::panic::Location::caller();
                static SEEN: Mutex<Vec<(&'static str, u32)>> = Mutex::new(Vec::new());
                let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
                if !seen.contains(&(at.file(), at.line())) {
                    seen.push((at.file(), at.line()));
                    eprintln!("[lock] given up at {at} while the process state is in use");
                }
            }
        }
    }

    /// Give up every hold this host thread has; returns how many, for
    /// `reacquire`.
    #[track_caller]
    pub fn release_all(self: &Arc<Self>) -> usize {
        self.check_not_in_use();
        self.release_all_unchecked()
    }

    fn release_all_unchecked(self: &Arc<Self>) -> usize {
        let depth = {
            let owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
            if owner.thread != Some(std::thread::current().id()) {
                return 0;
            }
            owner.depth
        };
        for _ in 0..depth {
            self.release();
        }
        depth
    }

    /// Take the lock again as many times as `release_all` gave it up.
    #[track_caller]
    pub fn reacquire(self: &Arc<Self>, depth: usize) {
        for _ in 0..depth {
            self.acquire();
        }
    }
}

/// Run `f` without the lock of the process this host thread is in the
/// system for (sleeping, waiting for another thread or process).
#[track_caller]
pub fn unlocked<R>(f: impl FnOnce() -> R) -> R {
    let lock = ACTIVE.with(|active| active.borrow().last().cloned());
    match lock {
        Some(lock) => {
            lock.check_not_in_use();
            let depth = lock.release_all_unchecked();
            let result = f();
            let _doing = std::doing("lock: again");
            lock.reacquire(depth);
            result
        }
        None => f(),
    }
}

/// Holds a lock for a scope.
pub struct Hold(Arc<BigLock>);

impl Hold {
    /// Take the lock and be in the system for its process.
    #[track_caller]
    pub fn new(lock: &Arc<BigLock>) -> Self {
        lock.acquire();
        ACTIVE.with(|active| active.borrow_mut().push(lock.clone()));
        Self(lock.clone())
    }

    /// Take the lock ahead of the process's own threads
    /// (`BigLock::acquire_urgent`): the desktop looking at a program.
    #[track_caller]
    pub fn urgent(lock: &Arc<BigLock>) -> Self {
        lock.acquire_urgent();
        ACTIVE.with(|active| active.borrow_mut().push(lock.clone()));
        Self(lock.clone())
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        ACTIVE.with(|active| {
            let mut active = active.borrow_mut();
            if let Some(index) = active.iter().rposition(|l| Arc::ptr_eq(l, &self.0)) {
                active.remove(index);
            }
        });
        self.0.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_only_by_the_thread_that_took_it() {
        let lock = BigLock::new();
        assert!(!lock.held());
        lock.acquire();
        assert!(lock.held());
        let other = lock.clone();
        assert!(!std::thread::spawn(move || other.held()).join().unwrap());
        lock.release();
        assert!(!lock.held());
    }

    #[test]
    fn not_held_while_program_code_runs() {
        // Program code runs between `release_all` and `reacquire`: the
        // process's state may not be looked at there (another thread of
        // the process may be using it), and `held` says so.
        let lock = BigLock::new();
        lock.acquire();
        lock.acquire();
        let depth = lock.release_all();
        assert_eq!(depth, 2);
        assert!(!lock.held());
        lock.reacquire(depth);
        assert!(lock.held());
        lock.release();
        assert!(lock.held());
        lock.release();
        assert!(!lock.held());
    }

    /// Wait (a while at most) until the lock's state is as `f` says.
    fn until(lock: &BigLock, f: impl Fn(&Owner) -> bool) {
        let started = std::time::Instant::now();
        while !f(&lock.owner.lock().unwrap()) {
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "the lock never got there");
            std::thread::yield_now();
        }
    }

    #[test]
    fn an_urgent_thread_goes_before_threads_coming_back_for_the_lock() {
        // The desktop waits for a program's lock while the program's
        // threads keep taking it: when it is given up, the desktop gets it,
        // not the next of the program's threads (which used to take it
        // first, over and over, leaving the desktop waiting for seconds).
        let lock = BigLock::new();
        let order = Arc::new(Mutex::new(Vec::new()));
        lock.acquire();
        let urgent = {
            let (lock, order) = (lock.clone(), order.clone());
            std::thread::spawn(move || {
                lock.acquire_urgent();
                order.lock().unwrap().push("desktop");
                lock.release();
            })
        };
        until(&lock, |o| o.urgent == 1);
        let program = {
            let (lock, order) = (lock.clone(), order.clone());
            std::thread::spawn(move || {
                lock.acquire();
                order.lock().unwrap().push("program");
                lock.release();
            })
        };
        until(&lock, |o| o.waiting == 2);
        lock.release();
        urgent.join().unwrap();
        program.join().unwrap();
        assert_eq!(*order.lock().unwrap(), ["desktop", "program"]);
    }

    #[test]
    fn a_free_lock_is_left_to_a_waiting_urgent_thread() {
        // Between the release and the urgent thread waking up, the lock
        // is free: a thread of the program arriving then must not take it.
        let lock = BigLock::new();
        lock.owner.lock().unwrap().urgent = 1;
        let other = lock.clone();
        let taken = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let thread = {
            let taken = taken.clone();
            std::thread::spawn(move || {
                other.acquire();
                taken.store(true, std::sync::atomic::Ordering::SeqCst);
                other.release();
            })
        };
        until(&lock, |o| o.waiting == 1);
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!taken.load(std::sync::atomic::Ordering::SeqCst), "took a lock an urgent thread waits for");
        // The urgent thread has had it: the others go on.
        lock.owner.lock().unwrap().urgent = 0;
        lock.free.notify_all();
        thread.join().unwrap();
        assert!(taken.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn an_urgent_thread_takes_a_lock_it_holds_again() {
        let lock = BigLock::new();
        let hold = Hold::urgent(&lock);
        lock.acquire_urgent();
        lock.acquire();
        assert_eq!(lock.owner.lock().unwrap().depth, 3);
        lock.release();
        lock.release();
        drop(hold);
        assert!(!lock.held());
    }

    #[test]
    fn another_thread_enters_while_one_runs_program_code() {
        // One thread's program code runs; another takes the lock meanwhile
        // and the first, coming back, waits for it before going on.
        let lock = BigLock::new();
        let hold = Hold::new(&lock);
        let depth = lock.release_all();
        let other = lock.clone();
        let (taken_tx, taken_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let thread = std::thread::spawn(move || {
            other.acquire();
            taken_tx.send(()).unwrap();
            go_rx.recv().unwrap();
            other.release();
        });
        taken_rx.recv().unwrap();
        assert!(!lock.held());
        go_tx.send(()).unwrap();
        lock.reacquire(depth);
        assert!(lock.held());
        thread.join().unwrap();
        drop(hold);
        assert!(!lock.held());
    }
}
