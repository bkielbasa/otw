//! Where the processors' time goes: each timer interrupt (1000 a second
//! on every CPU) charges a millisecond to the CPU's idle time, or to the
//! task it interrupted: the kernel or program code, and the process that
//! task runs (`sched::Task::pid`). Task Manager, `GetProcessTimes`,
//! `GetSystemTimes` and `NtQuerySystemInformation` read these counts
//! (`otw_vm::platform::load`). Counted without locks: an interrupt only
//! adds.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use otw_vm::platform::load::CpuTimes;

use crate::apic::MAX_CPUS;

/// Microseconds a timer interrupt stands for.
const TICK_US: u64 = 1000;

struct Cpu {
    idle: AtomicU64,
    kernel: AtomicU64,
    user: AtomicU64,
}

static CPUS: [Cpu; MAX_CPUS] = [const { Cpu { idle: AtomicU64::new(0), kernel: AtomicU64::new(0), user: AtomicU64::new(0) } }; MAX_CPUS];

/// Processes' counts, by slot: the process id (0: free), user and kernel
/// microseconds.
const SLOTS: usize = 1024;
static PIDS: [AtomicU32; SLOTS] = [const { AtomicU32::new(0) }; SLOTS];
static USER: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
static KERNEL: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];

fn start(pid: u32) -> usize {
    (pid as usize).wrapping_mul(2654435761) % SLOTS
}

/// A slot once taken by a process that ended (free to take again; a
/// probe goes past it).
const ENDED: u32 = 1;

/// The slot process `pid` counts in, taken if it has none (None: full).
fn slot(pid: u32, take: bool) -> Option<usize> {
    let first = start(pid);
    let mut reusable = None;
    for n in 0..SLOTS {
        let i = (first + n) % SLOTS;
        let owner = PIDS[i].load(Ordering::Relaxed);
        if owner == pid {
            return Some(i);
        }
        if owner == ENDED && reusable.is_none() {
            reusable = Some(i);
        }
        if owner == 0 {
            break;
        }
    }
    if !take {
        return None;
    }
    // Not there: the first ended slot on the way, else a free one.
    for n in 0..SLOTS {
        let i = reusable.unwrap_or((first + n) % SLOTS);
        let free = PIDS[i].load(Ordering::Relaxed);
        if (free == 0 || free == ENDED) && PIDS[i].compare_exchange(free, pid, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
            USER[i].store(0, Ordering::Relaxed);
            KERNEL[i].store(0, Ordering::Relaxed);
            return Some(i);
        }
        reusable = None;
    }
    None
}

/// A timer interrupt on CPU `cpu`: it was idle, or running process
/// `pid`'s code (`user`) or the kernel's for it (`pid` 0: the kernel's
/// own work, such as the desktop, charged to the System process as
/// Windows charges its kernel threads, so the processes and System Idle
/// Process add up to the machine's busy and idle time, #2005).
pub fn tick(cpu: usize, idle: bool, user: bool, pid: u32) {
    let Some(counts) = CPUS.get(cpu) else { return };
    if idle {
        counts.idle.fetch_add(TICK_US, Ordering::Relaxed);
        return;
    }
    if user { &counts.user } else { &counts.kernel }.fetch_add(TICK_US, Ordering::Relaxed);
    let pid = if pid == 0 { otw_vm::win32::procs::api::SYSTEM_PID } else { pid };
    if let Some(i) = slot(pid, true) {
        if user { &USER[i] } else { &KERNEL[i] }.fetch_add(TICK_US, Ordering::Relaxed);
    }
}

/// Process `pid` ended: its slot is free again (its times are not asked
/// for after its end).
pub fn forget(pid: u32) {
    if let Some(i) = slot(pid, false) {
        // A probe must not stop there: the slot keeps a marker no process
        // of the kernel's has (their ids are 0x1000 and up).
        PIDS[i].store(ENDED, Ordering::Relaxed);
    }
}

pub fn process_times(pid: u32) -> Option<(u64, u64)> {
    let i = slot(pid, false)?;
    Some((USER[i].load(Ordering::Relaxed), KERNEL[i].load(Ordering::Relaxed)))
}

pub fn cpu_times(count: usize) -> (CpuTimes, Vec<CpuTimes>) {
    let each: Vec<CpuTimes> = CPUS[..count.min(MAX_CPUS)]
        .iter()
        .map(|c| CpuTimes { idle: c.idle.load(Ordering::Relaxed), kernel: c.kernel.load(Ordering::Relaxed), user: c.user.load(Ordering::Relaxed) })
        .collect();
    let all = each.iter().fold(CpuTimes::default(), |a, c| CpuTimes { idle: a.idle + c.idle, kernel: a.kernel + c.kernel, user: a.user + c.user });
    (all, each)
}
