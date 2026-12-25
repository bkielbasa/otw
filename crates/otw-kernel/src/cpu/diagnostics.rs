//! Diagnostics: API call statistics, the stall watchdog and return addresses on the stack.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// OTW_STATS=1: how long API calls take, by function (including the guest
/// code they call back and their waits), printed now and then.
pub(super) mod api_stats {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use std::{cell::RefCell, collections::HashMap, time::{Duration, Instant}};

    thread_local! {
        static STATS: RefCell<(HashMap<String, (u64, Duration)>, Option<Instant>, Option<Instant>)> =
            RefCell::new((HashMap::new(), None, None));
    }

    pub fn enabled() -> bool {
        thread_local! {
            static ON: bool = std::env::var_os("OTW_STATS").is_some();
        }
        ON.with(|on| *on)
    }

    pub fn record(name: &str, took: Duration) {
        STATS.with(|stats| {
            let mut stats = stats.borrow_mut();
            let entry = stats.0.entry(name.to_string()).or_default();
            entry.0 += 1;
            entry.1 += took;
            let begun = *stats.2.get_or_insert_with(Instant::now);
            let last = *stats.1.get_or_insert_with(Instant::now);
            if last.elapsed() >= Duration::from_secs(15) {
                stats.1 = Some(Instant::now());
                let mut rows: Vec<(&String, &(u64, Duration))> = stats.0.iter().collect();
                if std::env::var_os("OTW_STATS_BY_COUNT").is_some() {
                    rows.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
                } else {
                    rows.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
                }
                let calls: u64 = stats.0.values().map(|v| v.0).sum();
                eprintln!(
                    "[stats] {} after {:.0?}: {calls} calls",
                    std::thread::current().name().unwrap_or("main"),
                    begun.elapsed()
                );
                for (name, (count, total)) in rows.into_iter().take(20) {
                    eprintln!("[stats]   {name:<36} {count:>9} calls {total:>10.2?}");
                }
            }
        });
    }
}

/// The words on the stack that look like return addresses into mapped
/// code (a rough backtrace for diagnostics).
/// OTW_STALL_DUMP=N: every N seconds (three times), the process's last
/// calls (OTW_LAST_CALLS) and, at its next API call, the CPU's view of
/// its threads, for a run that stalls (#231).
pub(super) fn stall_watchdog(process: &Arc<ProcessShared>) {
    let Some(every) = std::env::var("OTW_STALL_DUMP").ok().and_then(|v| v.trim().parse::<u64>().ok()) else { return };
    let weak = Arc::downgrade(process);
    let pid = std::process::id();
    let _ = std::thread::Builder::new().name("otw-stall".into()).spawn(move || {
        for round in 1..=3u64 {
            std::thread::sleep(std::time::Duration::from_secs(every));
            let Some(process) = weak.upgrade() else { return };
            let report = process.recent.lock().unwrap_or_else(|p| p.into_inner()).as_ref().map(|r| r.report(process.first_thread())).unwrap_or_default();
            eprintln!("[stall] host process {pid} after {} s, first thread {}:\n{report}", every * round, process.first_thread());
            // Every CPU's exit state as Unicorn sees it (#345): a stop
            // that was asked for and never taken shows here.
            unsafe extern "C" {
                fn otw_dump_exit_states();
            }
            // SAFETY: reads the open engines under Unicorn's own lock.
            unsafe { otw_dump_exit_states() };
            process.dump_due.store(true, Ordering::SeqCst);
        }
    });
}

/// OTW_MEM_REPORT=N: every N seconds while the process runs, the host
/// memory its address space holds (#2208): the pool's and the rest's, and
/// its largest ranges by what the host holds of them.
pub(super) fn mem_report(process: &Arc<ProcessShared>, command_line: &str) {
    let Some(every) = std::env::var("OTW_MEM_REPORT").ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|&n| n > 0) else { return };
    let weak = Arc::downgrade(process);
    // The process by its kind (Chromium's `--type=`) or its program.
    let label: String = command_line
        .split_whitespace()
        .find(|word| word.starts_with("--type=") || word.starts_with("--utility-sub-type="))
        .map(str::to_string)
        .unwrap_or_else(|| command_line.chars().take(60).collect());
    let _ = std::thread::Builder::new().name("otw-memreport".into()).spawn(move || {
        let mut seconds = 0;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(every));
            seconds += every;
            let Some(process) = weak.upgrade() else {
                eprintln!("[mem] {seconds} s {label}: ended");
                return;
            };
            let usage = process.space.host_usage();
            let mib = |bytes: u64| bytes as f64 / (1u64 << 20) as f64;
            eprintln!(
                "[mem] {seconds} s thread {} {label}: host {:.1} MiB (pool {:.1} of {:.1} MiB, mapped in it {:.1}; other {:.1} MiB), {} ranges, {:.1} MiB mapped",
                process.first_thread(),
                mib(usage.resident()),
                mib(usage.pool_resident),
                mib(usage.pool_size),
                mib(usage.ranges.iter().filter(|r| r.pool).map(|r| r.resident).sum()),
                mib(usage.other_resident),
                usage.ranges.len(),
                mib(usage.mapped()),
            );
            let mut ranges = usage.ranges.clone();
            ranges.sort_by(|a, b| b.resident.cmp(&a.resident));
            for range in ranges.iter().take(12).filter(|r| r.resident > 0) {
                eprintln!(
                    "[mem]   {:#014x} {:>10.1} MiB mapped {:>9.1} MiB held at host {:#x}{}",
                    range.start,
                    mib(range.size),
                    mib(range.resident),
                    range.host,
                    if range.pool { " (pool)" } else { "" }
                );
            }
        }
    });
    static ALL: std::sync::Once = std::sync::Once::new();
    ALL.call_once(|| {
        let _ = std::thread::Builder::new().name("otw-memreport-all".into()).spawn(move || {
            let mut seconds = 0;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(every));
                seconds += every;
                let mut blocks: Vec<(usize, usize, usize)> =
                    crate::memory::live::blocks().into_iter().map(|(at, size)| (at, size, crate::memory::resident_at(at, size))).collect();
                blocks.sort_by(|a, b| b.2.cmp(&a.2));
                let mib = |bytes: usize| bytes as f64 / (1u64 << 20) as f64;
                eprintln!(
                    "[mem] {seconds} s all: {} blocks alive, {:.1} MiB, host holds {:.1} MiB",
                    blocks.len(),
                    mib(blocks.iter().map(|b| b.1).sum()),
                    mib(blocks.iter().map(|b| b.2).sum())
                );
                for (at, size, resident) in blocks.iter().take(16) {
                    eprintln!("[mem]   block at host {at:#x} {:>10.1} MiB, {:>9.1} MiB held", mib(*size), mib(*resident));
                }
            }
        });
    });
}

pub(super) fn stack_returns(uc: &Unicorn<'_, ()>) -> String {
    let rsp = stack_pointer(uc);
    // Up to 4 KiB of it, read a page at a time: a read that runs past the
    // stack's top fails whole, and the frames near the top matter most.
    let mut stack = Vec::new();
    let mut at = rsp;
    while stack.len() < 0x1000 {
        let mut chunk = vec![0u8; (0x1000 - (at & 0xfff)) as usize];
        if uc.mem_read(at, &mut chunk).is_err() {
            break;
        }
        at += chunk.len() as u64;
        stack.extend_from_slice(&chunk);
    }
    let regions: Vec<(u64, u64)> = uc.mem_regions().map(|r| r.iter().map(|r| (r.begin, r.end)).collect()).unwrap_or_default();
    let mut returns = Vec::new();
    let width = if engine_x64(uc) { 8 } else { 4 };
    for word in stack.chunks_exact(width) {
        let mut bytes = [0u8; 8];
        bytes[..width].copy_from_slice(word);
        let value = u64::from_le_bytes(bytes);
        if value > 0x40_0000 && value < 0x1_0000_0000 && regions.iter().any(|&(b, e)| value >= b && value <= e) {
            let mut before = [0u8; 6];
            // A call ends just before a return address: call rel32,
            // call [rip+disp32] or [reg+disp32], call [reg+disp8] (a
            // virtual call), call reg.
            if uc.mem_read(value - 6, &mut before).is_ok()
                && (before[1] == 0xE8 || before[0] == 0xFF || (before[3] == 0xFF && before[4] & 0x38 == 0x10) || before[4] == 0xFF)
            {
                returns.push(format!("{value:#x}"));
            }
        }
        if returns.len() >= 32 {
            break;
        }
    }
    returns.join(" ")
}
