//! OTW_STATS=1: how long API calls take, by function, printed now and then
//! for each host thread. Two times for each function: all of it (with the
//! guest code it calls back, the calls that code makes and its waits) and
//! its own (without the calls made from inside it). With the threads
//! taking turns on one host thread a table is the whole process's and a
//! call's own time holds the threads that ran while it waited; with
//! `OTW_PARALLEL_THREADS=1` a table is one thread's.
//!
//! `OTW_STATS_EVERY` (seconds, 15) is how often a table is printed,
//! `OTW_STATS_ROWS` (20) how many functions it shows, `OTW_STATS_BY_COUNT`
//! sorts by calls and `OTW_STATS_BY_ALL` by the whole time instead of the
//! own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use std::{cell::RefCell, collections::HashMap, time::{Duration, Instant}};

/// One function's calls: how many, all their time, their own time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Row {
    pub calls: u64,
    pub all: Duration,
    pub own: Duration,
}

/// How a table is sorted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Order {
    Own,
    All,
    Calls,
}

/// The calls of one host thread.
#[derive(Default)]
pub(crate) struct Table {
    rows: HashMap<String, Row>,
    /// The time of the calls made from inside each call under way, the
    /// outermost first.
    inside: Vec<Duration>,
}

impl Table {
    /// A call begins: what [`Table::end`] is given back.
    pub(crate) fn begin(&mut self) -> usize {
        self.inside.push(Duration::ZERO);
        self.inside.len() - 1
    }

    /// The call `begun` is over after `took`. (Calls begun inside it that
    /// never ended, a thread that exited in one, are dropped with it.)
    pub(crate) fn end(&mut self, begun: usize, name: &str, took: Duration) {
        let inside = self.inside.get(begun).copied().unwrap_or_default();
        self.inside.truncate(begun);
        if let Some(outer) = self.inside.last_mut() {
            *outer += took;
        }
        let row = self.rows.entry(name.to_string()).or_default();
        row.calls += 1;
        row.all += took;
        row.own += took.saturating_sub(inside);
    }

    /// The call `begun` was not made after all: nothing is counted.
    pub(crate) fn forget(&mut self, begun: usize) {
        self.inside.truncate(begun);
    }

    pub(crate) fn calls(&self) -> u64 {
        self.rows.values().map(|row| row.calls).sum()
    }

    /// The first `shown` functions in `order`, the largest first (equal
    /// ones by name).
    pub(crate) fn sorted(&self, order: Order, shown: usize) -> Vec<(&str, Row)> {
        let mut rows: Vec<(&str, Row)> = self.rows.iter().map(|(name, row)| (name.as_str(), *row)).collect();
        rows.sort_by(|a, b| {
            let by = match order {
                Order::Own => b.1.own.cmp(&a.1.own),
                Order::All => b.1.all.cmp(&a.1.all),
                Order::Calls => b.1.calls.cmp(&a.1.calls),
            };
            by.then_with(|| a.0.cmp(b.0))
        });
        rows.truncate(shown);
        rows
    }
}

thread_local! {
    static STATS: RefCell<(Table, Option<Instant>, Option<Instant>)> = RefCell::new((Table::default(), None, None));
}

pub fn enabled() -> bool {
    thread_local! {
        static ON: bool = std::env::var_os("OTW_STATS").is_some();
    }
    ON.with(|on| *on)
}

fn number(variable: &str, default: u64) -> u64 {
    std::env::var(variable).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}

/// (How often a table is printed, how many functions it shows, its order.)
fn settings() -> (Duration, usize, Order) {
    thread_local! {
        static SETTINGS: (Duration, usize, Order) = (
            Duration::from_secs(number("OTW_STATS_EVERY", 15).max(1)),
            number("OTW_STATS_ROWS", 20) as usize,
            if std::env::var_os("OTW_STATS_BY_COUNT").is_some() {
                Order::Calls
            } else if std::env::var_os("OTW_STATS_BY_ALL").is_some() {
                Order::All
            } else {
                Order::Own
            },
        );
    }
    SETTINGS.with(|settings| *settings)
}

/// A call begins, when the statistics are on: what [`record`] is given.
/// (The locks keep their counts from the first one on.)
pub fn begin() -> Option<(Instant, usize)> {
    enabled().then(|| {
        crate::lock::PROFILING.store(true, std::sync::atomic::Ordering::Relaxed);
        let begun = STATS.with(|stats| stats.borrow_mut().0.begin());
        (Instant::now(), begun)
    })
}

/// The call [`begin`] began was not made after all.
pub fn forget(begun: Option<(Instant, usize)>) {
    if let Some((_, begun)) = begun {
        STATS.with(|stats| stats.borrow_mut().0.forget(begun));
    }
}

/// `name` kept for good, as a process's lock is told what its holder does
/// ([`crate::lock::BigLock::note_doing`]).
pub fn tag(name: &str) -> &'static &'static str {
    thread_local! {
        static TAGS: RefCell<HashMap<String, &'static &'static str>> = RefCell::new(HashMap::new());
    }
    TAGS.with(|tags| {
        let mut tags = tags.borrow_mut();
        if let Some(tag) = tags.get(name) {
            return *tag;
        }
        let kept: &'static str = Box::leak(name.to_string().into_boxed_str());
        let tag: &'static &'static str = Box::leak(Box::new(kept));
        tags.insert(name.to_string(), tag);
        tag
    })
}

/// What the processes' locks were held for, all the threads' reports
/// together.
#[derive(Default)]
pub(crate) struct Holds {
    /// By what the holder did: holds, microseconds.
    by_name: HashMap<&'static str, (u64, u64)>,
    stats: crate::lock::LockStats,
}

impl Holds {
    /// What a lock went through since it was last asked.
    pub(crate) fn add(&mut self, holds: Vec<(&'static str, u64, u64)>, stats: crate::lock::LockStats) {
        for (name, count, us) in holds {
            let row = self.by_name.entry(name).or_default();
            row.0 += count;
            row.1 += us;
        }
        self.stats.taken += stats.taken;
        self.stats.held_us += stats.held_us;
        self.stats.contended += stats.contended;
        self.stats.waited_us += stats.waited_us;
        self.stats.slept += stats.slept;
        self.stats.beaten += stats.beaten;
    }

    /// The `shown` longest, longest first (equal ones by name).
    pub(crate) fn longest(&self, shown: usize) -> Vec<(&'static str, u64, u64)> {
        let mut rows: Vec<(&'static str, u64, u64)> = self.by_name.iter().map(|(name, (count, us))| (*name, *count, *us)).collect();
        rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(b.0)));
        rows.truncate(shown);
        rows
    }
}

fn holds() -> std::sync::MutexGuard<'static, Holds> {
    static HOLDS: std::sync::OnceLock<std::sync::Mutex<Holds>> = std::sync::OnceLock::new();
    HOLDS.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner())
}

/// The call [`begin`] began is over. `lock`: its process's lock, whose
/// holds are printed with the thread's table.
pub fn record(name: &str, (started, begun): (Instant, usize), lock: Option<&crate::lock::BigLock>) {
    let took = started.elapsed();
    STATS.with(|stats| {
        let mut stats = stats.borrow_mut();
        stats.0.end(begun, name, took);
        let first = *stats.2.get_or_insert_with(Instant::now);
        let last = *stats.1.get_or_insert_with(Instant::now);
        let (every, shown, order) = settings();
        if last.elapsed() >= every {
            stats.1 = Some(Instant::now());
            eprintln!("[stats] {} after {:.0?}: {} calls", std::thread::current().name().unwrap_or("main"), first.elapsed(), stats.0.calls());
            for (name, row) in stats.0.sorted(order, shown) {
                eprintln!("[stats]   {name:<36} {:>9} calls {:>10.2?} own {:>10.2?}", row.calls, row.all, row.own);
            }
            if let Some(lock) = lock {
                let mut holds = holds();
                holds.add(lock.take_holds(), lock.take_stats());
                let s = holds.stats;
                eprintln!(
                    "[locks] taken {} times, held {} ms; {} waits of {} ms in all; {} slept",
                    s.taken,
                    s.held_us / 1000,
                    s.contended,
                    s.waited_us / 1000,
                    s.slept
                );
                for (name, count, us) in holds.longest(shown.min(25)) {
                    eprintln!("[locks]   {name:<36} {count:>9} holds {:>8} ms", us / 1000);
                }
            }
        }
    });
}

#[cfg(test)]
#[path = "api_stats_tests.rs"]
mod tests;
