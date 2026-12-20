//! The processors a program is told it has.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// The processors a program is told it has (GetSystemInfo, its affinity
/// masks, GetActiveProcessorCount, GetLogicalProcessorInformation...):
/// those its threads really run on at once, in one processor group (at
/// most 64; 32 for a 32-bit process, whose masks are 32 bits).
///
/// Never more than there are: software decides by it whether it may skip
/// what only several processors need. .NET's CoreCLR, told of one, gives
/// all threads one allocation context guarded by `inc [lock]` without a
/// `lock` prefix (its single-processor allocation helpers); run on eight
/// processors two threads took the same memory for two objects, and the
/// GC heap was corrupt (#468). Never fewer either, for the same reason.
pub fn processor_count(ctx: &ApiContext, wide: bool) -> u32 {
    ctx.shared.borrow().processors.clamp(1, if wide { 64 } else { 32 })
}

/// A mask of the first `count` processors (an affinity mask).
pub fn processor_mask(count: u32) -> u64 {
    if count >= 64 {
        u64::MAX
    } else {
        (1u64 << count) - 1
    }
}

/// The processors a new process is told of ([`SharedState::processors`]),
/// as the system that runs it sets it with [`set_machine_processors`]; 0:
/// not set, see [`default_processors`].
static MACHINE_PROCESSORS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// The processors every new process is told of from now on (the
/// bare-metal kernel's, `thread_tasks::processors`), and that the
/// registry's `NUMBER_OF_PROCESSORS` gives.
pub fn set_machine_processors(processors: u32) {
    MACHINE_PROCESSORS.store(processors.max(1), core::sync::atomic::Ordering::Relaxed);
}

/// The processors a new process is told of: as set
/// ([`set_machine_processors`]), else [`default_processors`].
pub fn machine_processors() -> u32 {
    match MACHINE_PROCESSORS.load(core::sync::atomic::Ordering::Relaxed) {
        0 => default_processors(),
        set => set,
    }
}

/// Without a system that says otherwise: under the headless runner (std),
/// [`runner_processors`] for `OTW_PARALLEL_THREADS` and the host's CPUs;
/// one otherwise (the bare-metal kernel sets its own).
fn default_processors() -> u32 {
    #[cfg(feature = "std")]
    {
        static CPUS: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
        let mut cpus = CPUS.load(core::sync::atomic::Ordering::Relaxed);
        if cpus == 0 {
            cpus = crate::platform::load::cpu_count();
            CPUS.store(cpus, core::sync::atomic::Ordering::Relaxed);
        }
        runner_processors(std::env::var("OTW_PARALLEL_THREADS").ok().as_deref(), cpus)
    }
    #[cfg(not(feature = "std"))]
    1
}

/// The most processors the headless runner tells a program of.
///
/// Each guest thread there is a host thread running a CPU emulator of its
/// own, with its own translation cache (the same decoder code translated
/// once per thread), and the build hosts that run it share their CPUs
/// between several jobs. A program's pools grow with the count (VLC's
/// H.264 decoder makes a frame thread per processor and one more, six at
/// most, #435: with six it shows 178 of a 1080p clip's 180 pictures, with
/// one 2).
pub const RUNNER_MOST_PROCESSORS: u32 = 8;

/// The processors a program under the headless runner is told of:
/// `setting` is `OTW_PARALLEL_THREADS`, `cpus` the host's. With it on
/// (not "0"), each guest thread runs on a host thread of its own, at the
/// same time as the others: the host's processors, at most
/// [`RUNNER_MOST_PROCESSORS`]. Off, the threads take turns on one host
/// thread: one. A program sizes its thread pools by it (VLC's decoder
/// makes one frame thread per processor, #435), and must never be told of
/// fewer than run its threads (CoreCLR's single-processor allocation, #468).
pub fn runner_processors(setting: Option<&str>, cpus: usize) -> u32 {
    if setting.is_some_and(|v| v != "0") {
        (cpus.max(1) as u32).min(RUNNER_MOST_PROCESSORS)
    } else {
        1
    }
}
