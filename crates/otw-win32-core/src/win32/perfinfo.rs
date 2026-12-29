//! What a program asks of the machine's memory and processors' power
//! (#2132): KERNEL32's K32GetPerformanceInfo (PSAPI's GetPerformanceInfo)
//! and POWRPROF's CallNtPowerInformation. Node's process metrics and
//! Chromium's system metrics read the first; Chromium's CPU frequency
//! sampling calls the second hundreds of times.
//!
//! What Windows answers (windows-oracle `vsc2132.c`, run 51767167001 and
//! round b 51767961324, Windows Server 2025 and 2022, x86 and x64; replayed
//! by `perfinfo_tests` from testdata/vsc2132-windows.txt):
//!
//! - GetPerformanceInfo takes a size of at least its structure's (56 bytes
//!   for a 32-bit program, 104 for a 64-bit one), writes the structure
//!   without its tail padding (100 bytes) and `cb` as the structure's
//!   size, TRUE; a smaller size is FALSE, ERROR_BAD_LENGTH, nothing
//!   written. Its pages are 4 KiB; the physical pages are
//!   GlobalMemoryStatusEx's total over the page size, the available ones
//!   its available memory's, the commit limit its page file total's and
//!   the commit charge what of that is used; the peak is never below the
//!   charge; the kernel's total is its paged and non-paged pools', and the
//!   system cache and both pools are nonzero (#2156). The counts are the
//!   processes, threads and handles the system has.
//! - CallNtPowerInformation's ProcessorInformation (11) is a
//!   PROCESSOR_POWER_INFORMATION (24 bytes) per processor, in order, each
//!   clock (the maximum, the current, the limit) the CentralProcessor
//!   key's `~MHz`; too small a buffer (by a byte, or one entry of
//!   several) STATUS_BUFFER_TOO_SMALL with nothing written, a bigger one
//!   takes only the entries; no output buffer, or an input buffer,
//!   STATUS_INVALID_PARAMETER (AdministratorPowerPolicy's input of 4
//!   bytes STATUS_BUFFER_TOO_SMALL: too short for its structure; an input
//!   size without an input is none). The other levels a program reads:
//!   SystemPowerCapabilities (4, 76 bytes, GetPwrCapabilities'),
//!   SystemBatteryState (5, 32), SystemPowerPolicyCurrent (8, 232),
//!   AdministratorPowerPolicy (9, 24), SystemPowerInformation (12, 16),
//!   LastWakeTime and LastSleepTime (14, 15, 8: 0, never slept),
//!   SystemExecutionState (16, 4); each too small a buffer
//!   STATUS_BUFFER_TOO_SMALL, none STATUS_INVALID_PARAMETER. The
//!   processor power policies (18, 19, 22) are STATUS_NOT_IMPLEMENTED,
//!   every other level STATUS_INVALID_PARAMETER.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicU64, Ordering};

use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_NOACCESS: u32 = 998;
const STATUS_SUCCESS: u32 = 0;
const STATUS_NOT_IMPLEMENTED: u32 = 0xC000_0002;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;

const PAGE: u64 = 4096;
/// ProcessorInformation's PROCESSOR_POWER_INFORMATION.
const PROCESSOR_ENTRY: usize = 24;
const PROCESSOR_INFORMATION: u32 = 11;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "K32GetPerformanceInfo" | "GetPerformanceInfo" => 2,
        "CallNtPowerInformation" => 5,
        _ => return None,
    })
}

/// The machine's memory as GetPerformanceInfo counts it, in pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pages {
    pub commit_total: u64,
    pub commit_limit: u64,
    pub commit_peak: u64,
    pub physical_total: u64,
    pub physical_available: u64,
    pub system_cache: u64,
    pub kernel_paged: u64,
    pub kernel_nonpaged: u64,
}

/// The highest commit charge seen, in pages.
static PEAK: AtomicU64 = AtomicU64::new(0);

/// The pages of a machine with `total` bytes of memory, `free` of them
/// free, whose processes' working sets take `working` bytes; the page
/// file is GlobalMemoryStatusEx's (2 GiB over the memory). What is in
/// use outside processes' working sets is divided between the system
/// cache and the kernel's paged and non-paged pools (at least a page
/// each when the machine has room, as on Windows, #2156).
pub fn pages(total: u64, free: u64, working: u64) -> Pages {
    let free = free.min(total);
    let used = total - free;
    // (GlobalMemoryStatusEx's page file: the commit limit and charge the
    // kernel counts, #2341, or the memory and 2 GiB more.)
    let (limit, charge) = crate::win32::commitcharge::now(total, free);
    let commit_total = charge / PAGE;
    let peak = PEAK.fetch_max(commit_total, Ordering::Relaxed).max(commit_total);
    let physical_total = total / PAGE;
    let outside = (used.saturating_sub(working) / PAGE).max(if physical_total >= 3 { 3 } else { 0 });
    let system_cache = outside / 2;
    let kernel = outside - system_cache;
    let kernel_paged = kernel / 2;
    let kernel_nonpaged = kernel - kernel_paged;
    Pages {
        commit_total,
        commit_limit: limit / PAGE,
        commit_peak: peak,
        physical_total,
        physical_available: free / PAGE,
        system_cache,
        kernel_paged,
        kernel_nonpaged,
    }
}

/// PERFORMANCE_INFORMATION laid out for a program of `ptr` bytes'
/// pointers: the structure's size, and its bytes without the tail
/// padding (what Windows writes).
pub fn performance_information(ptr: u32, pages: &Pages, handles: u32, processes: u32, threads: u32) -> (u32, Vec<u8>) {
    let size: u32 = if ptr == 8 { 104 } else { 56 };
    let mut bytes = size.to_le_bytes().to_vec();
    if ptr == 8 {
        bytes.extend_from_slice(&[0; 4]);
    }
    let kernel = pages.kernel_paged + pages.kernel_nonpaged;
    for value in [
        pages.commit_total,
        pages.commit_limit,
        pages.commit_peak,
        pages.physical_total,
        pages.physical_available,
        pages.system_cache,
        kernel,
        pages.kernel_paged,
        pages.kernel_nonpaged,
        PAGE,
    ] {
        // (SIZE_T: a 32-bit program's counts cut to 32 bits, as there.)
        bytes.extend_from_slice(&value.to_le_bytes()[..ptr as usize]);
    }
    for count in [handles, processes, threads] {
        bytes.extend_from_slice(&count.to_le_bytes());
    }
    (size, bytes)
}

/// PROCESSOR_POWER_INFORMATION for `count` processors of `mhz`: each its
/// number, the clock as its maximum, current one and limit, and one idle
/// state (C1, the one it is in: Chromium counts such a processor as
/// active).
pub fn processor_power(count: u32, mhz: u32) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(count as usize * PROCESSOR_ENTRY);
    for number in 0..count {
        for value in [number, mhz, mhz, mhz, 1, 1] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}

/// The CentralProcessor key's `~MHz`.
fn mhz() -> u32 {
    use crate::win32::processor::{central_processor_values, Value};
    let arm64 = crate::win32::SharedState::KERNEL_ARM64 || crate::win32::arm_machine().is_some();
    central_processor_values(arm64).into_iter().find_map(|(name, value)| match (name.as_str(), value) {
        ("~MHz", Value::Dword(mhz)) => Some(mhz),
        _ => None,
    }).unwrap_or(0)
}

/// SYSTEM_POWER_POLICY (SystemPowerPolicyCurrent), as all four runs had
/// it (a machine on AC power): revision 1, its DWORDs that are not 0 by
/// offset (the power button's action, the sleep and lid policies, the
/// broadcast flags, the idle time-outs and video settings).
fn system_power_policy() -> [u8; 232] {
    const SET: [(usize, u32); 16] = [
        (0, 1), (4, 6), (40, 1), (68, 1), (72, 1), (76, 1), (80, 1), (92, 1),
        (100, 5), (112, 1), (116, 1), (124, 10), (136, 1), (140, 1), (164, 1), (188, 1),
    ];
    let mut policy = [0u8; 232];
    for (offset, value) in SET {
        policy[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    policy
}

/// How idle the processors have been since start, in percent (0 where
/// the system does not count it).
fn idleness() -> u32 {
    match crate::platform::load::cpu_times() {
        Some((all, _)) if all.total() > 0 => (all.idle * 100 / all.total()) as u32,
        _ => 0,
    }
}

/// SYSTEM_BATTERY_STATE from the machine's power status.
pub fn battery_state(status: &crate::win32::power::Status) -> [u8; 32] {
    let mut bytes = [0u8; 32];
    let present = status.battery_flag != 128 && status.battery_flag != 255;
    bytes[0] = (status.ac_line == 1) as u8;
    bytes[1] = present as u8;
    bytes[2] = (present && status.battery_flag & 8 != 0) as u8;
    bytes[3] = (present && status.ac_line == 0) as u8;
    if present {
        // (Capacities in percent of a full charge.)
        let percent = if status.battery_percent <= 100 { u32::from(status.battery_percent) } else { 0 };
        bytes[8..12].copy_from_slice(&100u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&percent.to_le_bytes());
        bytes[20..24].copy_from_slice(&status.seconds_left.to_le_bytes());
    }
    bytes
}

/// What CallNtPowerInformation's `level` gives (with nothing to set),
/// or the status it fails with whatever the buffer.
pub fn power_level(ctx: &ApiContext, level: u32, wide: bool) -> Result<Vec<u8>, u32> {
    Ok(match level {
        4 => crate::win32::power::capability_bytes().to_vec(),
        5 => battery_state(&crate::win32::power::status()).to_vec(),
        8 => system_power_policy().to_vec(),
        // ADMINISTRATOR_POWER_POLICY, as both machines had it: sleep from
        // S1 to hibernation, any video and disk timeout.
        9 => [2u32, 5, 0, u32::MAX, 0, u32::MAX].iter().flat_map(|v| v.to_le_bytes()).collect(),
        PROCESSOR_INFORMATION => processor_power(crate::win32::processor_count(ctx, wide), mhz()),
        // SYSTEM_POWER_INFORMATION: no idleness timeout, how idle the
        // processors are (percent), no time left, the active cooling mode.
        12 => {
            let mut information = vec![0u8; 16];
            information[4..8].copy_from_slice(&idleness().to_le_bytes());
            information
        }
        // The last wake and sleep (never), the execution state.
        14 | 15 => vec![0u8; 8],
        16 => vec![0u8; 4],
        18 | 19 | 22 => return Err(STATUS_NOT_IMPLEMENTED),
        _ => return Err(STATUS_INVALID_PARAMETER),
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let done = |value: u64| Some(ApiOutcome::wide(value, count));
    let ptr = memory.ptr_size();
    match name {
        // (&information, size)
        "K32GetPerformanceInfo" | "GetPerformanceInfo" => {
            let (total, free) = crate::platform::load::memory().unwrap_or((2 << 30, 1 << 30));
            let list = crate::win32::procs::api::all(ctx, memory);
            let working = list.iter().map(|info| info.working_set).sum();
            let threads = list.iter().map(|info| info.threads.len() as u32).sum();
            let handles = list.iter().map(|info| info.handles).sum();
            let (size, bytes) = performance_information(ptr, &pages(total, free, working), handles, list.len() as u32, threads);
            if (arg(1) as u32) < size {
                ctx.shared.borrow_mut().last_error = ERROR_BAD_LENGTH;
                return done(0);
            }
            if memory.write_bytes_at(arg(0), &bytes).is_none() {
                ctx.shared.borrow_mut().last_error = ERROR_NOACCESS;
                return done(0);
            }
            done(1)
        }
        // (level, input, input size, output, output size): an NTSTATUS.
        "CallNtPowerInformation" => {
            let (level, input, output, size) = (arg(0) as u32, arg(1), arg(3), arg(4) as u32);
            // (An input is a setting: AdministratorPowerPolicy's is its
            // structure, which 4 bytes are too few for; the others read
            // only. An input size without an input is no input.)
            if input != 0 {
                let status = if level == 9 && (arg(2) as u32) < 24 { STATUS_BUFFER_TOO_SMALL } else { STATUS_INVALID_PARAMETER };
                return done(u64::from(status));
            }
            let bytes = match power_level(ctx, level, ptr == 8) {
                Ok(bytes) => bytes,
                Err(status) => return done(u64::from(status)),
            };
            if output == 0 {
                return done(u64::from(STATUS_INVALID_PARAMETER));
            }
            if (size as usize) < bytes.len() {
                return done(u64::from(STATUS_BUFFER_TOO_SMALL));
            }
            let _ = memory.write_bytes_at(output, &bytes);
            done(u64::from(STATUS_SUCCESS))
        }
        _ => None,
    }
}
