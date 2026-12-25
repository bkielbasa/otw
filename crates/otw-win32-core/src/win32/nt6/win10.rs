//! KERNEL32 functions of Windows 8 and 10 that current programs look up
//! with GetProcAddress at start (Firefox among them, #108), and fall back
//! from when they are missing: packaged apps, API set presence, DEP and
//! CET, the interrupt clock, prefetching, the thread's stack, process
//! information classes, and the thread start routine.
//!
//! Each answers for OTW's machine: no program runs as a packaged app, the
//! API sets are those the loader serves (an API set resolves to its host
//! DLL), a 64-bit process always has DEP (a 32-bit one has it as the
//! system policy and its image say, and may set it as on Windows), no
//! process has CET shadow stacks, and OTW maps memory whole (there is
//! nothing to prefetch). 32-bit processes get these too (#116), but the
//! thread start routine, which is x64 code.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::BTreeMap, sync::Mutex};

use super::{fail, own_process};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const ERROR_ACCESS_DENIED: u32 = 5;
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
        "GetSystemDEPPolicy" => 0,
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
            // (The length's out whole: one at an address whose low half
            // is 0 is no NULL, #2028.)
            if a[0] == 0 {
                return Some(ERROR_INVALID_PARAMETER as u64);
            }
            APPMODEL_ERROR_NO_PACKAGE
        }
        "GetCurrentPackageInfo" => {
            if a[1] == 0 {
                return Some(ERROR_INVALID_PARAMETER as u64);
            }
            APPMODEL_ERROR_NO_PACKAGE
        }

        // ── API sets ──
        // (&namespace, &present): NTSTATUS. Present when the loader would
        // load it: an api-ms-win-/ext-ms-win- set it has a host for.
        "ApiSetQueryApiSetPresence" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let set = unicode_string(memory, a[0]);
            let _ = memory.write_bytes_at(a[1], &[api_set_present(&set) as u8]);
            STATUS_SUCCESS
        }
        // (&namespace, &in schema, &present): the name without ".dll".
        "ApiSetQueryApiSetPresenceEx" => {
            if a[0] == 0 || a[1] == 0 || a[2] == 0 {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let set = unicode_string(memory, a[0]);
            if set.contains('.') {
                return Some(STATUS_INVALID_PARAMETER);
            }
            let present = api_set_present(&set) as u8;
            let _ = memory.write_bytes_at(a[1], &[present]);
            let _ = memory.write_bytes_at(a[2], &[present]);
            STATUS_SUCCESS
        }
        // (name): BOOL.
        "IsApiSetImplemented" => {
            let set = super::read_text_at(memory, a[0], false);
            u64::from(!set.contains('.') && api_set_present(&set))
        }

        // ── DEP and CET ──
        // "Supported for 32-bit processes only. If this function is called
        // on a 64-bit process, it fails with ERROR_NOT_SUPPORTED" (a 64-bit
        // process always has DEP); the same for asking.
        "SetProcessDEPPolicy" | "GetProcessDEPPolicy" if ctx.shared.borrow().x64 => fail(ctx, ERROR_NOT_SUPPORTED),
        // (flags): a 32-bit process's, see `Dep::set`; the CPU back end
        // follows a change.
        "SetProcessDEPPolicy" => {
            let mut dep = dep_of(ctx, memory);
            match dep.set(p(0)) {
                Ok(change) => {
                    ctx.shared.borrow_mut().nt6.dep = Some(dep);
                    if let Some(on) = change {
                        let done = memory.set_keep_data_from_running(on);
                        if std::env::var_os("OTW_TRACE_DEP").is_some() {
                            let how = if done { "" } else { " (recorded only: the CPU back end cannot change it now)" };
                            eprintln!("[dep] SetProcessDEPPolicy({:#x}): DEP {}{how}", p(0), if on { "on" } else { "off" });
                        }
                    }
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (process, &flags, &permanent): this process's; OTW does not
        // keep another's.
        "GetProcessDEPPolicy" => {
            match own_process(ctx, a[0]) {
                Some(true) => {}
                Some(false) => return Some(fail(ctx, ERROR_NOT_SUPPORTED)),
                None => return Some(fail(ctx, ERROR_INVALID_HANDLE)),
            }
            if p(1) == 0 || p(2) == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let dep = dep_of(ctx, memory);
            let _ = memory.write_u32(p(1), dep.flags()); // guard: values (a 32-bit program's: a 64-bit one is refused above)
            let _ = memory.write_u32(p(2), u32::from(dep.permanent)); // guard: values (a 32-bit program's)
            1
        }
        // (): DEP_SYSTEM_POLICY_TYPE, OTW_DEP's (OptIn by default).
        "GetSystemDEPPolicy" => u64::from(system_dep_policy(&std::env::var("OTW_DEP").unwrap_or_default())),
        // (environment): user-mode CET (shadow stacks) is not offered.
        "IsUserCetAvailableInEnvironment" => 0,

        // ── Clocks ──
        // (&time): 100 ns units since the machine started (the interrupt
        // time counts sleep, as the unbiased one does not; OTW's machine
        // does not sleep).
        "QueryInterruptTime" | "QueryInterruptTimePrecise" => {
            let _ = memory.write_u64_at(a[0], crate::win32::clock::uptime_us() * 10);
            0
        }

        // ── Memory ──
        // (process, count, ranges, flags): a hint, taken as one. Windows
        // reads the ranges' pages in; OTW reads a mapped file's pages when
        // they are touched. Firefox prefetches its whole 172 MB xul.dll
        // mapped as an image (and parts of omni.ja): reading it in made a
        // cold start on a 35 MB/s disk 10 s instead of 7 s, as it touches
        // half of it (#1973).
        "PrefetchVirtualMemory" => {
            // (The ranges whole: an array at an address whose low half
            // is 0 is no NULL, #2028.)
            if a[3] != 0 || (a[1] != 0 && a[2] == 0) {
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
            // The outs whole: on a stack above 4 GiB (#1963).
            let _ = memory.write_ptr_at(a[0], low);
            let _ = memory.write_ptr_at(a[1], high);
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
            // (The information whole, #2028.)
            let result = if name == "SetProcessInformation" {
                set_information(memory, pid, p(1), a[2], p(3))
            } else {
                get_information(memory, pid, x64, p(1), a[2], p(3))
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

/// DEP_SYSTEM_POLICY_TYPE.
pub const DEP_ALWAYS_OFF: u32 = 0;
pub const DEP_ALWAYS_ON: u32 = 1;
pub const DEP_OPT_IN: u32 = 2;
pub const DEP_OPT_OUT: u32 = 3;

/// SetProcessDEPPolicy's and GetProcessDEPPolicy's flags.
const PROCESS_DEP_ENABLE: u32 = 0x1;
const PROCESS_DEP_DISABLE_ATL_THUNK_EMULATION: u32 = 0x2;

/// The system's DEP policy for an `OTW_DEP` setting (`pe::dep_for`).
pub fn system_dep_policy(mode: &str) -> u32 {
    match mode.to_ascii_lowercase().as_str() {
        "alwaysoff" => DEP_ALWAYS_OFF,
        "alwayson" => DEP_ALWAYS_ON,
        "optout" => DEP_OPT_OUT,
        _ => DEP_OPT_IN,
    }
}

/// A 32-bit process's DEP, as Windows keeps it (its execute options).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dep {
    /// Data may not run as code.
    pub enabled: bool,
    /// ATL thunk emulation is off (the code ATL 7.1 and older writes into
    /// data is not emulated when it faults).
    pub atl_thunks_off: bool,
    /// The setting can no longer change.
    pub permanent: bool,
}

impl Dep {
    /// At the start, under the system policy `policy`: on or off as the
    /// CPU back end has it (`enabled`, `pe::dep_for`'s choice). An image
    /// marked NX_COMPAT gets DEP for good, with ATL thunk emulation off
    /// (Windows Vista SP1 and later); AlwaysOn and AlwaysOff leave no
    /// choice either. An old program under OptIn or OptOut may still set
    /// it.
    pub fn at_start(policy: u32, nx_compat: bool, enabled: bool) -> Self {
        let permanent = matches!(policy, DEP_ALWAYS_ON | DEP_ALWAYS_OFF) || nx_compat;
        Dep { enabled, atl_thunks_off: enabled && nx_compat, permanent }
    }

    /// GetProcessDEPPolicy's flags.
    pub fn flags(&self) -> u32 {
        if !self.enabled {
            return 0;
        }
        PROCESS_DEP_ENABLE | if self.atl_thunks_off { PROCESS_DEP_DISABLE_ATL_THUNK_EMULATION } else { 0 }
    }

    /// SetProcessDEPPolicy(flags), as KERNEL32 does it through
    /// NtSetInformationProcess(ProcessExecuteFlags): PROCESS_DEP_ENABLE
    /// turns DEP on for good (MEM_EXECUTE_OPTION_PERMANENT: "after DEP is
    /// enabled for a process, subsequent calls ... are ignored", by
    /// failing), with ATL thunk emulation off if asked; 0 turns it off.
    /// The emulation flag alone, or unknown flags: ERROR_INVALID_PARAMETER.
    /// Where the setting is permanent (from the start, or an earlier call):
    /// ERROR_ACCESS_DENIED (STATUS_ACCESS_DENIED), what an NX_COMPAT
    /// program such as Firefox gets. Ok with DEP's new state when it
    /// changes, for the CPU back end.
    pub fn set(&mut self, flags: u32) -> Result<Option<bool>, u32> {
        if flags & !(PROCESS_DEP_ENABLE | PROCESS_DEP_DISABLE_ATL_THUNK_EMULATION) != 0
            || flags == PROCESS_DEP_DISABLE_ATL_THUNK_EMULATION
        {
            return Err(ERROR_INVALID_PARAMETER);
        }
        if self.permanent {
            return Err(ERROR_ACCESS_DENIED);
        }
        let enable = flags & PROCESS_DEP_ENABLE != 0;
        let change = (enable != self.enabled).then_some(enable);
        *self = Dep { enabled: enable, atl_thunks_off: flags & PROCESS_DEP_DISABLE_ATL_THUNK_EMULATION != 0, permanent: enable };
        Ok(change)
    }
}

/// This process's DEP: kept once asked or set; at first from the CPU
/// back end (without one, `pe::dep_for`'s choice) and the program's image.
pub(crate) fn dep_of(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Dep {
    if let Some(dep) = ctx.shared.borrow().nt6.dep {
        return dep;
    }
    let mode = std::env::var("OTW_DEP").unwrap_or_default();
    let x64 = ctx.shared.borrow().x64;
    let characteristics = image_dll_characteristics(memory, ctx.image_base);
    let enabled = memory
        .keeps_data_from_running()
        .unwrap_or_else(|| crate::kernel::pe::dep_for(&mode, x64, characteristics));
    let nx_compat = characteristics & crate::kernel::pe::NX_COMPAT != 0;
    let dep = Dep::at_start(system_dep_policy(&mode), nx_compat, enabled);
    ctx.shared.borrow_mut().nt6.dep = Some(dep);
    dep
}

/// The DllCharacteristics of the image mapped at `base` (0 if it cannot
/// be read): at 70 in the optional header, of PE32 and PE32+ alike.
fn image_dll_characteristics(memory: &mut dyn GuestMemory, base: u32) -> u16 {
    if base == 0 {
        return 0;
    }
    let Some(header) = memory.read_u32(base + 0x3C) else { return 0 };
    memory.read_bytes(base.wrapping_add(header).wrapping_add(24 + 70), 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

/// The text of a UNICODE_STRING at `va`, it and its buffer whole (#1963).
fn unicode_string(memory: &mut dyn GuestMemory, va: u64) -> String {
    let length = memory.read_u16_at(va).unwrap_or(0) as usize;
    let buffer = if memory.ptr_size() == 8 { memory.read_u64_at(va + 8).unwrap_or(0) } else { u64::from(memory.read_u32_at(va + 4).unwrap_or(0)) };
    let bytes = memory.read_bytes_at(buffer, length & !1).unwrap_or_default();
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

fn set_information(memory: &mut dyn GuestMemory, pid: u32, class: u32, at: u64, size: u32) -> Result<(), u32> {
    let mut words = |count: u32| -> Result<Vec<u32>, u32> {
        if size != count * 4 {
            return Err(ERROR_BAD_LENGTH);
        }
        let bytes = memory.read_bytes_at(at, size as usize).ok_or(ERROR_INVALID_PARAMETER)?;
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
            let bytes = memory.read_bytes_at(at, size as usize).ok_or(ERROR_INVALID_PARAMETER)?;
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

fn get_information(memory: &mut dyn GuestMemory, pid: u32, x64: bool, class: u32, at: u64, size: u32) -> Result<(), u32> {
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
    memory.write_bytes_at(at, &bytes).ok_or(ERROR_INVALID_PARAMETER)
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

    /// A 32-bit process's memory with its CPU back end's DEP: on or off
    /// (`None`: no back end), and whether the back end can change it.
    struct X86 {
        memory: crate::win32::nt6::testing::Sparse,
        dep: Option<bool>,
        can_change: bool,
        changes: Vec<bool>,
    }

    impl GuestMemory for X86 {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn keeps_data_from_running(&mut self) -> Option<bool> {
            self.dep
        }
        fn set_keep_data_from_running(&mut self, on: bool) -> bool {
            self.changes.push(on);
            if self.can_change {
                self.dep = Some(on);
            }
            self.can_change
        }
    }

    const IMAGE: u32 = 0x40_0000;

    /// A 32-bit process whose image (at IMAGE) has `dll_characteristics`
    /// and whose CPU keeps data from running if `dep`.
    fn x86(dll_characteristics: u16, dep: Option<bool>) -> (ApiContext, X86) {
        let mut ctx = ApiContext::default();
        ctx.image_base = IMAGE;
        let mut memory = X86 { memory: crate::win32::nt6::testing::Sparse::new(4), dep, can_change: true, changes: Vec::new() };
        let _ = memory.write_u32(IMAGE + 0x3C, 0x80);
        let _ = memory.write_bytes(IMAGE + 0x80 + 24 + 70, &dll_characteristics.to_le_bytes());
        (ctx, memory)
    }

    /// A 32-bit program's call, as its import or GetProcAddress makes it.
    fn call32(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        SystemCalls::call(ctx, memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::narrow(args), 0)
            .unwrap_or_else(|| panic!("{name}: no 32-bit implementation"))
            .value
    }

    /// GetProcessDEPPolicy's (flags, permanent).
    fn policy(ctx: &ApiContext, memory: &mut X86) -> (u32, u32) {
        assert_eq!(call32(ctx, memory, "GetProcessDEPPolicy", &[u32::MAX, 0x1000, 0x1004]), 1);
        (memory.read_u32(0x1000).unwrap(), memory.read_u32(0x1004).unwrap())
    }

    #[test]
    fn a_32_bit_process_finds_the_windows_10_functions() {
        // Issue #116: 32-bit Firefox and installers look them up with
        // GetProcAddress; only 64-bit processes found them.
        use crate::kernel::pe::ImportName;
        for (name, count) in [
            ("SetProcessDEPPolicy", 1), ("GetProcessDEPPolicy", 3), ("GetSystemDEPPolicy", 0),
            ("ApiSetQueryApiSetPresence", 2), ("GetCurrentPackageId", 2), ("QueryInterruptTime", 1),
            ("VirtualAlloc2", 7), ("GetCurrentThreadStackLimits", 2), ("SetProcessInformation", 4),
            ("IsUserCetAvailableInEnvironment", 1), ("PrefetchVirtualMemory", 4),
        ] {
            assert_eq!(crate::win32::arg_count("KERNEL32.dll", &ImportName::ByName(name.into())), Some(count), "{name}");
        }
        for (dll, name) in [
            ("USER32.dll", "GetPointerInfo"), ("USER32.dll", "IsWindowArranged"), ("GDI32.dll", "D3DKMTQueryStatistics"),
            ("OLE32.dll", "CoIncrementMTAUsage"), ("MSCTF.dll", "SetInputScopes"), ("dbghelp.dll", "MiniDumpWriteDump"),
        ] {
            assert!(crate::win32::arg_count(dll, &ImportName::ByName(name.into())).is_some(), "{dll}!{name}");
        }
        // As 32-bit calls: no package, the stack from the 32-bit TEB.
        let (ctx, mut memory) = x86(0, None);
        assert_eq!(call32(&ctx, &mut memory, "GetCurrentPackageId", &[0x1000, 0]), APPMODEL_ERROR_NO_PACKAGE as u32);
        let teb = memory.current_tib();
        let _ = memory.write_u32(teb + 4, 0x30_0000);
        let _ = memory.write_u32(teb + 8, 0x2F_0000);
        let _ = memory.write_u32(teb + 0xE0C, 0x20_0000);
        let _ = memory.write_bytes(0x1000, &[0xEE; 16]);
        call32(&ctx, &mut memory, "GetCurrentThreadStackLimits", &[0x1000, 0x1004]);
        assert_eq!(memory.read_bytes(0x1000, 12).unwrap(), [0x20_0000u32, 0x30_0000, 0xEEEE_EEEE].iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>(), "ULONG_PTRs of 4 bytes");
        let (ctx, mut memory) = x86(0, None);
        assert_eq!(call32(&ctx, &mut memory, "GetProcessInformation", &[u32::MAX, 9, 0x2000, 8]), 1);
        assert_eq!((memory.read_u32(0x2000), memory.read_u32(0x2004)), (Some(0x14C), Some(0x5)), "i386, user mode, WOW64");
        forget(ctx.shared.borrow().pid);
    }

    #[test]
    fn an_nx_compat_program_has_dep_for_good() {
        // Firefox: DEP on from the start, permanent, ATL thunks not
        // emulated; SetProcessDEPPolicy then fails with ERROR_ACCESS_DENIED.
        let (ctx, mut memory) = x86(crate::kernel::pe::NX_COMPAT, Some(true));
        assert_eq!(policy(&ctx, &mut memory), (PROCESS_DEP_ENABLE | PROCESS_DEP_DISABLE_ATL_THUNK_EMULATION, 1));
        for flags in [PROCESS_DEP_ENABLE, 0, 3] {
            assert_eq!(call32(&ctx, &mut memory, "SetProcessDEPPolicy", &[flags]), 0, "{flags}");
            assert_eq!(last_error(&ctx), ERROR_ACCESS_DENIED);
        }
        assert!(memory.changes.is_empty(), "the CPU is left as it is");
    }

    #[test]
    fn an_old_program_turns_dep_on_once() {
        // Not NX_COMPAT, under OptIn: DEP off and still the program's to
        // set (tests/dep_vm.rs: such a program may run its data).
        let (ctx, mut memory) = x86(0, Some(false));
        assert_eq!(policy(&ctx, &mut memory), (0, 0));
        // Unknown flags; the emulation flag without PROCESS_DEP_ENABLE.
        for flags in [4, PROCESS_DEP_DISABLE_ATL_THUNK_EMULATION] {
            assert_eq!(call32(&ctx, &mut memory, "SetProcessDEPPolicy", &[flags]), 0);
            assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        }
        assert_eq!(policy(&ctx, &mut memory), (0, 0));
        // On, for good: the CPU stops data from running.
        assert_eq!(call32(&ctx, &mut memory, "SetProcessDEPPolicy", &[PROCESS_DEP_ENABLE]), 1);
        assert_eq!(memory.changes, [true]);
        assert_eq!(memory.dep, Some(true));
        assert_eq!(policy(&ctx, &mut memory), (PROCESS_DEP_ENABLE, 1));
        assert_eq!(call32(&ctx, &mut memory, "SetProcessDEPPolicy", &[0]), 0);
        assert_eq!(last_error(&ctx), ERROR_ACCESS_DENIED);
        assert_eq!(memory.dep, Some(true));

        // With ATL thunk emulation off too.
        let (ctx, mut memory) = x86(0, Some(false));
        assert_eq!(call32(&ctx, &mut memory, "SetProcessDEPPolicy", &[3]), 1);
        assert_eq!(policy(&ctx, &mut memory), (3, 1));

        // A back end that cannot change it now: what the program is told
        // stays Windows'.
        let (ctx, mut memory) = x86(0, Some(false));
        memory.can_change = false;
        assert_eq!(call32(&ctx, &mut memory, "SetProcessDEPPolicy", &[PROCESS_DEP_ENABLE]), 1);
        assert_eq!(policy(&ctx, &mut memory), (PROCESS_DEP_ENABLE, 1));
    }

    #[test]
    fn under_opt_out_an_old_program_may_turn_dep_off() {
        // OTW_DEP=OptOut: DEP on for every program, but not for good for
        // one not marked NX_COMPAT.
        let mut dep = Dep::at_start(DEP_OPT_OUT, false, true);
        assert_eq!((dep.flags(), dep.permanent), (PROCESS_DEP_ENABLE, false));
        assert_eq!(dep.set(0), Ok(Some(false)));
        assert_eq!((dep.flags(), dep.permanent), (0, false));
        // Off again changes nothing; on is for good.
        assert_eq!(dep.set(0), Ok(None));
        assert_eq!(dep.set(PROCESS_DEP_ENABLE), Ok(Some(true)));
        assert_eq!(dep.set(0), Err(ERROR_ACCESS_DENIED));
        // Through the call: the CPU follows.
        let (ctx, mut memory) = x86(0, Some(true));
        ctx.shared.borrow_mut().nt6.dep = Some(Dep::at_start(DEP_OPT_OUT, false, true));
        assert_eq!(call32(&ctx, &mut memory, "SetProcessDEPPolicy", &[0]), 1);
        assert_eq!(memory.dep, Some(false));
        assert_eq!(policy(&ctx, &mut memory), (0, 0));
    }

    #[test]
    fn always_on_and_always_off_leave_no_choice() {
        assert_eq!(system_dep_policy(""), DEP_OPT_IN);
        assert_eq!(system_dep_policy("optin"), DEP_OPT_IN);
        assert_eq!(system_dep_policy("OptOut"), DEP_OPT_OUT);
        assert_eq!(system_dep_policy("AlwaysOn"), DEP_ALWAYS_ON);
        assert_eq!(system_dep_policy("AlwaysOff"), DEP_ALWAYS_OFF);
        let mut on = Dep::at_start(DEP_ALWAYS_ON, false, true);
        assert_eq!((on.flags(), on.permanent), (PROCESS_DEP_ENABLE, true));
        assert_eq!(on.set(0), Err(ERROR_ACCESS_DENIED));
        let mut off = Dep::at_start(DEP_ALWAYS_OFF, true, false);
        assert_eq!((off.flags(), off.permanent), (0, true));
        assert_eq!(off.set(PROCESS_DEP_ENABLE), Err(ERROR_ACCESS_DENIED));
        // Without a CPU back end, the loader's choice (pe::dep_for).
        let (ctx, mut memory) = x86(crate::kernel::pe::NX_COMPAT, None);
        if std::env::var_os("OTW_DEP").is_none() {
            assert_eq!(policy(&ctx, &mut memory), (3, 1));
            assert_eq!(call32(&ctx, &mut memory, "GetSystemDEPPolicy", &[]), DEP_OPT_IN);
        }
    }

    #[test]
    fn get_process_dep_policy_checks_its_arguments() {
        let (ctx, mut memory) = x86(0, Some(false));
        assert_eq!(call32(&ctx, &mut memory, "GetProcessDEPPolicy", &[u32::MAX, 0, 0x1004]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        assert_eq!(call32(&ctx, &mut memory, "GetProcessDEPPolicy", &[0x1234, 0x1000, 0x1004]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
        // A 64-bit process has DEP and cannot ask so.
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "GetProcessDEPPolicy", &[u64::MAX, 0x1000, 0x1004]), 0);
        assert_eq!(last_error(&ctx), ERROR_NOT_SUPPORTED);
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
        let pid = ctx.shared.borrow().pid;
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
        assert_eq!(settings_of(pid).memory_priority, 2);
        assert_eq!(set(&mut memory, &ctx, 0, &[6]), 0);
        // The machine: AMD64, user and kernel mode.
        assert_eq!(call(&ctx, &mut memory, "GetProcessInformation", &[u64::MAX, 9, 0x2000, 8]), 1);
        assert_eq!((memory.read_u32(0x2000), memory.read_u32(0x2004)), (Some(0x8664), Some(3)));
        // Classes that are not set this way.
        assert_eq!(set(&mut memory, &ctx, 9, &[0x8664, 3]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        assert_eq!(call(&ctx, &mut memory, "SetProcessInformation", &[0x1234, 0, 0x1000, 4]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
        forget(pid);
        assert_eq!(settings_of(pid), Settings::default());
    }
}

#[cfg(test)]
#[path = "win10_high_tests.rs"]
mod high_tests;
