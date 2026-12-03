//! KERNEL32 functions of Windows 8 and 10 that current programs look up
//! with GetProcAddress at start (Firefox among them, #108), and fall back
//! from when they are missing: packaged apps, API set presence, DEP and
//! CET, the interrupt clock, prefetching, the thread's stack, process
//! information classes, and the thread start routine.
//!
//! Each answers for OTW's machine: no program runs as a packaged app, the
//! API sets are those the loader serves (an API set resolves to its host
//! DLL), a 64-bit process always has DEP and never has CET shadow stacks,
//! and OTW maps memory whole (there is nothing to prefetch).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::BTreeMap, sync::Mutex};

use super::{fail, own_process};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
/// The process is not running as a packaged app.
pub const APPMODEL_ERROR_NO_PACKAGE: u64 = 15700;

const STATUS_SUCCESS: u64 = 0;
const STATUS_INVALID_PARAMETER: u64 = 0xC000_000D;

/// PROCESS_INFORMATION_CLASS.
const MEMORY_PRIORITY: u32 = 0;
const MEMORY_EXHAUSTION: u32 = 1;
const POWER_THROTTLING: u32 = 4;
const PROTECTION_LEVEL: u32 = 7;
const LEAP_SECOND: u32 = 8;
const MACHINE_TYPE: u32 = 9;

/// MEMORY_PRIORITY_VERY_LOW .. MEMORY_PRIORITY_NORMAL.
const MEMORY_PRIORITY_NORMAL: u32 = 5;
/// PROCESS_POWER_THROTTLING_CURRENT_VERSION and its control bits
/// (EXECUTION_SPEED, IGNORE_TIMER_RESOLUTION).
const POWER_THROTTLING_VERSION: u32 = 1;
const POWER_THROTTLING_BITS: u32 = 0x1 | 0x4;
/// PROCESS_LEAP_SECOND_INFO_FLAG_ENABLE_SIXTY_SECOND.
const LEAP_SECOND_SIXTY: u32 = 1;
/// PROTECTION_LEVEL_NONE.
const PROTECTION_LEVEL_NONE: u32 = 0xFFFF_FFFE;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "IsUserCetAvailableInEnvironment" | "SetProcessDEPPolicy" | "QueryInterruptTime" | "QueryInterruptTimePrecise"
        | "IsApiSetImplemented" => 1,
        "GetCurrentPackageId" | "GetCurrentPackageFamilyName" | "GetCurrentPackagePath" | "GetCurrentThreadStackLimits"
        | "ApiSetQueryApiSetPresence" => 2,
        "ApiSetQueryApiSetPresenceEx" | "GetProcessDEPPolicy" | "BaseThreadInitThunk" => 3,
        "GetCurrentPackageInfo" | "PrefetchVirtualMemory" | "SetProcessInformation" | "GetProcessInformation" => 4,
        "VirtualAlloc2" => 7,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // ── Packaged apps: OTW runs none ──
        // (&length, buffer), (flags, &length, buffer, &count): what a
        // program not run from a package gets.
        "GetCurrentPackageId" | "GetCurrentPackageFamilyName" | "GetCurrentPackagePath" => {
            if p(0) == 0 {
                return Some(ERROR_INVALID_PARAMETER as u64);
            }
            APPMODEL_ERROR_NO_PACKAGE
        }
        "GetCurrentPackageInfo" => {
            if p(1) == 0 {
                return Some(ERROR_INVALID_PARAMETER as u64);
            }
            APPMODEL_ERROR_NO_PACKAGE
        }

        // ── API sets ──
        // (&namespace, &present): NTSTATUS. Present when the loader would
        // load it: an api-ms-win-/ext-ms-win- set it has a host for.
        "ApiSetQueryApiSetPresence" => {
            if p(0) == 0 || p(1) == 0 {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let set = unicode_string(memory, p(0));
            let _ = memory.write_bytes(p(1), &[api_set_present(&set) as u8]);
            STATUS_SUCCESS
        }
        // (&namespace, &in schema, &present): the name without ".dll".
        "ApiSetQueryApiSetPresenceEx" => {
            if p(0) == 0 || p(1) == 0 || p(2) == 0 {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let set = unicode_string(memory, p(0));
            if set.contains('.') {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let present = api_set_present(&set) as u8;
            let _ = memory.write_bytes(p(1), &[present]);
            let _ = memory.write_bytes(p(2), &[present]);
            STATUS_SUCCESS
        }
        // (name): BOOL.
        "IsApiSetImplemented" => {
            let set = super::read_text(memory, p(0), false);
            u64::from(!set.contains('.') && api_set_present(&set))
        }

        // ── DEP and CET ──
        // "Supported for 32-bit processes only. If this function is called
        // on a 64-bit process, it fails with ERROR_NOT_SUPPORTED" (a 64-bit
        // process always has DEP); the same for asking.
        "SetProcessDEPPolicy" | "GetProcessDEPPolicy" => fail(ctx, ERROR_NOT_SUPPORTED),
        // (environment): user-mode CET (shadow stacks) is not offered.
        "IsUserCetAvailableInEnvironment" => 0,

        // ── Clocks ──
        // (&time): 100 ns units since the machine started (the interrupt
        // time counts sleep, as the unbiased one does not; OTW's machine
        // does not sleep).
        "QueryInterruptTime" | "QueryInterruptTimePrecise" => {
            let _ = memory.write_u64(p(0), crate::win32::clock::uptime_us() * 10);
            0
        }

        // ── Memory ──
        // (process, count, ranges, flags): a hint. OTW maps memory whole;
        // there is nothing to read in ahead.
        "PrefetchVirtualMemory" => {
            if a[3] != 0 || (a[1] != 0 && p(2) == 0) {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            if own_process(ctx, a[0]).is_none() {
                return Some(fail(ctx, ERROR_INVALID_HANDLE));
            }
            1
        }
        "VirtualAlloc2" => super::alloc2::virtual_alloc2(ctx, memory, a),
        // (&low, &high): the stack's reservation, from the TEB: its
        // DeallocationStack (or StackLimit, where OTW maps the stack
        // whole) and StackBase.
        "GetCurrentThreadStackLimits" => {
            let (low, high) = stack_limits(memory);
            let _ = memory.write_ptr(p(0), low);
            let _ = memory.write_ptr(p(1), high);
            0
        }

        // ── Process information classes ──
        // (process, class, information, size)
        "SetProcessInformation" | "GetProcessInformation" => {
            let pid = match own_process(ctx, a[0]) {
                Some(true) => ctx.shared.borrow().pid,
                Some(false) => match crate::win32::sync::process_id(ctx, p(0)) {
                    Some(pid) => pid,
                    None => return Some(fail(ctx, ERROR_INVALID_HANDLE)),
                },
                None => return Some(fail(ctx, ERROR_INVALID_HANDLE)),
            };
            let x64 = if pid == ctx.shared.borrow().pid {
                ctx.shared.borrow().x64
            } else {
                crate::win32::procs::find(pid).is_none_or(|info| info.x64)
            };
            let result = if name == "SetProcessInformation" {
                set_information(memory, pid, p(1), p(2), p(3))
            } else {
                get_information(memory, pid, x64, p(1), p(2), p(3))
            };
            match result {
                Ok(()) => 1,
                Err(code) => fail(ctx, code),
            }
        }
        _ => return None,
    })
}

/// BaseThreadInitThunk's system call: reached from its machine code
/// (`native`) when the thread's routine returned, with its exit code
/// first. The thread ends (the process, if it was the last one).
pub fn thread_returned(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u64) -> Option<ApiOutcome> {
    crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("ExitThread".into()), &[code as u32], 0)
        .map(|outcome| ApiOutcome { arg_count: 3, ..outcome })
}

/// The text of a UNICODE_STRING at `va`.
fn unicode_string(memory: &mut dyn GuestMemory, va: u32) -> String {
    let length = memory.read_bytes(va, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])) as usize;
    let buffer = if memory.ptr_size() == 8 { memory.read_u64(va + 8).unwrap_or(0) as u32 } else { memory.read_u32(va + 4).unwrap_or(0) };
    let bytes = memory.read_bytes(buffer, length & !1).unwrap_or_default();
    let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// Whether the API set `name` (with or without ".dll") is there: what
/// the loader loads (`api_set_host`).
pub fn api_set_present(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let base = lower.split('.').next().unwrap_or("");
    (base.starts_with("api-ms-win-") || base.starts_with("ext-ms-win-")) && crate::win32::api_set_host(base).is_some()
}

/// The running thread's stack: (DeallocationStack or StackLimit,
/// StackBase).
fn stack_limits(memory: &mut dyn GuestMemory) -> (u64, u64) {
    let teb = memory.current_tib();
    if memory.ptr_size() == 8 {
        let base = memory.read_u64(teb + 0x08).unwrap_or(0);
        let limit = memory.read_u64(teb + 0x10).unwrap_or(0);
        let deallocation = memory.read_u64(teb + 0x1478).unwrap_or(0);
        (if deallocation != 0 && deallocation <= limit { deallocation } else { limit }, base)
    } else {
        let base = memory.read_u32(teb + 0x04).unwrap_or(0) as u64;
        let limit = memory.read_u32(teb + 0x08).unwrap_or(0) as u64;
        let deallocation = memory.read_u32(teb + 0xE0C).unwrap_or(0) as u64;
        (if deallocation != 0 && deallocation <= limit { deallocation } else { limit }, base)
    }
}

/// What SetProcessInformation set for a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub memory_priority: u32,
    /// PROCESS_POWER_THROTTLING_STATE: control and state masks.
    pub throttling: (u32, u32),
    pub leap_seconds: u32,
    /// Fail fast when a commit fails (PROCESS_MEMORY_EXHAUSTION_INFO).
    pub fail_fast_on_commit: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { memory_priority: MEMORY_PRIORITY_NORMAL, throttling: (0, 0), leap_seconds: 0, fail_fast_on_commit: false }
    }
}

/// Every process's settings, by process id: the parent sets its
/// children's (Firefox throttles its background content processes).
fn settings() -> std::sync::MutexGuard<'static, BTreeMap<u32, Settings>> {
    static SETTINGS: Mutex<BTreeMap<u32, Settings>> = Mutex::new(BTreeMap::new());
    SETTINGS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A process's settings.
pub fn settings_of(pid: u32) -> Settings {
    settings().get(&pid).copied().unwrap_or_default()
}

/// The process ended: its settings go.
pub fn forget(pid: u32) {
    settings().remove(&pid);
}

fn set_information(memory: &mut dyn GuestMemory, pid: u32, class: u32, at: u32, size: u32) -> Result<(), u32> {
    let mut words = |count: u32| -> Result<Vec<u32>, u32> {
        if size != count * 4 {
            return Err(ERROR_BAD_LENGTH);
        }
        let bytes = memory.read_bytes(at, size as usize).ok_or(ERROR_INVALID_PARAMETER)?;
        Ok(bytes.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect())
    };
    let mut current = settings_of(pid);
    match class {
        // MEMORY_PRIORITY_INFORMATION: VERY_LOW (1) to NORMAL (5).
        MEMORY_PRIORITY => {
            let priority = words(1)?[0];
            if !(1..=MEMORY_PRIORITY_NORMAL).contains(&priority) {
                return Err(ERROR_INVALID_PARAMETER);
            }
            current.memory_priority = priority;
        }
        // PROCESS_MEMORY_EXHAUSTION_INFO: version 1, type 0 (fail fast on
        // commit failure), value 0 or 1; 16 bytes in a 64-bit process.
        MEMORY_EXHAUSTION => {
            let expected = if memory.ptr_size() == 8 { 16 } else { 12 };
            if size != expected {
                return Err(ERROR_BAD_LENGTH);
            }
            let bytes = memory.read_bytes(at, size as usize).ok_or(ERROR_INVALID_PARAMETER)?;
            let version = u16::from_le_bytes([bytes[0], bytes[1]]);
            let kind = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
            let value = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
            if version != 1 || kind != 0 || value > 1 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            current.fail_fast_on_commit = value == 1;
        }
        // PROCESS_POWER_THROTTLING_STATE: version, control mask, state
        // mask (within the control mask).
        POWER_THROTTLING => {
            let values = words(3)?;
            let (version, control, state) = (values[0], values[1], values[2]);
            if version != POWER_THROTTLING_VERSION || control & !POWER_THROTTLING_BITS != 0 || state & !control != 0 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            current.throttling = (control, state);
        }
        // PROCESS_LEAP_SECOND_INFO: flags, reserved.
        LEAP_SECOND => {
            let values = words(2)?;
            if values[0] & !LEAP_SECOND_SIXTY != 0 || values[1] != 0 {
                return Err(ERROR_INVALID_PARAMETER);
            }
            current.leap_seconds = values[0];
        }
        _ => return Err(ERROR_INVALID_PARAMETER),
    }
    settings().insert(pid, current);
    Ok(())
}

fn get_information(memory: &mut dyn GuestMemory, pid: u32, x64: bool, class: u32, at: u32, size: u32) -> Result<(), u32> {
    let current = settings_of(pid);
    let words: Vec<u32> = match class {
        MEMORY_PRIORITY => vec![current.memory_priority],
        POWER_THROTTLING => vec![POWER_THROTTLING_VERSION, current.throttling.0, current.throttling.1],
        LEAP_SECOND => vec![current.leap_seconds, 0],
        PROTECTION_LEVEL => vec![PROTECTION_LEVEL_NONE],
        // PROCESS_MACHINE_INFORMATION: the machine (AMD64 or i386), then
        // MACHINE_ATTRIBUTES: UserEnabled, plus KernelEnabled for the
        // machine's own and Wow64Container for 32-bit code.
        MACHINE_TYPE => {
            let (machine, attributes) = if x64 { (0x8664u32, 0x1 | 0x2) } else { (0x014C, 0x1 | 0x4) };
            vec![machine, attributes]
        }
        _ => return Err(ERROR_INVALID_PARAMETER),
    };
    if size != words.len() as u32 * 4 {
        return Err(ERROR_BAD_LENGTH);
    }
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    memory.write_bytes(at, &bytes).ok_or(ERROR_INVALID_PARAMETER)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::{call, last_error, wide, x64};

    #[test]
    fn no_program_is_a_packaged_app() {
        let (ctx, mut memory) = x64();
        for name in ["GetCurrentPackageId", "GetCurrentPackageFamilyName", "GetCurrentPackagePath"] {
            assert_eq!(call(&ctx, &mut memory, name, &[0x1000, 0]), APPMODEL_ERROR_NO_PACKAGE, "{name}");
            assert_eq!(call(&ctx, &mut memory, name, &[0, 0]), ERROR_INVALID_PARAMETER as u64, "{name}");
        }
        assert_eq!(call(&ctx, &mut memory, "GetCurrentPackageInfo", &[0, 0x1000, 0, 0x1008]), APPMODEL_ERROR_NO_PACKAGE);
    }

    /// A UNICODE_STRING at 0x1000 naming `text` (at 0x1100).
    fn namespace(memory: &mut dyn GuestMemory, text: &str) {
        let bytes = wide(text);
        let _ = memory.write_bytes(0x1100, &bytes);
        let length = (bytes.len() - 2) as u16;
        let _ = memory.write_bytes(0x1000, &[length.to_le_bytes(), (length + 2).to_le_bytes()].concat());
        let _ = memory.write_u64(0x1008, 0x1100);
    }

    #[test]
    fn api_sets_are_present_when_the_loader_has_them() {
        let (ctx, mut memory) = x64();
        for (set, present) in [
            ("api-ms-win-core-synch-l1-2-0", 1),
            ("api-ms-win-core-apiquery-l1-1-0.dll", 1),
            ("ext-ms-win-ntuser-window-l1-1-0", 1),
            ("kernel32", 0),
            ("api-ms-onecoreuap-print-render-l1-1-0", 0),
        ] {
            namespace(&mut memory, set);
            let _ = memory.write_bytes(0x2000, &[0xAA]);
            assert_eq!(call(&ctx, &mut memory, "ApiSetQueryApiSetPresence", &[0x1000, 0x2000]), STATUS_SUCCESS);
            assert_eq!(memory.read_bytes(0x2000, 1).unwrap()[0], present, "{set}");
        }
        assert_eq!(call(&ctx, &mut memory, "ApiSetQueryApiSetPresence", &[0x1000, 0]), STATUS_INVALID_PARAMETER);
        // The Ex form takes no extension.
        namespace(&mut memory, "api-ms-win-core-synch-l1-2-0.dll");
        assert_eq!(call(&ctx, &mut memory, "ApiSetQueryApiSetPresenceEx", &[0x1000, 0x2000, 0x2001]), STATUS_INVALID_PARAMETER);
        namespace(&mut memory, "api-ms-win-core-synch-l1-2-0");
        assert_eq!(call(&ctx, &mut memory, "ApiSetQueryApiSetPresenceEx", &[0x1000, 0x2000, 0x2001]), STATUS_SUCCESS);
        assert_eq!(memory.read_bytes(0x2000, 2).unwrap(), [1, 1]);
        let _ = memory.write_bytes(0x3000, b"api-ms-win-core-file-l1-1-0\0");
        assert_eq!(call(&ctx, &mut memory, "IsApiSetImplemented", &[0x3000]), 1);
        let _ = memory.write_bytes(0x3000, b"api-ms-win-core-file-l1-1-0.dll\0");
        assert_eq!(call(&ctx, &mut memory, "IsApiSetImplemented", &[0x3000]), 0);
    }

    #[test]
    fn a_64_bit_process_cannot_set_its_dep_and_has_no_cet() {
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "SetProcessDEPPolicy", &[1]), 0);
        assert_eq!(last_error(&ctx), ERROR_NOT_SUPPORTED);
        assert_eq!(call(&ctx, &mut memory, "IsUserCetAvailableInEnvironment", &[0]), 0);
    }

    #[test]
    fn interrupt_time_counts_100_ns_since_start() {
        let (ctx, mut memory) = x64();
        let before = crate::win32::clock::uptime_us() * 10;
        call(&ctx, &mut memory, "QueryInterruptTime", &[0x1000]);
        let time = memory.read_u64(0x1000).unwrap();
        assert!(time >= before && time <= crate::win32::clock::uptime_us() * 10);
    }

    #[test]
    fn prefetching_is_a_hint_that_checks_its_arguments() {
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "PrefetchVirtualMemory", &[u64::MAX, 1, 0x1000, 0]), 1);
        assert_eq!(call(&ctx, &mut memory, "PrefetchVirtualMemory", &[u64::MAX, 1, 0x1000, 1]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        assert_eq!(call(&ctx, &mut memory, "PrefetchVirtualMemory", &[u64::MAX, 1, 0, 0]), 0);
        assert_eq!(call(&ctx, &mut memory, "PrefetchVirtualMemory", &[0x1234, 1, 0x1000, 0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
    }

    #[test]
    fn the_stack_limits_come_from_the_teb() {
        let (ctx, mut memory) = x64();
        let teb = memory.current_tib();
        let _ = memory.write_u64(teb + 0x08, 0x20_0000);
        let _ = memory.write_u64(teb + 0x10, 0x10_0000);
        call(&ctx, &mut memory, "GetCurrentThreadStackLimits", &[0x1000, 0x1008]);
        assert_eq!((memory.read_u64(0x1000).unwrap(), memory.read_u64(0x1008).unwrap()), (0x10_0000, 0x20_0000));
        // The reservation's start, when the TEB has it.
        let _ = memory.write_u64(teb + 0x1478, 0xF_0000);
        call(&ctx, &mut memory, "GetCurrentThreadStackLimits", &[0x1000, 0x1008]);
        assert_eq!(memory.read_u64(0x1000).unwrap(), 0xF_0000);
    }

    #[test]
    fn process_information_is_kept_and_checked() {
        let (ctx, mut memory) = x64();
        ctx.shared.borrow_mut().pid = 0x7_7100;
        let set = |memory: &mut dyn GuestMemory, ctx: &ApiContext, class: u64, words: &[u32]| {
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            let _ = memory.write_bytes(0x1000, &bytes);
            crate::win32::nt6::call(ctx, memory, "SetProcessInformation", &[u64::MAX, class, 0x1000, bytes.len() as u64]).unwrap().wide.unwrap()
        };
        // EcoQoS on, then read back.
        assert_eq!(set(&mut memory, &ctx, 4, &[1, 1, 1]), 1);
        assert_eq!(call(&ctx, &mut memory, "GetProcessInformation", &[u64::MAX, 4, 0x2000, 12]), 1);
        assert_eq!(memory.read_bytes(0x2000, 12).unwrap(), [1u32, 1, 1].iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        // A state outside the control mask, a wrong version, a wrong size.
        assert_eq!(set(&mut memory, &ctx, 4, &[1, 0, 1]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        assert_eq!(set(&mut memory, &ctx, 4, &[2, 1, 1]), 0);
        assert_eq!(set(&mut memory, &ctx, 4, &[1, 1]), 0);
        assert_eq!(last_error(&ctx), ERROR_BAD_LENGTH);
        // Memory priority: normal until set; 1 to 5.
        assert_eq!(call(&ctx, &mut memory, "GetProcessInformation", &[u64::MAX, 0, 0x2000, 4]), 1);
        assert_eq!(memory.read_u32(0x2000), Some(5));
        assert_eq!(set(&mut memory, &ctx, 0, &[2]), 1);
        assert_eq!(settings_of(0x7_7100).memory_priority, 2);
        assert_eq!(set(&mut memory, &ctx, 0, &[6]), 0);
        // The machine: AMD64, user and kernel mode.
        assert_eq!(call(&ctx, &mut memory, "GetProcessInformation", &[u64::MAX, 9, 0x2000, 8]), 1);
        assert_eq!((memory.read_u32(0x2000), memory.read_u32(0x2004)), (Some(0x8664), Some(3)));
        // Classes that are not set this way.
        assert_eq!(set(&mut memory, &ctx, 9, &[0x8664, 3]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        assert_eq!(call(&ctx, &mut memory, "SetProcessInformation", &[0x1234, 0, 0x1000, 4]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
        forget(0x7_7100);
        assert_eq!(settings_of(0x7_7100), Settings::default());
    }
}
