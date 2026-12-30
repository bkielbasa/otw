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

pub mod after;
#[cfg(test)]
mod beaten_tests;

/// With `OTW_TRACE_BLOCKS=1` (`platform::blocks`, #2318): what the
/// processes' locks went through, each counted at its line here. The
/// sleeps for a lock and the wakes of its releases are counted by the
/// library's conditions, at the place that asked for the lock.
mod noted {
    #[allow(unused_imports)]
    use crate::platform as std;

    /// A thread took a lock nobody held.
    pub(super) fn taken() {
        std::blocks::note();
    }
    /// A thread found a lock held by another and spun for it.
    pub(super) fn found_held() {
        std::blocks::note();
    }
    /// A thread went to sleep for a lock (once per wait for it).
    pub(super) fn queued() {
        std::blocks::note();
    }
    /// A thread a release woke found the lock taken again.
    pub(super) fn beaten() {
        std::blocks::note();
    }
    /// A release gave the lock to a waiter (urgent, or starving).
    pub(super) fn handed() {
        std::blocks::note();
    }
}

/// How long a thread may wait for the lock while others keep taking it
/// before it is handed the lock (see [`Owner::handoff`]).
const STARVING: std::time::Duration = std::time::Duration::from_millis(2);

/// How long a thread spins for the lock, while another holds it, before
/// it goes to sleep for it.
const SPIN: std::time::Duration = std::time::Duration::from_micros(40);

/// A thread waiting for the lock.
struct Waiter {
    thread: ThreadId,
    urgent: bool,
    /// When it began to wait.
    since: std::time::Instant,
    /// What wakes it (each its own: a release wakes the one it means to).
    wake: Arc<Condvar>,
    /// Whether a release woke it (since it last looked).
    notified: bool,
    /// Whether it sleeps (on `wake`). One that does not (woken, it spins
    /// for the lock, or is on its way to sleep) looks at the lock under
    /// its mutex before it sleeps: a release has no need to wake it, and
    /// did 620,000 times a minute with idle Firefox (#2318).
    asleep: bool,
}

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
    /// The waiting threads, in the order they came.
    queue: std::collections::VecDeque<Waiter>,
    /// The thread the lock was given to on its release (it has yet to wake
    /// up and take it): no other takes it meanwhile. A release hands it to
    /// an urgent thread, or to the thread that has waited longest once that
    /// one has waited [`STARVING`]: otherwise a thread coming back for it
    /// takes it first, again and again, while the woken one is still on
    /// its way, and with a hundred threads of Firefox doing so its main
    /// thread waited seconds for the lock (keys and messages piled up: #79).
    handoff: Option<ThreadId>,
    /// When the holder took it (for the profiler).
    held_since: Option<std::time::Instant>,
    /// Holds by what the holder did (`BigLock::note_doing`; 0: not said):
    /// how many and how long in all, in microseconds ([`PROFILING`]).
    holds: std::collections::BTreeMap<usize, (u64, u64)>,
    /// The threads the holder woke that take this lock back when they
    /// wake: woken at its release (`after`).
    kept: Vec<Arc<dyn after::Wake>>,
}

/// What an urgent hold (the desktop looking at a program) is named in
/// the profiler's holds.
static URGENT: &str = "(the desktop)";

/// Whether locks keep the profiler's counts (`BigLock::take_stats`,
/// `take_holds`; the bare-metal kernel's OTW_PROFILE): what took a
/// process's lock, how long it was held and how its waiters fared.
pub static PROFILING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A number telling this host thread from the others alive (never 0):
/// the address of a thread-local.
fn thread_tag() -> usize {
    thread_local! {
        static TAG: u8 = const { 0 };
    }
    TAG.with(|t| t as *const u8 as usize)
}

fn profiling() -> bool {
    PROFILING.load(std::sync::atomic::Ordering::Relaxed)
}

impl Owner {
    /// Whether `me` must wait (`urgent`: as an urgent thread).
    fn blocked(&self, me: ThreadId, urgent: bool) -> bool {
        match (self.thread, self.handoff) {
            (Some(t), _) => t != me,
            (None, Some(t)) => t != me,
            (None, None) => !urgent && self.urgent > 0,
        }
    }

    /// The lock was given up: hand it to the waiter that must have it next
    /// (an urgent one, or one that has waited too long), or wake the one
    /// that has waited longest to try for it. Returns what wakes it.
    fn next(&mut self) -> Option<Arc<Condvar>> {
        let index = self.queue.iter().position(|w| w.urgent).or((!self.queue.is_empty()).then_some(0))?;
        let waiter = &mut self.queue[index];
        if waiter.urgent || waiter.since.elapsed() >= STARVING {
            self.handoff = Some(waiter.thread);
            noted::handed();
        }
        if !waiter.asleep {
            return None;
        }
        waiter.notified = true;
        Some(waiter.wake.clone())
    }
}

/// How long threads waited for a process's lock, for the profiler: waits,
/// the sum and the longest in microseconds, waits over 1 ms, over 5 ms
/// and over 20 ms (as `kobj::PIPE_WAITS`).
pub static LOCK_WAITS: [std::sync::atomic::AtomicU64; 6] = [const { std::sync::atomic::AtomicU64::new(0) }; 6];

fn note_lock_wait(waited: std::time::Duration) {
    use std::sync::atomic::Ordering::Relaxed;
    let us = waited.as_micros() as u64;
    LOCK_WAITS[0].fetch_add(1, Relaxed);
    LOCK_WAITS[1].fetch_add(us, Relaxed);
    LOCK_WAITS[2].fetch_max(us, Relaxed);
    for (index, limit) in [(3, 1_000), (4, 5_000), (5, 20_000)] {
        if us > limit {
            LOCK_WAITS[index].fetch_add(1, Relaxed);
        }
    }
}

#[derive(Default)]
pub struct BigLock {
    owner: Mutex<Owner>,
    /// Whether some thread holds it (what spinning threads look at,
    /// without taking `owner`).
    busy: std::sync::atomic::AtomicBool,
    /// The holder's [`thread_tag`] (0: none): a thread taking the lock
    /// again sees it holds it, without spinning for itself.
    holder: std::sync::atomic::AtomicUsize,
    /// What tells whether the process's state is in use (it must not be
    /// when the lock is given up): a function and its argument.
    in_use: std::sync::OnceLock<(fn(usize) -> bool, usize)>,
    /// What reads and puts back the process's state of the call a thread
    /// is in ([`CallState`]): two functions and their argument.
    call_state: std::sync::OnceLock<(fn(usize) -> Option<CallState>, fn(usize, CallState), usize)>,
    /// What the holder is doing (a `&'static str`'s address, 0: not
    /// said), for OTW_TRACE_LONG_WAITS.
    doing: std::sync::atomic::AtomicUsize,
    /// Where the holder took it (a `&'static Location`'s address).
    taken_at: std::sync::atomic::AtomicUsize,
    /// How many times a thread went to sleep for it (the rest of the
    /// contended acquisitions spun).
    slept: std::sync::atomic::AtomicU64,
    /// For the profiler (see [`LockStats`]).
    stats: [std::sync::atomic::AtomicU64; 6],
    /// The thread holding it was abandoned in the middle of a call (the
    /// bare-metal kernel, a block made for the program that could not be
    /// had: #349): the process's state is no one's to look at again, and
    /// the lock is never given up.
    abandoned: std::sync::atomic::AtomicBool,
    /// How many holds began (a thread took it while no one held it): two
    /// looks that find it busy with the same count found one hold, however
    /// far apart they were (#2026).
    begun: std::sync::atomic::AtomicU64,
    /// How long a thread spins for it, in microseconds, if not [`SPIN`]
    /// (0): a test spins for as long as the holder takes, so that what it
    /// checks does not hang on how busy the host is (#470).
    #[cfg(test)]
    spin_us: std::sync::atomic::AtomicU64,
    /// How many times a thread began to spin for it.
    #[cfg(test)]
    spun: std::sync::atomic::AtomicU64,
}

/// What a thread of a process does on finding the process's lock
/// abandoned ([`BigLock::abandon`]): set by the kernel, which ends the
/// thread there and never comes back. Unset, the thread panics.
static ON_ABANDONED: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Name what a thread does that finds its process's lock abandoned (the
/// function must not return).
pub fn set_on_abandoned(stop: fn()) {
    let _ = ON_ABANDONED.set(stop);
}

/// The calling thread, a thread of a process whose lock was abandoned,
/// goes no further.
fn stop_abandoned() -> ! {
    if let Some(stop) = ON_ABANDONED.get() {
        stop();
    }
    panic!("the lock of a process whose thread was abandoned");
}

/// What a process's lock went through, for the profiler.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LockStats {
    /// Times a thread took it (not counting holds of a thread that held
    /// it already).
    pub taken: u64,
    /// Microseconds it was held, all holds together.
    pub held_us: u64,
    /// Times a thread found it held and waited (spinning, or asleep).
    pub contended: u64,
    /// Microseconds those waited, all together.
    pub waited_us: u64,
    /// Times a thread went to sleep for it.
    pub slept: u64,
    /// Times a release woke a sleeping thread and that thread found it
    /// taken again (by a thread that had not slept for it).
    pub beaten: u64,
}

const TAKEN: usize = 0;
const HELD_US: usize = 1;
const CONTENDED: usize = 2;
const WAITED_US: usize = 3;
const SLEPT: usize = 4;
const BEATEN: usize = 5;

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
    /// a `Hold`), innermost last: the one whose waits give up its lock;
    /// with whether it was taken urgently (the desktop looking at a
    /// program, which slow work never gives up: see [`released`]).
    static ACTIVE: RefCell<Vec<(Arc<BigLock>, bool)>> = const { RefCell::new(Vec::new()) };
    /// The call states this host thread saved on giving locks up
    /// (`release_all`), innermost last, with the lock each is for and what
    /// its holder was doing (`BigLock::note_doing`).
    static KEPT: RefCell<Vec<(usize, Option<CallState>, usize)>> = const { RefCell::new(Vec::new()) };
    /// OTW_TRACE_LONG_WAITS: this thread's last long wait for a lock, told
    /// once it gives the lock up.
    static LONG_WAIT: RefCell<Option<String>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// For each last hold this thread gave back of a lock that can tell:
    /// whether the process's state was in use then.
    static GIVEN_BACK: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) };
}

/// What this thread's last holds found when they went (see
/// `BigLock::check_given_back`), since the last time asked.
#[cfg(test)]
pub fn take_given_back() -> Vec<bool> {
    GIVEN_BACK.with(|g| std::mem::take(&mut *g.borrow_mut()))
}

/// What a process keeps about the call a thread is in, though it is the
/// thread's own (its last error, which thread it is, whether in a system
/// service; the subsystem says what it is: `set_call_state`). While the
/// thread has given the lock up (it waits, sleeps, or runs program code —
/// a callback — in the middle of the call), another thread's call sets it
/// to its own; the thread gets its own back with the lock (#103). The
/// fourth word is the subsystem's ticket for what does not fit in words:
/// a 64-bit program's whole arguments (#2874).
pub type CallState = [u32; 4];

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
        if !self.acquire_as(false) {
            stop_abandoned();
        }
    }

    /// Take the lock before any thread that is not urgent itself: for the
    /// desktop, which must not wait behind a busy program's threads (they
    /// take the lock again and again; one waking up to take it would find
    /// it taken once more, for seconds).
    #[track_caller]
    pub fn acquire_urgent(self: &Arc<Self>) {
        if !self.acquire_as(true) {
            stop_abandoned();
        }
    }

    /// Give the process up for good (#349): its thread holding the lock
    /// was abandoned in the middle of a call, so the process's state may
    /// be half-updated and borrowed for ever. No one takes the lock again:
    /// the threads waiting for it are woken, and they and any thread that
    /// comes for it later find it abandoned (a thread of the process goes
    /// no further, [`set_on_abandoned`]; the desktop, looking with
    /// [`Hold::look`], gets nothing and leaves the program alone).
    pub fn abandon(&self) {
        self.abandoned.store(true, std::sync::atomic::Ordering::SeqCst);
        let owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
        for waiter in &owner.queue {
            waiter.wake.notify_one();
        }
    }

    /// Whether the process was given up ([`BigLock::abandon`]).
    pub fn abandoned(&self) -> bool {
        self.abandoned.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How long a thread finding it held spins before it sleeps.
    fn spin_limit(&self) -> std::time::Duration {
        #[cfg(test)]
        {
            let us = self.spin_us.load(std::sync::atomic::Ordering::Relaxed);
            if us != 0 {
                return std::time::Duration::from_micros(us);
            }
        }
        SPIN
    }

    /// Spin while a thread holds the lock, for the spin limit at most (or
    /// `left`, if less).
    fn spin(&self, left: Option<std::time::Duration>) {
        let limit = left.map_or(self.spin_limit(), |left| left.min(self.spin_limit()));
        let started = std::time::Instant::now();
        #[cfg(test)]
        self.spun.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut spins = 0u32;
        while self.busy.load(std::sync::atomic::Ordering::Relaxed) && !self.abandoned() {
            std::hint::spin_loop();
            spins += 1;
            if spins % 64 == 0 && started.elapsed() >= limit {
                break;
            }
        }
    }

    /// Take the lock; false (not taken) if it was abandoned.
    #[track_caller]
    fn acquire_as(self: &Arc<Self>, urgent: bool) -> bool {
        matches!(self.acquire_within(urgent, None), Within::Taken)
    }

    /// Take the lock, waiting at most `limit` for it (None: for as long as
    /// it takes; zero: only if that needs no wait).
    #[track_caller]
    fn acquire_within(self: &Arc<Self>, urgent: bool, limit: Option<std::time::Duration>) -> Within {
        if self.abandoned() {
            return Within::Gone;
        }
        let me = std::thread::current().id();
        // Spin a while before sleeping: the lock is held for short spells
        // (a system call, tens of microseconds), and a thread that went to
        // sleep for it costs far more to wake (on the bare-metal kernel
        // ~150-280 us a hand-off, most of Firefox's waits: #102).
        // (A thread holding it already takes it again at once: it spun for
        // itself, 40 us a nested hold, counted as a contended wait.)
        let contended = self.busy.load(std::sync::atomic::Ordering::Relaxed) && self.holder.load(std::sync::atomic::Ordering::Relaxed) != thread_tag();
        let started = contended.then(std::time::Instant::now);
        if contended {
            noted::found_held();
        }
        if let Some(started) = started.filter(|_| limit != Some(std::time::Duration::ZERO)) {
            let limit = limit.map_or(self.spin_limit(), |limit| limit.min(self.spin_limit()));
            #[cfg(test)]
            self.spun.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut spins = 0u32;
            while self.busy.load(std::sync::atomic::Ordering::Relaxed) && !self.abandoned() {
                std::hint::spin_loop();
                spins += 1;
                if spins % 64 == 0 && started.elapsed() >= limit {
                    break;
                }
            }
        }
        let mut long_wait = None;
        let mut owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
        // Taken by another thread, given to one, or left for an urgent one
        // (a thread holding it already takes it again in any case).
        if !owner.blocked(me, urgent) {
            if let Some(started) = started {
                self.note_wait(started.elapsed());
            }
        } else if limit == Some(std::time::Duration::ZERO) {
            return Within::Busy;
        } else {
            let started = started.unwrap_or_else(std::time::Instant::now);
            let holder = self.doing.load(std::sync::atomic::Ordering::Relaxed);
            let taken_at = self.taken_at.load(std::sync::atomic::Ordering::Relaxed);
            self.slept.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            noted::queued();
            let wake = Arc::new(Condvar::new());
            owner.queue.push_back(Waiter { thread: me, urgent, since: started, wake: wake.clone(), notified: false, asleep: false });
            owner.waiting += 1;
            owner.urgent += usize::from(urgent);
            let mut timed_out = false;
            while owner.blocked(me, urgent) {
                if self.abandoned() {
                    break;
                }
                if profiling() {
                    self.stats[SLEPT].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                if let Some(waiter) = owner.queue.iter_mut().find(|w| w.thread == me) {
                    waiter.asleep = true;
                }
                owner = match limit {
                    None => wake.wait(owner).unwrap_or_else(|p| p.into_inner()),
                    Some(limit) => {
                        let left = limit.saturating_sub(started.elapsed());
                        if left.is_zero() {
                            timed_out = true;
                            break;
                        }
                        wake.wait_timeout(owner, left).unwrap_or_else(|p| p.into_inner()).0
                    }
                };
                let notified = owner.queue.iter_mut().find(|w| w.thread == me).is_some_and(|w| {
                    w.asleep = false;
                    std::mem::take(&mut w.notified)
                });
                if notified && owner.blocked(me, urgent) {
                    noted::beaten();
                    if profiling() {
                        self.stats[BEATEN].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    // Woken for a free lock, it found it taken again by a
                    // thread that was running (one coming back for it
                    // gets there first). That hold is as short as any:
                    // spin for its end as a thread that just came does,
                    // rather than sleep to be woken, and beaten, again.
                    // Idle Firefox's threads slept 3.3 times for every
                    // wait for their lock, 850,000 sleeps a minute (#2318).
                    // (A release meanwhile wakes this thread, first in
                    // the queue, in vain: it looks under the mutex before
                    // it sleeps, and whoever holds the lock then wakes it.)
                    if owner.thread.is_some() {
                        drop(owner);
                        let left = limit.map(|limit| limit.saturating_sub(started.elapsed()));
                        self.spin(left);
                        owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
                    }
                }
            }
            if let Some(index) = owner.queue.iter().position(|w| w.thread == me) {
                owner.queue.remove(index);
            }
            if owner.handoff == Some(me) {
                owner.handoff = None;
            }
            owner.waiting -= 1;
            owner.urgent -= usize::from(urgent);
            if self.abandoned() {
                return Within::Gone;
            }
            if timed_out {
                // Not taken after all. An urgent waiter kept the others
                // off a free lock (`Owner::blocked`), and a release may
                // have woken this one rather than another: the next one
                // tries.
                if owner.thread.is_none() && owner.handoff.is_none() {
                    if let Some(wake) = owner.next() {
                        wake.notify_one();
                    }
                }
                return Within::Busy;
            }
            self.note_wait(started.elapsed());
            if let Some(threshold) = long_wait_threshold() {
                let ms = started.elapsed().as_millis() as u64;
                if ms >= threshold {
                    let what = if holder == 0 { "?" } else { unsafe { *(holder as *const &'static str) } };
                    let at = if taken_at == 0 { None } else { Some(unsafe { &*(taken_at as *const core::panic::Location<'static>) }) };
                    long_wait = Some(format!("[lock] {:?} {:p}: a thread waited {ms} ms for it, held by one that took it at {at:?} (in {what})", std::time::Instant::now(), Arc::as_ptr(self)));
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
        if self.abandoned() {
            return Within::Gone;
        }
        self.take(&mut owner, me, urgent);
        // (Logged once the thread has given the lock up again: written to
        // the serial port here, under the lock, each line made every other
        // thread wait for it about a millisecond more, so that each of
        // their waits went over the threshold and logged a line too. On
        // bare metal VLC's threads took the lock 1,200 times a second,
        // every one of them after a wait of 18 ms: #176.)
        if long_wait.is_some() {
            LONG_WAIT.with(|l| *l.borrow_mut() = long_wait);
        }
        Within::Taken
    }

    /// Take the lock, if no other thread holds it, it was given to none
    /// and no urgent thread waits for it (this one holding it already
    /// takes it again); never waits. For the desktop's quick looks at a
    /// program (has it drawn?): an urgent thread waiting for a busy
    /// program's lock made every one of the program's threads wait behind
    /// it, a thousand times a second (#176).
    #[track_caller]
    pub fn try_acquire_urgent(self: &Arc<Self>) -> bool {
        let me = std::thread::current().id();
        let mut owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
        if owner.blocked(me, true) || self.abandoned() {
            return false;
        }
        self.take(&mut owner, me, true);
        true
    }

    /// `me` takes the lock (it is free for it, or `me` holds it).
    #[track_caller]
    fn take(&self, owner: &mut std::sync::MutexGuard<'_, Owner>, me: ThreadId, urgent: bool) {
        if owner.thread.is_none() && std::env::var_os("OTW_TRACE_LOCK").is_some() {
            owner.name = std::thread::current().name().unwrap_or("?").to_string();
        }
        if owner.thread.is_none() && trace_lock() {
            owner.since = Some(std::time::Instant::now());
        }
        // (A hold of the desktop's is named as one: it holds the lock for
        // what it looks at, not for a call of the program's.)
        let fresh = if urgent { &URGENT as *const &'static str as usize } else { 0 };
        if owner.thread.is_none() && long_wait_threshold().is_some() {
            let at: &'static core::panic::Location<'static> = core::panic::Location::caller();
            self.taken_at.store(at as *const _ as usize, std::sync::atomic::Ordering::Relaxed);
            self.doing.store(fresh, std::sync::atomic::Ordering::Relaxed);
        }
        if owner.thread.is_none() && profiling() {
            owner.held_since = Some(std::time::Instant::now());
            self.doing.store(fresh, std::sync::atomic::Ordering::Relaxed);
            self.stats[TAKEN].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        if owner.thread.is_none() {
            self.begun.fetch_add(1, std::sync::atomic::Ordering::Release);
            noted::taken();
        }
        owner.thread = Some(me);
        self.holder.store(thread_tag(), std::sync::atomic::Ordering::Relaxed);
        self.busy.store(true, std::sync::atomic::Ordering::Relaxed);
        owner.depth += 1;
    }

    /// A thread waited for the lock this long (spinning, or asleep).
    fn note_wait(&self, waited: std::time::Duration) {
        note_lock_wait(waited);
        if profiling() {
            self.stats[CONTENDED].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.stats[WAITED_US].fetch_add(waited.as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Its holds since the last call by what the holder did (with
    /// [`PROFILING`] on): name, count, microseconds; longest first.
    pub fn take_holds(&self) -> Vec<(&'static str, u64, u64)> {
        let holds = std::mem::take(&mut self.owner.lock().unwrap_or_else(|p| p.into_inner()).holds);
        let mut holds: Vec<(&'static str, u64, u64)> =
            holds.into_iter().map(|(doing, (n, us))| (if doing == 0 { "(not said)" } else { unsafe { *(doing as *const &'static str) } }, n, us)).collect();
        holds.sort_by(|a, b| b.2.cmp(&a.2));
        holds
    }

    /// How many times a thread began to spin for it (a test seeing that
    /// another thread now waits for it).
    #[cfg(test)]
    pub(crate) fn times_spun(&self) -> u64 {
        self.spun.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// What the lock went through since the last call (for the profiler).
    pub fn take_stats(&self) -> LockStats {
        let take = |i: usize| self.stats[i].swap(0, std::sync::atomic::Ordering::Relaxed);
        LockStats { taken: take(TAKEN), held_us: take(HELD_US), contended: take(CONTENDED), waited_us: take(WAITED_US), slept: take(SLEPT), beaten: take(BEATEN) }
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
            self.holder.store(0, std::sync::atomic::Ordering::Relaxed);
            self.busy.store(false, std::sync::atomic::Ordering::Relaxed);
            if let Some(since) = owner.held_since.take() {
                let us = since.elapsed().as_micros() as u64;
                self.stats[HELD_US].fetch_add(us, std::sync::atomic::Ordering::Relaxed);
                {
                    let doing = self.doing.load(std::sync::atomic::Ordering::Relaxed);
                    let entry = owner.holds.entry(doing).or_default();
                    entry.0 += 1;
                    entry.1 += us;
                }
            }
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
            if let Some(wake) = owner.next() {
                wake.notify_one();
            }
            let kept = core::mem::take(&mut owner.kept);
            drop(owner);
            // The threads this one woke while it held the lock: woken
            // now, they find it free (#2318).
            after::make(kept);
            if let Some(line) = LONG_WAIT.with(|l| l.borrow_mut().take()) {
                eprintln!("{line}");
            }
        }
    }

    /// Who holds it, for a report that found it taken: where the holder
    /// took it and what it said it does (both known with
    /// OTW_TRACE_LONG_WAITS or the profiler on), and how deep its hold is.
    pub fn holder_said(&self) -> String {
        let (depth, thread) = {
            let owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
            (owner.depth, owner.thread)
        };
        let doing = self.doing.load(std::sync::atomic::Ordering::Relaxed);
        let taken_at = self.taken_at.load(std::sync::atomic::Ordering::Relaxed);
        let what = if doing == 0 { "?" } else { unsafe { *(doing as *const &'static str) } };
        let at = if taken_at == 0 { None } else { Some(unsafe { &*(taken_at as *const core::panic::Location<'static>) }) };
        format!("held by {thread:?} {depth} deep, taken at {at:?}, in {what}")
    }

    /// How many holds of it have begun so far: the same count at two looks
    /// that found it busy says one hold lasted from the first to the
    /// second (a thread that gave it up and took it again began another).
    pub fn holds_begun(&self) -> u64 {
        self.begun.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Whether some thread holds it now, read without waiting for anything
    /// (one word): what the desktop asks of a program a frame left out,
    /// every step, until it is free (#3037).
    pub fn taken(&self) -> bool {
        self.busy.load(std::sync::atomic::Ordering::Acquire)
    }

    /// The thread holding it (none: free).
    pub fn holder(&self) -> Option<ThreadId> {
        self.owner.lock().unwrap_or_else(|p| p.into_inner()).thread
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

    /// Name what reads (`None`: it cannot now, the state is in use) and
    /// puts back the process's state of the call a thread is in: read
    /// whenever a thread gives the lock up, put back when it has it again.
    pub fn set_call_state(&self, save: fn(usize) -> Option<CallState>, restore: fn(usize, CallState), argument: usize) {
        let _ = self.call_state.set((save, restore, argument));
    }

    /// The state of the call this thread is in (`set_call_state`), to be
    /// put back with [`BigLock::put_call_state`]: for a thread that gives
    /// the CPU up in the middle of a call while it keeps the lock for the
    /// thread that goes on (#489: the headless runner's threads change
    /// host stacks on one host thread, which holds the lock throughout).
    pub fn call_state(&self) -> Option<CallState> {
        self.call_state.get().and_then(|&(save, _, argument)| save(argument))
    }

    /// Put back what [`BigLock::call_state`] read.
    pub fn put_call_state(&self, saved: Option<CallState>) {
        if let (Some(saved), Some(&(_, restore, argument))) = (saved, self.call_state.get()) {
            restore(argument, saved);
        }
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

    /// Before this host thread's last hold goes (`Hold`'s drop): the
    /// process's state must not be in use then, as another thread may take
    /// the lock at once and borrow it (#387: a desktop's borrow that
    /// outlived its hold). Said once, in the log; for the tests, noted
    /// ([`take_given_back`]).
    fn check_given_back(&self) {
        let Some(&(check, argument)) = self.in_use.get() else { return };
        let last = {
            let owner = self.owner.lock().unwrap_or_else(|p| p.into_inner());
            owner.thread == Some(std::thread::current().id()) && owner.depth == 1
        };
        if !last {
            return;
        }
        let in_use = check(argument);
        #[cfg(test)]
        GIVEN_BACK.with(|g| g.borrow_mut().push(in_use));
        static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if in_use && !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            eprintln!("[lock] a hold given back while the process state is in use");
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
        if depth > 0 {
            let saved = self.call_state.get().and_then(|&(save, _, argument)| save(argument));
            let doing = self.doing.load(std::sync::atomic::Ordering::Relaxed);
            KEPT.with(|kept| kept.borrow_mut().push((Arc::as_ptr(self) as usize, saved, doing)));
        }
        for _ in 0..depth {
            self.release();
        }
        depth
    }

    /// Take the lock again as many times as `release_all` gave it up, and
    /// put back the call's state it saved then.
    #[track_caller]
    pub fn reacquire(self: &Arc<Self>, depth: usize) {
        for _ in 0..depth {
            self.acquire();
        }
        if depth > 0 {
            let me = Arc::as_ptr(self) as usize;
            let kept = KEPT.with(|kept| {
                let mut kept = kept.borrow_mut();
                let index = kept.iter().rposition(|&(lock, _, _)| lock == me)?;
                let (_, saved, doing) = kept.remove(index);
                Some((saved, doing))
            });
            let (saved, doing) = kept.unwrap_or((None, 0));
            if let (Some(saved), Some(&(_, restore, argument))) = (saved, self.call_state.get()) {
                restore(argument, saved);
            }
            // The rest of the call the thread is in (after its wait, its
            // slow work, its callback) is still that call's, for the
            // profiler and the long-wait log: not "(not said)" (#176).
            if doing != 0 {
                self.doing.store(doing, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
}

/// The call states a host stack saved on giving locks up
/// (`BigLock::release_all`) and has yet to take back (`reacquire`): the
/// part of this host thread's list that belongs to the calls in progress
/// on that stack (#489). The headless runner's threads each have a host
/// stack of their own on one host thread; `reacquire` takes the innermost
/// state kept for its lock, which is the right one only while the list
/// holds the running stack's entries on top.
#[derive(Default)]
pub struct Kept(Vec<(usize, Option<CallState>, usize)>);

/// How many call states this host thread has kept: where a stack about
/// to run begins its own ([`put_kept`], [`take_kept`]).
pub fn kept_mark() -> usize {
    KEPT.with(|kept| kept.borrow().len())
}

/// A stack goes on: its kept call states go back on top of the list.
pub fn put_kept(stack: Kept) {
    KEPT.with(|kept| kept.borrow_mut().extend(stack.0));
}

/// A stack stops: the call states kept since `mark` are its own.
pub fn take_kept(mark: usize) -> Kept {
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        let mark = mark.min(kept.len());
        Kept(kept.split_off(mark))
    })
}

/// The lock this host thread is in the system for, if any: the one a
/// thread asleep inside [`unlocked`] takes back when it wakes
/// ([`BigLock::wake`]).
pub fn active() -> Option<Arc<BigLock>> {
    ACTIVE.with(|active| active.borrow().last().map(|(lock, _)| lock.clone()))
}

/// Run `f` without the lock of the process this host thread is in the
/// system for (sleeping, waiting for another thread or process).
#[track_caller]
pub fn unlocked<R>(f: impl FnOnce() -> R) -> R {
    let lock = ACTIVE.with(|active| active.borrow().last().map(|(lock, _)| lock.clone()));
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

/// How often [`released`] gave a process's lock up (for the profiler).
pub static RELEASED_FOR_WORK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Run `f`, slow work that touches nothing of the process's own (the
/// disk, the network: reading a whole file, asking a name server), without
/// the lock of the process this host thread is in the system for, when
/// that is safe; with the lock held otherwise. While a call holds the
/// lock every other thread of the process waits for it, Firefox's main
/// thread among them (#89, #90).
///
/// The lock is given up only when all of these hold:
/// - this thread holds it, taken by a program's own thread (`Hold::new`),
///   not by the desktop looking at a program (`Hold::urgent`: what it
///   looks at must not change under it);
/// - the process says its state is not in use (`set_in_use_check`; a
///   process that says nothing keeps its lock: one whose threads take
///   turns in the headless runner);
/// - an enclosing `released` has not given it up already (then `f` just
///   runs).
///
/// The caller must hold no other lock that a thread holding this one may
/// wait for (the lock is taken again at the end: the other way round, two
/// threads would wait for each other), and must look again, after it, at
/// anything of the process it decided on before (another thread may have
/// changed it meanwhile).
#[track_caller]
pub fn released<R>(f: impl FnOnce() -> R) -> R {
    let lock = ACTIVE.with(|active| active.borrow().last().filter(|(_, urgent)| !urgent).map(|(lock, _)| lock.clone()));
    let Some(lock) = lock else { return f() };
    let Some(&(in_use, argument)) = lock.in_use.get() else { return f() };
    if !lock.held() || in_use(argument) {
        return f();
    }
    RELEASED_FOR_WORK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let depth = lock.release_all_unchecked();
    let result = f();
    let _doing = std::doing("lock: again after slow work");
    lock.reacquire(depth);
    result
}

/// How many locks of processes other than `own`'s this host thread holds
/// (#365): a thread given up in the middle of a call of `own`'s process
/// would keep them for good, and their processes' threads would wait for
/// ever. `u32::MAX` if the list of them is being changed (a thread given
/// up then could hold any). Never waits for a lock this thread holds: the
/// caller asks only once it holds no lock of the library (each lock's
/// owner is behind one of those).
pub fn others_held(own: *const BigLock) -> u32 {
    ACTIVE
        .try_with(|active| match active.try_borrow() {
            Ok(active) => {
                let mut seen: Vec<*const BigLock> = Vec::new();
                for (lock, _) in active.iter() {
                    let at = Arc::as_ptr(lock);
                    if at != own && !seen.contains(&at) && lock.held() {
                        seen.push(at);
                    }
                }
                seen.len() as u32
            }
            Err(_) => u32::MAX,
        })
        .unwrap_or(0)
}

/// Whether this host thread holds the lock of the process it is in the
/// system for (false outside any).
pub fn holding() -> bool {
    ACTIVE.with(|active| active.borrow().last().is_some_and(|(lock, _)| lock.held()))
}

/// What a wait for the lock with a time limit came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Within {
    Taken,
    /// Another thread kept it all that time.
    Busy,
    /// The process was given up ([`BigLock::abandon`]).
    Gone,
}

/// What a look at a process with a time limit found
/// ([`Hold::look_at_within`]).
pub enum Seen<T> {
    /// Its state, under its lock.
    Got(T),
    /// Another thread held its lock all the time the look could wait: a
    /// program in a long call, or one that never gives its lock up (#563).
    Busy,
    /// The process was given up: there is nothing of it to look at.
    Gone,
}

impl<T> Seen<T> {
    /// The state, if it was had.
    pub fn got(self) -> Option<T> {
        match self {
            Seen::Got(t) => Some(t),
            Seen::Busy | Seen::Gone => None,
        }
    }
}

/// Holds a lock for a scope.
pub struct Hold(Arc<BigLock>);

impl Hold {
    /// Take the lock and be in the system for its process.
    #[track_caller]
    pub fn new(lock: &Arc<BigLock>) -> Self {
        lock.acquire();
        ACTIVE.with(|active| active.borrow_mut().push((lock.clone(), false)));
        Self(lock.clone())
    }

    /// Take the lock ahead of the process's own threads
    /// (`BigLock::acquire_urgent`): the desktop looking at a program.
    #[track_caller]
    pub fn urgent(lock: &Arc<BigLock>) -> Self {
        lock.acquire_urgent();
        ACTIVE.with(|active| active.borrow_mut().push((lock.clone(), true)));
        Self(lock.clone())
    }
}

impl Hold {
    /// Take the lock as [`Hold::urgent`] does, to look at the program (the
    /// desktop, a status report); None if the process was given up
    /// ([`BigLock::abandon`]): there is nothing of it to look at.
    #[track_caller]
    pub fn look(lock: &Arc<BigLock>) -> Option<Self> {
        if !lock.acquire_as(true) {
            return None;
        }
        ACTIVE.with(|active| active.borrow_mut().push((lock.clone(), true)));
        Some(Self(lock.clone()))
    }

    /// Look at `state`, the Win32 state of the process whose lock is
    /// `lock`, as [`Hold::look`] does (the desktop, a status report): None
    /// if the process was given up. The borrow goes back before the lock
    /// does, however the result is used (#387; see [`Looked`]).
    #[track_caller]
    pub fn look_at<'a, T>(lock: &Arc<BigLock>, state: &'a RefCell<T>) -> Option<Looked<'a, T>> {
        let hold = Self::look(lock)?;
        Some(Looked { state: state.borrow(), _hold: hold })
    }

    /// As [`Hold::look_at`], to change `state`.
    #[track_caller]
    pub fn look_at_mut<'a, T>(lock: &Arc<BigLock>, state: &'a RefCell<T>) -> Option<LookedMut<'a, T>> {
        let hold = Self::look(lock)?;
        Some(LookedMut { state: state.borrow_mut(), _hold: hold })
    }

    /// Take the lock as [`Hold::look`] does, waiting at most `limit` for
    /// it (zero: only if it is free).
    #[track_caller]
    pub fn look_within(lock: &Arc<BigLock>, limit: std::time::Duration) -> Seen<Self> {
        match lock.acquire_within(true, Some(limit)) {
            Within::Taken => {
                ACTIVE.with(|active| active.borrow_mut().push((lock.clone(), true)));
                Seen::Got(Self(lock.clone()))
            }
            Within::Busy => Seen::Busy,
            Within::Gone => Seen::Gone,
        }
    }

    /// Look at `state` as [`Hold::look_at`] does, waiting at most `limit`
    /// for the lock: the desktop, which must never wait without limit for
    /// a program that keeps its lock (#563).
    #[track_caller]
    pub fn look_at_within<'a, T>(lock: &Arc<BigLock>, state: &'a RefCell<T>, limit: std::time::Duration) -> Seen<Looked<'a, T>> {
        match Self::look_within(lock, limit) {
            Seen::Got(hold) => Seen::Got(Looked { state: state.borrow(), _hold: hold }),
            Seen::Busy => Seen::Busy,
            Seen::Gone => Seen::Gone,
        }
    }

    /// As [`Hold::look_at_within`], to change `state`.
    #[track_caller]
    pub fn look_at_mut_within<'a, T>(lock: &Arc<BigLock>, state: &'a RefCell<T>, limit: std::time::Duration) -> Seen<LookedMut<'a, T>> {
        match Self::look_within(lock, limit) {
            Seen::Got(hold) => Seen::Got(LookedMut { state: state.borrow_mut(), _hold: hold }),
            Seen::Busy => Seen::Busy,
            Seen::Gone => Seen::Gone,
        }
    }

    /// Take the lock as [`Hold::urgent`] does if that needs no wait
    /// ([`BigLock::try_acquire_urgent`]); None if it is busy.
    #[track_caller]
    pub fn try_urgent(lock: &Arc<BigLock>) -> Option<Self> {
        if !lock.try_acquire_urgent() {
            return None;
        }
        ACTIVE.with(|active| active.borrow_mut().push((lock.clone(), true)));
        Some(Self(lock.clone()))
    }
}

/// A process's state borrowed under its lock ([`Hold::look_at`]): the
/// borrow is given back first, then the lock, whatever the borrow is
/// used in.
///
/// Written out by hand, `let Some(_hold) = look(lock) else { .. };
/// state.borrow().pid == pid` as a block's last expression gave the lock
/// up first: Rust (before the 2024 edition) drops the temporaries of a
/// block's tail expression after the block's own variables, so the
/// `Ref` outlived `_hold`. The desktop did so for every program while
/// following the foreground window, and a thread of the program that took
/// the lock in that moment found the state still borrowed at its call's
/// first `borrow_mut` (`procs::tick`): "RefCell already borrowed" (#387).
/// Struct fields are dropped in the order they are declared: `state`
/// before `_hold`.
pub struct Looked<'a, T> {
    state: std::cell::Ref<'a, T>,
    _hold: Hold,
}

impl<T> core::ops::Deref for Looked<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.state
    }
}

/// [`Looked`], to change the state ([`Hold::look_at_mut`]).
pub struct LookedMut<'a, T> {
    state: std::cell::RefMut<'a, T>,
    _hold: Hold,
}

impl<T> core::ops::Deref for LookedMut<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.state
    }
}

impl<T> core::ops::DerefMut for LookedMut<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.state
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        ACTIVE.with(|active| {
            let mut active = active.borrow_mut();
            if let Some(index) = active.iter().rposition(|(l, _)| Arc::ptr_eq(l, &self.0)) {
                active.remove(index);
            }
        });
        self.0.check_given_back();
        self.0.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wait until `lock` has `n` threads queued for it.
    fn wait_for_waiters(lock: &Arc<BigLock>, n: usize) {
        let started = std::time::Instant::now();
        while lock.owner.lock().unwrap().waiting < n {
            assert!(started.elapsed() < std::time::Duration::from_secs(10), "no thread came to wait");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    /// #2026: a hold begins when a thread takes the free lock, not when
    /// the holder takes it again (a nested hold, or after a wait it gave
    /// the lock up for, which is another hold).
    #[test]
    fn a_hold_begins_when_the_free_lock_is_taken() {
        let lock = BigLock::new();
        assert_eq!(lock.holds_begun(), 0);
        lock.acquire();
        lock.acquire();
        assert_eq!(lock.holds_begun(), 1, "taken again by its holder: the same hold");
        let depth = lock.release_all();
        assert_eq!(lock.holds_begun(), 1);
        lock.reacquire(depth);
        assert_eq!(lock.holds_begun(), 2, "given up and taken again: another hold");
        lock.release();
        lock.release();
        let look = Hold::try_urgent(&lock);
        assert!(look.is_some());
        drop(look);
        assert_eq!(lock.holds_begun(), 3, "the desktop's look is a hold too");
    }

    /// #440: a status report that finds a process's lock held does not
    /// wait for it (held for good, it stopped every report after it): it
    /// tries (`Hold::try_urgent`) and says who holds it.
    #[test]
    fn a_report_finds_a_held_lock_busy_and_says_who_holds_it() {
        let lock = BigLock::new();
        let free = lock.holder_said();
        assert!(free.starts_with("held by None 0 deep"), "{free}");
        assert_eq!(lock.holder(), None);
        let (taken, done) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let holder = {
            let lock = lock.clone();
            std::thread::spawn(move || {
                lock.acquire();
                lock.acquire();
                taken.0.send(std::thread::current().id()).unwrap();
                done.1.recv().unwrap();
                lock.release();
                lock.release();
            })
        };
        let id = taken.1.recv().unwrap();
        assert!(Hold::try_urgent(&lock).is_none(), "a look does not wait for a held lock");
        assert!(lock.holder_said().starts_with(&format!("held by Some({id:?}) 2 deep")), "{}", lock.holder_said());
        // The holder itself, for the report to say what its task does (#472).
        assert_eq!(lock.holder(), Some(id));
        done.0.send(()).unwrap();
        holder.join().unwrap();
        assert!(Hold::try_urgent(&lock).is_some());
    }

    /// #563: the desktop looks at a program with a time limit. A program
    /// that keeps its lock for good (a built-in program's loop inside one
    /// call) no longer stops the desktop: the look gives up, says so, and
    /// a look of limit zero does not wait at all.
    #[test]
    fn a_look_with_a_limit_gives_up_on_a_lock_held_for_good() {
        let lock = BigLock::new();
        let state = RefCell::new(7);
        let (taken, done) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let holder = {
            let lock = lock.clone();
            std::thread::spawn(move || {
                lock.acquire();
                taken.0.send(()).unwrap();
                done.1.recv().unwrap();
                lock.release();
            })
        };
        taken.1.recv().unwrap();
        let started = std::time::Instant::now();
        assert!(matches!(Hold::look_at_within(&lock, &state, std::time::Duration::from_millis(30)), Seen::Busy));
        let waited = started.elapsed();
        assert!(waited >= std::time::Duration::from_millis(30), "it waited its limit: {waited:?}");
        assert!(waited < std::time::Duration::from_secs(5), "and no longer: {waited:?}");
        let started = std::time::Instant::now();
        assert!(matches!(Hold::look_within(&lock, std::time::Duration::ZERO), Seen::Busy));
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "a look of limit zero does not wait");
        // Its waits left nothing behind: no waiter is counted.
        assert_eq!(lock.owner.lock().unwrap().waiting, 0);
        assert_eq!(lock.owner.lock().unwrap().urgent, 0);
        done.0.send(()).unwrap();
        holder.join().unwrap();
        let Seen::Got(looked) = Hold::look_at_within(&lock, &state, std::time::Duration::from_millis(30)) else { panic!("free: taken") };
        assert_eq!(*looked, 7);
        assert!(lock.held());
        drop(looked);
        assert!(!lock.held());
        let Seen::Got(mut changed) = Hold::look_at_mut_within(&lock, &state, std::time::Duration::ZERO) else { panic!("free: taken at once") };
        *changed = 8;
        drop(changed);
        assert_eq!(*state.borrow(), 8);
    }

    /// An urgent look that gave up must not keep the program's own
    /// threads off the lock: while it waited, they were held back for it
    /// (`Owner::blocked`).
    #[test]
    fn a_look_that_gave_up_leaves_the_lock_to_the_program_threads() {
        let lock = BigLock::new();
        lock.spin_us.store(1, std::sync::atomic::Ordering::SeqCst);
        lock.acquire();
        let waiting = {
            let lock = lock.clone();
            std::thread::spawn(move || {
                lock.acquire();
                lock.release();
                "took it"
            })
        };
        wait_for_waiters(&lock, 1);
        let looking = {
            let lock = lock.clone();
            std::thread::spawn(move || matches!(Hold::look_within(&lock, std::time::Duration::from_millis(50)), Seen::Busy))
        };
        wait_for_waiters(&lock, 2);
        assert!(looking.join().unwrap(), "the look gave up");
        lock.release();
        assert_eq!(waiting.join().unwrap(), "took it");
        assert!(matches!(Hold::look_within(&lock, std::time::Duration::ZERO), Seen::Got(_)));
    }

    #[test]
    fn a_look_with_a_limit_at_an_abandoned_process_gets_nothing() {
        let lock = BigLock::new();
        lock.acquire();
        let looking = {
            let lock = lock.clone();
            std::thread::spawn(move || matches!(Hold::look_within(&lock, std::time::Duration::from_secs(30)), Seen::Gone))
        };
        wait_for_waiters(&lock, 1);
        lock.abandon();
        assert!(looking.join().unwrap(), "woken: gone, not busy");
        let other = lock.clone();
        assert!(std::thread::spawn(move || matches!(Hold::look_within(&other, std::time::Duration::ZERO), Seen::Gone)).join().unwrap());
    }

    #[test]
    fn an_abandoned_lock_stops_the_process_threads_waiting_for_it() {
        // #349: the thread holding the lock was abandoned in a call. A
        // thread of the process asleep for the lock is woken and goes no
        // further (the kernel ends it there; unset, it panics).
        let lock = BigLock::new();
        lock.acquire();
        let waiting = {
            let lock = lock.clone();
            std::thread::spawn(move || {
                lock.acquire();
                "took the lock"
            })
        };
        wait_for_waiters(&lock, 1);
        lock.abandon();
        assert!(waiting.join().is_err(), "the waiting thread stopped");
        assert!(lock.abandoned());
        // And one that comes for it later.
        let later = lock.clone();
        assert!(std::thread::spawn(move || later.acquire()).join().is_err());
        let later = lock.clone();
        assert!(std::thread::spawn(move || later.acquire_urgent()).join().is_err());
    }

    #[test]
    fn locks_of_other_processes_held_are_counted() {
        // #365: a call of one process that holds another's lock (a look
        // at it, a program started inside the call) may not be given up.
        let own = BigLock::new();
        let other = BigLock::new();
        assert_eq!(others_held(Arc::as_ptr(&own)), 0, "no lock held");
        let _own = Hold::new(&own);
        let _again = Hold::new(&own);
        assert_eq!(others_held(Arc::as_ptr(&own)), 0, "its own lock, twice");
        {
            let _looked = Hold::look(&other).unwrap();
            let _twice = Hold::new(&other);
            assert_eq!(others_held(Arc::as_ptr(&own)), 1, "another's, once however often taken");
        }
        assert_eq!(others_held(Arc::as_ptr(&own)), 0, "given back");
        // Its own lock given back while it waits: the other's still counts.
        drop(_again);
        drop(_own);
        let _other = Hold::new(&other);
        let _own = Hold::new(&own);
        unlocked(|| assert_eq!(others_held(Arc::as_ptr(&own)), 1));
        // The list being changed: anything may be held.
        ACTIVE.with(|active| {
            let _changing = active.borrow_mut();
            assert_eq!(others_held(Arc::as_ptr(&own)), u32::MAX);
        });
    }

    #[test]
    fn the_desktop_looking_at_an_abandoned_process_gets_nothing() {
        // The desktop waits (urgently) for a program's lock to draw it; the
        // program's thread is abandoned meanwhile: the desktop is woken
        // with nothing to look at, and later looks get nothing at once.
        let lock = BigLock::new();
        lock.acquire();
        let looking = {
            let lock = lock.clone();
            std::thread::spawn(move || Hold::look(&lock).is_some())
        };
        wait_for_waiters(&lock, 1);
        lock.abandon();
        assert!(!looking.join().unwrap(), "no hold");
        let other = lock.clone();
        assert!(std::thread::spawn(move || Hold::look(&other).is_none() && Hold::try_urgent(&other).is_none()).join().unwrap());
    }

    #[test]
    fn a_lock_not_abandoned_is_looked_at_as_before() {
        let lock = BigLock::new();
        let hold = Hold::look(&lock).expect("free: taken");
        assert!(lock.held());
        drop(hold);
        assert!(!lock.held());
        assert!(!lock.abandoned());
    }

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
        {
            let mut owner = lock.owner.lock().unwrap();
            owner.urgent = 0;
            for waiter in &owner.queue {
                waiter.wake.notify_one();
            }
        }
        thread.join().unwrap();
        assert!(taken.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn a_lock_given_to_a_waiting_thread_is_left_to_it() {
        // Handed to a thread that has yet to wake up, the lock is free but
        // not for a thread arriving meanwhile.
        let lock = BigLock::new();
        let elsewhere = std::thread::spawn(|| std::thread::current().id()).join().unwrap();
        lock.owner.lock().unwrap().handoff = Some(elsewhere);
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
        assert!(!taken.load(std::sync::atomic::Ordering::SeqCst), "took a lock given to another thread");
        {
            let mut owner = lock.owner.lock().unwrap();
            owner.handoff = None;
            owner.queue[0].wake.notify_one();
        }
        thread.join().unwrap();
        assert!(taken.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn a_thread_waits_for_the_lock_only_briefly_while_another_keeps_taking_it() {
        // Firefox's threads make system calls one after the other: each
        // gave the lock up and took it again before the thread woken for
        // it was on a CPU, and the main thread waited seconds for it (keys
        // reached its window in bursts, the address bar's Ctrl+L came too
        // late: #79). A thread that has waited a while is handed the lock.
        let lock = BigLock::new();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let busy = {
            let (lock, stop) = (lock.clone(), stop.clone());
            std::thread::spawn(move || {
                // (For a while at most: a lock never given up would leave
                // the test waiting for good.)
                let began = std::time::Instant::now();
                while !stop.load(std::sync::atomic::Ordering::Relaxed) && began.elapsed() < std::time::Duration::from_secs(10) {
                    lock.acquire();
                    let started = std::time::Instant::now();
                    while started.elapsed() < std::time::Duration::from_micros(200) {
                        std::hint::spin_loop();
                    }
                    lock.release();
                }
            })
        };
        until(&lock, |o| o.thread.is_some());
        let mut longest = std::time::Duration::ZERO;
        for _ in 0..20 {
            let started = std::time::Instant::now();
            lock.acquire();
            longest = longest.max(started.elapsed());
            lock.release();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        busy.join().unwrap();
        // (Handed the lock, a thread waits ~2 ms; without the hand-off it
        // waited until the other stopped, 10 s. The bound leaves room for
        // a host busy with other work (#470).)
        assert!(longest < std::time::Duration::from_secs(1), "waited {longest:?} for the lock");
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
    fn a_thread_spins_rather_than_sleeps_for_a_lock_held_briefly() {
        // Firefox's threads take the lock for tens of microseconds at a
        // time; going to sleep for it and being woken cost ~200 us a time
        // on the bare-metal kernel (#102). A thread finding it held spins
        // first, and gets it without sleeping.
        // (The holder gives it up once the waiter spins, and the waiter
        // spins for as long as that takes: a hold timed in microseconds
        // outlasted the 40 us spin whenever the host was busy, and the
        // waiter slept (#470).)
        let lock = BigLock::new();
        lock.spin_us.store(60_000_000, std::sync::atomic::Ordering::Relaxed);
        for round in 1..=50 {
            lock.acquire();
            let other = lock.clone();
            let waiter = std::thread::spawn(move || {
                other.acquire();
                other.release();
            });
            let started = std::time::Instant::now();
            while lock.spun.load(std::sync::atomic::Ordering::SeqCst) < round {
                assert!(started.elapsed() < std::time::Duration::from_secs(10), "the waiter never spun for the lock");
                std::thread::yield_now();
            }
            lock.release();
            waiter.join().unwrap();
        }
        let slept = lock.slept.load(std::sync::atomic::Ordering::Relaxed);
        assert_eq!(slept, 0, "went to sleep {slept} times (of 50 acquisitions of a lock held)");
    }

    #[test]
    fn a_thread_takes_a_lock_it_holds_again_without_waiting_for_itself() {
        // The thread holding the lock found it busy and spun the full
        // 40 us for itself on each nested hold, counted as a contended
        // wait (#102).
        PROFILING.store(true, std::sync::atomic::Ordering::Relaxed);
        let lock = BigLock::new();
        lock.acquire();
        for _ in 0..1000 {
            lock.acquire();
            lock.release();
        }
        lock.release();
        assert_eq!(lock.take_stats().contended, 0);
        // (Counted, not timed: a busy host stretched the 1000 holds.)
        assert_eq!(lock.spun.load(std::sync::atomic::Ordering::SeqCst), 0, "spun for itself");
    }

    #[test]
    fn the_profiler_sees_how_busy_a_lock_is_and_what_held_it() {
        // Firefox's main-process lock was held 70-85% of the time, ~25 us
        // a hold, when its threads waited ~150 us each for it (#102): the
        // counts that showed it.
        PROFILING.store(true, std::sync::atomic::Ordering::Relaxed);
        let lock = BigLock::new();
        static CALL: &str = "KERNEL32.dll!ReadFile";
        for _ in 0..3 {
            lock.acquire();
            lock.acquire(); // (Again: one hold.)
            lock.note_doing(&CALL);
            std::thread::sleep(std::time::Duration::from_millis(2));
            lock.release();
            lock.release();
        }
        lock.acquire();
        let other = lock.clone();
        let waiter = std::thread::spawn(move || {
            other.acquire();
            other.release();
        });
        until(&lock, |o| o.waiting == 1);
        lock.release();
        waiter.join().unwrap();
        let stats = lock.take_stats();
        assert_eq!(stats.taken, 5);
        assert!(stats.held_us >= 3 * 2_000, "{stats:?}");
        assert_eq!(stats.contended, 1);
        assert!(stats.waited_us >= 40 && stats.slept >= 1, "{stats:?}");
        let holds = lock.take_holds();
        assert_eq!(holds.iter().find(|h| h.0 == CALL).map(|h| h.1), Some(3));
        assert_eq!(holds.iter().map(|h| h.1).sum::<u64>(), 5);
        assert_eq!(lock.take_stats(), LockStats::default(), "taken since the last look only");
    }

    #[test]
    fn the_rest_of_a_call_after_a_wait_is_held_for_that_call() {
        // The profile of VLC on bare metal put 3.4 s of 5 under "(not
        // said)": what a call did after its wait (taking the lock back)
        // was named by nothing. It is the call's (#176); an urgent hold
        // is the desktop's.
        PROFILING.store(true, std::sync::atomic::Ordering::Relaxed);
        let lock = BigLock::new();
        static CALL: &str = "USER32.dll!MsgWaitForMultipleObjectsEx";
        let hold = Hold::new(&lock);
        lock.note_doing(&CALL);
        unlocked(|| ());
        drop(hold);
        let desktop = lock.clone();
        std::thread::spawn(move || drop(Hold::urgent(&desktop))).join().unwrap();
        let holds = lock.take_holds();
        assert_eq!(holds.iter().find(|h| h.0 == CALL).map(|h| h.1), Some(2), "{holds:?}");
        assert_eq!(holds.iter().find(|h| h.0 == URGENT).map(|h| h.1), Some(1), "{holds:?}");
        assert!(!holds.iter().any(|h| h.0 == "(not said)"), "{holds:?}");
    }

    #[test]
    fn a_quick_look_takes_a_free_lock_and_never_waits_for_a_busy_one() {
        // The desktop asks a program whether it drew, every step; waiting
        // urgently for a busy program's lock put each of its threads in a
        // queue behind the desktop (#176). The look takes the lock only
        // when it is free.
        let lock = BigLock::new();
        let look = Hold::try_urgent(&lock).expect("a free lock");
        assert!(lock.held());
        drop(look);
        assert!(!lock.held());
        lock.acquire();
        let other = lock.clone();
        let started = std::time::Instant::now();
        assert!(std::thread::spawn(move || Hold::try_urgent(&other).is_none()).join().unwrap(), "held by another thread");
        assert!(started.elapsed() < std::time::Duration::from_millis(500));
        assert_eq!(lock.owner.lock().unwrap().urgent, 0, "and nobody waits behind it");
        // Its holder looks again freely.
        drop(Hold::try_urgent(&lock).expect("its own"));
        lock.release();
        // Given to a waiting thread: not taken from it.
        let elsewhere = std::thread::spawn(|| std::thread::current().id()).join().unwrap();
        lock.owner.lock().unwrap().handoff = Some(elsewhere);
        let other = lock.clone();
        assert!(std::thread::spawn(move || Hold::try_urgent(&other).is_none()).join().unwrap(), "given to another");
    }

    /// The in-use check of the tests below: the flag `argument` points at.
    fn flag_in_use(argument: usize) -> bool {
        unsafe { &*(argument as *const std::sync::atomic::AtomicBool) }.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// A lock whose process state is in use while the flag says so.
    fn checked_lock() -> (Arc<BigLock>, &'static std::sync::atomic::AtomicBool) {
        let lock = BigLock::new();
        let flag: &'static std::sync::atomic::AtomicBool = Box::leak(Box::new(std::sync::atomic::AtomicBool::new(false)));
        lock.set_in_use_check(flag_in_use, flag as *const _ as usize);
        (lock, flag)
    }

    /// Whether another thread could take the lock while this one was in
    /// `released`.
    fn taken_meanwhile(lock: &Arc<BigLock>) -> bool {
        let other = lock.clone();
        released(move || {
            std::thread::spawn(move || {
                // (It would wait for good while the lock is held: give up.)
                let started = std::time::Instant::now();
                while started.elapsed() < std::time::Duration::from_millis(200) {
                    if !other.busy.load(std::sync::atomic::Ordering::SeqCst) {
                        other.acquire();
                        other.release();
                        return true;
                    }
                    std::thread::yield_now();
                }
                false
            })
            .join()
            .unwrap()
        })
    }

    #[test]
    fn slow_work_runs_without_the_lock() {
        // A program's file call reading a whole file from the disk: the
        // process's other threads take the lock meanwhile (#89), and the
        // call has it again, as deep as before, when the work is done.
        let (lock, _) = checked_lock();
        let hold = Hold::new(&lock);
        lock.acquire();
        assert!(released(|| !lock.held()));
        assert!(taken_meanwhile(&lock));
        assert!(lock.held());
        assert_eq!(lock.owner.lock().unwrap().depth, 2);
        lock.release();
        drop(hold);
        assert!(!lock.held());
    }

    #[test]
    fn slow_work_keeps_the_lock_while_the_state_is_in_use() {
        // A caller in the middle of using the process's state (a borrow
        // held across the call) must not let another thread at it.
        let (lock, in_use) = checked_lock();
        let _hold = Hold::new(&lock);
        in_use.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(released(|| lock.held()));
        assert!(!taken_meanwhile(&lock));
    }

    #[test]
    fn slow_work_keeps_a_lock_the_desktop_took() {
        // The desktop looking at a program (an urgent hold) does not let
        // the program's threads change what it looks at.
        let (lock, _) = checked_lock();
        let _hold = Hold::urgent(&lock);
        assert!(released(|| lock.held()));
    }

    #[test]
    fn slow_work_keeps_the_lock_of_a_process_that_says_nothing_of_its_state() {
        // (The hosted runner's processes: no in-use check.)
        let lock = BigLock::new();
        let hold = Hold::new(&lock);
        assert!(released(|| lock.held()));
        // Outside any process, the work just runs.
        drop(hold);
        assert_eq!(released(|| 7), 7);
    }

    #[test]
    fn slow_work_within_slow_work_gives_the_lock_up_once() {
        let (lock, _) = checked_lock();
        let _hold = Hold::new(&lock);
        released(|| {
            assert!(!lock.held());
            released(|| assert!(!lock.held()));
            assert!(!lock.held());
        });
        assert!(lock.held());
        assert_eq!(lock.owner.lock().unwrap().depth, 1);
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

    /// A process's call state for the tests: [thread, last error, in a
    /// service, ticket], `None` while "in use".
    fn save_state(argument: usize) -> Option<CallState> {
        *unsafe { &*(argument as *const Mutex<Option<CallState>>) }.lock().unwrap()
    }

    fn restore_state(argument: usize, saved: CallState) {
        *unsafe { &*(argument as *const Mutex<Option<CallState>>) }.lock().unwrap() = Some(saved);
    }

    fn lock_keeping_call_state() -> (Arc<BigLock>, &'static Mutex<Option<CallState>>) {
        let lock = BigLock::new();
        let state: &'static Mutex<Option<CallState>> = Box::leak(Box::new(Mutex::new(Some([7, 32, 0, 0]))));
        // (Never in use: slow work gives it up.)
        lock.set_in_use_check(|_| false, 0);
        lock.set_call_state(save_state, restore_state, state as *const _ as usize);
        (lock, state)
    }

    /// Another thread's call, made while this one has given the lock up:
    /// it sets the process's call state to its own.
    fn other_call(lock: &Arc<BigLock>, state: &'static Mutex<Option<CallState>>) {
        let other = lock.clone();
        std::thread::spawn(move || {
            other.acquire();
            *state.lock().unwrap() = Some([9, 0, 1, 3]);
            other.release();
        })
        .join()
        .unwrap();
    }

    #[test]
    fn a_wait_comes_back_with_its_own_call_state() {
        // Thread 7 (last error 32) waits without the lock; thread 9's call
        // sets its own meanwhile; thread 7 goes on with its own (#103).
        let (lock, state) = lock_keeping_call_state();
        let hold = Hold::new(&lock);
        unlocked(|| other_call(&lock, state));
        assert_eq!(*state.lock().unwrap(), Some([7, 32, 0, 0]));
        // So does slow work, and program code run in the middle of a call
        // (a callback: `release_all`).
        *state.lock().unwrap() = Some([7, 5, 0, 0]);
        released(|| other_call(&lock, state));
        let depth = lock.release_all();
        other_call(&lock, state);
        lock.reacquire(depth);
        assert_eq!(*state.lock().unwrap(), Some([7, 5, 0, 0]));
        drop(hold);
    }

    #[test]
    fn what_the_thread_changes_while_it_holds_the_lock_is_kept() {
        // A callback's own calls (SetLastError) are the thread's: what it
        // has when it gives the lock up again is what comes back.
        let (lock, state) = lock_keeping_call_state();
        let hold = Hold::new(&lock);
        let depth = lock.release_all();
        lock.reacquire(depth);
        *state.lock().unwrap() = Some([7, 6, 0, 0]);
        unlocked(|| other_call(&lock, state));
        assert_eq!(*state.lock().unwrap(), Some([7, 6, 0, 0]));
        drop(hold);
    }

    #[test]
    fn nested_locks_each_get_their_own_call_state_back() {
        // A program started inside another's call runs on its parent's
        // host thread with a lock of its own.
        let (outer, outer_state) = lock_keeping_call_state();
        let (inner, inner_state) = lock_keeping_call_state();
        *inner_state.lock().unwrap() = Some([20, 2, 0, 0]);
        let outer_hold = Hold::new(&outer);
        let depth = outer.release_all();
        other_call(&outer, outer_state);
        let inner_hold = Hold::new(&inner);
        unlocked(|| other_call(&inner, inner_state));
        assert_eq!(*inner_state.lock().unwrap(), Some([20, 2, 0, 0]));
        drop(inner_hold);
        outer.reacquire(depth);
        assert_eq!(*outer_state.lock().unwrap(), Some([7, 32, 0, 0]));
        drop(outer_hold);
    }

    #[test]
    fn a_state_in_use_when_given_up_is_left_alone() {
        // It could not be read (borrowed across the wait): nothing is put
        // back over what is there.
        let (lock, state) = lock_keeping_call_state();
        let hold = Hold::new(&lock);
        *state.lock().unwrap() = None;
        unlocked(|| other_call(&lock, state));
        assert_eq!(*state.lock().unwrap(), Some([9, 0, 1, 3]));
        drop(hold);
    }

    /// A lock that can tell whether `state`, its process's state, is in
    /// use (as the bare-metal kernel's runner sets one up).
    fn lock_with_state() -> (Arc<BigLock>, &'static RefCell<u32>) {
        fn in_use(state: usize) -> bool {
            unsafe { &*(state as *const RefCell<u32>) }.try_borrow_mut().is_err()
        }
        let state: &'static RefCell<u32> = Box::leak(Box::new(RefCell::new(0x1134)));
        let lock = BigLock::new();
        lock.set_in_use_check(in_use, state as *const RefCell<u32> as usize);
        take_given_back();
        (lock, state)
    }

    #[test]
    fn a_borrow_in_a_blocks_last_expression_outlives_a_hold_written_out() {
        // What the desktop did following the foreground window (#387):
        // Rust (before the 2024 edition) drops the tail expression's
        // temporary `Ref` after the block's `_hold`, so the lock went back
        // with the state still borrowed.
        let (lock, state) = lock_with_state();
        let is = |pid: u32| {
            let Some(_hold) = Hold::look(&lock) else { return false };
            *state.borrow() == pid
        };
        assert!(is(0x1134));
        assert_eq!(take_given_back(), [true]);
        // A statement's temporaries go at its end, before the hold.
        let is = |pid: u32| {
            let Some(_hold) = Hold::look(&lock) else { return false };
            let same = *state.borrow() == pid;
            drop(_hold);
            same
        };
        assert!(is(0x1134));
        assert_eq!(take_given_back(), [false]);
    }

    #[test]
    fn a_state_looked_at_is_given_back_before_the_lock() {
        let (lock, state) = lock_with_state();
        assert!(Hold::look_at(&lock, state).is_some_and(|shared| *shared == 0x1134));
        // As the last expression of a block too.
        let is = |pid: u32| {
            let Some(shared) = Hold::look_at(&lock, state) else { return false };
            *shared == pid
        };
        assert!(is(0x1134));
        *Hold::look_at_mut(&lock, state).unwrap() = 0x1004;
        assert_eq!(*state.borrow(), 0x1004);
        assert_eq!(take_given_back(), [false, false, false]);
        assert!(!lock.held());
    }

    #[test]
    fn the_thread_that_takes_the_lock_next_finds_the_state_free() {
        // A thread of the program waits for the lock while the desktop
        // looks; once it has the lock, its call borrows the state at once
        // (`procs::tick`, #387).
        let (lock, state) = lock_with_state();
        let at = state as *const RefCell<u32> as usize;
        let looked = Hold::look_at(&lock, state).unwrap();
        let other = lock.clone();
        let thread = std::thread::spawn(move || {
            other.acquire();
            let free = unsafe { &*(at as *const RefCell<u32>) }.try_borrow_mut().is_ok();
            other.release();
            free
        });
        wait_for_waiters(&lock, 1);
        drop(looked);
        assert!(thread.join().unwrap());
    }

    #[test]
    fn a_process_given_up_is_not_looked_at() {
        let (lock, state) = lock_with_state();
        lock.abandon();
        assert!(Hold::look_at(&lock, state).is_none());
        assert!(Hold::look_at_mut(&lock, state).is_none());
        assert!(state.try_borrow_mut().is_ok());
    }
}
