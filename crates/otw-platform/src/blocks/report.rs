//! `OTW_TRACE_BLOCKS=1`: what the log says every five seconds.

use super::{counted, name, Kind};
use std::collections::HashMap;
use std::panic::Location;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How many places and threads a report names at most.
const PLACES: usize = 40;
const THREADS: usize = 16;

struct Last {
    at: Instant,
    /// What each place had counted at the last report.
    places: HashMap<(u8, &'static str, u32), u64>,
    /// The process's switches (voluntary, involuntary) and CPU time (ms).
    process: (u64, u64, u64),
    /// Each host thread's switches (voluntary, involuntary).
    threads: HashMap<u32, (u64, u64)>,
}

static LAST: Mutex<Option<Last>> = Mutex::new(None);

/// The process's context switches (voluntary, involuntary) and the CPU
/// time it used (ms), ended threads included.
#[cfg(unix)]
pub fn process() -> (u64, u64, u64) {
    let mut usage: libc::rusage = unsafe { core::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
        return (0, 0, 0);
    }
    let ms = |t: libc::timeval| t.tv_sec as u64 * 1000 + t.tv_usec as u64 / 1000;
    (usage.ru_nvcsw as u64, usage.ru_nivcsw as u64, ms(usage.ru_utime) + ms(usage.ru_stime))
}

#[cfg(not(unix))]
pub fn process() -> (u64, u64, u64) {
    (0, 0, 0)
}

/// Each host thread alive: its id, its name and its switches (voluntary,
/// involuntary). Linux only.
fn threads() -> Vec<(u32, String, (u64, u64))> {
    let mut all = Vec::new();
    let Ok(tasks) = ::std::fs::read_dir("/proc/self/task") else {
        return all;
    };
    for task in tasks.flatten() {
        let Some(tid) = task.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(status) = ::std::fs::read_to_string(task.path().join("status")) else {
            continue;
        };
        let field = |name: &str| status.lines().find_map(|line| line.strip_prefix(name)).map(|rest| rest.trim().to_string());
        let number = |name: &str| field(name).and_then(|value| value.parse::<u64>().ok()).unwrap_or(0);
        all.push((tid, field("Name:").unwrap_or_default(), (number("voluntary_ctxt_switches:"), number("nonvoluntary_ctxt_switches:"))));
    }
    all
}

/// Say what was counted since the last report, if five seconds passed
/// (one thread says it; another that comes meanwhile goes on).
pub(super) fn due() {
    let Ok(mut last) = LAST.try_lock() else {
        return;
    };
    let now = Instant::now();
    let Some(before) = last.as_mut() else {
        *last = Some(Last { at: now, places: HashMap::new(), process: process(), threads: threads().into_iter().map(|(tid, _, n)| (tid, n)).collect() });
        return;
    };
    let passed = now.duration_since(before.at);
    if passed < Duration::from_secs(5) {
        return;
    }
    let secs = passed.as_secs_f64();
    let mut lines: Vec<(Kind, &'static Location<'static>, u64)> = Vec::new();
    for (kind, place, n) in counted() {
        let since = n - before.places.insert((kind as u8, place.file(), place.line()), n).unwrap_or(0);
        if since != 0 {
            lines.push((kind, place, since));
        }
    }
    lines.sort_by_key(|&(_, _, n)| core::cmp::Reverse(n));
    let process = process();
    let was = core::mem::replace(&mut before.process, process);
    let mut text = format!(
        "[blocks] {secs:.1} s: {} voluntary and {} involuntary switches, {} ms of CPU\n",
        process.0 - was.0,
        process.1 - was.1,
        process.2 - was.2
    );
    for (kind, place, n) in lines.into_iter().take(PLACES) {
        text.push_str(&format!("[blocks] {n:>8} {:<14} {}:{}\n", name(kind), place.file(), place.line()));
    }
    let mut busiest: Vec<(u32, String, (u64, u64))> = Vec::new();
    let alive = threads();
    let count = alive.len();
    let mut seen = HashMap::new();
    for (tid, name, n) in alive {
        let was = before.threads.get(&tid).copied().unwrap_or((0, 0));
        seen.insert(tid, n);
        busiest.push((tid, name, (n.0.saturating_sub(was.0), n.1.saturating_sub(was.1))));
    }
    before.threads = seen;
    busiest.sort_by_key(|&(_, _, (voluntary, _))| core::cmp::Reverse(voluntary));
    for (tid, name, (voluntary, involuntary)) in busiest.into_iter().take(THREADS).filter(|(_, _, (voluntary, _))| *voluntary != 0) {
        text.push_str(&format!("[blocks] thread {tid} ({name}) of {count}: {voluntary} voluntary, {involuntary} involuntary\n"));
    }
    before.at = now;
    drop(last);
    ::std::eprint!("{text}");
}
