//! Where the host threads block and wake each other, counted per place
//! in the code (#2318).
//!
//! A program that sits idle should cost its host next to no context
//! switches, and where they come from cannot be seen from outside on a
//! host that refuses ptrace. So the library's own blocking primitives
//! count themselves: every wait on a condition, every notify, every lock
//! found held by another thread, every sleep, yield and park, each under
//! the place that made it (`#[track_caller]`).
//!
//! With `OTW_TRACE_BLOCKS=1` the log says every five seconds what was
//! counted since, the busiest places first, with the process's context
//! switches and CPU time over the same five seconds and the host threads
//! that switched most (Linux: `/proc/self/task`). Off, each primitive
//! costs one load of a flag.
//!
//! A thread's own counts by kind ([`of_this_thread`]) are what a unit
//! test asserts ("one waiter woken per signal"), whatever the other
//! tests' threads do meanwhile.

use std::cell::Cell;
use std::panic::Location;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};

/// What was counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    /// A wait on a condition (the thread may sleep).
    Wait = 0,
    /// A wait on a condition with a time limit.
    TimedWait = 1,
    /// One waiter of a condition woken.
    NotifyOne = 2,
    /// Every waiter of a condition woken.
    NotifyAll = 3,
    /// A lock found held by another thread (the thread sleeps for it).
    Contended = 4,
    /// A sleep.
    Sleep = 5,
    /// The CPU given up for a moment.
    Yield = 6,
    /// A park of the thread.
    Park = 7,
    /// A blocking call of the host's (what watches the sockets).
    Host = 8,
    /// Something that is no blocking itself but explains it, counted at
    /// its place: a process's lock taken, found held, slept for, lost to
    /// another thread after a wake; the CPU's entries into the system.
    Note = 9,
}

const KINDS: usize = 10;
const NAMES: [&str; KINDS] = ["wait", "timed wait", "notify one", "notify all", "contended lock", "sleep", "yield", "park", "host call", "note"];

/// 0: not looked up yet; 1: off; 2: counting; 3: counting and saying.
static STATE: AtomicU8 = AtomicU8::new(0);

/// Whether the primitives count themselves.
#[inline]
pub fn on() -> bool {
    match STATE.load(Ordering::Relaxed) {
        0 => look_up(),
        state => state >= 2,
    }
}

#[cold]
fn look_up() -> bool {
    let traced = ::std::env::var_os("OTW_TRACE_BLOCKS").is_some();
    // (A test that switched it on meanwhile keeps its count.)
    let _ = STATE.compare_exchange(0, if traced { 3 } else { 1 }, Ordering::Relaxed, Ordering::Relaxed);
    STATE.load(Ordering::Relaxed) >= 2
}

/// Count from now on, without the log's lines (a unit test's).
pub fn switch_on() {
    let _ = STATE.fetch_max(2, Ordering::Relaxed);
}

thread_local! {
    /// What this host thread counted, by kind.
    static OWN: Cell<[u64; KINDS]> = const { Cell::new([0; KINDS]) };
}

/// How many of `kind` the calling thread counted so far.
pub fn of_this_thread(kind: Kind) -> u64 {
    OWN.with(|own| own.get()[kind as usize])
}

/// The places: each a key (the kind in the top byte over the address of
/// the place's `Location`) and its count. A slot is claimed once and
/// never given back.
const SLOTS: usize = 4096;
static KEYS: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
static COUNTS: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];

/// Count one `kind` at the caller's place, if counting is on.
#[inline]
#[track_caller]
pub fn count(kind: Kind) {
    if on() {
        add(kind, Location::caller());
    }
}

/// Count one `kind` at `place` (what a `#[track_caller]` primitive found
/// its caller to be), if counting is on.
#[inline]
pub fn count_at(kind: Kind, place: &'static Location<'static>) {
    if on() {
        add(kind, place);
    }
}

#[cold]
fn add(kind: Kind, place: &'static Location<'static>) {
    let _ = OWN.try_with(|own| {
        let mut counts = own.get();
        counts[kind as usize] += 1;
        own.set(counts);
    });
    let key = (place as *const Location<'static> as u64 & 0x00ff_ffff_ffff_ffff) | ((kind as u64 + 1) << 56);
    let mut slot = (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 52) as usize % SLOTS;
    for _ in 0..SLOTS {
        let found = match KEYS[slot].load(Ordering::Relaxed) {
            0 => KEYS[slot].compare_exchange(0, key, Ordering::Relaxed, Ordering::Relaxed).unwrap_or_else(|taken| taken),
            found => found,
        };
        if found == 0 || found == key {
            COUNTS[slot].fetch_add(1, Ordering::Relaxed);
            break;
        }
        slot = (slot + 1) % SLOTS;
    }
    if STATE.load(Ordering::Relaxed) == 3 {
        report::due();
    }
}

/// What was counted so far: each kind and place with its count, the
/// places of one line of the code together, the busiest first.
pub fn counted() -> Vec<(Kind, &'static Location<'static>, u64)> {
    let mut all: Vec<(Kind, &'static Location<'static>, u64)> = Vec::new();
    for slot in 0..SLOTS {
        let key = KEYS[slot].load(Ordering::Relaxed);
        if key == 0 {
            continue;
        }
        let kind = KIND_OF[(key >> 56) as usize - 1];
        // (Claimed with the address of a `&'static Location`.)
        let place: &'static Location<'static> = unsafe { &*((key & 0x00ff_ffff_ffff_ffff) as *const Location<'static>) };
        let n = COUNTS[slot].load(Ordering::Relaxed);
        match all.iter_mut().find(|(k, p, _)| *k == kind && p.file() == place.file() && p.line() == place.line()) {
            Some(same) => same.2 += n,
            None => all.push((kind, place, n)),
        }
    }
    all.sort_by_key(|&(_, _, n)| core::cmp::Reverse(n));
    all
}

const KIND_OF: [Kind; KINDS] = [Kind::Wait, Kind::TimedWait, Kind::NotifyOne, Kind::NotifyAll, Kind::Contended, Kind::Sleep, Kind::Yield, Kind::Park, Kind::Host, Kind::Note];

/// Count one [`Kind::Note`] at the caller's place, if counting is on.
#[inline]
#[track_caller]
pub fn note() {
    count(Kind::Note);
}

/// The name of a kind in the log.
pub fn name(kind: Kind) -> &'static str {
    NAMES[kind as usize]
}

mod report;

#[cfg(test)]
#[path = "blocks_tests.rs"]
mod tests;
