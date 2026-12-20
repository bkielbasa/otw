//! Functions 64-bit programs for Windows 7 and later call that Windows 95
//! never had: the native API (`ntdll`) entry points programs use directly,
//! and the KERNEL32 additions of Vista and later (completion ports, job
//! objects, thread-pool timers, process attribute lists, ...).
//!
//! Arguments arrive in full width. Most map onto what the subsystem
//! already has; services OTW does not provide (job objects, other
//! processes' memory, file mapping through the native API) report failure
//! the way Windows does, so programs take their fallback paths.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{HashMap, VecDeque};

use crate::{
    kernel::pe::ImportName,
    win32::{unicode, vmem, ApiContext, ApiOutcome, GuestMemory},
};

const STATUS_SUCCESS: u64 = 0;
const STATUS_NOT_IMPLEMENTED: u64 = 0xC000_0002;
const STATUS_INVALID_INFO_CLASS: u64 = 0xC000_0003;
const STATUS_INFO_LENGTH_MISMATCH: u64 = 0xC000_0004;

#[derive(Debug, Default)]
pub struct State {
    /// NTDLL's export table has been filled in.
    pub exports_written: bool,
    /// NTDLL's exports in their order: a `syscall`'s service number is an
    /// index here.
    pub services: Vec<&'static str>,
    /// A call made as a system service (a `syscall`) is under way: what
    /// OTW does then is the kernel's part, not to be intercepted again.
    pub in_service: bool,
    /// Completion ports: queued (bytes, key, overlapped) packets.
    /// Completion ports' packets (bytes, key, overlapped, when queued).
    pub ports: HashMap<u32, VecDeque<(u32, u64, u64, std::time::Instant)>>,
    /// Vectored exception handlers, first to call first.
    pub vectored: Vec<(u32, u64)>,
    /// Vectored continue handlers (AddVectoredContinueHandler), first to
    /// call first: called when a handler goes on at the context (#284).
    pub continue_handlers: Vec<(u32, u64)>,
    /// Their count, for a call made without the lock (`lockless`).
    pub vectored_count: std::sync::Arc<crate::win32::lockless::VectoredHandlers>,
    next_vectored: u32,
    /// Function tables added for generated code: (base, table, count).
    pub function_tables: Vec<(u64, u64, u32)>,
    /// Where OTW's machine code that makes no frame lies (C runtime and
    /// KERNEL32 leaves placed in the program, `native::placed_at`): [start,
    /// end) ranges. An exception there unwinds as from a leaf (#262).
    pub native_leaves: Vec<(u64, u64)>,
    /// The COM apartment of each thread that joined one: 0 single-threaded,
    /// 1 multithreaded.
    pub apartments: HashMap<u32, u32>,
    /// Each module's delay-loaded imports, (dll in lower case, name).
    pub delay_imports: HashMap<u32, std::collections::HashSet<(String, String)>>,
}

/// The delay-load imports a mapped module declares.
fn read_delay_imports(memory: &mut dyn GuestMemory, base: u32) -> std::collections::HashSet<(String, String)> {
    let mut found = std::collections::HashSet::new();
    let Some(pe) = memory.read_u32(base + 0x3C) else { return found };
    let x64 = memory.read_bytes(base + pe + 24, 2).is_some_and(|m| m == [0x0B, 0x02]);
    let directory = base + pe + 24 + if x64 { 112 } else { 96 } + 13 * 8;
    let rva = memory.read_u32(directory).unwrap_or(0);
    if rva == 0 {
        return found;
    }
    let width = if x64 { 8 } else { 4 };
    for entry in 0..256 {
        let at = base + rva + entry * 32;
        let name = memory.read_u32(at + 4).unwrap_or(0);
        if name == 0 {
            break;
        }
        let dll = String::from_utf8_lossy(&crate::win32::read_cstr(memory, base + name)).to_ascii_lowercase();
        let names = memory.read_u32(at + 16).unwrap_or(0);
        for index in 0..4096 {
            let value = if x64 { memory.read_u64(base + names + index * width).unwrap_or(0) } else { memory.read_u32(base + names + index * width).unwrap_or(0) as u64 };
            if value == 0 {
                break;
            }
            if value >> (width * 8 - 1) != 0 {
                found.insert((dll.clone(), format!("#{}", value & 0xFFFF)));
            } else {
                let function = crate::win32::read_cstr(memory, base + value as u32 + 2);
                found.insert((dll.clone(), String::from_utf8_lossy(&function).into_owned()));
            }
        }
    }
    found
}

/// Whether a loaded module declares `dll!name` as a delay-loaded import:
/// its loader helper asks GetProcAddress for it, and gets a thunk even
/// when the function is not implemented (calling it then stops the
/// program with its name, as a missing ordinary import does).
pub fn declared_delay_import(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str) -> bool {
    let mut bases: Vec<u32> = vec![ctx.image_base];
    bases.extend(ctx.modules.borrow().iter().filter(|m| !m.path.is_empty()).map(|m| m.image_base));
    let host = |dll: &str| crate::win32::api_set_host(dll).unwrap_or(dll).to_ascii_lowercase();
    let key = (host(dll), name.to_owned());
    for base in bases {
        let known = ctx.shared.borrow().nt.delay_imports.contains_key(&base);
        if !known {
            let set = read_delay_imports(memory, base);
            ctx.shared.borrow_mut().nt.delay_imports.insert(base, set);
        }
        if ctx.shared.borrow().nt.delay_imports.get(&base).is_some_and(|set| set.iter().any(|(d, n)| *n == key.1 && host(d) == key.0)) {
            return true;
        }
    }
    false
}

/// Lock (`Some(exclusive)`) or unlock (`None`) a range of an open file
/// (see `locks`): the file is named by [`locked_file`], the owner by the
/// process and handle.
pub fn lock_range(ctx: &ApiContext, file: u32, start: u64, length: u64, lock: Option<bool>) -> Result<(), u32> {
    let (path, pid) = {
        let shared = ctx.shared.borrow();
        (shared.file_paths.get(&file).cloned(), shared.pid)
    };
    let Some(path) = path else { return Err(6) }; // ERROR_INVALID_HANDLE
    let key = locked_file(ctx, pid, file, &path);
    crate::win32::locks::with(|locks| match lock {
        Some(exclusive) => locks.lock(&key, (pid, file), start, length, exclusive),
        None => locks.unlock(&key, (pid, file), start, length),
    })
}

/// The file whose locks a handle meets: the host file the share-mode
/// table has for it (CreateFile noted it there, a duplicate shares it,
/// a rename moved it), else the host file its path names now, else (a
/// file on a network share) its full guest path. Never the path as the
/// program wrote it: two names of one file are one file (#1110).
fn locked_file(ctx: &ApiContext, pid: u32, handle: u32, guest: &[u8]) -> String {
    if let Some(key) = crate::win32::shares::with(|s| s.path_of((pid, handle)).map(str::to_owned)) {
        return key;
    }
    match crate::win32::crt::resolve(ctx, guest, crate::win32::security::FileOp::Read) {
        Ok(host) => crate::win32::shares::key(&host.to_string_lossy()),
        Err(_) => String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, guest)).into_owned(),
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    if let Some(count) = crate::win32::ntfile::arg_count(name)
        .or_else(|| crate::win32::ntnative::arg_count(name))
        .or_else(|| crate::win32::keyed::arg_count(name))
        .or_else(|| crate::win32::workers::arg_count(name))
        .or_else(|| crate::win32::netcfg::watch::arg_count(name))
    {
        return Some(count);
    }
    Some(match name {
        "FlushProcessWriteBuffers" | "GetCurrentProcessorNumber" | "SwitchToThread" | "RtlGetLastWin32Error"
        | "GetCurrentProcessorNumberEx" => 0,
        "GetThreadId" | "QueryUnbiasedInterruptTime" | "QueryUnbiasedInterruptTimePrecise" | "RtlCaptureContext2"
        | "DeleteProcThreadAttributeList" | "InterlockedFlushSList" | "InterlockedPopEntrySList" | "QueryDepthSList"
        | "RemoveVectoredExceptionHandler" | "RtlRemoveVectoredExceptionHandler" | "RtlRemoveVectoredContinueHandler"
        | "OutputDebugStringA" | "OutputDebugStringW" | "NtClose" | "RtlSetLastWin32Error" | "RtlNtStatusToDosError" | "UnregisterWait"
        | "RtlQueryPerformanceCounter" | "RtlFreeUnicodeString" | "RtlFreeAnsiString" | "RtlAcquireSRWLockExclusive"
        | "RtlAcquireSRWLockShared" | "RtlReleaseSRWLockExclusive" | "RtlReleaseSRWLockShared" | "RtlInitializeSRWLock"
        | "RtlWakeAllConditionVariable" | "RtlWakeConditionVariable" | "RtlRunOnceInitialize" | "AttachConsole"
        | "WindowsDeleteString" | "SetDefaultDllDirectories"
        | "WakeByAddressAll" | "WakeByAddressSingle" | "RtlInitializeConditionVariable" => 1,
        "AddVectoredExceptionHandler" | "RemoveVectoredContinueHandler" | "AddVectoredContinueHandler"
        | "RtlAddVectoredExceptionHandler" | "RtlAddVectoredContinueHandler"
        | "InterlockedPushEntrySList" | "RtlInitUnicodeString" | "RtlInitAnsiString" | "GetProcessHandleCount"
        | "GetProcessHeaps" | "IsWow64Process" | "SetThreadAffinityMask" | "GetCurrentApplicationUserModelId"
        | "GetCurrentPackageFullName" | "GetUserDefaultLocaleName"
        | "UnregisterWaitEx" | "GetThreadContext" | "SetThreadContext" | "GetFileInformationByHandle"
        | "WindowsGetStringRawBuffer" | "RoInitialize" | "WerRegisterRuntimeExceptionModule"
        | "WerUnregisterRuntimeExceptionModule" | "GetProcessId" | "GetThreadIOPendingFlag" => 2,
        "FlushInstructionCache" | "NtFlushInstructionCache" | "ZwFlushInstructionCache"
        | "RtlCompareMemory" | "RtlRunOnceComplete" | "RtlCompareUnicodeString" | "RtlEqualUnicodeString"
        | "RtlDuplicateUnicodeString" | "RtlAnsiStringToUnicodeString" | "RtlUnicodeStringToAnsiString"
        | "RtlAllocateHeap" | "RtlFreeHeap" | "CreateHardLinkW" | "CreateSymbolicLinkW"
        | "SetHandleInformation" | "CopyFile2" | "GetLogicalProcessorInformationEx"
        | "RtlAddFunctionTable" | "RoGetActivationFactory" => 3,
        "RtlCaptureStackBackTrace" | "RtlRunOnceBeginInitialize" | "RtlRunOnceExecuteOnce" | "RtlReAllocateHeap"
        | "HeapSetInformation" | "EnumSystemLocalesEx" | "WaitOnAddress"
        | "SetThreadInformation" | "CreateEventExW" | "CreateEventExA" | "CreateMutexExW" | "CreateMutexExA" | "CreateWaitableTimerExW"
        | "CreateWaitableTimerExA" | "RtlSleepConditionVariableSRW" | "CreateIoCompletionPort"
        | "InitializeProcThreadAttributeList" | "SetFileInformationByHandle"
        | "PostQueuedCompletionStatus" | "VirtualFreeEx"
        | "WindowsCreateStringReference" | "WindowsCreateString" => 4,
        "GetProcessTimes" | "VirtualAllocEx" | "VirtualProtectEx" | "WriteProcessMemory" | "ReadProcessMemory"
        | "GetQueuedCompletionStatus" | "CreateFile2" | "NtQueryObject"
        | "NtReadVirtualMemory" | "NtQueryInformationProcess" | "NtWriteVirtualMemory" => 5,
        "CreateSemaphoreExW" | "SearchPathW" | "RegisterWaitForSingleObject"
        | "NtQueryVirtualMemory" | "SetWaitableTimer" => 6,
        "NtDuplicateObject" | "CreateRemoteThread" | "SetWaitableTimerEx" | "UpdateProcThreadAttribute" | "NtCreateSection" => 7,
        "NtOpenFile" => 6,
        "K32EnumProcessModules" | "EnumProcessModules" => 4,
        "NtUnmapViewOfSection" => 2,
        "NtMapViewOfSection" => 10,
        "memcmp" | "memcpy" | "memmove" | "memset" => 3,
        "InitializeAcl" => 3,
        "CoGetApartmentType" => 2,
        "CommandLineToArgvW" => 2,
        "GetFinalPathNameByHandleW" | "GetFileInformationByHandleEx" => 4,
        "GetDpiForMonitor" => 4,
        "GetDpiForWindow" | "EnableNonClientDpiScaling" | "SetThreadDpiAwarenessContext" | "SetProcessDpiAwarenessContext"
        | "IsValidDpiAwarenessContext" | "GetAwarenessFromDpiAwarenessContext" | "SetProcessDpiAwareness" | "GetWindowDpiAwarenessContext" => 1,
        "GetDpiForSystem" | "GetThreadDpiAwarenessContext" | "SetProcessDPIAware" | "IsProcessDPIAware" => 0,
        "AreDpiAwarenessContextsEqual" | "GetSystemMetricsForDpi" | "GetProcessDpiAwareness" => 2,
        "GetThreadDpiHostingBehavior" => 0,
        "SetThreadDpiHostingBehavior" => 1,
        "AdjustWindowRectExForDpi" => 5,
        // The native API's exact counts: a 32-bit caller's stack is
        // removed by the callee (#166).
        "NtQuerySection" | "NtQueryInformationThread" => 5,
        "NtSetInformationProcess" | "NtQuerySystemInformation" => 4,
        "NtOpenDirectoryObject" | "NtCancelIoFileEx" => 3,
        "NtQueryDirectoryObject" => 7,
        "NtReadFile" | "NtWriteFile" => 9,
        "LdrResolveDelayLoadedAPI" => 6,
        "NtCreateFile" => 11,
        "NtDeviceIoControlFile" | "NtFsControlFile" => 10,
        "RtlGetLastNtStatus" => 0,
        "K32GetModuleFileNameExW" => 4,
        "LdrLoadDll" => 4,
        "LdrUnloadDll" => 1,
        "CreateDXGIFactory" | "CreateDXGIFactory1" => 2,
        "CreateDXGIFactory2" => 3,
        "D3D11CreateDevice" => 10,
        "D3D10CreateDevice1" => 7,
        "Direct3DCreate9" => 1,
        "Direct3DCreate9Ex" => 2,
        "D2D1CreateFactory" => 4,
        "DwmFlush" => 0,
        "DwmGetCompositionTimingInfo" => 2,
        "MsgWaitForMultipleObjectsEx" => 5,
        "LockFileEx" => 6,
        "UnlockFileEx" => 5,
        "VirtualQueryEx" => 4,
        "GetNamedSecurityInfoW" => 8,
        "SetupDiGetClassDevsW" => 4,
        "SetupDiDestroyDeviceInfoList" => 1,
        "SetupDiEnumDeviceInfo" => 3,
        "SetupDiGetDeviceRegistryPropertyW" => 7,
        "SetWinEventHook" => 7,
        "UnhookWinEvent" | "UnregisterDeviceNotification" | "IsWinEventHookInstalled" => 1,
        "RegisterDeviceNotificationW" => 3,
        "EnumDisplayDevicesW" => 4,
        "SHGetPropertyStoreForWindow" => 3,
        "SetCurrentProcessExplicitAppUserModelID" | "GetCurrentProcessExplicitAppUserModelID" => 1,
        "SHGetPropertyStoreFromParsingName" => 5,
        "SHStrDupW" | "SHStrDupA" => 2,
        "GetComputerNameExA" | "GetComputerNameExW" => 3,
        "CreateWaitableTimerW" | "CreateWaitableTimerA" | "OpenWaitableTimerW" | "OpenWaitableTimerA" => 3,
        "CancelWaitableTimer" => 1,
        "RtlAddGrowableFunctionTable" => 6,
        "RtlGrowFunctionTable" => 2,
        "RtlDeleteGrowableFunctionTable" | "RtlDeleteFunctionTable" => 1,
        "GetSecurityDescriptorControl" => 3,
        "RegisterTraceGuidsW" => 8,
        // RTL bitmaps (WPF's composition engine keeps its handle tables in
        // them), the native names of the SList functions, debugger output,
        // and the classic event tracing a provider asks about (#58).
        "RtlInitializeBitMap" | "RtlClearBits" | "RtlSetBits" | "RtlFindClearBits" | "RtlFindClearBitsAndSet"
        | "RtlAreBitsSet" | "RtlAreBitsClear" => 3,
        "RtlNumberOfSetBits" | "RtlClearAllBits" | "RtlSetAllBits" => 1,
        "RtlInterlockedFlushSList" | "RtlInterlockedPopEntrySList" | "RtlQueryDepthSList" => 1,
        "RtlInterlockedPushEntrySList" => 2,
        "DbgPrintEx" | "DbgPrompt" => 3,
        "DbgPrint" => 1,
        "DbgBreakPoint" => 0,
        // (A TRACEHANDLE first: one 64-bit argument, two 32-bit slots.)
        "GetTraceEnableFlags" | "GetTraceEnableLevel" | "UnregisterTraceGuids" => 2,
        "GetTraceLoggerHandle" => 1,
        "TraceEvent" => 3,
        "TraceMessage" => 4,
        "AllocateLocallyUniqueId" => 1,
        "GetGuiResources" => 2,
        "GlobalMemoryStatusEx" | "IsValidSecurityDescriptor" => 1,
        "GetSystemCpuSetInformation" => 5,
        "GetUserPreferredUILanguages" | "GetThreadPreferredUILanguages" | "GetUserDefaultPreferredUILanguages" => 4,
        "LCIDToLocaleName" => 4,
        "LocaleNameToLCID" => 2,
        "GetDisplayConfigBufferSizes" => 3,
        "RoActivateInstance" => 2,
        "VirtualAlloc" | "VirtualProtect" => 4,
        "VirtualFree" | "VirtualQuery" => 3,
        "timeGetTime" => 0,
        "timeBeginPeriod" | "timeEndPeriod" => 1,
        "timeGetDevCaps" => 2,
        "ProcessPrng" | "SystemFunction036" => 2,
        "BCryptGenRandom" => 4,
        "SetThreadStackGuarantee" | "EventUnregister" => 1,
        // (A REGHANDLE first: one 64-bit argument, two 32-bit slots.)
        "EventRegister" => 4,
        "EventSetInformation" => 4,
        "EventWriteTransfer" => 6,
        "GetSecurityInfo" => 8,
        "AddAccessAllowedAce" | "AddAccessDeniedAce" => 4,
        "AddAccessAllowedAceEx" | "AddMandatoryAce" => 5,
        "SetSecurityDescriptorGroup" | "SetSecurityDescriptorOwner" => 3,
        "GetLengthSid" | "IsValidSid" => 1,
        "CopySid" => 3,
        _ => return None,
    })
}

fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &'static str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, ImportName::named(name), args, 0)
        .map(|o| o.value)
        .unwrap_or(0)
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// A DPI_AWARENESS_CONTEXT pseudo-handle (-1 to -5), as a 32- or 64-bit
/// program passes it.
fn dpi_context(value: u64) -> Option<i32> {
    let value = value as u32 as i32;
    (-5..=-1).contains(&value).then_some(value)
}

/// Random bytes: the host's (/dev/urandom), else on bare metal the CPU's
/// random number generator (RDRAND) where it has one, mixed with the
/// time-stamp counter, the clock and a count of calls (SplitMix64): never
/// the same bytes twice (NSS fails when its source repeats).
/// `len` random bytes written at `va` a piece at a time (a length the
/// program got wrong makes no buffer that big, #348); None at the first
/// piece that cannot be written.
/// The attributes `UpdateProcThreadAttribute` knows on Windows 11
/// (`ProcThreadAttributeMax`, with room): the most a list may be made for.
const PROC_THREAD_ATTRIBUTES: u32 = 32;

pub fn write_random(memory: &mut dyn GuestMemory, va: u64, len: u64) -> Option<()> {
    const PIECE: u64 = 4096;
    let mut piece = [0u8; PIECE as usize];
    let mut done = 0u64;
    while done < len {
        let count = (len - done).min(PIECE) as usize;
        fill_random(&mut piece[..count], (va + done) as u32);
        memory.write_bytes_at(va.checked_add(done)?, &piece[..count])?;
        done += count as u64;
    }
    Some(())
}

pub fn fill_random(bytes: &mut [u8], salt: u32) {
    let from_host = std::fs::File::open("/dev/urandom").ok().and_then(|mut file| {
        use std::io::Read;
        file.read_exact(bytes).ok()
    });
    if from_host.is_some() {
        return;
    }
    fn cpu_counter() -> u64 {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: RDTSC is present on every x86_64 processor.
        return unsafe { core::arch::x86_64::_rdtsc() };
        #[cfg(target_arch = "aarch64")]
        // SAFETY: CNTVCT_EL0 is readable in user mode and kernel mode.
        return unsafe {
            let count: u64;
            core::arch::asm!("mrs {}, cntvct_el0", out(reg) count, options(nomem, nostack, preserves_flags));
            count
        };
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        0
    }
    #[cfg(target_arch = "x86_64")]
    let rdrand = core::arch::x86_64::__cpuid(1).ecx & (1 << 30) != 0;
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let calls = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut state = cpu_counter()
        ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64
        ^ calls.wrapping_mul(0xD6E8_FEB8_6659_FD93)
        ^ (salt as u64).rotate_left(29);
    for chunk in bytes.chunks_mut(8) {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state ^ cpu_counter().rotate_left(17);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        #[cfg(target_arch = "x86_64")]
        if rdrand {
            let mut hardware = 0u64;
            // SAFETY: the CPU says it has RDRAND.
            if unsafe { core::arch::x86_64::_rdrand64_step(&mut hardware) } == 1 {
                z ^= hardware;
            }
        }
        chunk.copy_from_slice(&z.to_le_bytes()[..chunk.len()]);
    }
}

/// GetLogicalProcessorInformationEx's records for `relationship` (0 core,
/// 1 NUMA node, 2 cache, 3 package, 4 group, 0xFFFF all), in the layout of
/// a 64-bit process (`wide`) or a 32-bit one, for the `processors` that
/// GetSystemInfo reports (`processor_count`, #468): a core each, in one
/// package, NUMA node and group, sharing the cache. The C++ runtime's
/// std::thread::hardware_concurrency counts the package's processors;
/// with none, ANGLE's worker pool started no thread and waited on its
/// first shader compile for ever (#64).
pub fn processor_information(relationship: u32, wide: bool, processors: u32) -> Vec<u8> {
    let processors = processors.clamp(1, if wide { 64 } else { 32 });
    let all = crate::win32::processor_mask(processors);
    let mask_size = if wide { 8 } else { 4 };
    // GROUP_AFFINITY: the mask, the group, three reserved words.
    let group_affinity = |out: &mut Vec<u8>, mask: u64| {
        out.extend_from_slice(&mask.to_le_bytes()[..mask_size]);
        out.extend_from_slice(&[0; 8]);
    };
    let record = |kind: u32, mask: u64| -> Vec<u8> {
        let mut body = Vec::new();
        match kind {
            // PROCESSOR_RELATIONSHIP: flags, efficiency class, 20
            // reserved bytes, the group count, then (aligned) the groups.
            0 | 3 => {
                body.extend_from_slice(&[0; 22]);
                body.extend_from_slice(&1u16.to_le_bytes());
                group_affinity(&mut body, mask);
            }
            // NUMA_NODE_RELATIONSHIP: the node, 18 reserved bytes, the
            // group count, the group.
            1 => {
                body.extend_from_slice(&[0; 22]);
                body.extend_from_slice(&1u16.to_le_bytes());
                group_affinity(&mut body, mask);
            }
            // CACHE_RELATIONSHIP: a unified 256 KiB level 2 cache.
            2 => {
                body.extend_from_slice(&[2, 8]);
                body.extend_from_slice(&64u16.to_le_bytes());
                body.extend_from_slice(&(256u32 << 10).to_le_bytes());
                body.extend_from_slice(&0u32.to_le_bytes());
                body.extend_from_slice(&[0; 18]);
                body.extend_from_slice(&1u16.to_le_bytes());
                group_affinity(&mut body, mask);
            }
            // GROUP_RELATIONSHIP: one group of them all.
            _ => {
                body.extend_from_slice(&1u16.to_le_bytes());
                body.extend_from_slice(&1u16.to_le_bytes());
                body.extend_from_slice(&[0; 20]);
                body.extend_from_slice(&[processors as u8, processors as u8]);
                body.extend_from_slice(&[0; 38]);
                body.extend_from_slice(&mask.to_le_bytes()[..mask_size]);
            }
        }
        let mut out = kind.to_le_bytes().to_vec();
        out.extend_from_slice(&(8 + body.len() as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    };
    // A core per processor.
    let cores = || (0..processors).flat_map(|i| record(0, 1 << i)).collect::<Vec<u8>>();
    match relationship {
        0xFFFF => {
            let mut out = cores();
            for kind in 1..=4 {
                out.extend(record(kind, all));
            }
            out
        }
        0 => cores(),
        1..=4 => record(relationship, all),
        _ => Vec::new(),
    }
}

fn alloc(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

/// OutputDebugStringA's exception: (length with its NUL, ANSI string).
pub const DBG_PRINTEXCEPTION_C: u32 = 0x4001_0006;

/// The process's vectored exception and continue handlers and its
/// top-level filter, for an exception dispatch (`eh::dispatcher_with`).
pub fn exception_handlers(ctx: &ApiContext) -> crate::kernel::eh::Vectored {
    let shared = ctx.shared.borrow();
    crate::kernel::eh::Vectored {
        exception: shared.nt.vectored.iter().map(|&(_, handler)| handler).collect(),
        continue_: shared.nt.continue_handlers.iter().map(|&(_, handler)| handler).collect(),
        filter: shared.unhandled_filter,
    }
}

/// OutputDebugStringW's, since Windows 10: (length with its NUL in UTF-16
/// units, wide string, length with its NUL, the string in the ANSI code
/// page).
pub const DBG_PRINTEXCEPTION_WIDE_C: u32 = 0x4001_000A;

/// `OutputDebugStringA`/`W(text)`. There is no debugger (OTW has none):
/// on Windows the call raises DBG_PRINTEXCEPTION_C inside an `__except`
/// of its own, so the process's vectored handlers see it (crash reporters
/// and loggers collect debug strings that way) and its frame handlers
/// never do; then it is handled and the call returns, the last error as
/// it was. OutputDebugStringW raises DBG_PRINTEXCEPTION_WIDE_C first; a
/// vectored handler returning EXCEPTION_CONTINUE_EXECUTION ends it there,
/// else the A exception follows with the ANSI copy (Wine's tests of
/// Windows 10). With no vectored handler there is nothing to raise to.
/// OTW prints the string when OTW_DEBUG_STRINGS is set (#263). Then a
/// debug monitor (DbgView), if one listens, is handed the string
/// (`debug_monitor`, #285).
fn output_debug_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, pointer: u64) {
    // (W with no string does nothing; A takes it as an empty one.)
    if wide && pointer == 0 {
        return;
    }
    let call = if wide { "OutputDebugStringW" } else { "OutputDebugStringA" };
    let text = pointer as u32;
    let units = wide.then(|| unicode::read_wstr(memory, text));
    let ansi = match &units {
        Some(units) => unicode::wide_to_ansi(units),
        None if text == 0 => Vec::new(),
        None => crate::kernel::memory::read_cstr(memory, text),
    };
    if crate::win32::kobj::debug_monitor_maybe() && crate::win32::sync::made_again(ctx, memory.current_thread(), call, &[text]) == Some(MONITOR_STEP) {
        // Made again after waiting for the monitor off the CPU: the rest
        // was done.
        debug_monitor(ctx, memory, call, text, &ansi);
        return;
    }
    // Made again after its exception's vectored handlers ran in guest
    // code (`seh64::Raise::InGuest`, #489): on from that raise.
    let raised = crate::win32::seh64::raised_before(ctx, memory);
    if raised.is_none() && std::env::var_os("OTW_DEBUG_STRINGS").is_some() {
        eprint!("[debug] {}", String::from_utf8_lossy(&ansi));
    }
    if (raised.is_some() || !ctx.shared.borrow().nt.vectored.is_empty()) && !raise_debug_string(ctx, memory, units.as_deref(), pointer, &ansi, raised) {
        return;
    }
    debug_monitor(ctx, memory, call, text, &ansi);
}

/// The step OutputDebugString comes off the CPU at: waiting for a debug
/// monitor to take the last string (`made_again`).
const MONITOR_STEP: u32 = 1;

/// How long OutputDebugString waits for a busy monitor, as Windows' does.
const MONITOR_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// OutputDebugString hands `ansi` to a debug monitor (DbgView, or any
/// program that made the DBWIN_BUFFER section and the DBWIN_BUFFER_READY
/// and DBWIN_DATA_READY events), as Windows' does once the exception is
/// handled (#285): it waits up to 10 seconds for the monitor's buffer to
/// be free, then writes the process id and the string into it and sets
/// DATA_READY (`kobj::Kernel::debug_monitor_write`). A thread that comes
/// off the CPU while it waits goes on waiting when the call is made again
/// (the wait starts anew then).
fn debug_monitor(ctx: &ApiContext, memory: &mut dyn GuestMemory, call: &'static str, text: u32, ansi: &[u8]) {
    if !crate::win32::kobj::debug_monitor_maybe() {
        return;
    }
    let pid = ctx.shared.borrow().pid;
    let deadline = std::time::Instant::now() + MONITOR_WAIT;
    loop {
        if crate::win32::kobj::with(|k| k.debug_monitor_write(pid, ansi)) != crate::win32::kobj::DebugMonitor::Busy {
            return;
        }
        if std::time::Instant::now() >= deadline {
            return;
        }
        let last_error = ctx.shared.borrow().last_error;
        let went_on = crate::win32::sync::pause(ctx, memory, 5);
        ctx.shared.borrow_mut().last_error = last_error;
        if !went_on {
            crate::win32::sync::came_off_in(ctx, memory.current_thread(), call, &[text], MONITOR_STEP);
            return;
        }
    }
}

/// OutputDebugString's exceptions, to the process's vectored handlers
/// (see `output_debug_string`): false when the call is over for now, a
/// handler having gone on elsewhere, or the call returning into the
/// handlers (they run in guest code, and the call is made again when
/// they are done: `before` is then how the exception raised before
/// ended, with the ANSI copy and the last error it carried).
fn raise_debug_string(ctx: &ApiContext, memory: &mut dyn GuestMemory, units: Option<&[u16]>, pointer: u64, ansi: &[u8], before: Option<(u32, bool, [u64; 2])>) -> bool {
    use crate::win32::seh64::{raise_to_vectored, Raise};
    let text = pointer as u32;
    // The ANSI string the exception points at: the program's own for A,
    // the conversion for W.
    let (copy, last_error) = match before {
        Some((_, _, [copy, last_error])) => (copy as u32, last_error as u32),
        None => {
            let copy = if units.is_some() || text == 0 {
                let at = alloc(ctx, ansi.len() as u32 + 1);
                let _ = memory.write_bytes(at, &[ansi, &[0u8][..]].concat());
                at
            } else {
                0
            };
            (copy, ctx.shared.borrow().last_error)
        }
    };
    let carried = [copy as u64, last_error as u64];
    let (ansi_at, ansi_length) = (if copy != 0 { copy as u64 } else { pointer }, ansi.len() as u64 + 1);
    let call = if units.is_some() { "OutputDebugStringW" } else { "OutputDebugStringA" };
    // The wide exception, then, unless a handler continued it, the ANSI
    // one; each once.
    let mut done = before.map(|(code, continued, _)| (code, continued));
    if let (None, Some(units)) = (done, units) {
        let params = [units.len() as u64 + 1, pointer, ansi_length, ansi_at];
        match raise_to_vectored(ctx, memory, call, DBG_PRINTEXCEPTION_WIDE_C, &params, carried) {
            Raise::InGuest => return false,
            Raise::Done(continued) => done = Some((DBG_PRINTEXCEPTION_WIDE_C, continued)),
        }
    }
    if matches!(done, None | Some((DBG_PRINTEXCEPTION_WIDE_C, false))) && raise_to_vectored(ctx, memory, call, DBG_PRINTEXCEPTION_C, &[ansi_length, ansi_at], carried) == Raise::InGuest {
        return false;
    }
    if memory.resume_pending() || memory.stopping() {
        return false;
    }
    let mut shared = ctx.shared.borrow_mut();
    if copy != 0 {
        shared.heap.free(copy);
    }
    shared.last_error = last_error;
    true
}

/// A UNICODE_STRING / ANSI_STRING: Length, MaximumLength, Buffer.
fn read_counted(memory: &mut dyn GuestMemory, va: u32) -> (u16, u16, u32) {
    let bytes = memory.read_bytes(va, 4).unwrap_or_else(|| vec![0; 4]);
    let buffer = memory.read_ptr(va + memory.ptr_size()).unwrap_or(0) as u32;
    (u16::from_le_bytes([bytes[0], bytes[1]]), u16::from_le_bytes([bytes[2], bytes[3]]), buffer)
}

fn write_counted(memory: &mut dyn GuestMemory, va: u32, length: u16, maximum: u16, buffer: u32) {
    let mut bytes = length.to_le_bytes().to_vec();
    bytes.extend_from_slice(&maximum.to_le_bytes());
    let _ = memory.write_bytes(va, &bytes);
    let size = memory.ptr_size();
    let _ = memory.write_ptr(va + size, buffer as u64);
}

fn unicode_string(memory: &mut dyn GuestMemory, va: u32) -> Vec<u16> {
    let (length, _, buffer) = read_counted(memory, va);
    let bytes = memory.read_bytes(buffer, length as usize).unwrap_or_default();
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// An RTL_BITMAP: its size in bits and its buffer of ULONGs.
struct RtlBitmap {
    size: u32,
    buffer: u32,
}

impl RtlBitmap {
    fn read(memory: &mut dyn GuestMemory, header: u32) -> Self {
        let size = memory.read_u32(header).unwrap_or(0);
        let buffer = memory.read_ptr(header + memory.ptr_size()).unwrap_or(0) as u32;
        Self { size, buffer }
    }

    fn get(&self, memory: &mut dyn GuestMemory, bit: u32) -> bool {
        bit < self.size && memory.read_bytes(self.buffer + bit / 8, 1).is_some_and(|b| b[0] >> (bit % 8) & 1 != 0)
    }

    /// Set or clear `count` bits from `start` (those inside the map).
    fn fill(&self, memory: &mut dyn GuestMemory, start: u32, count: u32, set: bool) {
        let end = start.saturating_add(count).min(self.size);
        for bit in start..end {
            let at = self.buffer + bit / 8;
            let byte = memory.read_bytes(at, 1).map_or(0, |b| b[0]);
            let mask = 1u8 << (bit % 8);
            let _ = memory.write_bytes(at, &[if set { byte | mask } else { byte & !mask }]);
        }
    }

    /// The first run of `count` clear bits, looked for from `hint` on and
    /// then from the start.
    fn find_clear(&self, memory: &mut dyn GuestMemory, count: u32, hint: u32) -> Option<u32> {
        if count == 0 {
            return Some(if hint < self.size { hint } else { 0 });
        }
        if count > self.size {
            return None;
        }
        let hint = if hint >= self.size { 0 } else { hint };
        let last = self.size - count;
        (hint..=last).chain(0..hint.min(last + 1)).find(|&start| (start..start + count).all(|bit| !self.get(memory, bit)))
    }
}

/// SLIST_HEADER: the first entry and the depth. In a 64-bit process the
/// header is 16 bytes, the entry address (shifted by four) in the second
/// half; in a 32-bit one the entry is the first pointer.
fn slist(memory: &mut dyn GuestMemory, head: u32) -> (u32, u16) {
    if memory.ptr_size() == 8 {
        let low = memory.read_u64(head).unwrap_or(0);
        let high = memory.read_u64(head + 8).unwrap_or(0);
        ((high & !0xF) as u32, low as u16)
    } else {
        let first = memory.read_u32(head).unwrap_or(0);
        let depth = memory.read_bytes(head + 4, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
        (first, depth)
    }
}

fn set_slist(memory: &mut dyn GuestMemory, head: u32, first: u32, depth: u16) {
    if memory.ptr_size() == 8 {
        let low = memory.read_u64(head).unwrap_or(0);
        let sequence = ((low >> 16) + 1) & 0xFFFF_FFFF_FFFF;
        let _ = memory.write_u64(head, depth as u64 | sequence << 16);
        let _ = memory.write_u64(head + 8, (first as u64 & !0xF) | 1); // header-8 bit marks the x64 format
    } else {
        let _ = memory.write_u32(head, first);
        let _ = memory.write_bytes(head + 4, &depth.to_le_bytes());
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    if crate::win32::ntfile::arg_count(name).is_some() {
        return crate::win32::ntfile::call(ctx, memory, name, a);
    }
    if crate::win32::ntnative::arg_count(name).is_some() {
        return crate::win32::ntnative::call(ctx, memory, name, a);
    }
    if crate::win32::keyed::arg_count(name).is_some() {
        return crate::win32::keyed::call(ctx, memory, name, a);
    }
    if crate::win32::workers::arg_count(name).is_some() {
        return crate::win32::workers::call(ctx, memory, name, a);
    }
    if crate::win32::netcfg::watch::arg_count(name).is_some() {
        return Some(ApiOutcome::wide(u64::from(crate::win32::netcfg::watch::thread(ctx, memory)), 1));
    }
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let size = memory.ptr_size();
    match name {
        "OutputDebugStringA" | "OutputDebugStringW" => {
            output_debug_string(ctx, memory, name == "OutputDebugStringW", arg(0));
            ok(0)
        }
        // ── C library functions NTDLL exports ──
        "memcpy" | "memmove" => {
            let bytes = memory.read_bytes(p(1), arg(2) as usize).unwrap_or_default();
            let _ = memory.write_bytes(p(0), &bytes);
            ok(arg(0))
        }
        "memset" => {
            let _ = memory.fill_bytes_at(arg(0), p(1) as u8, arg(2).min(usize::MAX as u64) as usize);
            ok(arg(0))
        }
        "memcmp" => {
            let x = memory.read_bytes(p(0), arg(2) as usize).unwrap_or_default();
            let y = memory.read_bytes(p(1), arg(2) as usize).unwrap_or_default();
            ok(match x.cmp(&y) {
                std::cmp::Ordering::Less => u32::MAX as u64,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            })
        }
        "RtlCompareMemory" => {
            let x = memory.read_bytes(p(0), arg(2) as usize).unwrap_or_default();
            let y = memory.read_bytes(p(1), arg(2) as usize).unwrap_or_default();
            ok(x.iter().zip(&y).take_while(|(a, b)| a == b).count() as u64)
        }
        // ── Processor, time, processes ──
        "FlushInstructionCache" => {
            memory.flush_instruction_cache(arg(1), arg(2));
            ok(1)
        }
        "NtFlushInstructionCache" | "ZwFlushInstructionCache" => {
            memory.flush_instruction_cache(arg(1), arg(2));
            ok(STATUS_SUCCESS)
        }
        // A barrier on every processor running the process's threads
        // (CoreCLR's thread suspension for a collection relies on it, #468).
        "FlushProcessWriteBuffers" => {
            crate::platform::barrier::flush_process_write_buffers();
            ok(0)
        }
        "SwitchToThread" => {
            win32(ctx, memory, "KERNEL32.dll", "Sleep", &[0]);
            ok(1)
        }
        "GetCurrentProcessorNumber" => ok(0),
        "GetCurrentProcessorNumberEx" => {
            let _ = memory.write_bytes(p(0), &[0u8; 4]);
            ok(0)
        }
        "GetThreadId" => ok(crate::win32::sync::thread_id_of(ctx, memory, p(0)).unwrap_or(0) as u64),
        // (thread, &pending): OTW finishes every I/O request before the
        // call that made it returns, so no thread ever has one pending
        // (.NET's thread pool asks before letting an idle worker go).
        "GetThreadIOPendingFlag" => {
            if crate::win32::sync::thread_id_of(ctx, memory, p(0)).is_none() {
                set_error(ctx, 6); // ERROR_INVALID_HANDLE
                return ok(0);
            }
            if p(1) == 0 {
                set_error(ctx, 998); // ERROR_NOACCESS
                return ok(0);
            }
            let _ = memory.write_u32(p(1), 0);
            ok(1)
        }
        "GetProcessId" => ok(1),
        // (process, module, buffer, size): this process's modules.
        "K32GetModuleFileNameExW" => {
            let me = p(0) == u32::MAX || crate::win32::sync::process_id(ctx, p(0)) == Some(ctx.shared.borrow().pid);
            if !me {
                set_error(ctx, 5);
                return ok(0);
            }
            ok(win32(ctx, memory, "KERNEL32.dll", "GetModuleFileNameW", &[p(1), p(2), p(3)]) as u64)
        }
        "QueryUnbiasedInterruptTime" | "QueryUnbiasedInterruptTimePrecise" => {
            let ticks = ctx.shared.borrow().ticks();
            let _ = memory.write_u64(p(0), ticks * 10_000);
            ok(1)
        }
        "GetProcessTimes" => {
            win32(ctx, memory, "KERNEL32.dll", "GetSystemTimeAsFileTime", &[p(1)]);
            for index in 2..5 {
                let _ = memory.write_u64(p(index), 0);
            }
            let start = memory.read_u64(p(1)).unwrap_or(0).saturating_sub(ctx.shared.borrow().started.elapsed().as_micros() as u64 * 10);
            let _ = memory.write_u64(p(1), start);
            ok(1)
        }
        "GetProcessHandleCount" => {
            let _ = memory.write_u32(p(1), 32);
            ok(1)
        }
        "GetProcessHeaps" => {
            let heap = win32(ctx, memory, "KERNEL32.dll", "GetProcessHeap", &[]);
            if arg(0) >= 1 && p(1) != 0 {
                let _ = memory.write_ptr(p(1), crate::kernel::syscall::widen(heap));
            }
            ok(1)
        }
        // A 32-bit program told it runs on Windows 7 runs under WOW64 on a
        // 64-bit Windows (OTW runs 64-bit programs): installers of 64-bit
        // programs check.
        "IsWow64Process" => {
            let wow64 = { let shared = ctx.shared.borrow(); !shared.x64 && shared.needs_nt };
            let _ = memory.write_u32(p(1), u32::from(wow64));
            ok(1)
        }
        "SetThreadAffinityMask" => ok(1),
        "SetThreadInformation" | "HeapSetInformation" | "SetDefaultDllDirectories"
        | "SetHandleInformation"
        | "EnumSystemLocalesEx" => ok(1),
        // (file, class, buffer, size): FileBasicInfo (0) sets the file's
        // times (#738); the rest is taken as done.
        "SetFileInformationByHandle" => {
            if p(1) != 0 {
                return ok(1);
            }
            if p(3) < 40 {
                set_error(ctx, 24); // ERROR_BAD_LENGTH
                return ok(0);
            }
            match crate::win32::kernel32::set_basic_information(ctx, memory, p(0), p(2)) {
                Ok(()) => ok(1),
                Err(code) => {
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        // (wait[, completion event]): the wait's thread stops (see `waits`),
        // in 32-bit processes too (#237): Firefox's launcher unregisters its
        // wait on the browser process with an event (#207).
        "UnregisterWait" | "UnregisterWaitEx" => {
            let completion = if name == "UnregisterWaitEx" { p(1) } else { 0 };
            crate::win32::waits::unregister(ctx, memory, p(0), completion);
            ok(1)
        }
        // ── Another process's memory (a sandbox's broker and its target) ──
        "ReadProcessMemory" | "WriteProcessMemory" | "NtReadVirtualMemory" | "NtWriteVirtualMemory" | "VirtualAllocEx"
        | "VirtualFreeEx" | "VirtualProtectEx" | "VirtualQueryEx" | "NtQueryVirtualMemory"
            if other_process(ctx, p(0)).is_some() =>
        {
            let target = other_process(ctx, p(0)).expect("checked");
            remote_memory(ctx, memory, name, target, a)
        }
        "GetLogicalProcessorInformationEx" => {
            // (relationship, buffer, &length)
            let records = processor_information(p(0), size == 8, crate::win32::processor_count(ctx, size == 8));
            let length = memory.read_u32(p(2)).unwrap_or(0);
            let _ = memory.write_u32(p(2), records.len() as u32);
            if p(1) == 0 || (length as usize) < records.len() {
                set_error(ctx, 122); // ERROR_INSUFFICIENT_BUFFER
                return ok(0);
            }
            let _ = memory.write_bytes(p(1), &records);
            ok(1)
        }
        // (thread, &context): the registers of a thread of this process
        // off the CPU or in a call, or the caller's where this call
        // returns (#508); one on a CPU of its own once it has stopped
        // (suspended, or stopped for the read and let go on, as on
        // Windows: #642). Only the parts ContextFlags names are written.
        // Another process's thread cannot be read: ERROR_NOT_SUPPORTED.
        "GetThreadContext" | "SetThreadContext" => {
            let get = name == "GetThreadContext";
            let Some(id) = crate::win32::sync::thread_id_of(ctx, memory, p(0)) else {
                set_error(ctx, 6); // ERROR_INVALID_HANDLE
                return ok(0);
            };
            if crate::win32::sync::thread_handle_ended(ctx, p(0)) && p(0) != 0xFFFF_FFFE {
                // A thread that has ended: ERROR_GEN_FAILURE, but
                // ERROR_ACCESS_DENIED for a 32-bit SetThreadContext
                // (Windows Server 2025; scripts/windows-oracle/susp642.c).
                set_error(ctx, if !get && size == 4 { 5 } else { 31 });
                return ok(0);
            }
            let own = crate::win32::sync::remote_thread_process(ctx, p(0)).is_none();
            // (SetThreadContext on the calling thread itself: not done.)
            let done = own
                && if get {
                    crate::win32::nt6::thread_context(ctx, memory, id, p(1))
                } else {
                    id != memory.current_thread() && crate::win32::nt6::set_thread_context(ctx, memory, id, p(1))
                };
            if done {
                ok(1)
            } else {
                set_error(ctx, 50); // ERROR_NOT_SUPPORTED
                ok(0)
            }
        }
        "CreateHardLinkW" | "CreateSymbolicLinkW" | "AttachConsole"
        => {
            set_error(ctx, 50); // ERROR_NOT_SUPPORTED
            ok(0)
        }
        "CreateRemoteThread" => {
            set_error(ctx, 5);
            ok(0)
        }
        "GetCurrentPackageFullName" => ok(15700), // APPMODEL_ERROR_NO_PACKAGE
        // (&length, id): a program not run as a packaged app has no
        // application user model ID of its own (Firefox's uninstall task).
        "GetCurrentApplicationUserModelId" => ok(15703), // APPMODEL_ERROR_NO_APPLICATION
        "GetUserDefaultLocaleName" => {
            let name: Vec<u16> = "en-US".encode_utf16().collect();
            if (arg(1) as usize) <= name.len() {
                return ok(0);
            }
            unicode::write_wide(memory, p(0), &name, true);
            ok(name.len() as u64 + 1)
        }
        "InitializeProcThreadAttributeList" => {
            // (list, count, flags, &size): at most one entry of each
            // attribute Windows knows (a count past them is
            // ERROR_INVALID_PARAMETER there, and here no list of
            // gigabytes is zeroed, #348).
            if p(1) > PROC_THREAD_ATTRIBUTES {
                set_error(ctx, 87);
                return ok(0);
            }
            let needed = 48 + 24 * p(1).max(1);
            if p(0) == 0 {
                let _ = memory.write_ptr(p(3), needed as u64);
                set_error(ctx, 122); // ERROR_INSUFFICIENT_BUFFER
                return ok(0);
            }
            let _ = memory.fill_bytes(p(0), 0, needed as usize);
            ok(1)
        }
        "UpdateProcThreadAttribute" => {
            // (list, flags, attribute, value, size, ...): kept as a count
            // and (attribute, value, size) entries after the list's
            // first 8 bytes, for CreateProcess to read.
            let entries = memory.read_u32(p(0) + 4).unwrap_or(0);
            let entry = p(0) + 8 + entries * 24;
            let _ = memory.write_u64(entry, arg(2));
            let _ = memory.write_u64(entry + 8, arg(3));
            let _ = memory.write_u64(entry + 16, arg(4));
            let _ = memory.write_u32(p(0), 0x4C57_544F);
            let _ = memory.write_u32(p(0) + 4, entries + 1);
            ok(1)
        }
        "DeleteProcThreadAttributeList" => ok(0),
        "WerRegisterRuntimeExceptionModule" | "WerUnregisterRuntimeExceptionModule" | "RoInitialize" => ok(0),
        // ── Memory of a process (only this one) ──
        "VirtualAllocEx" => ok(win32(ctx, memory, "KERNEL32.dll", "VirtualAlloc", &[p(1), p(2), p(3), p(4)]) as u64),
        "VirtualFreeEx" => ok(win32(ctx, memory, "KERNEL32.dll", "VirtualFree", &[p(1), p(2), p(3)]) as u64),
        "VirtualProtectEx" => ok(win32(ctx, memory, "KERNEL32.dll", "VirtualProtect", &[p(1), p(2), p(3), p(4)]) as u64),
        "WriteProcessMemory" | "NtWriteVirtualMemory" | "NtReadVirtualMemory" | "ReadProcessMemory" => {
            // (process, base, buffer, size, &done): this process only.
            let (from, to) = if name == "NtReadVirtualMemory" || name == "ReadProcessMemory" { (p(1), p(2)) } else { (p(2), p(1)) };
            let bytes = memory.read_bytes(from, arg(3) as usize).unwrap_or_default();
            let _ = memory.write_bytes(to, &bytes);
            if p(4) != 0 {
                let _ = memory.write_ptr(p(4), bytes.len() as u64);
            }
            ok(if name.starts_with("Nt") { STATUS_SUCCESS } else { 1 })
        }
        "NtQueryVirtualMemory" => {
            // (process, address, class, buffer, length, &returned)
            if arg(2) != 0 {
                return ok(STATUS_INVALID_INFO_CLASS);
            }
            let returned = call(ctx, memory, "VirtualQuery", &[arg(1), arg(3), arg(4)]).map(|o| o.value).unwrap_or(0);
            if p(5) != 0 {
                let _ = memory.write_ptr(p(5), returned as u64);
            }
            ok(if returned != 0 { STATUS_SUCCESS } else { 0xC000_000D })
        }
        // Another process's basic information: its PEB, as it says.
        "NtQueryInformationProcess" if arg(1) == 0 && other_process(ctx, p(0)).is_some() => {
            let target = other_process(ctx, p(0)).expect("checked");
            let Some(crate::win32::remote::Reply::Value(peb)) = crate::win32::remote::ask(target, crate::win32::remote::Request::Peb) else {
                return ok(0xC000_010A); // STATUS_PROCESS_IS_TERMINATING
            };
            for (index, value) in [0u64, peb, 1, u64::from(target), u64::from(ctx.shared.borrow().pid), 0].into_iter().enumerate() {
                let _ = memory.write_ptr(p(2) + index as u32 * size, value);
            }
            if p(4) != 0 {
                let _ = memory.write_u32(p(4), 6 * size);
            }
            ok(STATUS_SUCCESS)
        }
        // ProcessHandleTable (58): this process's handles, as 32-bit values
        // (a sandboxed process looks through them for ones to close).
        "NtQueryInformationProcess" if arg(1) == 58 && (p(0) == u32::MAX || other_process(ctx, p(0)).is_none()) => {
            let me = ctx.shared.borrow().pid;
            let mut handles: Vec<u32> = crate::win32::kobj::with(|k| k.handles_of(me));
            {
                let shared = ctx.shared.borrow();
                // (Not the closed ones a wait still holds, #305.)
                handles.extend(shared.sync.objects.keys().copied().filter(|h| !crate::win32::sync::closed_in(&shared.sync, *h)));
                handles.extend(shared.files.keys().copied());
            }
            handles.sort_unstable();
            handles.dedup();
            let bytes: Vec<u8> = handles.iter().flat_map(|h| h.to_le_bytes()).collect();
            if p(4) != 0 {
                let _ = memory.write_u32(p(4), bytes.len() as u32);
            }
            if (p(3) as usize) < bytes.len() {
                return ok(0xC000_0004); // STATUS_INFO_LENGTH_MISMATCH
            }
            let _ = memory.write_bytes(p(2), &bytes);
            ok(STATUS_SUCCESS)
        }
        "NtQueryInformationProcess" => {
            // (process, class, buffer, length, &returned): basic information.
            if arg(1) != 0 {
                return ok(STATUS_INVALID_INFO_CLASS);
            }
            let teb = memory.current_tib();
            let peb = if size == 8 { memory.read_u64(teb + 0x60).unwrap_or(0) } else { memory.read_u32(teb + 0x30).unwrap_or(0) as u64 };
            let mut values = vec![0u64, peb, 1, 8, 1, 0];
            values.truncate(6);
            for (index, value) in values.into_iter().enumerate() {
                let _ = memory.write_ptr(p(2) + index as u32 * size, value);
            }
            if p(4) != 0 {
                let _ = memory.write_u32(p(4), 6 * size);
            }
            ok(STATUS_SUCCESS)
        }
        "NtClose" => {
            // (A handle closed before: STATUS_INVALID_HANDLE, #305.)
            let closed = win32(ctx, memory, "KERNEL32.dll", "CloseHandle", &[p(0)]) != 0;
            ok(if closed { STATUS_SUCCESS } else { 0xC000_0008 }) // STATUS_INVALID_HANDLE
        }
        "NtQueryObject" if p(1) == 0 => {
            // (handle, ObjectBasicInformation, buffer, length, &returned):
            // what a process may do with a handle to a shared object. Firefox's
            // hook of NtMapViewOfSection asks it of each section it maps and
            // undoes the mapping, STATUS_ACCESS_DENIED, if it cannot learn
            // whether the view may be executable: its sandbox's IPC memory
            // among them (#360).
            const SIZE: u32 = 0x38;
            let me = ctx.shared.borrow().pid;
            let access = crate::win32::kobj::with(|k| {
                k.get(me, p(0)).map(|object| match object {
                    // SECTION_QUERY | MAP_WRITE | MAP_READ and the standard
                    // rights: OTW's shared sections are data, never images.
                    crate::win32::kobj::Object::Section { .. } | crate::win32::kobj::Object::ReservedSection { .. } => 0x000F_0007u32,
                    _ => 0x001F_FFFF,
                })
            });
            let Some(access) = access else { return ok(STATUS_NOT_IMPLEMENTED) };
            if p(4) != 0 {
                let _ = memory.write_u32(p(4), SIZE);
            }
            if p(3) < SIZE {
                return ok(STATUS_INFO_LENGTH_MISMATCH);
            }
            let mut info = vec![0u8; SIZE as usize];
            info[4..8].copy_from_slice(&access.to_le_bytes());
            info[8..12].copy_from_slice(&1u32.to_le_bytes()); // HandleCount
            info[12..16].copy_from_slice(&1u32.to_le_bytes()); // PointerCount
            let _ = memory.write_bytes(p(2), &info);
            ok(STATUS_SUCCESS)
        }
        "NtDuplicateObject" | "NtMapViewOfSection" | "NtUnmapViewOfSection" | "NtOpenFile" | "NtQueryObject" => {
            ok(STATUS_NOT_IMPLEMENTED)
        }
        // ── Heaps, errors, strings of the native API ──
        "RtlAllocateHeap" => ok(win32(ctx, memory, "KERNEL32.dll", "HeapAlloc", &[p(0), p(1), p(2)]) as u64),
        "RtlFreeHeap" => ok(win32(ctx, memory, "KERNEL32.dll", "HeapFree", &[p(0), p(1), p(2)]) as u64),
        "RtlReAllocateHeap" => ok(win32(ctx, memory, "KERNEL32.dll", "HeapReAlloc", &[p(0), p(1), p(2), p(3)]) as u64),
        "RtlGetLastWin32Error" => ok(ctx.shared.borrow().last_error as u64),
        "RtlSetLastWin32Error" => {
            set_error(ctx, p(0));
            ok(0)
        }
        "RtlNtStatusToDosError" => ok(match p(0) {
            0 => 0,
            0xC000_0034 | 0xC000_000F => 2,
            0xC000_003A => 3,
            0xC000_0022 => 5,
            0xC000_0008 => 6,
            0xC000_0017 => 8,
            0xC000_0002 => 50,
            0xC000_000D => 87,
            0xC000_0023 => 122,
            0x0000_0102 => 258,
            _ => 317,
        }),
        "RtlQueryPerformanceCounter" => {
            win32(ctx, memory, "KERNEL32.dll", "QueryPerformanceCounter", &[p(0)]);
            ok(1)
        }
        "RtlInitUnicodeString" | "RtlInitAnsiString" => {
            let length = if p(1) == 0 {
                0
            } else if name == "RtlInitUnicodeString" {
                unicode::read_wstr(memory, p(1)).len() * 2
            } else {
                crate::win32::read_cstr(memory, p(1)).len()
            };
            let unit = if name == "RtlInitUnicodeString" { 2 } else { 1 };
            let maximum = if p(1) == 0 { 0 } else { length + unit };
            write_counted(memory, p(0), length as u16, maximum as u16, p(1));
            ok(0)
        }
        "RtlFreeUnicodeString" | "RtlFreeAnsiString" => {
            let (_, _, buffer) = read_counted(memory, p(0));
            if buffer != 0 {
                ctx.shared.borrow_mut().heap.free(buffer);
            }
            write_counted(memory, p(0), 0, 0, 0);
            ok(0)
        }
        "RtlDuplicateUnicodeString" => {
            // (flags, source, destination): 1 = terminate.
            let text = unicode_string(memory, p(1));
            let terminate = arg(0) & 1 != 0;
            let bytes = text.len() as u32 * 2 + if terminate { 2 } else { 0 };
            let buffer = alloc(ctx, bytes.max(2));
            unicode::write_wide(memory, buffer, &text, terminate);
            write_counted(memory, p(2), (text.len() * 2) as u16, bytes as u16, buffer);
            ok(STATUS_SUCCESS)
        }
        "RtlAnsiStringToUnicodeString" => {
            // (destination, source, allocate)
            let (length, _, buffer) = read_counted(memory, p(1));
            let bytes = memory.read_bytes(buffer, length as usize).unwrap_or_default();
            let text = unicode::ansi_to_wide(&bytes);
            let target = if arg(2) != 0 {
                let block = alloc(ctx, text.len() as u32 * 2 + 2);
                write_counted(memory, p(0), (text.len() * 2) as u16, (text.len() * 2 + 2) as u16, block);
                block
            } else {
                let (_, maximum, block) = read_counted(memory, p(0));
                if (maximum as usize) < text.len() * 2 {
                    return ok(0x8000_0005); // STATUS_BUFFER_OVERFLOW
                }
                let _ = memory.write_bytes(p(0), &((text.len() * 2) as u16).to_le_bytes());
                block
            };
            unicode::write_wide(memory, target, &text, true);
            ok(STATUS_SUCCESS)
        }
        "RtlUnicodeStringToAnsiString" => {
            // (As RtlUnicodeToMultiByteN: best fits, #777.)
            let text = unicode::wide_to_cp(unicode::ACP, &unicode_string(memory, p(1)));
            let target = if arg(2) != 0 {
                let block = alloc(ctx, text.len() as u32 + 1);
                write_counted(memory, p(0), text.len() as u16, text.len() as u16 + 1, block);
                block
            } else {
                let (_, _, block) = read_counted(memory, p(0));
                let _ = memory.write_bytes(p(0), &(text.len() as u16).to_le_bytes());
                block
            };
            let mut bytes = text;
            bytes.push(0);
            let _ = memory.write_bytes(target, &bytes);
            ok(STATUS_SUCCESS)
        }
        "RtlCompareUnicodeString" | "RtlEqualUnicodeString" => {
            let fold = |u: u16| if arg(2) != 0 { unicode_upper(u) } else { u };
            let x: Vec<u16> = unicode_string(memory, p(0)).into_iter().map(fold).collect();
            let y: Vec<u16> = unicode_string(memory, p(1)).into_iter().map(fold).collect();
            if name == "RtlEqualUnicodeString" {
                return ok(u64::from(x == y));
            }
            ok(match x.cmp(&y) {
                std::cmp::Ordering::Less => u32::MAX as u64,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            })
        }
        // ── Locks, one-time initialisation (the native names) ──
        "RtlAcquireSRWLockExclusive" | "RtlAcquireSRWLockShared" => {
            crate::win32::sync::srw_acquire(ctx, memory, p(0), name.ends_with("Exclusive"));
            ok(0)
        }
        "RtlReleaseSRWLockExclusive" | "RtlReleaseSRWLockShared" => {
            crate::win32::sync::srw_release(ctx, memory, p(0), name.ends_with("Exclusive"));
            ok(0)
        }
        "RtlWakeAllConditionVariable" | "RtlWakeConditionVariable" | "WakeByAddressAll" | "WakeByAddressSingle" => {
            if trace_address() == Some(p(0)) {
                eprintln!("[addr] {name} {:#x} by thread {} value {:x?}", p(0), memory.current_thread(), memory.read_bytes(p(0), 4));
            }
            crate::win32::sync::wake(ctx, p(0), name.ends_with("All") || name == "RtlWakeAllConditionVariable");
            ok(0)
        }
        "RtlInitializeSRWLock" | "RtlInitializeConditionVariable" | "RtlRunOnceInitialize" => {
            let _ = memory.write_ptr(p(0), 0);
            ok(0)
        }
        "RtlSleepConditionVariableSRW" => {
            // (condition, lock, timeout*, flags)
            let timeout = if p(2) == 0 { u32::MAX } else { ((memory.read_u64(p(2)).unwrap_or(0) as i64).unsigned_abs() / 10_000).min(u32::MAX as u64 - 1) as u32 };
            let exclusive = p(3) & 1 == 0;
            let lock = p(1);
            // (Off the CPU, the call is made again: see `sleep_condition`.)
            let key = [p(0), lock, timeout, u32::from(exclusive)];
            let woken = crate::win32::sync::sleep_condition(
                ctx,
                memory,
                "RtlSleepConditionVariableSRW",
                &key,
                |ctx, memory| crate::win32::sync::srw_release(ctx, memory, lock, exclusive),
                |ctx, memory| crate::win32::sync::srw_acquire(ctx, memory, lock, exclusive),
            );
            match woken {
                Some(true) | None => ok(STATUS_SUCCESS),
                Some(false) => ok(0x102), // STATUS_TIMEOUT
            }
        }
        "RtlRunOnceBeginInitialize" => {
            // (once, flags, &context) (win32::once)
            use crate::win32::once::Begin;
            match crate::win32::once::begin(ctx, memory, p(0), arg(1) as u32) {
                Begin::Done(context) => {
                    if p(2) != 0 {
                        let _ = memory.write_ptr(p(2), context);
                    }
                    ok(STATUS_SUCCESS)
                }
                Begin::Pending => ok(0x0000_0103), // STATUS_PENDING
                // The call is made again.
                Begin::OffCpu => ok(STATUS_SUCCESS),
                Begin::NotDone => ok(0xC000_0001), // STATUS_UNSUCCESSFUL
                Begin::Invalid => ok(0xC000_000D), // STATUS_INVALID_PARAMETER
            }
        }
        "RtlRunOnceComplete" => {
            // (once, flags, context)
            match crate::win32::once::complete(ctx, memory, p(0), arg(1) as u32, arg(2)) {
                Ok(()) => ok(STATUS_SUCCESS),
                Err(true) => ok(0xC000_0035), // STATUS_OBJECT_NAME_COLLISION
                Err(false) => ok(0xC000_000D),
            }
        }
        "RtlRunOnceExecuteOnce" => {
            // (once, function, parameter, &context)
            use crate::win32::once::Begin;
            match crate::win32::once::begin(ctx, memory, p(0), 0) {
                Begin::Done(context) => {
                    if p(3) != 0 {
                        let _ = memory.write_ptr(p(3), context);
                    }
                    return ok(STATUS_SUCCESS);
                }
                Begin::Pending => {}
                Begin::OffCpu => return ok(STATUS_SUCCESS),
                _ => return ok(0xC000_0001),
            }
            let result = memory.call_guest_at(arg(1), &[arg(0), arg(2), arg(3)]).unwrap_or(0) as u32;
            let context = if result != 0 && p(3) != 0 { memory.read_ptr(p(3)).unwrap_or(0) & !3 } else { 0 };
            let flags = if result != 0 { 0 } else { crate::win32::once::INIT_FAILED };
            let _ = crate::win32::once::complete(ctx, memory, p(0), flags, context);
            if result != 0 {
                ok(STATUS_SUCCESS)
            } else {
                ok(0xC000_0001)
            }
        }
        "WaitOnAddress" => {
            // (address, compare, size, timeout): until the value differs.
            let (address, compare, length, timeout) = (p(0), p(1), arg(2) as usize, p(3));
            // The thread waits until the value changes (WakeByAddress* need
            // do nothing: the waiting thread looks at the value).
            let expected = memory.read_bytes(compare, length).unwrap_or_default();
            if trace_address() == Some(address) {
                eprintln!("[addr] WaitOnAddress {address:#x} by thread {} expecting {expected:x?} now {:x?}", memory.current_thread(), memory.read_bytes(address, length));
            }
            if memory.read_bytes(address, length).unwrap_or_default() != expected {
                return ok(1);
            }
            if timeout == 0 {
                set_error(ctx, 1460); // ERROR_TIMEOUT
                return ok(0);
            }
            let changed = crate::win32::sync::wait_on_address(ctx, memory, address, expected, timeout);
            if !changed {
                set_error(ctx, 1460);
            }
            ok(u64::from(changed))
        }
        // ── Interlocked singly linked lists ──
        "InterlockedPushEntrySList" => {
            let (first, depth) = slist(memory, p(0));
            let _ = memory.write_ptr(p(1), first as u64);
            set_slist(memory, p(0), p(1), depth.wrapping_add(1));
            ok(first as u64)
        }
        "InterlockedPopEntrySList" => {
            let (first, depth) = slist(memory, p(0));
            if first == 0 {
                return ok(0);
            }
            let next = memory.read_ptr(first).unwrap_or(0) as u32;
            set_slist(memory, p(0), next, depth.saturating_sub(1));
            ok(first as u64)
        }
        "InterlockedFlushSList" => {
            let (first, _) = slist(memory, p(0));
            set_slist(memory, p(0), 0, 0);
            ok(first as u64)
        }
        "QueryDepthSList" => ok(slist(memory, p(0)).1 as u64),
        "RtlInterlockedFlushSList" | "RtlInterlockedPopEntrySList" | "RtlQueryDepthSList" | "RtlInterlockedPushEntrySList" => {
            let name = &name[3..];
            call(ctx, memory, name, a)
        }
        // ── RTL bitmaps: RTL_BITMAP { ULONG SizeOfBitMap; PULONG Buffer } ──
        "RtlInitializeBitMap" => {
            let _ = memory.write_u32(p(0), p(2));
            let _ = memory.write_ptr(p(0) + memory.ptr_size(), p(1) as u64);
            ok(0)
        }
        "RtlClearAllBits" | "RtlSetAllBits" => {
            let bitmap = RtlBitmap::read(memory, p(0));
            bitmap.fill(memory, 0, bitmap.size, name == "RtlSetAllBits");
            ok(0)
        }
        "RtlClearBits" | "RtlSetBits" => {
            let bitmap = RtlBitmap::read(memory, p(0));
            bitmap.fill(memory, p(1), p(2), name == "RtlSetBits");
            ok(0)
        }
        "RtlAreBitsSet" | "RtlAreBitsClear" => {
            let bitmap = RtlBitmap::read(memory, p(0));
            let want = name == "RtlAreBitsSet";
            let (start, count) = (p(1), p(2));
            let all = count != 0 && start.checked_add(count).is_some_and(|end| end <= bitmap.size) && (start..start + count).all(|i| bitmap.get(memory, i) == want);
            ok(all as u64)
        }
        "RtlNumberOfSetBits" => {
            let bitmap = RtlBitmap::read(memory, p(0));
            ok((0..bitmap.size).filter(|&i| bitmap.get(memory, i)).count() as u64)
        }
        "RtlFindClearBits" | "RtlFindClearBitsAndSet" => {
            let bitmap = RtlBitmap::read(memory, p(0));
            match bitmap.find_clear(memory, p(1), p(2)) {
                Some(index) => {
                    if name == "RtlFindClearBitsAndSet" {
                        bitmap.fill(memory, index, p(1), true);
                    }
                    ok(index as u64)
                }
                None => ok(u32::MAX as u64),
            }
        }
        // ── Debugger output and classic event tracing: no debugger, no
        // trace session ──
        // (No debugger to break into: going on is what a program that
        // checked IsDebuggerPresent first would do.)
        "DbgPrintEx" | "DbgPrint" | "DbgPrompt" | "DbgBreakPoint" => ok(0),
        "GetTraceEnableFlags" | "GetTraceEnableLevel" | "TraceEvent" | "TraceMessage" | "UnregisterTraceGuids" => ok(0),
        "GetTraceLoggerHandle" => {
            set_error(ctx, 6); // ERROR_INVALID_HANDLE
            ok(u64::MAX)
        }
        "AllocateLocallyUniqueId" => {
            static NEXT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0x1_0000);
            let luid = NEXT.fetch_add(1, core::sync::atomic::Ordering::SeqCst);
            ok(memory.write_u64(p(0), luid).is_some() as u64)
        }
        "GetGuiResources" => ok(16),
        // ── Synchronisation objects with the Vista signatures ──
        "CreateEventExW" | "CreateEventExA" => {
            // (security, name, flags: 1 manual reset, 2 initially set, access)
            let function = if name.ends_with('W') { "CreateEventW" } else { "CreateEventA" };
            ok(win32(ctx, memory, "KERNEL32.dll", function, &[p(0), p(2) & 1, (p(2) >> 1) & 1, p(1)]) as u64)
        }
        // (security, name, flags: 1 CREATE_MUTEX_INITIAL_OWNER, access):
        // .NET's Mutex (ILSpy's settings lock, #58).
        "CreateMutexExW" | "CreateMutexExA" => {
            let function = if name.ends_with('W') { "CreateMutexW" } else { "CreateMutexA" };
            ok(win32(ctx, memory, "KERNEL32.dll", function, &[p(0), p(2) & 1, p(1)]) as u64)
        }
        "CreateSemaphoreExW" => {
            ok(win32(ctx, memory, "KERNEL32.dll", "CreateSemaphoreW", &[p(0), p(1), p(2), p(3)]) as u64)
        }
        // (security, name, flags: 1 manual reset, access)
        // A name makes it the session's; SECURITY_ATTRIBUTES' bInheritHandle
        // hands it to a child (#306).
        "CreateWaitableTimerExW" | "CreateWaitableTimerExA" => {
            let timer = crate::win32::sync::timer_name(memory, p(1), name.ends_with('W'));
            let inherit = crate::win32::sync::inherits(memory, p(0));
            ok(crate::win32::sync::create_timer(ctx, p(2) & 1 != 0, timer, inherit) as u64)
        }
        "CreateWaitableTimerW" | "CreateWaitableTimerA" => {
            let timer = crate::win32::sync::timer_name(memory, p(2), name.ends_with('W'));
            let inherit = crate::win32::sync::inherits(memory, p(0));
            ok(crate::win32::sync::create_timer(ctx, p(1) != 0, timer, inherit) as u64)
        }
        // (access, inherit, name)
        "OpenWaitableTimerW" | "OpenWaitableTimerA" => {
            let timer = crate::win32::sync::timer_name(memory, p(2), name.ends_with('W'));
            ok(crate::win32::sync::open_timer(ctx, timer, p(1) != 0) as u64)
        }
        "CancelWaitableTimer" => {
            crate::win32::sync::cancel_timer_routine(ctx, p(0));
            ok(u64::from(crate::win32::sync::cancel_timer(ctx, p(0))))
        }
        "SetWaitableTimerEx" | "SetWaitableTimer" => {
            // (timer, &due time, period ms, ...): a negative due time is
            // relative in 100 ns units, a positive one a FILETIME.
            let due = memory.read_u64(p(1)).unwrap_or(0) as i64;
            let delay = if due < 0 {
                due.unsigned_abs() / 10_000
            } else {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000)
                    .unwrap_or(0);
                (due as u64).saturating_sub(now) / 10_000
            };
            let set = crate::win32::sync::set_timer(ctx, p(0), delay, p(2) as u64);
            // A completion routine (and its argument): called by the thread
            // setting it, in its alertable waits (`apc`).
            // The routine is the timer's, not the handle's (#330).
            if set {
                crate::win32::sync::set_timer_routine(ctx, p(0), memory.current_thread(), arg(3), arg(4), delay, p(2) as u64);
            }
            ok(u64::from(set))
        }
        // ── Completion ports ──
        "CreateIoCompletionPort" => {
            // (file, existing port, key, threads): files are not associated.
            if p(1) != 0 {
                return ok(arg(1));
            }
            let port = win32(ctx, memory, "KERNEL32.dll", "CreateEventW", &[0, 1, 0, 0]);
            ctx.shared.borrow_mut().nt.ports.insert(port, VecDeque::new());
            ok(port as u64)
        }
        "PostQueuedCompletionStatus" => {
            // (port, bytes, key, overlapped)
            let queued = {
                let mut shared = ctx.shared.borrow_mut();
                match shared.nt.ports.get_mut(&p(0)) {
                    Some(queue) => {
                        queue.push_back((p(1), arg(2), arg(3), std::time::Instant::now()));
                        true
                    }
                    None => {
                        shared.last_error = 6;
                        false
                    }
                }
            };
            if queued {
                // The port's event wakes a thread waiting for a packet.
                win32(ctx, memory, "KERNEL32.dll", "SetEvent", &[p(0)]);
            }
            ok(u64::from(queued))
        }
        "GetQueuedCompletionStatus" => {
            // (port, &bytes, &key, &overlapped, timeout)
            let port = p(0);
            let empty = |ctx: &ApiContext| ctx.shared.borrow().nt.ports.get(&port).is_none_or(|q| q.is_empty());
            if empty(ctx) {
                win32(ctx, memory, "KERNEL32.dll", "ResetEvent", &[port]);
                win32(ctx, memory, "KERNEL32.dll", "WaitForSingleObject", &[port, p(4)]);
            }
            let packet = ctx.shared.borrow_mut().nt.ports.get_mut(&port).and_then(VecDeque::pop_front);
            match packet {
                Some((bytes, key, overlapped, queued)) => {
                    crate::win32::kobj::note_port_wait(queued);
                    let _ = memory.write_u32(p(1), bytes);
                    let _ = memory.write_ptr(p(2), key);
                    let _ = memory.write_ptr(p(3), overlapped);
                    ok(1)
                }
                None => {
                    let _ = memory.write_ptr(p(3), 0);
                    set_error(ctx, 258); // WAIT_TIMEOUT
                    ok(0)
                }
            }
        }
        // (&wait, object, callback, context, timeout, flags): a thread of
        // its own waits and calls back (`waits`), in 32-bit processes too
        // (#237).
        "RegisterWaitForSingleObject" => match crate::win32::waits::register(ctx, memory, p(1), arg(2), arg(3), p(4), p(5)) {
            Some(wait) => {
                let _ = memory.write_ptr(p(0), u64::from(wait));
                ok(1)
            }
            None => {
                set_error(ctx, 8);
                ok(0)
            }
        },
        // ── Files ──
        "CreateFile2" => {
            // (name, access, share, disposition, parameters)
            // (CREATEFILE2_EXTENDED_PARAMETERS: size, attributes, flags,
            // QoS flags, SECURITY_ATTRIBUTES*, template.)
            let attributes = if p(4) != 0 { memory.read_u32(p(4) + 4).unwrap_or(0x80) } else { 0x80 };
            let security = if p(4) != 0 { memory.read_u32(p(4) + 16).unwrap_or(0) } else { 0 };
            let handle = win32(ctx, memory, "KERNEL32.dll", "CreateFileW", &[p(0), p(1), p(2), security, p(3), attributes, 0]);
            ok(crate::kernel::syscall::widen(handle))
        }
        "CopyFile2" => {
            let done = win32(ctx, memory, "KERNEL32.dll", "CopyFileW", &[p(0), p(1), 0]);
            ok(if done != 0 { 0 } else { 0x8007_0002 })
        }
        "GetFileInformationByHandle" => {
            // BY_HANDLE_FILE_INFORMATION: attributes, three times, volume
            // serial, size high/low, links, index high/low.
            let Some(length) = crate::win32::crt::file_size(ctx, p(0)) else {
                set_error(ctx, 6);
                return ok(0);
            };
            // The times are GetFileAttributesEx's (the .NET Framework's
            // loader checks that both report the same write time).
            let metadata = ctx.shared.borrow().files.get(&p(0)).and_then(|f| f.metadata().ok());
            let directory = metadata.as_ref().is_some_and(|m| m.is_dir());
            let (created, accessed, written) = metadata.as_ref().map_or((0, 0, 0), |m| crate::win32::kernel32::handle_times(ctx, p(0), m));
            let attributes = match &metadata {
                Some(metadata) => crate::win32::fileattr::of_handle(ctx, p(0), metadata),
                None if directory => 0x10,
                None => 0x80,
            };
            let mut bytes = attributes.to_le_bytes().to_vec();
            for time in [created, accessed, written] {
                bytes.extend_from_slice(&time.to_le_bytes());
            }
            bytes.extend_from_slice(&0x4F54_5700u32.to_le_bytes());
            bytes.extend_from_slice(&((length >> 32) as u32).to_le_bytes());
            bytes.extend_from_slice(&(length as u32).to_le_bytes());
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
            bytes.extend_from_slice(&p(0).to_le_bytes());
            let _ = memory.write_bytes(p(1), &bytes);
            ok(1)
        }
        "SearchPathW" => {
            set_error(ctx, 2);
            ok(0)
        }
        "K32EnumProcessModules" | "EnumProcessModules" => {
            // (process, modules, bytes, &needed)
            let mut bases: Vec<u32> = vec![ctx.image_base];
            bases.extend(ctx.modules.borrow().iter().map(|m| m.image_base).filter(|&b| b != ctx.image_base));
            let needed = bases.len() as u32 * size;
            for (index, base) in bases.iter().enumerate() {
                if (index as u32 + 1) * size <= p(2) {
                    let _ = memory.write_ptr(p(1) + index as u32 * size, *base as u64);
                }
            }
            let _ = memory.write_u32(p(3), needed);
            ok(1)
        }
        // ── Exceptions ──
        // NTDLL's Rtl names are the same functions (KERNEL32's forward to
        // them on Windows), on the same lists (#311).
        "AddVectoredExceptionHandler" | "AddVectoredContinueHandler" | "RtlAddVectoredExceptionHandler"
        | "RtlAddVectoredContinueHandler" => {
            let mut shared = ctx.shared.borrow_mut();
            shared.nt.next_vectored += 1;
            let handle = 0x7EC0_0000 + shared.nt.next_vectored;
            // (First, handler): the front of the list or its end.
            let nt = &mut shared.nt;
            let list = if name.ends_with("AddVectoredExceptionHandler") { &mut nt.vectored } else { &mut nt.continue_handlers };
            if arg(0) != 0 {
                list.insert(0, (handle, arg(1)));
            } else {
                list.push((handle, arg(1)));
            }
            nt.vectored_count.set(nt.vectored.len());
            ok(handle as u64)
        }
        "RemoveVectoredExceptionHandler" | "RemoveVectoredContinueHandler" | "RtlRemoveVectoredExceptionHandler"
        | "RtlRemoveVectoredContinueHandler" => {
            // Each from its own list; nonzero if it was there.
            let mut shared = ctx.shared.borrow_mut();
            let nt = &mut shared.nt;
            let list = if name.ends_with("RemoveVectoredExceptionHandler") { &mut nt.vectored } else { &mut nt.continue_handlers };
            let before = list.len();
            list.retain(|(h, _)| *h != p(0));
            let removed = list.len() != before;
            nt.vectored_count.set(nt.vectored.len());
            ok(removed as u64)
        }
        "RtlAddFunctionTable" => {
            // (table, entry count, base)
            ctx.shared.borrow_mut().nt.function_tables.push((arg(2), arg(0), p(1)));
            ok(1)
        }
        "RtlCaptureStackBackTrace" => ok(0),
        "RtlAddGrowableFunctionTable" => {
            // (&handle, table, count, maximum, base, limit)
            let index = {
                let mut shared = ctx.shared.borrow_mut();
                shared.nt.function_tables.push((arg(4), arg(1), p(2)));
                shared.nt.function_tables.len() as u64
            };
            let _ = memory.write_ptr(p(0), 0x6F00_0000 + index);
            ok(STATUS_SUCCESS)
        }
        "RtlGrowFunctionTable" => {
            let index = (arg(0).wrapping_sub(0x6F00_0000)) as usize;
            if let Some(entry) = ctx.shared.borrow_mut().nt.function_tables.get_mut(index.wrapping_sub(1)) {
                entry.2 = p(1);
            }
            ok(0)
        }
        "RtlDeleteGrowableFunctionTable" | "RtlDeleteFunctionTable" => {
            crate::win32::nt6::clr::delete_table_callback(ctx, arg(0));
            ok(1)
        }
        // (descriptor, &control, &revision)
        "GetSecurityDescriptorControl" => {
            let Some(head) = memory.read_bytes(p(0), 4).filter(|h| h[0] == 1) else {
                set_error(ctx, 1338); // ERROR_INVALID_SECURITY_DESCR
                return ok(0);
            };
            let _ = memory.write_bytes(p(1), &head[2..4]);
            let _ = memory.write_u32(p(2), head[0] as u32);
            ok(1)
        }
        "RegisterTraceGuidsW" => {
            let _ = memory.write_u64(p(7), 0);
            ok(0)
        }
        "ProcessPrng" | "SystemFunction036" => {
            let _ = write_random(memory, arg(0), arg(1));
            ok(1)
        }
        // BCryptGenRandom(algorithm, buffer, length, flags): the system's
        // random bytes (ring's, so TLS keys, come from here).
        "BCryptGenRandom" => {
            // (A ULONG length.)
            let _ = write_random(memory, arg(1), arg(2) as u32 as u64);
            ok(STATUS_SUCCESS)
        }
        "SetThreadStackGuarantee" => ok(1),
        // (file, buffer, length, flags): \\?\C:\... for a file OTW opened.
        "GetFinalPathNameByHandleW" => {
            let Some(path) = ctx.shared.borrow().file_paths.get(&p(0)).cloned() else {
                set_error(ctx, 6);
                return ok(0);
            };
            let absolute = crate::win32::crt::absolute(ctx, &path);
            let mut text: Vec<u16> = if p(3) & 0xF == 0 { r"\\?\".encode_utf16().collect() } else { Vec::new() };
            // (OTW's paths are UTF-8: the name whole, #706.)
            text.extend(crate::win32::crt::path_wide(&absolute));
            if (p(2) as usize) <= text.len() {
                return ok(text.len() as u64 + 1);
            }
            unicode::write_wide(memory, p(1), &text, true);
            ok(text.len() as u64)
        }
        // (file, class, buffer, size): basic, standard, attribute-tag and
        // id information from the host file.
        "GetFileInformationByHandleEx" => {
            let metadata = ctx.shared.borrow().files.get(&p(0)).and_then(|f| f.metadata().ok());
            let Some(metadata) = metadata else {
                set_error(ctx, 6);
                return ok(0);
            };
            let attributes = crate::win32::fileattr::of_handle(ctx, p(0), &metadata);
            let mut bytes = Vec::new();
            match p(1) {
                0 => {
                    // (The times every call reports, with those the handle
                    // keeps after a -1: #752, #778.)
                    let (created, accessed, written) = crate::win32::kernel32::handle_times(ctx, p(0), &metadata);
                    for value in [created, accessed, written, written] {
                        bytes.extend_from_slice(&value.to_le_bytes());
                    }
                    bytes.extend_from_slice(&attributes.to_le_bytes());
                    bytes.extend_from_slice(&[0; 4]);
                }
                1 => {
                    let size = if metadata.is_dir() { 0 } else { metadata.len() };
                    bytes.extend_from_slice(&((size + 4095) & !4095).to_le_bytes());
                    bytes.extend_from_slice(&size.to_le_bytes());
                    bytes.extend_from_slice(&1u32.to_le_bytes());
                    bytes.extend_from_slice(&[0, u8::from(metadata.is_dir()), 0, 0]);
                }
                9 => {
                    bytes.extend_from_slice(&attributes.to_le_bytes());
                    bytes.extend_from_slice(&0u32.to_le_bytes());
                }
                18 => {
                    #[cfg(all(feature = "std", unix))]
                    let inode = std::os::unix::fs::MetadataExt::ino(&metadata);
                    #[cfg(not(all(feature = "std", unix)))]
                    let inode = metadata.len() ^ 0x5A5A;
                    bytes.extend_from_slice(&0x4F54_5700u64.to_le_bytes());
                    bytes.extend_from_slice(&inode.to_le_bytes());
                    bytes.extend_from_slice(&0u64.to_le_bytes());
                }
                _ => {
                    set_error(ctx, 50);
                    return ok(0);
                }
            }
            if (p(3) as usize) < bytes.len() {
                set_error(ctx, 24); // ERROR_BAD_LENGTH
                return ok(0);
            }
            let _ = memory.write_bytes(p(2), &bytes);
            ok(1)
        }
        // One display at 96 dots per inch.
        "GetDpiForMonitor" => {
            let _ = memory.write_u32(p(2), 96);
            let _ = memory.write_u32(p(3), 96);
            ok(0)
        }
        "GetDpiForWindow" | "GetDpiForSystem" => ok(96),
        "EnableNonClientDpiScaling" | "SetProcessDPIAware" | "IsProcessDPIAware" | "SetProcessDpiAwarenessContext" => ok(1),
        // The contexts are the pseudo-handles -1 (unaware) to -5 (unaware,
        // GDI scaled); anything else (0 among them) is none. WinForms
        // refuses to enter a scope for no context.
        "IsValidDpiAwarenessContext" => ok(u64::from(dpi_context(arg(0)).is_some())),
        "AreDpiAwarenessContextsEqual" => ok(u64::from(dpi_context(arg(0)).is_some() && dpi_context(arg(0)) == dpi_context(arg(1)))),
        // Windows of a thread are hosted as its own (DPI_HOSTING_BEHAVIOR_DEFAULT).
        "GetThreadDpiHostingBehavior" | "SetThreadDpiHostingBehavior" => ok(0),
        // The process and its windows: DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
        // (-4), awareness 2.
        "GetWindowDpiAwarenessContext" => ok(u64::MAX - 3),
        // A thread's own context: the process's until it sets another, and
        // what it set afterwards. WPF's render thread enumerates the
        // monitors once in each context, keeping each pass's bounds under
        // the context the thread then reports: told -4 every time, its
        // second pass found bounds there already, took it for a display
        // change and never made its render target (#462).
        "GetThreadDpiAwarenessContext" => {
            let context = ctx.shared.borrow().dpi_contexts.get(&memory.current_thread()).copied().unwrap_or(-4);
            ok(context as i64 as u64)
        }
        // (context): the thread's previous context; NULL for no context.
        "SetThreadDpiAwarenessContext" => {
            let Some(context) = dpi_context(arg(0)) else {
                set_error(ctx, 87); // ERROR_INVALID_PARAMETER
                return ok(0);
            };
            let thread = memory.current_thread();
            let old = ctx.shared.borrow_mut().dpi_contexts.insert(thread, context).unwrap_or(-4);
            ok(old as i64 as u64)
        }
        // DPI_AWARENESS: unaware 0, system 1, per monitor 2; invalid -1.
        "GetAwarenessFromDpiAwarenessContext" => ok(match dpi_context(arg(0)) {
            Some(-1 | -5) => 0,
            Some(-2) => 1,
            Some(_) => 2,
            None => u32::MAX as u64,
        }),
        "SetProcessDpiAwareness" => ok(0),
        "GetProcessDpiAwareness" => {
            let _ = memory.write_u32(p(1), 2);
            ok(0)
        }
        "GetSystemMetricsForDpi" => ok(win32(ctx, memory, "USER32.dll", "GetSystemMetrics", &[p(0)]) as u64),
        "AdjustWindowRectExForDpi" => ok(win32(ctx, memory, "USER32.dll", "AdjustWindowRectEx", &[p(0), p(1), p(2), p(3)]) as u64),
        // NtQuerySection(section, class, buffer, length, &returned): basic
        // information (base, attributes SEC_COMMIT, maximum size).
        "NtQuerySection" if p(1) == 0 => {
            let Some((_, size)) = ctx.shared.borrow().file_mappings.get(&p(0)).copied() else {
                return ok(0xC000_0008); // STATUS_INVALID_HANDLE
            };
            ok(crate::win32::ipc::section_basic_information(memory, p(2), p(3), p(4), size as u64))
        }
        // NtReadFile/NtWriteFile(file, event, APC, its context, &IO status,
        // buffer, length, &offset, key): ReadFile/WriteFile, at once (Rust
        // programs write their standard output and errors this way).
        "NtReadFile" | "NtWriteFile" => {
            let write = name == "NtWriteFile";
            let offset = if p(7) != 0 { memory.read_u64(p(7)).map(|o| o as i64).unwrap_or(-2) } else { -2 };
            if offset == -1 && write {
                // FILE_WRITE_TO_END_OF_FILE (0xFFFFFFFF:FFFFFFFF): at the
                // end of the file (#580). (-2, FILE_USE_FILE_POINTER_POSITION:
                // where the file's position is.)
                let high = alloc(ctx, 4);
                let _ = memory.write_u32(high, 0);
                win32(ctx, memory, "KERNEL32.dll", "SetFilePointer", &[p(0), 0, high, 2]);
                ctx.shared.borrow_mut().heap.free(high);
            } else if offset >= 0 {
                let high = alloc(ctx, 4);
                let _ = memory.write_u32(high, (offset >> 32) as u32);
                win32(ctx, memory, "KERNEL32.dll", "SetFilePointer", &[p(0), offset as u32, high, 0]);
                ctx.shared.borrow_mut().heap.free(high);
            }
            let done = alloc(ctx, 4);
            let _ = memory.write_u32(done, 0);
            let succeeded = win32(ctx, memory, "KERNEL32.dll", if write { "WriteFile" } else { "ReadFile" }, &[p(0), p(5), p(6), done, 0]) != 0;
            let count = memory.read_u32(done).unwrap_or(0);
            ctx.shared.borrow_mut().heap.free(done);
            let status = match (succeeded, write) {
                (true, false) if count == 0 && p(6) != 0 => 0xC000_0011, // STATUS_END_OF_FILE
                (true, _) => STATUS_SUCCESS,
                (false, _) if ctx.shared.borrow().last_error == 109 => 0xC000_014B, // STATUS_PIPE_BROKEN
                (false, _) => 0xC000_0185, // STATUS_IO_DEVICE_ERROR
            };
            // IO_STATUS_BLOCK: the status (pointer-sized), the bytes moved.
            if p(4) != 0 {
                let size = memory.ptr_size();
                let _ = memory.write_ptr(p(4), u64::from(status));
                let _ = memory.write_ptr(p(4) + size, u64::from(count));
            }
            ok(status)
        }
        // Native calls for what OTW does not offer through them.
        "NtQuerySection" | "NtQueryInformationThread" | "NtSetInformationProcess" | "NtQuerySystemInformation"
        | "NtOpenDirectoryObject" | "NtQueryDirectoryObject" | "NtCreateFile"
        | "NtDeviceIoControlFile" | "NtFsControlFile" | "NtCancelIoFileEx" | "LdrResolveDelayLoadedAPI"
        | "NtCreateSection" => ok(STATUS_NOT_IMPLEMENTED),
        "RtlGetLastNtStatus" => ok(0),
        "LdrLoadDll" => {
            // (search path, flags, &name, &handle)
            let name = unicode_string(memory, p(2));
            let text = alloc(ctx, name.len() as u32 * 2 + 2);
            unicode::write_wide(memory, text, &name, true);
            let handle = win32(ctx, memory, "KERNEL32.dll", "LoadLibraryW", &[text]);
            ctx.shared.borrow_mut().heap.free(text);
            let _ = memory.write_ptr(p(3), handle as u64);
            ok(if handle != 0 { STATUS_SUCCESS } else { 0xC000_0135 })
        }
        "LdrUnloadDll" => ok(STATUS_SUCCESS),
        // No Direct3D or DXGI: programs draw in software.
        "CreateDXGIFactory" | "CreateDXGIFactory1" | "CreateDXGIFactory2" => {
            let out = if name == "CreateDXGIFactory2" { p(2) } else { p(1) };
            let _ = memory.write_ptr(out, 0);
            ok(0x887A_0004) // DXGI_ERROR_UNSUPPORTED
        }
        "D3D11CreateDevice" => {
            for index in [7, 9] {
                if p(index) != 0 {
                    let _ = memory.write_ptr(p(index), 0);
                }
            }
            ok(0x887A_0004)
        }
        "D3D10CreateDevice1" | "D2D1CreateFactory" => ok(0x8000_4005),
        // No Direct3D 9 adapter: Direct3DCreate9Ex says so and leaves no
        // object, Direct3DCreate9 gives none, and WPF's composition
        // engine draws in software (#58).
        "Direct3DCreate9Ex" => {
            if p(1) != 0 {
                let _ = memory.write_ptr(p(1), 0);
            }
            ok(0x8876_086A) // D3DERR_NOTAVAILABLE
        }
        "Direct3DCreate9" => ok(0),
        // DWM_TIMING_INFO (packed) of a 60 Hz display: rates, the refresh
        // period and the last vertical blank in performance-counter ticks
        // (microseconds).
        "DwmGetCompositionTimingInfo" => {
            let now = crate::win32::clock::uptime_us();
            let period = 16_667u64;
            let vblank = now - now % period;
            let mut bytes = vec![0u8; 0x120];
            bytes[0..4].copy_from_slice(&0x120u32.to_le_bytes());
            bytes[4..8].copy_from_slice(&60u32.to_le_bytes());
            bytes[8..12].copy_from_slice(&1u32.to_le_bytes());
            bytes[12..20].copy_from_slice(&period.to_le_bytes());
            bytes[20..24].copy_from_slice(&60u32.to_le_bytes());
            bytes[24..28].copy_from_slice(&1u32.to_le_bytes());
            bytes[28..36].copy_from_slice(&vblank.to_le_bytes());
            bytes[36..44].copy_from_slice(&(now / period).to_le_bytes());
            bytes[48..56].copy_from_slice(&vblank.to_le_bytes());
            let size = memory.read_u32(p(1)).unwrap_or(0).clamp(0, 0x120) as usize;
            let _ = memory.write_bytes(p(1), &bytes[..size.max(44)]);
            ok(0)
        }
        // The next frame of a 60 Hz display.
        "DwmFlush" => {
            let now = ctx.shared.borrow().ticks();
            let wait = 16 - (now % 16).min(15);
            win32(ctx, memory, "KERNEL32.dll", "Sleep", &[wait as u32]);
            ok(0)
        }
        // (count, handles, timeout, wake mask, flags: 1 = wait for all)
        "MsgWaitForMultipleObjectsEx" => {
            ok(win32(ctx, memory, "USER32.dll", "MsgWaitForMultipleObjectsEx", &[p(0), p(1), p(2), p(3), p(4)]) as u64)
        }
        // LockFileEx(file, flags, reserved, length low, high, overlapped)
        // and UnlockFileEx(file, reserved, length low, high, overlapped):
        // the range starts at the OVERLAPPED's offset. Flags:
        // LOCKFILE_FAIL_IMMEDIATELY 1, LOCKFILE_EXCLUSIVE_LOCK 2. A lock
        // that would wait fails at once as well (nothing could release it
        // while this call holds the subsystem).
        "LockFileEx" | "UnlockFileEx" => {
            let locking = name == "LockFileEx";
            let first = if locking { 3 } else { 2 };
            let length = arg(first) & 0xFFFF_FFFF | (arg(first + 1) & 0xFFFF_FFFF) << 32;
            let overlapped = p(first + 2);
            if overlapped == 0 {
                set_error(ctx, 87);
                return ok(0);
            }
            let at = overlapped + 2 * size;
            let start = memory.read_u32(at).unwrap_or(0) as u64 | (memory.read_u32(at + 4).unwrap_or(0) as u64) << 32;
            let exclusive = locking && p(1) & 2 != 0;
            match lock_range(ctx, p(0), start, length, locking.then_some(exclusive)) {
                Ok(()) => ok(1),
                Err(code) => {
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        "VirtualQueryEx" => ok(win32(ctx, memory, "KERNEL32.dll", "VirtualQuery", &[p(1), p(2), p(3), 0]) as u64),
        "GetNamedSecurityInfoW" => {
            let name = String::from_utf16_lossy(&unicode::read_wstr(memory, p(0)));
            let object = crate::win32::security::api::named_object(ctx, &name, p(1));
            ok(security_info(ctx, memory, object.as_ref(), p(2), [p(3), p(4), p(5), p(6), p(7)]) as u64)
        }
        // (class GUID, enumerator, parent window, flags): the one device
        // there is, the graphics adapter (`gpu`), when asked for.
        "SetupDiGetClassDevsW" => {
            let display = p(0) != 0 && memory.read_bytes(p(0), 16).is_some_and(|guid| guid == crate::win32::gpu::class_guid());
            let enumerator = (p(1) != 0).then(|| String::from_utf16_lossy(&unicode::read_wstr(memory, p(1))));
            if crate::win32::gpu::lists_adapter(display, enumerator.as_deref(), p(3)) {
                ok(crate::win32::gpu::DEVICE_SET as u64)
            } else {
                // No devices (INVALID_HANDLE_VALUE).
                ok(u64::MAX)
            }
        }
        "SetupDiDestroyDeviceInfoList" => ok(1),
        // (set, index, SP_DEVINFO_DATA: size, class GUID, DevInst, reserved)
        "SetupDiEnumDeviceInfo" => {
            if p(0) != crate::win32::gpu::DEVICE_SET || p(1) != 0 {
                set_error(ctx, 259); // ERROR_NO_MORE_ITEMS
                return ok(0);
            }
            let _ = memory.write_bytes(p(2) + 4, &crate::win32::gpu::class_guid());
            let _ = memory.write_u32(p(2) + 20, 1);
            let _ = memory.write_ptr(p(2) + 24, 0);
            ok(1)
        }
        // (set, SP_DEVINFO_DATA, property, &type, buffer, buffer size,
        // &size needed)
        "SetupDiGetDeviceRegistryPropertyW" => {
            let found = (p(0) == crate::win32::gpu::DEVICE_SET).then(|| crate::win32::gpu::property(p(2))).flatten();
            let Some((kind, data)) = found else {
                set_error(ctx, 13); // ERROR_INVALID_DATA: no such property
                return ok(0);
            };
            if p(3) != 0 {
                let _ = memory.write_u32(p(3), kind);
            }
            if p(6) != 0 {
                let _ = memory.write_u32(p(6), data.len() as u32);
            }
            if p(4) == 0 || (p(5) as usize) < data.len() {
                set_error(ctx, 122); // ERROR_INSUFFICIENT_BUFFER
                return ok(0);
            }
            let _ = memory.write_bytes(p(4), &data);
            ok(1)
        }
        "SetWinEventHook" => ok(0x3E70),
        // No hook is ever called (SetWinEventHook's are not), so none
        // listens for any event: WPF asks before it makes a popup's
        // accessibility bridge (opening a menu, #58).
        "IsWinEventHookInstalled" => ok(0),
        "UnhookWinEvent" | "UnregisterDeviceNotification" => ok(1),
        "RegisterDeviceNotificationW" => ok(0xDE70),
        "EnumDisplayDevicesW" => {
            // (device, index, DISPLAY_DEVICEW, flags): one display.
            if p(0) != 0 || p(1) != 0 {
                return ok(0);
            }
            let info = p(2);
            let size = memory.read_u32(info).unwrap_or(840);
            let _ = memory.write_bytes(info + 4, &vec![0u8; size.saturating_sub(4).min(836) as usize]);
            let name: Vec<u16> = r"\\.\DISPLAY1".encode_utf16().collect();
            unicode::write_wide(memory, info + 4, &name, true);
            // The graphics adapter the device manager and DXGI describe
            // (`gpu`): its description, instance ID and video key.
            let string: Vec<u16> = crate::win32::gpu::DESCRIPTION.encode_utf16().collect();
            unicode::write_wide(memory, info + 68, &string, true);
            let _ = memory.write_u32(info + 324, 0x5); // ATTACHED_TO_DESKTOP | PRIMARY_DEVICE
            if size >= 840 {
                let id: Vec<u16> = crate::win32::gpu::DEVICE_ID.encode_utf16().collect();
                unicode::write_wide(memory, info + 328, &id, true);
                let key: Vec<u16> = crate::win32::gpu::DEVICE_KEY.encode_utf16().collect();
                unicode::write_wide(memory, info + 584, &key, true);
            }
            ok(1)
        }
        "SHGetPropertyStoreForWindow" => {
            let _ = memory.write_ptr(p(2), 0);
            ok(0x8000_4001)
        }
        // (path, bind context, flags, interface, &store): a file's
        // properties (a shortcut's AppUserModelID, set by Firefox's
        // installer) are not kept; E_NOTIMPL, as for a window's.
        "SHGetPropertyStoreFromParsingName" => {
            let _ = memory.write_ptr(p(4), 0);
            ok(0x8000_4001)
        }
        // (text, &copy): a copy in CoTaskMemAlloc'd memory, UTF-16.
        "SHStrDupW" | "SHStrDupA" => {
            if p(0) == 0 || p(1) == 0 {
                return ok(0x8007_0057); // E_INVALIDARG
            }
            let units = if name == "SHStrDupW" {
                unicode::read_wstr(memory, p(0))
            } else {
                unicode::ansi_to_wide(&crate::win32::read_cstr(memory, p(0)))
            };
            let copy = alloc(ctx, units.len() as u32 * 2 + 2);
            if copy == 0 {
                let _ = memory.write_ptr(p(1), 0);
                return ok(0x8007_000E); // E_OUTOFMEMORY
            }
            unicode::write_wide(memory, copy, &units, true);
            let _ = memory.write_ptr(p(1), u64::from(copy));
            ok(0)
        }
        // (id): kept for the process (its toasts' sender, #584).
        "SetCurrentProcessExplicitAppUserModelID" => {
            let units = unicode::read_wstr(memory, p(0));
            if p(0) == 0 || units.is_empty() {
                return ok(0x8007_0057); // E_INVALIDARG
            }
            ctx.shared.borrow_mut().app_user_model_id = Some(String::from_utf16_lossy(&units));
            ok(0)
        }
        // (&id): a CoTaskMemAlloc'd copy; none set: E_FAIL and null (as
        // Windows answers, #584).
        "GetCurrentProcessExplicitAppUserModelID" => {
            let id = ctx.shared.borrow().app_user_model_id.clone();
            let Some(id) = id else {
                let _ = memory.write_ptr(p(0), 0);
                return ok(0x8000_4005);
            };
            let units: Vec<u16> = id.encode_utf16().collect();
            let copy = alloc(ctx, units.len() as u32 * 2 + 2);
            if copy == 0 {
                let _ = memory.write_ptr(p(0), 0);
                return ok(0x8007_000E); // E_OUTOFMEMORY
            }
            unicode::write_wide(memory, copy, &units, true);
            let _ = memory.write_ptr(p(0), u64::from(copy));
            ok(0)
        }
        "GetComputerNameExA" | "GetComputerNameExW" => {
            // (format, buffer, &size): the NetBIOS names (0, 4, 5) and
            // the DNS host name (1, 3, 7); no domain (2, 6).
            let text = match p(0) {
                1 | 3 | 7 => crate::win32::netcfg::host_name(),
                2 | 6 => String::new(),
                _ => crate::win32::netcfg::computer_name(),
            };
            let text = text.as_str();
            let capacity = memory.read_u32(p(2)).unwrap_or(0);
            let _ = memory.write_u32(p(2), if (capacity as usize) > text.len() { text.len() } else { text.len() + 1 } as u32);
            if p(1) == 0 || (capacity as usize) <= text.len() {
                set_error(ctx, 234); // ERROR_MORE_DATA
                return ok(0);
            }
            if name.ends_with('W') {
                unicode::write_wide(memory, p(1), &text.encode_utf16().collect::<Vec<_>>(), true);
            } else {
                let _ = memory.write_bytes(p(1), &[text.as_bytes(), &[0]].concat());
            }
            ok(1)
        }
        // A 64-bit request: reservations of 4 GiB or more go above 4 GiB,
        // and so do those asked for at an address there (SpiderMonkey's
        // 2 GiB of JIT code, which in the low 4 GiB left too little room
        // for the workers Firefox starts later).
        "VirtualAlloc" => {
            let trace = std::env::var_os("OTW_TRACE_VMEM").is_some();
            let committing = vmem::owns_high(ctx, arg(0));
            let high = if committing {
                Some(vmem::commit_high(ctx, memory, arg(0), arg(1)))
            } else if (arg(1) >= vmem::HIGH_THRESHOLD || arg(0) >= vmem::HIGH_THRESHOLD) && p(2) & 0x2000 != 0 {
                Some(vmem::reserve_high(ctx, memory, arg(0), arg(1), p(2)))
            } else {
                None
            };
            if let Some(result) = high {
                if trace {
                    eprintln!("[vmem] high alloc {:#x} size {:#x} type {:#x} -> {result:x?}", arg(0), arg(1), p(2));
                }
                // Pages committed (again) with a protection of their own,
                // as below 4 GiB (vmem::alloc).
                if let (true, Ok(address)) = (committing, &result) {
                    high_protection_changed(memory, *address, arg(1));
                }
                return match result {
                    Ok(address) => ok(address),
                    Err(code) => {
                        set_error(ctx, code);
                        ok(0)
                    }
                };
            }
            if arg(1) > u32::MAX as u64 || arg(0) > u32::MAX as u64 {
                if std::env::var_os("OTW_TRACE_VMEM").is_some() {
                    eprintln!("[vmem] alloc {:#x} size {:#x} type {:#x} too large", arg(0), arg(1), p(2));
                }
                set_error(ctx, 8);
                return ok(0);
            }
            ok(win32(ctx, memory, "KERNEL32.dll", "VirtualAlloc", &[p(0), p(1), p(2), p(3)]) as u64)
        }
        "VirtualFree" if vmem::owns_high(ctx, arg(0)) => {
            // Decommitting leaves the pages mapped (no code may run there
            // any more); releasing unmaps them.
            if p(2) & 0x4000 != 0 {
                high_protection_changed(memory, arg(0), arg(1));
            }
            if p(2) & 0x8000 != 0 {
                if let Err(code) = vmem::release_high(ctx, memory, arg(0)) {
                    set_error(ctx, code);
                    return ok(0);
                }
            }
            ok(1)
        }
        "VirtualFree" => ok(win32(ctx, memory, "KERNEL32.dll", "VirtualFree", &[p(0), p(1), p(2)]) as u64),
        // Memory above 4 GiB keeps no protection of its own, but the
        // change still reaches the CPUs (#522): SpiderMonkey's JIT code
        // lives there, made writable, rewritten (by any thread, for any
        // of them) and made executable again; no other CPU would drop
        // what it translated of the old code.
        "VirtualProtect" if vmem::owns_high(ctx, arg(0)) => {
            high_protection_changed(memory, arg(0), arg(1));
            let _ = memory.write_u32(p(3), 4);
            ok(1)
        }
        "VirtualProtect" => ok(win32(ctx, memory, "KERNEL32.dll", "VirtualProtect", &[p(0), p(1), p(2), p(3)]) as u64),
        "VirtualQuery" => match vmem::query_high(ctx, arg(0)) {
            Some(values) => {
                if arg(2) < 48 {
                    set_error(ctx, 24);
                    return ok(0);
                }
                let mut bytes = [0u8; 48];
                for (offset, value, wide) in [(0, values[0], true), (8, values[1], true), (16, values[2], false), (24, values[3], true), (32, values[4], false), (36, values[5], false), (40, values[6], false)] {
                    let width = if wide { 8 } else { 4 };
                    bytes[offset..offset + width].copy_from_slice(&value.to_le_bytes()[..width]);
                }
                let _ = memory.write_bytes(p(1), &bytes);
                ok(48)
            }
            None => ok(win32(ctx, memory, "KERNEL32.dll", "VirtualQuery", &[p(0), p(1), p(2), 0]) as u64),
        },
        "GlobalMemoryStatusEx" => {
            let (total, free) = crate::platform::load::memory().unwrap_or((2 << 30, 1 << 30));
            let _ = memory.write_bytes(p(0), &memory_status_ex(total, free));
            ok(1)
        }
        "IsValidSecurityDescriptor" => ok(1),
        "GetDisplayConfigBufferSizes" => ok(50), // ERROR_NOT_SUPPORTED
        "GetSystemCpuSetInformation" => {
            // (buffer, length, &returned, process, flags): a CPU set for
            // each processor OTW reports (#468; SYSTEM_CPU_SET_INFORMATION,
            // 32 bytes each). Callers ask for the size first: they get it,
            // with ERROR_INSUFFICIENT_BUFFER, and allocate that much.
            const SIZE: u32 = 32;
            let processors = crate::win32::processor_count(ctx, size == 8);
            let total = SIZE * processors;
            if p(2) != 0 {
                let _ = memory.write_u32(p(2), total);
            }
            if p(0) == 0 || (p(1) as u32) < total {
                set_error(ctx, 122);
                return ok(0);
            }
            let mut sets = vec![0u8; total as usize];
            for (index, entry) in sets.chunks_exact_mut(SIZE as usize).enumerate() {
                entry[0..4].copy_from_slice(&SIZE.to_le_bytes()); // Size
                // Type 0 (CpuSetInformation); Id 0x100 + index; group 0;
                // the logical processor and its core; cache, NUMA node,
                // efficiency class 0.
                entry[8..12].copy_from_slice(&(0x100 + index as u32).to_le_bytes());
                entry[14] = index as u8;
                entry[15] = index as u8;
            }
            let _ = memory.write_bytes(p(0), &sets);
            ok(1)
        }
        "GetUserPreferredUILanguages" | "GetThreadPreferredUILanguages" | "GetUserDefaultPreferredUILanguages" => {
            // (flags, &count, buffer, &size): "en-US", a double-NUL list.
            let mut list: Vec<u16> = "en-US".encode_utf16().collect();
            list.extend([0, 0]);
            let _ = memory.write_u32(p(1), 1);
            let capacity = memory.read_u32(p(3)).unwrap_or(0);
            let _ = memory.write_u32(p(3), list.len() as u32);
            if p(2) != 0 {
                if capacity < list.len() as u32 {
                    set_error(ctx, 122);
                    return ok(0);
                }
                unicode::write_wide(memory, p(2), &list, false);
            }
            ok(1)
        }
        "LCIDToLocaleName" => {
            let text: Vec<u16> = "en-US".encode_utf16().collect();
            if p(1) == 0 || p(2) == 0 {
                return ok(text.len() as u64 + 1);
            }
            unicode::write_wide(memory, p(1), &text, true);
            ok(text.len() as u64 + 1)
        }
        "LocaleNameToLCID" => ok(0x409),
        "RoActivateInstance" => {
            let _ = memory.write_ptr(p(1), 0);
            ok(0x8004_0154)
        }
        // WINMM's timer: milliseconds since start.
        "timeGetTime" => ok(ctx.shared.borrow().ticks() & 0xFFFF_FFFF),
        "timeBeginPeriod" | "timeEndPeriod" => ok(0),
        "timeGetDevCaps" => {
            let _ = memory.write_u32(p(0), 1);
            let _ = memory.write_u32(p(0) + 4, 1_000_000);
            ok(0)
        }
        // Event tracing: registered, nothing is written.
        "EventRegister" => {
            let _ = memory.write_u64(p(3), 0x4554_5700);
            ok(0)
        }
        "EventUnregister" | "EventSetInformation" | "EventWriteTransfer" => ok(0),
        // (object, type, information, &owner, &group, &dacl, &sacl, &descriptor)
        "GetSecurityInfo" => {
            let object = crate::win32::security::api::handle_object(ctx, p(0), p(1));
            ok(security_info(ctx, memory, object.as_ref(), p(2), [p(3), p(4), p(5), p(6), p(7)]) as u64)
        }
        "CommandLineToArgvW" => {
            // (line, &count): one block of pointers then the strings.
            let line = unicode::read_wstr(memory, p(0));
            // An empty line is the program's own path.
            let args = if line.is_empty() {
                let own = crate::win32::command_line_text(ctx, memory);
                vec![crate::kernel::image::program_of(&own).encode_utf16().collect()]
            } else {
                crate::kernel::image::shell_arguments(&line)
            };
            let table = (args.len() as u32 + 1) * size;
            let total = table + args.iter().map(|a| a.len() as u32 * 2 + 2).sum::<u32>();
            let block = alloc(ctx, total);
            let mut text = block + table;
            for (index, arg) in args.iter().enumerate() {
                let _ = memory.write_ptr(block + index as u32 * size, text as u64);
                unicode::write_wide(memory, text, arg, true);
                text += arg.len() as u32 * 2 + 2;
            }
            let _ = memory.write_ptr(block + args.len() as u32 * size, 0);
            let _ = memory.write_u32(p(1), args.len() as u32);
            ok(block as u64)
        }
        "CoGetApartmentType" => {
            let thread = memory.current_thread();
            let apartment = ctx.shared.borrow().nt.apartments.get(&thread).copied();
            match apartment {
                Some(kind) => {
                    // APTTYPE_STA 0 (APTTYPE_MAINSTA 3 on the first thread), APTTYPE_MTA 1.
                    let kind = if kind == 0 && crate::win32::sync::is_main_thread(ctx, thread) { 3 } else { kind };
                    let _ = memory.write_u32(p(0), kind);
                    let _ = memory.write_u32(p(1), 0);
                    ok(0)
                }
                None => {
                    let _ = memory.write_u32(p(0), u32::MAX);
                    ok(0x8004_01F0) // CO_E_NOTINITIALIZED
                }
            }
        }
        // ── Security: descriptors are accepted, nothing is enforced ──
        "InitializeAcl" => {
            // ACL header: revision, size, ACE count.
            let mut header = vec![p(2) as u8, 0];
            header.extend_from_slice(&(p(1) as u16).to_le_bytes());
            header.extend_from_slice(&[0, 0, 0, 0]);
            let _ = memory.write_bytes(p(0), &header);
            ok(1)
        }
        // (acl, revision, [flags,] mask or policy, sid): the entry added at
        // the end of the ACL, if it has room.
        "AddAccessAllowedAce" | "AddAccessDeniedAce" | "AddAccessAllowedAceEx" | "AddMandatoryAce" => {
            let (kind, flags, mask, sid) = match name {
                "AddAccessAllowedAce" => (0u8, 0u8, p(2), p(3)),
                "AddAccessDeniedAce" => (1, 0, p(2), p(3)),
                "AddAccessAllowedAceEx" => (0, p(2) as u8, p(3), p(4)),
                _ => (0x11, p(2) as u8, p(3), p(4)), // SYSTEM_MANDATORY_LABEL_ACE
            };
            match append_ace(memory, p(0), kind, flags, mask, sid) {
                Ok(()) => ok(1),
                Err(code) => {
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        // (absolute descriptor, SID, defaulted): the pointer kept in it.
        "SetSecurityDescriptorGroup" | "SetSecurityDescriptorOwner" => {
            let ptr64 = memory.ptr_size() == 8;
            let head = memory.read_bytes(p(0), 4).unwrap_or_default();
            if head.first() != Some(&1) || head[3] & 0x80 != 0 {
                set_error(ctx, 1338); // ERROR_INVALID_SECURITY_DESCR
                return ok(0);
            }
            let owner = name == "SetSecurityDescriptorOwner";
            let flag: u16 = if owner { 0x0001 } else { 0x0002 }; // SE_OWNER/GROUP_DEFAULTED
            let mut control = u16::from_le_bytes([head[2], head[3]]) & !flag;
            if arg(2) != 0 {
                control |= flag;
            }
            let field = match (owner, ptr64) {
                (true, false) => 4,
                (false, false) => 8,
                (true, true) => 8,
                (false, true) => 16,
            };
            let _ = memory.write_bytes(p(0) + 2, &control.to_le_bytes());
            let _ = memory.write_ptr(p(0) + field, arg(1));
            ok(1)
        }
        "IsValidSid" => ok(1),
        "GetLengthSid" => {
            let count = memory.read_bytes(p(0) + 1, 1).and_then(|b| b.first().copied()).unwrap_or(0) as u64;
            ok(8 + 4 * count)
        }
        "CopySid" => {
            let count = memory.read_bytes(p(2) + 1, 1).and_then(|b| b.first().copied()).unwrap_or(0) as u32;
            let length = 8 + 4 * count;
            if p(0) < length {
                set_error(ctx, 122);
                return ok(0);
            }
            let bytes = memory.read_bytes(p(2), length as usize).unwrap_or_default();
            let _ = memory.write_bytes(p(1), &bytes);
            ok(1)
        }
        // ── Windows Runtime: not there ──
        // HSTRING: a header holding the length (at 4) and the characters'
        // address (at 16), as Windows lays it out: C++/WinRT makes its own
        // strings and hands them over.
        "WindowsCreateStringReference" | "WindowsCreateString" => {
            // (text, length, header, &string) / (text, length, &string)
            let (header, out) = if name == "WindowsCreateString" {
                let block = alloc(ctx, 32 + p(1) * 2 + 2);
                let text = memory.read_bytes(p(0), p(1) as usize * 2).unwrap_or_default();
                let _ = memory.write_bytes(block + 32, &text);
                let _ = memory.write_bytes(block + 32 + p(1) * 2, &[0, 0]);
                let _ = memory.write_u32(block + 4, p(1));
                let _ = memory.write_ptr(block + HSTRING_TEXT, (block + 32) as u64);
                (block, p(2))
            } else {
                let _ = memory.write_u32(p(2), 1);
                let _ = memory.write_u32(p(2) + 4, p(1));
                let _ = memory.write_ptr(p(2) + HSTRING_TEXT, arg(0));
                (p(2), p(3))
            };
            let _ = memory.write_ptr(out, if p(1) == 0 { 0 } else { header as u64 });
            ok(0)
        }
        "WindowsGetStringRawBuffer" => {
            if p(0) == 0 {
                if p(1) != 0 {
                    let _ = memory.write_u32(p(1), 0);
                }
                return ok(static_empty(ctx, memory) as u64);
            }
            if p(1) != 0 {
                let length = memory.read_u32(p(0) + 4).unwrap_or(0);
                let _ = memory.write_u32(p(1), length);
            }
            ok(memory.read_ptr(p(0) + HSTRING_TEXT).unwrap_or(0))
        }
        "WindowsDeleteString" => ok(0),
        // (class, iid, &factory): the classes OTW has (winrt).
        "RoGetActivationFactory" => {
            let class = hstring_text(memory, p(0));
            if std::env::var_os("OTW_TRACE_COM").is_some() {
                eprintln!("[winrt] RoGetActivationFactory {class}");
            }
            ok(crate::win32::dlls::registry::activation_factory(ctx, memory, &class, p(1), p(2)).unwrap_or_else(|| {
                // Not a class OTW has.
                if p(2) != 0 {
                    let _ = memory.write_ptr(p(2), 0);
                }
                0x8004_0154 // REGDB_E_CLASSNOTREG
            }))
        }
        _ => None,
    }
}

/// Where an HSTRING's header keeps the address of its characters.
const HSTRING_TEXT: u32 = 16;

/// A new HSTRING of `text` (an empty one is null), as
/// `WindowsCreateString` makes them: for a WinRT method's result.
pub fn new_hstring(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    if units.is_empty() {
        return 0;
    }
    let length = units.len() as u32 / 2;
    let block = alloc(ctx, 32 + length * 2 + 2);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_bytes(block + 32, &units);
    let _ = memory.write_bytes(block + 32 + length * 2, &[0, 0]);
    let _ = memory.write_u32(block, 0);
    let _ = memory.write_u32(block + 4, length);
    let _ = memory.write_ptr(block + HSTRING_TEXT, (block + 32) as u64);
    block
}

/// The text of an HSTRING (null: empty).
pub fn hstring_text(memory: &mut dyn GuestMemory, string: u32) -> String {
    if string == 0 {
        return String::new();
    }
    let length = memory.read_u32(string + 4).unwrap_or(0).min(1 << 20);
    let buffer = memory.read_ptr(string + HSTRING_TEXT).unwrap_or(0) as u32;
    let units: Vec<u16> = memory.read_bytes(buffer, length as usize * 2).unwrap_or_default().chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&units)
}

fn static_empty(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let block = alloc(ctx, 4);
    let _ = memory.write_u32(block, 0);
    block
}

fn unicode_upper(unit: u16) -> u16 {
    char::from_u32(unit as u32)
        .map(|c| {
            let mut upper = c.to_uppercase();
            if upper.len() == 1 { upper.next().unwrap_or(c) as u32 as u16 } else { unit }
        })
        .unwrap_or(unit)
}

/// NTDLL functions programs look up in its export table themselves
/// (rather than with GetProcAddress); those the subsystem implements are
/// exported.
pub(crate) const NTDLL_EXPORTS: &[&str] = &[
    "LdrLoadDll", "LdrUnloadDll", "NtAllocateVirtualMemory", "NtClose", "NtCreateFile", "NtDuplicateObject", "NtFreeVirtualMemory",
    "NtQueryAttributesFile", "NtSignalAndWaitForSingleObject", "NtCreateSection", "NtOpenThread", "NtOpenProcessTokenEx",
    "NtSetInformationFile", "RtlCreateHeap", "RtlDestroyHeap", "NtOpenProcessToken", "NtOpenThreadToken", "NtOpenThreadTokenEx",
    "NtImpersonateAnonymousToken", "NtOpenKey", "NtOpenKeyEx", "NtCreateKey", "_strnicmp", "strlen", "wcslen", "memcpy", "memset", "memcmp", "memmove",
    "NtMapViewOfSection", "NtOpenFile", "NtOpenProcess", "NtOpenSection", "NtProtectVirtualMemory",
    "NtQueryFullAttributesFile", "NtQueryInformationProcess", "NtQueryInformationThread", "NtQueryObject",
    "NtQuerySection", "NtQuerySystemInformation", "NtQueryVirtualMemory", "NtReadVirtualMemory",
    "NtSetInformationThread", "NtUnmapViewOfSection", "NtWaitForSingleObject", "NtWriteVirtualMemory",
    "RtlAcquireSRWLockExclusive", "RtlAcquireSRWLockShared", "RtlAddFunctionTable", "RtlAllocateHeap",
    "RtlAnsiStringToUnicodeString", "RtlCaptureContext", "RtlCaptureStackBackTrace", "RtlCompareMemory",
    "RtlCompareUnicodeString", "RtlDuplicateUnicodeString", "RtlEqualUnicodeString", "RtlFreeHeap",
    "RtlFreeUnicodeString", "RtlGetLastWin32Error", "RtlInitAnsiString", "RtlInitUnicodeString",
    "RtlLookupFunctionEntry", "RtlNtStatusToDosError", "RtlQueryPerformanceCounter", "RtlReAllocateHeap",
    "RtlReleaseSRWLockExclusive", "RtlReleaseSRWLockShared", "RtlRunOnceExecuteOnce", "RtlRunOnceInitialize",
    "RtlSetLastWin32Error", "RtlSleepConditionVariableSRW", "RtlUnwindEx", "RtlVirtualUnwind",
    "RtlWakeAllConditionVariable", "RtlWakeConditionVariable",
    // KERNEL32's vectored handler functions forward here (#311).
    "RtlAddVectoredExceptionHandler", "RtlRemoveVectoredExceptionHandler", "RtlAddVectoredContinueHandler",
    "RtlRemoveVectoredContinueHandler",
    // Chromium's sandbox makes its AppContainer tokens with it (#76).
    "NtCreateLowBoxToken", "RtlDeriveCapabilitySidsFromName",
];

/// The size of each export's stub in NTDLL's image.
const STUB_SIZE: u32 = 32;

/// The stub of export `index`: for the native system calls (`Nt…`,
/// `Zw…`) Windows' own system call stub, `mov r10, rcx; mov eax, index;
/// syscall; ret`, so that a sandbox's broker recognises it and can
/// intercept it in its target (the kernel turns the `syscall` into a call
/// of the function's thunk, see `SystemCalls::service_thunk`); for the
/// rest a jump to the thunk.
pub fn export_stub(name: &str, index: u32, thunk: u32) -> Vec<u8> {
    export_stub_for(crate::kernel::pe::IMAGE_FILE_MACHINE_AMD64, name, index, thunk)
}

/// Export stub in a synthetic 64-bit module image for `machine` (`0x8664` or
/// `0xAA64`). On ARM64, emits a 16-byte `ldr x16, #8; br x16; .quad target`.
pub fn export_stub_for(machine: u16, name: &str, index: u32, thunk: u32) -> Vec<u8> {
    if machine == crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64 {
        let mut code = Vec::with_capacity(16);
        code.extend_from_slice(&0x5800_0050u32.to_le_bytes());
        code.extend_from_slice(&0xD61F_0200u32.to_le_bytes());
        code.extend_from_slice(&(thunk as u64).to_le_bytes());
        return code;
    }
    let mut code = if name.starts_with("Nt") || name.starts_with("Zw") {
        let mut code = vec![0x4C, 0x8B, 0xD1, 0xB8];
        code.extend_from_slice(&index.to_le_bytes());
        code.extend_from_slice(&[0x0F, 0x05, 0xC3, 0x66, 0x66, 0x90, 0x66, 0x90]);
        code
    } else {
        // jmp [rip+0]; the thunk's address.
        let mut code = vec![0xFF, 0x25, 0, 0, 0, 0];
        code.extend_from_slice(&(thunk as u64).to_le_bytes());
        code
    };
    code.resize(STUB_SIZE as usize, 0xCC);
    code
}

/// The thunk a `syscall` with service number `service` goes to: that
/// export's function, called as a system service (so that what OTW does
/// on a sandbox's behalf does not call the sandbox's interception again).
pub fn service_thunk(ctx: &ApiContext, service: u32) -> Option<u32> {
    let name = *ctx.shared.borrow().nt.services.get(service as usize)?;
    crate::win32::kernel32::import_thunk(ctx, SERVICE_DLL, name)
}

/// The pseudo-DLL of system services (`service_thunk`): NTDLL's functions,
/// reached through a `syscall`.
pub const SERVICE_DLL: &str = "ntdll.dll!service";

/// Add an ACE (type, flags, mask, the SID at `sid`) after the ACL's
/// entries: ERROR_ALLOTTED_SPACE_EXCEEDED when it has no room,
/// ERROR_INVALID_ACL / ERROR_INVALID_SID for what is not one.
pub fn append_ace(memory: &mut dyn GuestMemory, acl: u32, kind: u8, flags: u8, mask: u32, sid: u32) -> Result<(), u32> {
    let head = memory.read_bytes(acl, 8).ok_or(1336u32)?;
    if !matches!(head[0], 2 | 4) {
        return Err(1336);
    }
    let size = u16::from_le_bytes([head[2], head[3]]) as u32;
    let count = u16::from_le_bytes([head[4], head[5]]);
    let mut used = 8u32;
    for _ in 0..count {
        let ace = memory.read_bytes(acl + used, 4).ok_or(1336u32)?;
        let length = u16::from_le_bytes([ace[2], ace[3]]) as u32;
        if length < 4 || used + length > size {
            return Err(1336);
        }
        used += length;
    }
    let sub = memory.read_bytes(sid + 1, 1).ok_or(1337u32)?[0] as usize;
    if sub > 15 {
        return Err(1337);
    }
    let sid_bytes = memory.read_bytes(sid, 8 + 4 * sub).ok_or(1337u32)?;
    let length = 8 + sid_bytes.len() as u32;
    if used + length > size {
        return Err(1344);
    }
    let mut ace = vec![kind, flags];
    ace.extend_from_slice(&(length as u16).to_le_bytes());
    ace.extend_from_slice(&mask.to_le_bytes());
    ace.extend_from_slice(&sid_bytes);
    memory.write_bytes(acl + used, &ace).ok_or(998u32)?;
    // A mandatory label needs revision 2 at least; an object ACE 4.
    memory.write_bytes(acl + 4, &(count + 1).to_le_bytes()).ok_or(998u32)?;
    Ok(())
}

/// Another process `handle` names (not the caller).
fn other_process(ctx: &ApiContext, handle: u32) -> Option<u32> {
    let me = ctx.shared.borrow().pid;
    if handle == u32::MAX {
        return None;
    }
    crate::win32::sync::process_id(ctx, handle).filter(|&pid| pid != me)
}

/// ReadProcessMemory and its kin on another process: asked of it
/// (`remote`). `a` are the call's arguments, the process first.
fn remote_memory(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, target: u32, a: &[u64]) -> Option<ApiOutcome> {
    use crate::win32::remote::{ask, Reply, Request};
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let native = name.starts_with("Nt");
    let failure = |ctx: &ApiContext, code: u32| {
        set_error(ctx, code);
        Some(ApiOutcome::wide(if native { 0xC000_0005 } else { 0 }, count))
    };
    let request = match name {
        "ReadProcessMemory" | "NtReadVirtualMemory" => Request::Read { address: arg(1), size: arg(3).min(64 << 20) as u32 },
        "WriteProcessMemory" | "NtWriteVirtualMemory" => {
            let Some(bytes) = memory.read_bytes(arg(2) as u32, arg(3).min(64 << 20) as usize) else {
                return failure(ctx, 998);
            };
            Request::Write { address: arg(1), bytes }
        }
        "VirtualAllocEx" => Request::Alloc { address: arg(1), size: arg(2), kind: arg(3) as u32, protect: arg(4) as u32 },
        "VirtualFreeEx" => Request::Free { address: arg(1), size: arg(2), kind: arg(3) as u32 },
        "VirtualProtectEx" => Request::Protect { address: arg(1), size: arg(2), protect: arg(3) as u32 },
        "VirtualQueryEx" => Request::Query { address: arg(1) },
        // MemoryBasicInformation only, as here (#247: Firefox's launcher
        // walks its suspended child's address space with it, for a free
        // region near a module).
        "NtQueryVirtualMemory" if arg(2) != 0 => return Some(ApiOutcome::wide(STATUS_INVALID_INFO_CLASS, count)),
        "NtQueryVirtualMemory" => Request::Query { address: arg(1) },
        _ => return None,
    };
    let reply = ask(target, request);
    if std::env::var_os("OTW_TRACE_REMOTE").is_some() {
        eprintln!("[remote] {name} in {target:#x} at {:#x}: {reply:x?}", arg(1));
    }
    let reply = match reply {
        Some(reply) => reply,
        None => return failure(ctx, 299), // ERROR_PARTIAL_COPY
    };
    match (name, reply) {
        // An address past the process's space, as here.
        ("NtQueryVirtualMemory", Reply::Failed(_)) => Some(ApiOutcome::wide(0xC000_000D, count)),
        (_, Reply::Failed(code)) => failure(ctx, code),
        ("ReadProcessMemory" | "NtReadVirtualMemory", Reply::Bytes(bytes)) => {
            if memory.write_bytes(arg(2) as u32, &bytes).is_none() {
                return failure(ctx, 998);
            }
            if arg(4) != 0 {
                let _ = memory.write_ptr(arg(4) as u32, bytes.len() as u64);
            }
            Some(ApiOutcome::wide(if native { STATUS_SUCCESS } else { 1 }, count))
        }
        ("WriteProcessMemory" | "NtWriteVirtualMemory", Reply::Value(written)) => {
            if arg(4) != 0 {
                let _ = memory.write_ptr(arg(4) as u32, written);
            }
            Some(ApiOutcome::wide(if native { STATUS_SUCCESS } else { 1 }, count))
        }
        ("VirtualAllocEx", Reply::Value(at)) => Some(ApiOutcome::wide(at, count)),
        ("VirtualFreeEx", Reply::Value(_)) => Some(ApiOutcome::wide(1, count)),
        ("VirtualProtectEx", Reply::Value(old)) => {
            if arg(4) != 0 {
                let _ = memory.write_u32(arg(4) as u32, old as u32);
            }
            Some(ApiOutcome::wide(1, count))
        }
        ("VirtualQueryEx", Reply::Bytes(bytes)) => {
            let n = bytes.len().min(arg(3) as usize);
            let _ = memory.write_bytes(arg(2) as u32, &bytes[..n]);
            Some(ApiOutcome::wide(n as u64, count))
        }
        // (process, address, class, buffer, length, &returned)
        ("NtQueryVirtualMemory", Reply::Bytes(bytes)) => {
            if arg(4) < bytes.len() as u64 {
                return Some(ApiOutcome::wide(STATUS_INFO_LENGTH_MISMATCH, count));
            }
            if memory.write_bytes(arg(3) as u32, &bytes).is_none() {
                return Some(ApiOutcome::wide(0xC000_0005, count));
            }
            if arg(5) != 0 {
                let _ = memory.write_ptr(arg(5) as u32, bytes.len() as u64);
            }
            Some(ApiOutcome::wide(STATUS_SUCCESS, count))
        }
        _ => failure(ctx, 87),
    }
}

/// Fill NTDLL's and KERNEL32's export tables (once per process, as it
/// starts): each export is a stub in its image (`export_stub`), at the
/// same place in every process.
///
/// A 32-bit process's images get them too (#194), with i386 stubs (see
/// `write_exports32`): 32-bit Firefox's sandbox broker looks its Nt*
/// functions up in NTDLL's export table and calls them.
pub fn ntdll_exports(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    use crate::kernel::memory::{KERNEL32_HANDLE32, KERNEL32_HANDLE64, NTDLL_HANDLE};
    if ctx.shared.borrow().nt.exports_written {
        return;
    }
    ctx.shared.borrow_mut().nt.exports_written = true;
    if !ctx.shared.borrow().x64 {
        let services = write_exports32(ctx, memory, NTDLL_HANDLE, "ntdll.dll", NTDLL_EXPORTS);
        ctx.shared.borrow_mut().nt.services = services;
        let large = ctx.shared.borrow().large_address_aware;
        let kernel32 = crate::kernel::memory::system_handle32(KERNEL32_HANDLE32, large);
        write_exports32(ctx, memory, kernel32, "KERNEL32.dll", KERNEL32_EXPORTS);
        return;
    }
    let services = write_exports(ctx, memory, NTDLL_HANDLE, "ntdll.dll", NTDLL_EXPORTS);
    ctx.shared.borrow_mut().nt.services = services;
    write_exports(ctx, memory, KERNEL32_HANDLE64, "KERNEL32.dll", KERNEL32_EXPORTS);
}

/// Point the program's own imports from NTDLL at NTDLL's exports, the
/// stubs in its image (`ntdll_exports`, written first), as Windows'
/// loader binds them.
///
/// Firefox's launcher process checks this before it sets up its child's
/// DLL blocklist: it walks firefox.exe's import address table for
/// ntdll.dll and fails (ERROR_INVALID_DATA, DllBlocklistInit.cpp:126)
/// unless every entry lies inside NTDLL's image; then it copies those
/// entries into the child's table, where the same addresses are NTDLL's
/// there too (#208). The subsystem's thunks lie outside every image.
/// Only the main image's table, and only names NTDLL's table exports.
pub fn bind_ntdll_imports(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    use crate::kernel::memory::NTDLL_HANDLE;
    let base = ctx.image_base;
    if base == 0 || memory.is_arm64() || memory.read_bytes(base, 2).as_deref() != Some(b"MZ") {
        return;
    }
    let Some(nt) = memory.read_u32(base + 0x3C).map(|offset| base + offset) else { return };
    // The import data directory: at 0x80 in PE32 headers, 0x90 in PE32+.
    let (wide, directory) = match memory.read_bytes(nt + 0x18, 2).as_deref() {
        Some([0x0B, 0x01]) => (false, 0x80),
        Some([0x0B, 0x02]) => (true, 0x90),
        _ => return,
    };
    if wide != (memory.ptr_size() == 8) {
        return;
    }
    let Some(imports) = memory.read_u32(nt + directory).filter(|&rva| rva != 0) else { return };
    // NTDLL's function table (the export directory is at 0x1000).
    let Some(functions) = memory.read_u32(NTDLL_HANDLE + 0x1000 + 0x1C).filter(|&rva| rva != 0) else { return };
    let services = ctx.shared.borrow().nt.services.clone();
    let size = memory.ptr_size();
    for descriptor in (0..256).map(|i| base + imports + 20 * i) {
        let (Some(names), Some(name), Some(slots)) =
            (memory.read_u32(descriptor), memory.read_u32(descriptor + 12), memory.read_u32(descriptor + 16))
        else {
            return;
        };
        if name == 0 {
            return;
        }
        if names == 0 || !crate::win32::read_cstr(memory, base + name).eq_ignore_ascii_case(b"ntdll.dll") {
            continue;
        }
        for i in 0..4096 {
            let Some(entry) = memory.read_ptr(base + names + size * i).filter(|&entry| entry != 0) else { break };
            // By ordinal: the high bit.
            if entry >> (8 * size - 1) != 0 {
                continue;
            }
            let function = crate::win32::read_cstr(memory, base + entry as u32 + 2);
            let Some(index) = services.iter().position(|s| s.as_bytes() == function.as_slice()) else { continue };
            if let Some(stub) = memory.read_u32(NTDLL_HANDLE + functions + 4 * index as u32).filter(|&rva| rva != 0) {
                let _ = memory.write_ptr(base + slots + size * i, u64::from(NTDLL_HANDLE + stub));
            }
        }
    }
}

/// The size of each export's stub in a 32-bit system DLL's image.
pub const STUB_SIZE32: u32 = 16;
/// Where a 32-bit system DLL's image has its table of system services
/// (the thunk of each export, by service number)...
const SERVICE_TABLE32: u32 = 0x7000;
/// ... and the routine its system call stubs call (WOW64's
/// `Wow64SystemServiceCall` in Windows).
pub const SERVICE_CALL32: u32 = 0x7FF0;

/// The i386 stub of export `index` of a 32-bit system DLL whose image is
/// at `base`, the stub at `at`: for the native system calls (`Nt…`,
/// `Zw…`) the stub of a 32-bit NTDLL under WOW64 on Windows 10,
/// `mov eax, index; mov edx, Wow64SystemServiceCall; call edx; ret 4n`,
/// which the Chromium sandbox's broker recognises (it reads those 16
/// bytes in its target, checks B8, BA, FF D2 and C2, and copies them to
/// call the function past its interception); for the rest a jump to the
/// thunk. `args` is the number of the function's 4-byte arguments.
pub fn export_stub32(name: &str, index: u32, thunk: u32, base: u32, at: u32, args: u16) -> Vec<u8> {
    let mut code = if name.starts_with("Nt") || name.starts_with("Zw") {
        let mut code = vec![0xB8];
        code.extend_from_slice(&index.to_le_bytes());
        code.push(0xBA);
        code.extend_from_slice(&(base + SERVICE_CALL32).to_le_bytes());
        code.extend_from_slice(&[0xFF, 0xD2, 0xC2]);
        code.extend_from_slice(&(args * 4).to_le_bytes());
        code
    } else {
        // jmp rel32, to the thunk.
        let mut code = vec![0xE9];
        code.extend_from_slice(&thunk.wrapping_sub(at + 5).to_le_bytes());
        code
    };
    code.resize(STUB_SIZE32 as usize, 0x90);
    code
}

/// The routine a 32-bit system call stub calls (`call edx`), the service
/// number in EAX: it drops the return address into the stub, so that the
/// function's thunk sees the stub's caller and its arguments, and jumps
/// to the thunk in the image's service table: `add esp, 4; jmp [table +
/// eax*4]`. The thunk pops the arguments and returns to the stub's
/// caller, as the stub's own `ret 4n` would have.
pub fn service_call32(base: u32) -> Vec<u8> {
    let mut code = vec![0x83, 0xC4, 0x04, 0xFF, 0x24, 0x85];
    code.extend_from_slice(&(base + SERVICE_TABLE32).to_le_bytes());
    code.resize(16, 0xCC);
    code
}

/// `write_exports` for a 32-bit process: the same tables in a PE32 image
/// (its export data directory at 0xF8), with i386 stubs
/// (`export_stub32`), whose system calls reach each function's system
/// service thunk through `service_call32` and the service table.
fn write_exports32(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    base: u32,
    dll: &str,
    exports: &[&'static str],
) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = exports.to_vec();
    names.sort_unstable();
    names.dedup();
    // NTDLL's C library functions (strlen, memcpy, _strnicmp...) are
    // MSVCRT's in a 32-bit process: cdecl, the caller pops.
    let owner = |name: &str| {
        let import = ImportName::ByName(name.into());
        [dll, "msvcrt.dll"]
            .into_iter()
            .take(if dll.eq_ignore_ascii_case("ntdll.dll") { 2 } else { 1 })
            .find_map(|owner| crate::win32::arg_count(owner, &import).map(|args| (owner, args)))
    };
    let entries: Vec<(&'static str, u32, u16)> = names
        .into_iter()
        .filter_map(|name| {
            let (owner, args) = owner(name)?;
            let thunk = crate::win32::kernel32::dynamic_thunk(ctx, owner, name)?;
            Some((name, thunk, args as u16))
        })
        .take(((SERVICE_CALL32 - SERVICE_TABLE32) / 4) as usize)
        .collect();
    let count = entries.len() as u32;
    let directory = 0x1000u32;
    let functions = directory + 40;
    let name_table = functions + 4 * count;
    let ordinals = name_table + 4 * count;
    let mut strings = ordinals + 2 * count;
    let dll_name = strings;
    let _ = memory.write_bytes(base + dll_name, &[dll.as_bytes(), b"\0"].concat());
    strings += dll.len() as u32 + 1;
    let _ = memory.write_bytes(base + SERVICE_CALL32, &service_call32(base));
    for (index, &(name, thunk, args)) in entries.iter().enumerate() {
        let index = index as u32;
        let stub = 0x8000 + index * STUB_SIZE32;
        let _ = memory.write_bytes(base + stub, &export_stub32(name, index, thunk, base, base + stub, args));
        // A system call reaches the function as a system service.
        let service = (name.starts_with("Nt") || name.starts_with("Zw"))
            .then(|| crate::win32::kernel32::import_thunk(ctx, SERVICE_DLL, name))
            .flatten()
            .unwrap_or(thunk);
        let _ = memory.write_u32(base + SERVICE_TABLE32 + 4 * index, service);
        let _ = memory.write_u32(base + functions + 4 * index, stub);
        let _ = memory.write_u32(base + name_table + 4 * index, strings);
        let _ = memory.write_bytes(base + ordinals + 2 * index, &(index as u16).to_le_bytes());
        let _ = memory.write_bytes(base + strings, &[name.as_bytes(), b"\0"].concat());
        strings += name.len() as u32 + 1;
    }
    let mut header = Vec::new();
    for value in [0u32, 0, 0, dll_name, 1, count, count, functions, name_table, ordinals] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    let _ = memory.write_bytes(base + directory, &header);
    // The export data directory of the optional header (PE32 at 0x98).
    let _ = memory.write_u32(base + 0x98 + 96, directory);
    let _ = memory.write_u32(base + 0x98 + 100, strings - directory);
    entries.into_iter().map(|(name, _, _)| name).collect()
}

/// KERNEL32's exports in a 64-bit process's image of it, for programs
/// that look functions up in its export table themselves (Firefox reads
/// The protection of the whole pages of `[address, address + size)` (a
/// range above 4 GiB) changed: told to the CPU back end (DEP's ranges,
/// every CPU's translations of code there, #522).
fn high_protection_changed(memory: &mut dyn GuestMemory, address: u64, size: u64) {
    let start = address & !0xFFF;
    let end = address.saturating_add(size.max(1)).saturating_add(0xFFF) & !0xFFF;
    memory.protection_changed(start, end - start);
}

/// FlushInstructionCache, GetModuleHandleW, GetSystemInfo and
/// VirtualProtect there, for the DLL blocklist of its children).
/// GetProcAddress serves all of KERNEL32's functions.
const KERNEL32_EXPORTS: &[&str] = &[
    "CloseHandle", "CreateEventW", "CreateFileW", "CreateThread", "DuplicateHandle", "ExitProcess",
    "FlushInstructionCache", "FreeLibrary", "GetCurrentProcess", "GetCurrentProcessId", "GetCurrentThread",
    "GetCurrentThreadId", "GetLastError", "GetModuleFileNameW", "GetModuleHandleA", "GetModuleHandleExW",
    "GetModuleHandleW", "GetProcAddress", "GetProcessHeap", "GetSystemInfo", "GetTickCount", "HeapAlloc",
    "HeapFree", "IsWow64Process", "LoadLibraryA", "LoadLibraryExW", "LoadLibraryW", "OutputDebugStringW",
    "SetLastError", "Sleep", "TerminateProcess", "VirtualAlloc", "VirtualFree", "VirtualProtect", "VirtualQuery",
    "WaitForSingleObject",
];

/// Write the export table of the subsystem's DLL `dll` (`exports`, those
/// it implements) into its image at `base`: the directory at 0x1000, then
/// the function, name and ordinal tables, the names, and the stubs from
/// 0x8000. Returns the names exported, in their order.
fn write_exports(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    base: u32,
    dll: &str,
    exports: &[&'static str],
) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = exports
        .iter()
        .copied()
        .filter(|name| crate::win32::has_implementation(dll, &ImportName::ByName((*name).into())))
        .collect();
    names.sort_unstable();
    names.dedup();
    let thunks: Vec<(&'static str, u32)> = names
        .into_iter()
        .filter_map(|name| crate::win32::kernel32::dynamic_thunk(ctx, dll, name).map(|thunk| (name, thunk)))
        .collect();
    let count = thunks.len() as u32;
    let directory = 0x1000u32;
    let functions = directory + 40;
    let name_table = functions + 4 * count;
    let ordinals = name_table + 4 * count;
    let mut strings = ordinals + 2 * count;
    let dll_name = strings;
    let _ = memory.write_bytes(base + dll_name, &[dll.as_bytes(), b"\0"].concat());
    strings += dll.len() as u32 + 1;
    let arm64 = memory.is_arm64()
        || ctx.shared.borrow().arm64
        || memory.read_bytes(base + 0x84, 2).as_deref()
            == Some(&crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64.to_le_bytes());
    let machine = if arm64 {
        let _ = memory.write_bytes(base + 0x84, &crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64.to_le_bytes());
        crate::kernel::pe::IMAGE_FILE_MACHINE_ARM64
    } else {
        crate::kernel::pe::IMAGE_FILE_MACHINE_AMD64
    };
    let stub_stride = if arm64 { 16 } else { STUB_SIZE };
    for (index, (name, thunk)) in thunks.iter().enumerate() {
        let index = index as u32;
        let stub = 0x8000 + index * stub_stride;
        let _ = memory.write_bytes(base + stub, &export_stub_for(machine, name, index, *thunk));
        let _ = memory.write_u32(base + functions + 4 * index, stub);
        let _ = memory.write_u32(base + name_table + 4 * index, strings);
        let _ = memory.write_bytes(base + ordinals + 2 * index, &(index as u16).to_le_bytes());
        let _ = memory.write_bytes(base + strings, &[name.as_bytes(), b"\0"].concat());
        strings += name.len() as u32 + 1;
    }
    let mut header = Vec::new();
    for value in [0u32, 0, 0, dll_name, 1, count, count, functions, name_table, ordinals] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    let _ = memory.write_bytes(base + directory, &header);
    // The export data directory of the optional header (PE32+ at 0x98).
    let _ = memory.write_u32(base + 0x98 + 112, directory);
    let _ = memory.write_u32(base + 0x98 + 116, strings - directory);
    thunks.into_iter().map(|(name, _)| name).collect()
}

/// OTW_TRACE_ADDRESS=0x...: trace waits and wakes on that address.
fn trace_address() -> Option<u32> {
    static ADDRESS: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *ADDRESS.get_or_init(|| std::env::var("OTW_TRACE_ADDRESS").ok().and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok()))
}

/// GetSecurityInfo and GetNamedSecurityInfo: the descriptor Windows would
/// show for `object` (`security::api::shown_descriptor`, #452), the
/// parts `information` asks for, in a LocalAlloc'd block. `out` are where
/// the owner, group, DACL, SACL and the self-relative descriptor holding
/// them go (each optional). ERROR_SUCCESS.
pub(crate) fn security_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Option<&crate::win32::security::object_acl::Object>, information: u32, out: [u32; 5]) -> u32 {
    let bytes = crate::win32::security::api::shown_descriptor(ctx, object, information);
    let block = alloc(ctx, bytes.len() as u32);
    let _ = memory.write_bytes(block, &bytes);
    let parts = crate::win32::security::descriptor::parts(&bytes, block as u64, false).unwrap_or_default();
    for (at, value) in out.into_iter().zip([parts.owner, parts.group, parts.dacl, parts.sacl, block as u64]) {
        if at != 0 {
            let _ = memory.write_ptr(at, value);
        }
    }
    0
}

/// MEMORYSTATUSEX for a machine of `total` bytes of memory, `free` of
/// them free: its load, physical memory, page file (the memory and 2 GiB
/// more) and a process's virtual memory, totals then what is free.
/// Firefox's stub installer installs 64-bit Firefox only on a machine of
/// more than 2 GiB (`RAM_NEEDED_FOR_64BIT`); told exactly 2 GiB, it
/// installed the 32-bit one (#146).
fn memory_status_ex(total: u64, free: u64) -> Vec<u8> {
    let free = free.min(total);
    let load = if total == 0 { 0 } else { ((total - free) * 100 / total) as u32 };
    let mut bytes = 64u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&load.to_le_bytes());
    for value in [total, free, total + (2 << 30), free + (2 << 30), 0x7FFE_0000, 0x6000_0000, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::win32::nt6::testing::x64;
    use crate::win32::GuestMemory;

    /// The logical processors std::thread::hardware_concurrency counts
    /// (msvcp140's _Thrd_hardware_concurrency): the bits of each package
    /// record's group masks.
    fn hardware_concurrency(records: &[u8], wide: bool) -> u32 {
        let mut count = 0;
        let mut at = 0;
        while at < records.len() {
            let word = |o: usize| u32::from_le_bytes(records[at + o..at + o + 4].try_into().unwrap());
            let (kind, size) = (word(0), word(4) as usize);
            if kind == 3 {
                let groups = u16::from_le_bytes([records[at + 30], records[at + 31]]) as usize;
                for g in 0..groups {
                    let mask_at = at + 32 + g * if wide { 16 } else { 12 };
                    let mask = if wide {
                        u64::from_le_bytes(records[mask_at..mask_at + 8].try_into().unwrap())
                    } else {
                        u64::from(u32::from_le_bytes(records[mask_at..mask_at + 4].try_into().unwrap()))
                    };
                    count += mask.count_ones();
                }
            }
            at += size;
        }
        count
    }

    /// #522: SpiderMonkey keeps its JIT code above 4 GiB, makes it
    /// writable, rewrites it (any thread, for any thread) and makes it
    /// executable again. Memory there keeps no protection of its own, but
    /// the CPU back end must hear of each change (every CPU drops what it
    /// translated of the old code): committing, VirtualProtect and
    /// decommitting, as below 4 GiB.
    #[test]
    fn protection_changes_above_4_gib_reach_the_cpu_back_end() {
        #[derive(Default)]
        struct Space {
            next: u32,
            changed: Vec<(u64, u64)>,
        }
        impl GuestMemory for Space {
            fn read_bytes(&mut self, _va: u32, len: usize) -> Option<Vec<u8>> {
                Some(vec![0; len])
            }
            fn write_bytes(&mut self, _va: u32, _bytes: &[u8]) -> Option<()> {
                Some(())
            }
            fn write_u32(&mut self, _va: u32, _value: u32) -> Option<()> {
                Some(())
            }
            fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
                let at = self.next.max(preferred);
                self.next = at + size;
                Some(at)
            }
            fn map_exact(&mut self, _va: u32, _size: u32) -> bool {
                true
            }
            fn map_shared(&mut self, _va: u64, _size: u64, _alias: Option<u32>) -> bool {
                true
            }
            fn ptr_size(&self) -> u32 {
                8
            }
            fn protection_changed(&mut self, va: u64, size: u64) {
                self.changed.push((va, size));
            }
        }
        let ctx = crate::win32::ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut space = Space::default();
        let call = |space: &mut Space, name: &str, args: &[u64]| super::call(&ctx, space, name, args).unwrap().wide.unwrap();
        const BASE: u64 = 0x2f2_b000_0000;
        // SpiderMonkey's reservation (MEM_RESERVE, PAGE_NOACCESS).
        assert_eq!(call(&mut space, "VirtualAlloc", &[BASE, 0x8000_0000, 0x2000, 0x01]), BASE);
        assert!(space.changed.is_empty(), "nothing committed yet");
        // Code pages committed read-write, then made executable.
        assert_eq!(call(&mut space, "VirtualAlloc", &[BASE + 0x1_0000, 0x2000, 0x1000, 0x04]), BASE + 0x1_0000);
        assert_eq!(space.changed.last(), Some(&(BASE + 0x1_0000, 0x2000)));
        assert_eq!(call(&mut space, "VirtualProtect", &[BASE + 0x1_0010, 0x1800, 0x20, 0x100]), 1);
        assert_eq!(space.changed.last(), Some(&(BASE + 0x1_0000, 0x2000)), "whole pages");
        assert_eq!(call(&mut space, "VirtualProtect", &[BASE + 0x1_1000, 0x10, 0x04, 0x100]), 1);
        assert_eq!(space.changed.last(), Some(&(BASE + 0x1_1000, 0x1000)));
        // Given back (MEM_DECOMMIT): no code runs there any more.
        assert_eq!(call(&mut space, "VirtualFree", &[BASE + 0x1_0000, 0x2000, 0x4000]), 1);
        assert_eq!(space.changed.last(), Some(&(BASE + 0x1_0000, 0x2000)));
        assert_eq!(space.changed.len(), 4);
    }

    #[test]
    fn nt_write_file_at_all_ones_writes_at_the_end_of_the_file() {
        // #580: a ByteOffset of 0xFFFFFFFF:FFFFFFFF (FILE_WRITE_TO_END_OF_FILE)
        // is the end of the file; -2 (FILE_USE_FILE_POINTER_POSITION) and
        // none are where the file's position is.
        let root = crate::win32::crt::TestDir::drive("nt-write-end").kept();
        std::fs::create_dir_all(&root).unwrap();
        let (ctx, mut memory) = x64();
        memory.write_bytes(0x2000, b"C:\\log.txt\0").unwrap();
        let kernel32 = |memory: &mut crate::win32::nt6::testing::Sparse, name: &'static str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", crate::win32::ImportName::named(name), args, 0).unwrap().value
        };
        // CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL)
        let file = kernel32(&mut memory, "CreateFileA", &[0x2000, 0xC000_0000, 0, 0, 2, 0, 0]);
        assert_ne!(file, u32::MAX);
        let write = |memory: &mut crate::win32::nt6::testing::Sparse, text: &[u8], offset: Option<u64>| {
            memory.write_bytes(0x2100, text).unwrap();
            let at = match offset {
                Some(offset) => {
                    memory.write_bytes(0x2200, &offset.to_le_bytes()).unwrap();
                    0x2200
                }
                None => 0,
            };
            let status = super::call(&ctx, memory, "NtWriteFile", &[u64::from(file), 0, 0, 0, 0x2300, 0x2100, text.len() as u64, at, 0]).unwrap().wide.unwrap();
            assert_eq!(status as u32, 0, "STATUS_SUCCESS");
        };
        write(&mut memory, b"abc", None);
        write(&mut memory, b"Z", Some(0));
        write(&mut memory, b"def", Some(u64::MAX));
        assert_eq!(kernel32(&mut memory, "SetFilePointer", &[file, 1, 0, 0]), 1);
        write(&mut memory, b"Y", Some(u64::MAX - 1));
        kernel32(&mut memory, "CloseHandle", &[file]);
        assert_eq!(std::fs::read(root.join("log.txt")).unwrap(), b"ZYcdef");
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    }

    #[test]
    fn no_win_event_hook_is_installed_for_any_event() {
        // WPF's Popup.CreateWindow asks for EVENT_SYSTEM_MENUPOPUPSTART
        // (6) and more; ILSpy's File menu ended the program with
        // EntryPointNotFoundException without it (#58).
        let (ctx, mut memory) = x64();
        assert_eq!(super::arg_count("IsWinEventHookInstalled"), Some(1));
        for event in [3u64, 6, 0x8005] {
            assert_eq!(super::call(&ctx, &mut memory, "IsWinEventHookInstalled", &[event]).unwrap().wide.unwrap_or(0) as u32, 0);
        }
    }

    #[test]
    fn create_mutex_ex_makes_a_named_mutex_owned_as_its_flags_say() {
        // .NET's Mutex calls CreateMutexExW (ILSpy's settings lock, #58):
        // (security, name, flags, access); CREATE_MUTEX_INITIAL_OWNER (1)
        // gives it to the caller, so it can release it.
        let (ctx, mut memory) = x64();
        for (at, text) in [(0x2000u32, "otw-nt-mutex-ex-owned"), (0x2100, "otw-nt-mutex-ex-free")] {
            let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            memory.write_bytes(at, &units).unwrap();
        }
        let create = |memory: &mut crate::win32::nt6::testing::Sparse, name: u64, flags: u64| {
            super::call(&ctx, memory, "CreateMutexExW", &[0, name, flags, 0x1F_0001]).unwrap().wide.unwrap()
        };
        assert!(super::arg_count("CreateMutexExW").is_some() && super::arg_count("CreateMutexExA").is_some());
        let owned = create(&mut memory, 0x2000, 1);
        let free = create(&mut memory, 0x2100, 0);
        assert!(owned != 0 && free != 0 && owned != free);
        let release = |memory: &mut crate::win32::nt6::testing::Sparse, handle: u64| {
            crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", crate::win32::ImportName::named("ReleaseMutex"), &[handle as u32], 0).unwrap().value
        };
        assert_eq!(release(&mut memory, owned), 1, "owned by its creator");
        assert_eq!(release(&mut memory, free), 0, "not owned");
        // The same name again opens the same mutex.
        assert_ne!(create(&mut memory, 0x2000, 0), 0);
        assert_eq!(ctx.shared.borrow().last_error, 183, "ERROR_ALREADY_EXISTS");
    }

    #[test]
    fn logical_processors_are_the_one_get_system_info_reports() {
        // The sizes of the SDK's structures, for both layouts.
        for (wide, package, group) in [(true, 48, 80), (false, 44, 76)] {
            let records = super::processor_information(3, wide, 1);
            assert_eq!(records.len(), package);
            assert_eq!(hardware_concurrency(&records, wide), 1);
            assert_eq!(super::processor_information(4, wide, 1).len(), group);
            let all = super::processor_information(0xFFFF, wide, 1);
            assert_eq!(hardware_concurrency(&all, wide), 1);
            // Each record's size leads to the next, and they fill the buffer.
            let mut at = 0;
            let mut kinds = Vec::new();
            while at < all.len() {
                kinds.push(u32::from_le_bytes(all[at..at + 4].try_into().unwrap()));
                at += u32::from_le_bytes(all[at + 4..at + 8].try_into().unwrap()) as usize;
            }
            assert_eq!((at, kinds), (all.len(), vec![0, 1, 2, 3, 4]));
        }
        // Too small a buffer: the size it needs, and ERROR_INSUFFICIENT_BUFFER.
        let (ctx, mut memory) = x64();
        let _ = memory.write_u32(0x2000, 0);
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, args: &[u64]| {
            super::call(&ctx, memory, "GetLogicalProcessorInformationEx", args).unwrap().wide.unwrap()
        };
        assert_eq!(call(&mut memory, &[3, 0, 0x2000]), 0);
        assert_eq!(memory.read_u32(0x2000), Some(48));
        assert_eq!(ctx.shared.borrow().last_error, 122);
        assert_eq!(call(&mut memory, &[3, 0x3000, 0x2000]), 1);
        assert_eq!(memory.read_u32(0x3000 + 32), Some(1));
    }

    #[test]
    fn fills_and_random_bytes_of_gigabytes_make_no_buffer_that_big() {
        // memset, RtlGenRandom, ProcessPrng, BCryptGenRandom with a length
        // the program got wrong (#348): what memory there is is written,
        // a piece at a time; no block of OTW's that size is asked for.
        use crate::kernel::memory::{TestWindow, FILL_PIECE};
        let ctx = crate::win32::ApiContext::default();
        let mut memory = TestWindow::new(0x1_0000, 0x2_0000);
        let _ = super::call(&ctx, &mut memory, "memset", &[0x1_0000, 0x5A, 0xFFFF_FFFF_FFFF]);
        assert!(memory.bytes.iter().all(|&b| b == 0x5A));
        assert_eq!(memory.largest, FILL_PIECE);
        for (name, args) in [
            ("SystemFunction036", [0x1_0000u64, 0xFFFF_FFFF, 0]),
            ("ProcessPrng", [0x1_0000, 0xFFFF_FFFF_FFFF, 0]),
            ("BCryptGenRandom", [0, 0x1_0000, 0xFFFF_FFFF]),
        ] {
            let mut memory = TestWindow::new(0x1_0000, 0x2_0000);
            let _ = super::call(&ctx, &mut memory, name, &args);
            assert!(memory.largest <= 4096, "{name}: {}", memory.largest);
            assert!(memory.bytes[0x1_F000..].iter().any(|&b| b != 0), "{name} wrote to the end");
        }
        // InitializeProcThreadAttributeList for 4 billion attributes:
        // ERROR_INVALID_PARAMETER, not a list of 96 GiB.
        let mut memory = TestWindow::new(0x1_0000, 0x2_0000);
        let made = super::call(&ctx, &mut memory, "InitializeProcThreadAttributeList", &[0x1_0000, 0xFFFF_FFFF, 0, 0x1_1000]);
        assert_eq!(made.map(|o| o.value), Some(0));
        assert_eq!(ctx.shared.borrow().last_error, 87);
    }

    #[test]
    fn nt_query_virtual_memory_answers_about_the_process_its_handle_names() {
        // #247: it answered about the caller's own memory whatever the
        // handle; Firefox's launcher walks its suspended child's address
        // space with it. Another process is asked, as for VirtualQueryEx.
        use std::sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc};
        const REGION: u32 = 0x5000_0000;
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let serving = {
            let stop = stop.clone();
            std::thread::spawn(move || {
                // The child: a region of its own, then it serves requests
                // (as one created suspended does, before it runs).
                let (ctx, sparse) = x64();
                let mut memory = Mapping(sparse, Vec::new());
                let pid = crate::win32::kobj::with(|k| k.new_pid(0, true));
                ctx.shared.borrow_mut().pid = pid;
                let at = super::call(&ctx, &mut memory, "VirtualAlloc", &[u64::from(REGION), 0x1_0000, 0x3000, 4]).unwrap().wide;
                assert_eq!(at, Some(u64::from(REGION)));
                crate::win32::remote::open(pid);
                tx.send(pid).unwrap();
                while !stop.load(Ordering::SeqCst) {
                    crate::win32::remote::serve(&ctx, &mut memory);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                crate::win32::remote::close(pid);
            })
        };
        let child = rx.recv().unwrap();
        let (ctx, mut memory) = x64();
        ctx.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, true));
        let process = crate::win32::sync::open_process(&ctx, child);
        let query = |memory: &mut crate::win32::nt6::testing::Sparse, process: u64, class: u64, length: u64| {
            let _ = memory.write_bytes(0x3000, &[0xEE; 0x40]);
            let _ = memory.write_u64(0x2000, 0);
            super::call(&ctx, memory, "NtQueryVirtualMemory", &[process, u64::from(REGION), class, 0x3000, length, 0x2000]).unwrap().wide.unwrap()
        };
        // The child's committed region (MEMORY_BASIC_INFORMATION64).
        assert_eq!(query(&mut memory, u64::from(process), 0, 0x30), super::STATUS_SUCCESS);
        assert_eq!(memory.read_u64(0x2000), Some(0x30), "the length returned");
        assert_eq!(memory.read_u64(0x3000), Some(u64::from(REGION)), "BaseAddress");
        assert_eq!(memory.read_u64(0x3000 + 24), Some(0x1_0000), "RegionSize");
        assert_eq!(memory.read_u32(0x3000 + 32), Some(0x1000), "State: MEM_COMMIT");
        // The caller has nothing there.
        assert_eq!(query(&mut memory, u64::MAX, 0, 0x30), super::STATUS_SUCCESS);
        assert_eq!(memory.read_u32(0x3000 + 32), Some(0x1_0000), "State: MEM_FREE, here");
        // Too short a buffer; another class.
        assert_eq!(query(&mut memory, u64::from(process), 0, 0x20), super::STATUS_INFO_LENGTH_MISMATCH);
        assert_eq!(query(&mut memory, u64::from(process), 2, 0x30), super::STATUS_INVALID_INFO_CLASS);
        stop.store(true, Ordering::SeqCst);
        serving.join().unwrap();
    }

    #[test]
    fn global_memory_status_ex_tells_of_the_machine_s_memory() {
        // A 3 GiB machine (the test VM), half of it in use.
        let status = super::memory_status_ex(3 << 30, 3 << 29);
        let field = |at: usize| u64::from_le_bytes(status[at..at + 8].try_into().unwrap());
        assert_eq!(status.len(), 64);
        assert_eq!(u32::from_le_bytes(status[4..8].try_into().unwrap()), 50);
        // More than 2 GiB: Firefox's stub installer picks 64-bit Firefox.
        assert_eq!((field(8), field(16)), (3 << 30, 3 << 29));
        assert!(field(8) > 0x8000_0000);
        assert_eq!((field(24), field(32)), (5 << 30, (3 << 29) + (2 << 30)));
        assert_eq!(super::memory_status_ex(0, 0)[4..8], [0, 0, 0, 0]);
    }

    #[test]
    fn shortcut_properties_for_32_bit_installers() {
        // Firefox's installer's ApplicationID plug-in (32-bit): SHStrDupW
        // copies, a file's property store is not to be had.
        use crate::kernel::pe::ImportName;
        use crate::win32::{nt6::testing::Sparse, GuestMemory};
        let ctx = crate::win32::ApiContext::default();
        let mut m = Sparse::new(4);
        let call = |m: &mut Sparse, dll: &str, name: &str, args: &[u32]| {
            crate::kernel::syscall::SystemCalls::call(&ctx, m, dll, &ImportName::ByName(name.into()), &crate::kernel::syscall::Args::narrow(args), 0).unwrap().value
        };
        let text: Vec<u8> = "Mozilla.Firefox".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let _ = m.write_bytes(0x1000, &text);
        assert_eq!(call(&mut m, "SHLWAPI.dll", "SHStrDupW", &[0x1000, 0x2000]), 0);
        let copy = m.read_u32(0x2000).unwrap();
        assert_ne!(copy, 0x1000);
        assert_eq!(crate::win32::unicode::read_wstr(&mut m, copy), "Mozilla.Firefox".encode_utf16().collect::<Vec<_>>());
        let _ = m.write_u32(0x3000, 0xDEAD);
        assert_eq!(call(&mut m, "SHELL32.dll", "SHGetPropertyStoreFromParsingName", &[0x1000, 0, 2, 0x4000, 0x3000]), 0x8000_4001);
        assert_eq!(m.read_u32(0x3000), Some(0), "no store");
        // Firefox's uninstall task (64-bit) asks for its own application
        // user model ID: not a packaged app, it has none.
        let (ctx64, mut m64) = x64();
        let got = super::call(&ctx64, &mut m64, "GetCurrentApplicationUserModelId", &[0x1000, 0x2000]).unwrap();
        assert_eq!(got.wide, Some(15703), "APPMODEL_ERROR_NO_APPLICATION");
    }

    #[test]
    fn the_explicit_app_user_model_id_is_kept_for_the_process() {
        // #584 (measured): none set, E_FAIL and null; set, a copy of it.
        let (ctx, mut m) = x64();
        let _ = m.write_u64(0x2000, 1);
        assert_eq!(super::call(&ctx, &mut m, "GetCurrentProcessExplicitAppUserModelID", &[0x2000]).unwrap().wide, Some(0x8000_4005));
        assert_eq!(m.read_u64(0x2000), Some(0));
        assert_eq!(super::call(&ctx, &mut m, "SetCurrentProcessExplicitAppUserModelID", &[0]).unwrap().wide, Some(0x8007_0057));
        let text: Vec<u8> = "OTW.Probe".encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let _ = m.write_bytes(0x1000, &text);
        assert_eq!(super::call(&ctx, &mut m, "SetCurrentProcessExplicitAppUserModelID", &[0x1000]).unwrap().wide, Some(0));
        assert_eq!(ctx.shared.borrow().app_user_model_id.as_deref(), Some("OTW.Probe"));
        assert_eq!(super::call(&ctx, &mut m, "GetCurrentProcessExplicitAppUserModelID", &[0x2000]).unwrap().wide, Some(0));
        let copy = m.read_u64(0x2000).unwrap() as u32;
        assert_ne!(copy, 0x1000);
        assert_eq!(crate::win32::unicode::read_wstr(&mut m, copy), "OTW.Probe".encode_utf16().collect::<Vec<_>>());
        // An HSTRING made for a result.
        let string = super::new_hstring(&ctx, &mut m, "Tag");
        assert_eq!(super::hstring_text(&mut m, string), "Tag");
        assert_eq!(super::new_hstring(&ctx, &mut m, ""), 0, "empty: null");
    }

    #[test]
    fn hstrings_are_laid_out_as_windows_lays_them_out() {
        // C++/WinRT makes its own strings (flags, length, two paddings,
        // then the characters' address) and passes them to
        // RoGetActivationFactory; Qt 6 ended when the class it asked for
        // could not be read.
        use crate::win32::GuestMemory;
        let (ctx, mut memory) = x64();
        // The Windows Runtime class OTW has (`winrt`).
        let class = "Windows.UI.ViewManagement.UISettings";
        let units: Vec<u8> = class.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = memory.write_bytes(0x2000, &units);
        let _ = memory.write_u32(0x1000, 0);
        let _ = memory.write_u32(0x1004, class.len() as u32);
        let _ = memory.write_u64(0x1010, 0x2000);
        assert_eq!(super::hstring_text(&mut memory, 0x1000), class);
        // A reference made here reads back the same way.
        let made = super::call(&ctx, &mut memory, "WindowsCreateStringReference", &[0x2000, class.len() as u64, 0x3000, 0x3100]).unwrap();
        assert_eq!(made.wide, Some(0));
        assert_eq!(memory.read_u64(0x3100), Some(0x3000));
        assert_eq!(super::hstring_text(&mut memory, 0x3000), class);
        // Its activation factory (the leaf `winrt`'s): `otw-vm`'s
        // `leaves::tests` (#405).
    }

    #[test]
    fn firefox_finds_the_graphics_adapter_and_its_driver_key() {
        // GfxInfo::Init (#192): the primary display device's ID and key,
        // then the device set for that ID and the driver key of its one
        // device. Without them Firefox blocks Direct3D 11 compositing as
        // an unknown vendor and never makes a device.
        let (ctx, mut m) = x64();
        let _ = m.write_u32(0x1000, 840);
        let got = super::call(&ctx, &mut m, "EnumDisplayDevicesW", &[0, 0, 0x1000, 0]).unwrap();
        assert_eq!(got.wide, Some(1));
        let text = |m: &mut crate::win32::nt6::testing::Sparse, at: u32| String::from_utf16(&crate::win32::unicode::read_wstr(m, at)).unwrap();
        assert_eq!(m.read_u32(0x1000 + 324), Some(5), "attached, primary");
        let id = text(&mut m, 0x1000 + 328);
        assert_eq!(id, crate::win32::gpu::DEVICE_ID);
        assert!(text(&mut m, 0x1000 + 584).starts_with(r"\Registry\Machine\System\"));
        assert_eq!(text(&mut m, 0x1000 + 68), "Microsoft Basic Render Driver");
        // No second display device.
        assert_eq!(super::call(&ctx, &mut m, "EnumDisplayDevicesW", &[0, 1, 0x1000, 0]).unwrap().wide, Some(0));

        // SetupDiGetClassDevsW(NULL, id, NULL, PRESENT | ALLCLASSES | PROFILE)
        let units: Vec<u16> = id.encode_utf16().collect();
        crate::win32::unicode::write_wide(&mut m, 0x2000, &units, true);
        let set = super::call(&ctx, &mut m, "SetupDiGetClassDevsW", &[0, 0x2000, 0, 0x2 | 0x4 | 0x8]).unwrap().wide.unwrap();
        assert_eq!(set, crate::win32::gpu::DEVICE_SET as u64);
        let _ = m.write_u32(0x3000, 32);
        assert_eq!(super::call(&ctx, &mut m, "SetupDiEnumDeviceInfo", &[set, 0, 0x3000]).unwrap().wide, Some(1));
        assert_eq!(m.read_bytes(0x3004, 16).unwrap(), crate::win32::gpu::class_guid());
        assert_eq!(super::call(&ctx, &mut m, "SetupDiEnumDeviceInfo", &[set, 1, 0x3000]).unwrap().wide, Some(0));
        // SPDRP_DRIVER into a 255-character buffer; too small a one says
        // how much it needs.
        let got = super::call(&ctx, &mut m, "SetupDiGetDeviceRegistryPropertyW", &[set, 0x3000, 9, 0x4000, 0x5000, 510, 0x4008]).unwrap();
        assert_eq!(got.wide, Some(1));
        assert_eq!(m.read_u32(0x4000), Some(1), "REG_SZ");
        assert_eq!(text(&mut m, 0x5000), crate::win32::gpu::DRIVER);
        let needed = (crate::win32::gpu::DRIVER.len() as u32 + 1) * 2;
        assert_eq!(m.read_u32(0x4008), Some(needed));
        let got = super::call(&ctx, &mut m, "SetupDiGetDeviceRegistryPropertyW", &[set, 0x3000, 9, 0, 0x5000, 4, 0x4008]).unwrap();
        assert_eq!(got.wide, Some(0));
        // A property the device does not have.
        let got = super::call(&ctx, &mut m, "SetupDiGetDeviceRegistryPropertyW", &[set, 0x3000, 0x1F, 0, 0x5000, 510, 0]).unwrap();
        assert_eq!(got.wide, Some(0));

        // Its second-GPU search, for display device interfaces: none.
        let none = super::call(&ctx, &mut m, "SetupDiGetClassDevsW", &[0, 0, 0, 0x2 | 0x10]).unwrap().wide.unwrap();
        assert_eq!(none, u64::MAX);
    }

    #[test]
    fn lock_file_ex_refuses_a_lock_another_handle_is_in_the_way_of() {
        use crate::win32::GuestMemory;
        let (ctx, mut memory) = x64();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.pid = 0x7777;
            for handle in [0x10, 0x20] {
                shared.file_paths.insert(handle, b"C:\\nt-lock-test\\db.sqlite".to_vec());
            }
        }
        // OVERLAPPED at 0x100: the range starts at 0x4000_0002.
        let _ = memory.write_u32(0x110, 0x4000_0002);
        let lock = |memory: &mut crate::win32::nt6::testing::Sparse, handle: u64, flags: u64| {
            super::call(&ctx, memory, "LockFileEx", &[handle, flags, 0, 510, 0, 0x100]).unwrap().wide.unwrap()
        };
        assert_eq!(lock(&mut memory, 0x10, 1), 1, "shared");
        assert_eq!(lock(&mut memory, 0x20, 3), 0, "exclusive, failing at once");
        assert_eq!(ctx.shared.borrow().last_error, 33);
        assert_eq!(super::call(&ctx, &mut memory, "UnlockFileEx", &[0x10, 0, 510, 0, 0x100]).unwrap().wide, Some(1));
        assert_eq!(lock(&mut memory, 0x20, 3), 1);
        assert_eq!(super::call(&ctx, &mut memory, "UnlockFileEx", &[0x10, 0, 510, 0, 0x100]).unwrap().wide, Some(0));
        assert_eq!(ctx.shared.borrow().last_error, 158);
        crate::win32::locks::with(|locks| locks.release(0x7777, None));
    }

    /// Memory that maps whatever it is asked to.
    struct Mapping(crate::win32::nt6::testing::Sparse, Vec<(u64, u64)>);

    impl crate::win32::GuestMemory for Mapping {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn map_exact(&mut self, _va: u32, _size: u32) -> bool {
            true
        }
        fn map_shared(&mut self, va: u64, size: u64, _alias: Option<u32>) -> bool {
            self.1.push((va, size));
            true
        }
    }

    #[test]
    fn a_reservation_asked_for_above_4_gib_is_made_there() {
        // SpiderMonkey reserves its 2 GiB of JIT code at a random address
        // above 4 GiB; refused, it took half the low 4 GiB, and later
        // workers found no room to start (Firefox's GMP installer hung).
        let (ctx, sparse) = x64();
        let mut memory = Mapping(sparse, Vec::new());
        let base = 0x2eb_9ad6_0000u64;
        let reserve = super::call(&ctx, &mut memory, "VirtualAlloc", &[base, 0x7fc0_1000, 0x2000, 1]).unwrap().wide;
        assert_eq!(reserve, Some(base));
        let commit = super::call(&ctx, &mut memory, "VirtualAlloc", &[base + 0x1_1000, 0x1000, 0x1000, 4]).unwrap().wide;
        assert_eq!(commit, Some(base + 0x1_1000));
        assert_eq!(memory.1, vec![(base + 0x1_1000, 0x1000)], "pages are mapped as they are committed");
        assert!(crate::win32::vmem::owns_high(&ctx, base + 0x7000_0000));
        // Not over a reservation already there.
        let again = super::call(&ctx, &mut memory, "VirtualAlloc", &[base - 0x1_0000, 0x2_0000, 0x2000, 1]).unwrap().wide;
        assert_eq!(again, Some(0));
        assert_eq!(ctx.shared.borrow().last_error, 487);
    }

    #[test]
    fn aces_are_added_to_an_acl_while_it_has_room() {
        use crate::win32::GuestMemory;
        let (ctx, mut memory) = x64();
        let sid = crate::win32::security::Sid::parse("S-1-16-4096").unwrap().to_bytes();
        let _ = memory.write_bytes(0x200, &sid);
        // An ACL of 28 bytes: room for one mandatory label (8 + 12) only.
        assert_eq!(super::call(&ctx, &mut memory, "InitializeAcl", &[0x100, 28, 2]).unwrap().wide, Some(1));
        assert_eq!(super::call(&ctx, &mut memory, "AddMandatoryAce", &[0x100, 2, 0, 1, 0x200]).unwrap().wide, Some(1));
        let acl = memory.read_bytes(0x100, 28).unwrap();
        assert_eq!(u16::from_le_bytes([acl[4], acl[5]]), 1);
        assert_eq!(&acl[8..12], &[0x11, 0, 20, 0], "SYSTEM_MANDATORY_LABEL_ACE");
        assert_eq!(crate::win32::security::acl::parse(&acl).unwrap().len(), 1);
        assert_eq!(super::call(&ctx, &mut memory, "AddAccessAllowedAce", &[0x100, 2, 0x1000_0000, 0x200]).unwrap().wide, Some(0));
        assert_eq!(ctx.shared.borrow().last_error, 1344);
    }

    #[test]
    fn a_registered_wait_can_be_unregistered() {
        let (ctx, mut memory) = x64();
        assert_eq!(super::arg_count("UnregisterWait"), Some(1));
        assert_eq!(super::arg_count("RegisterWaitForSingleObject"), Some(6));
        // A wait this process does not have (its thread could not be
        // made here, without a CPU) is gone already.
        assert_eq!(super::call(&ctx, &mut memory, "UnregisterWait", &[0x5A17]).unwrap().wide, Some(1));
        assert_eq!(super::call(&ctx, &mut memory, "UnregisterWaitEx", &[0x5A17, 0]).unwrap().wide, Some(1));
    }

    #[test]
    fn dpi_awareness_contexts_are_equal_only_when_they_are_the_same() {
        // WinForms (.NET 8) will not enter a DPI scope for "no context"
        // (0): told 0 equals every context, it threw NotSupportedException
        // making its first window.
        let (ctx, mut memory) = x64();
        fn equal(ctx: &crate::win32::ApiContext, memory: &mut dyn crate::win32::GuestMemory, a: i64, b: i64) -> Option<u64> {
            super::call(ctx, memory, "AreDpiAwarenessContextsEqual", &[a as u64, b as u64]).unwrap().wide
        }
        fn awareness(ctx: &crate::win32::ApiContext, memory: &mut dyn crate::win32::GuestMemory, a: i64) -> Option<u64> {
            super::call(ctx, memory, "GetAwarenessFromDpiAwarenessContext", &[a as u64]).unwrap().wide
        }
        assert_eq!(equal(&ctx, &mut memory, -4, 0), Some(0));
        assert_eq!(equal(&ctx, &mut memory, 0, 0), Some(0), "no context equals nothing");
        assert_eq!(equal(&ctx, &mut memory, -4, -4), Some(1));
        assert_eq!(equal(&ctx, &mut memory, -3, -4), Some(0));
        assert_eq!(equal(&ctx, &mut memory, 0xFFFF_FFFC, -4), Some(1), "as a 32-bit program passes it");
        assert_eq!(awareness(&ctx, &mut memory, -1), Some(0));
        assert_eq!(awareness(&ctx, &mut memory, -2), Some(1));
        assert_eq!(awareness(&ctx, &mut memory, -4), Some(2));
        assert_eq!(awareness(&ctx, &mut memory, 7), Some(u32::MAX as u64));
        assert_eq!(super::call(&ctx, &mut memory, "GetThreadDpiHostingBehavior", &[]).unwrap().wide, Some(0));
    }

    #[test]
    fn the_monitor_is_named_as_its_display_device() {
        // WPF's render thread (wpfgfx, CDisplaySet) lists the display
        // devices, then finds each one's monitor by the device name
        // GetMonitorInfoW puts in MONITORINFOEXW: a display left without a
        // monitor is taken for a display change, and nothing is drawn
        // (#462).
        use crate::win32::{unicode::read_wstr, GuestMemory, ImportName};
        let (ctx, mut memory) = x64();
        let _ = memory.write_u32(0x1000, 840);
        assert_eq!(super::call(&ctx, &mut memory, "EnumDisplayDevicesW", &[0, 0, 0x1000, 0]).unwrap().wide, Some(1));
        // DISPLAY_DEVICE_ATTACHED_TO_DESKTOP: a display WPF uses.
        assert_eq!(memory.read_u32(0x1000 + 324).unwrap() & 1, 1);
        let device = read_wstr(&mut memory, 0x1004);
        assert!(!device.is_empty());
        assert_eq!(super::call(&ctx, &mut memory, "EnumDisplayDevicesW", &[0, 1, 0x1000, 0]).unwrap().wide, Some(0), "one display");
        let user = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| crate::win32::dispatch_with_memory(&ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value;
        let monitor = user(&mut memory, "MonitorFromPoint", &[0, 0, 1]);
        assert_ne!(monitor, 0);
        let _ = memory.write_u32(0x2000, 104); // sizeof(MONITORINFOEXW)
        assert_eq!(user(&mut memory, "GetMonitorInfoW", &[monitor, 0x2000]), 1);
        assert_eq!(read_wstr(&mut memory, 0x2000 + 40), device);
    }

    #[test]
    fn a_thread_reports_the_dpi_awareness_context_it_set() {
        // WPF's render thread enumerates the monitors once in each DPI
        // awareness context (DpiAwarenessScope) and keys each pass's
        // bounds by the context GetThreadDpiAwarenessContext reports: one
        // fixed answer made its second pass look like a display change, and
        // it never rendered (#462).
        let (ctx, mut memory) = x64();
        let mut call = |name: &str, args: &[u64]| super::call(&ctx, &mut memory, name, args).unwrap().wide.unwrap();
        let context = |value: u64| value as u32 as i32;
        assert_eq!(context(call("GetThreadDpiAwarenessContext", &[])), -4, "the process's: per monitor v2");
        assert_eq!(context(call("SetThreadDpiAwarenessContext", &[-1i64 as u64])), -4, "the previous one");
        assert_eq!(context(call("GetThreadDpiAwarenessContext", &[])), -1);
        assert_eq!(context(call("SetThreadDpiAwarenessContext", &[0xFFFF_FFFE])), -1, "as a 32-bit program passes it");
        assert_eq!(context(call("GetThreadDpiAwarenessContext", &[])), -2);
        let current = call("GetThreadDpiAwarenessContext", &[]);
        assert_eq!(call("AreDpiAwarenessContextsEqual", &[current, -2i64 as u64]), 1);
        // No context: refused, the thread's own unchanged.
        assert_eq!(call("SetThreadDpiAwarenessContext", &[0]), 0);
        assert_eq!(call("SetThreadDpiAwarenessContext", &[7]), 0);
        assert_eq!(context(call("GetThreadDpiAwarenessContext", &[])), -2);
        assert_eq!(context(call("SetThreadDpiAwarenessContext", &[-4i64 as u64])), -2);
        assert_eq!(context(call("GetThreadDpiAwarenessContext", &[])), -4);
        // Windows keep the process's.
        assert_eq!(context(call("GetWindowDpiAwarenessContext", &[0x1234])), -4);
    }

    /// A process (64- or 32-bit) whose dynamic thunks start at 0x7000_0000.
    fn with_thunks(x64: bool) -> (crate::win32::ApiContext, crate::win32::nt6::testing::Sparse) {
        let (mut ctx, _) = crate::win32::nt6::testing::x64();
        ctx.shared.borrow_mut().x64 = x64;
        ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
        (ctx, crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }))
    }

    /// GetModuleHandle(`name`).
    fn module_handle(ctx: &crate::win32::ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, name: &str) -> u32 {
        use crate::win32::GuestMemory;
        let _ = memory.write_bytes(0x100, &[name.as_bytes(), b"\0"].concat());
        let name = crate::kernel::pe::ImportName::ByName("GetModuleHandleA".into());
        crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &name, &[0x100], 0).unwrap().value
    }

    /// The RVA of export `name` of the module at `module`, found as
    /// Firefox's `PEExportSection` finds it: the headers checked, then a
    /// binary search of the export names.
    fn export_rva(memory: &mut crate::win32::nt6::testing::Sparse, module: u32, name: &str) -> Option<u32> {
        use crate::win32::GuestMemory;
        if memory.read_bytes(module, 2)? != b"MZ" {
            return None;
        }
        let nt = module + memory.read_u32(module + 0x3C)?;
        if memory.read_bytes(nt, 4)? != b"PE\0\0" {
            return None;
        }
        // The data directories: at 0x88 in PE32+ headers, 0x78 in PE32.
        let data = match memory.read_bytes(nt + 0x18, 2)?.as_slice() {
            [0x0B, 0x02] => 0x88,
            [0x0B, 0x01] => 0x78,
            _ => return None,
        };
        let (directory, size) = (memory.read_u32(nt + data)?, memory.read_u32(nt + data + 4)?);
        if directory == 0 || size == 0 {
            return None;
        }
        let at = |memory: &mut crate::win32::nt6::testing::Sparse, offset: u32| memory.read_u32(module + directory + offset);
        let (count, functions, names, ordinals) = (at(memory, 0x18)?, at(memory, 0x1C)?, at(memory, 0x20)?, at(memory, 0x24)?);
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = (low + high) / 2;
            let at_name = module + memory.read_u32(module + names + 4 * middle)?;
            let text = crate::win32::read_cstr(memory, at_name);
            match text.as_slice().cmp(name.as_bytes()) {
                std::cmp::Ordering::Equal => {
                    let ordinal = u32::from(u16::from_le_bytes(memory.read_bytes(module + ordinals + 2 * middle, 2)?.try_into().ok()?));
                    return memory.read_u32(module + functions + 4 * ordinal);
                }
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
            }
        }
        None
    }

    #[test]
    fn kernel32_in_a_64_bit_process_has_headers_and_exports_at_its_handle() {
        // Firefox (as its sandbox starts its children) reads KERNEL32's
        // headers at GetModuleHandleW(L"kernel32.dll") and looks four
        // functions up in its export table; it was handed Windows 95's
        // handle, 0xBFF70000, which is no image in a 64-bit process.
        use crate::kernel::memory::{system_images64, KERNEL32_HANDLE64};
        use crate::win32::GuestMemory;
        let (ctx, mut memory) = with_thunks(true);
        for (base, _, headers) in system_images64() {
            let _ = memory.write_bytes(base, &headers);
        }
        let handle = module_handle(&ctx, &mut memory, "kernel32.dll");
        assert_eq!(handle, KERNEL32_HANDLE64);
        assert_eq!(module_handle(&ctx, &mut memory, "KERNEL32"), handle);
        for name in ["FlushInstructionCache", "GetModuleHandleW", "GetSystemInfo", "VirtualProtect"] {
            let rva = export_rva(&mut memory, handle, name).unwrap_or_else(|| panic!("{name} not exported"));
            // Its stub, in the image, jumps (jmp [rip+0]) to the function
            // GetProcAddress gives.
            let stub = memory.read_bytes(handle + rva, 14).unwrap();
            assert_eq!(stub[..6], [0xFF, 0x25, 0, 0, 0, 0], "{name}");
            let target = u64::from_le_bytes(stub[6..14].try_into().unwrap());
            let import = crate::kernel::pe::ImportName::ByName(name.into());
            let address = crate::win32::module::proc_address(&ctx, &mut memory, handle, &import, 0);
            assert_eq!(Some(target), address.map(u64::from), "{name}");
        }
        // GetModuleFileName and the like know the handle.
        assert_eq!(crate::win32::kernel32::system_module_name(handle), Some("KERNEL32.dll"));
        // LoadLibrary gives the same handle.
        let _ = memory.write_bytes(0x300, b"kernel32.dll\0");
        let load = crate::kernel::pe::ImportName::ByName("LoadLibraryA".into());
        assert_eq!(crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &load, &[0x300], 0).unwrap().value, handle);
    }

    #[test]
    fn kernel32s_exports_are_at_the_same_places_in_every_64_bit_process() {
        // Firefox finds the functions' RVAs in its own process and calls
        // them at KERNEL32's base plus those RVAs in its children.
        let (first, mut first_memory) = with_thunks(true);
        let (second, mut second_memory) = with_thunks(true);
        // The second process has made other dynamic thunks first.
        let _ = crate::win32::kernel32::dynamic_thunk(&second, "KERNEL32.dll", "GetTickCount");
        for memory in [&mut first_memory, &mut second_memory] {
            for (base, _, headers) in crate::kernel::memory::system_images64() {
                let _ = crate::win32::GuestMemory::write_bytes(memory, base, &headers);
            }
        }
        super::ntdll_exports(&first, &mut first_memory);
        super::ntdll_exports(&second, &mut second_memory);
        let base = crate::kernel::memory::KERNEL32_HANDLE64;
        for name in ["FlushInstructionCache", "GetModuleHandleW", "GetSystemInfo", "VirtualProtect"] {
            let rva = export_rva(&mut first_memory, base, name);
            assert!(rva.is_some(), "{name}");
            assert_eq!(rva, export_rva(&mut second_memory, base, name), "{name}");
        }
    }

    /// GetProcAddress(`module`, `name`).
    fn proc_address(ctx: &crate::win32::ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, module: u32, name: &str) -> u32 {
        use crate::win32::GuestMemory;
        let _ = memory.write_bytes(0x10400, &[name.as_bytes(), b"\0"].concat());
        let import = crate::kernel::pe::ImportName::ByName("GetProcAddress".into());
        crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &import, &[module, 0x10400], 0).unwrap().value
    }

    #[test]
    fn parking_lot_finds_wait_on_address_through_its_api_set() {
        // Rust's parking_lot (Firefox's xul.dll) picks its thread parker
        // with GetModuleHandleA("api-ms-win-core-synch-l1-2-0.dll") and
        // GetProcAddress; with neither that nor NT keyed events it stops
        // the program ("parking_lot requires either NT Keyed Events
        // (WinXP+) or WaitOnAddress/WakeByAddress (Win8+)").
        let (ctx, mut memory) = with_thunks(true);
        let synch = module_handle(&ctx, &mut memory, "api-ms-win-core-synch-l1-2-0.dll");
        assert_eq!(synch, crate::kernel::memory::KERNELBASE_HANDLE64);
        for name in ["WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll"] {
            assert_ne!(proc_address(&ctx, &mut memory, synch, name), 0, "{name}");
        }
        // KERNELBASE, where the API set lives on Windows, and without the
        // extension.
        assert_eq!(module_handle(&ctx, &mut memory, "KERNELBASE.dll"), synch);
        assert_eq!(module_handle(&ctx, &mut memory, "api-ms-win-core-synch-l1-2-0"), synch);
        // A DLL that is not there still is not.
        assert_eq!(module_handle(&ctx, &mut memory, "no-such-library.dll"), 0);
        assert_eq!(module_handle(&ctx, &mut memory, "ext-ms-win-no-such-set-l1-1-0.dll"), 0);
    }

    #[test]
    fn get_proc_address_finds_what_firefox_looks_up_at_start() {
        // #108, #114: Firefox looks these up with GetProcAddress in its
        // first minutes and takes a fallback for each one that is missing
        // (98 misses in a run, before OTW had them). Existing is part of
        // the answer: each is found in the DLL Windows has it in.
        let (ctx, mut memory) = with_thunks(true);
        for (dll, names) in [
            (
                "kernel32.dll",
                &[
                    "GetCurrentPackageId", "GetCurrentPackageFamilyName", "VirtualAlloc2", "SetProcessDEPPolicy",
                    "IsUserCetAvailableInEnvironment", "QueryInterruptTime", "PrefetchVirtualMemory",
                    "GetCurrentThreadStackLimits", "SetProcessInformation", "BaseThreadInitThunk", "IsValidLocaleName",
                    "FlsGetValue2",
                ][..],
            ),
            ("api-ms-win-core-apiquery-l2-1-0.dll", &["ApiSetQueryApiSetPresence"][..]),
            ("user32.dll", &["GetPointerInfo", "GetPointerPenInfo", "IsWindowArranged"][..]),
            ("gdi32.dll", &["D3DKMTQueryStatistics"][..]),
            ("ole32.dll", &["CoIncrementMTAUsage"][..]),
            ("msctf.dll", &["SetInputScopes"][..]),
            ("dbghelp.dll", &["MiniDumpWriteDump"][..]),
        ] {
            let module = module_handle(&ctx, &mut memory, dll);
            assert_ne!(module, 0, "{dll}");
            for name in names {
                ctx.shared.borrow_mut().last_error = 0;
                assert_ne!(proc_address(&ctx, &mut memory, module, name), 0, "{dll}!{name}");
                assert_eq!(ctx.shared.borrow().last_error, 0, "{dll}!{name}");
            }
        }
        // A name none of them has is still not found.
        let kernel32 = module_handle(&ctx, &mut memory, "kernel32.dll");
        assert_eq!(proc_address(&ctx, &mut memory, kernel32, "NoSuchFunctionAtAll"), 0);
        assert_eq!(ctx.shared.borrow().last_error, 127, "ERROR_PROC_NOT_FOUND");
    }

    #[test]
    fn kernel32_does_not_export_wait_on_address_as_on_windows() {
        // VLC 3's libvlccore (DllMain) looks WaitOnAddress,
        // WakeByAddressAll and WakeByAddressSingle up in KERNEL32; only
        // when they are missing, as on Windows, does it look up
        // InitializeConditionVariable, which it then calls. Found, VLC
        // called a null pointer (#126). They are KERNELBASE's, through
        // its API set.
        for x64 in [true, false] {
            let (ctx, mut memory) = with_thunks(x64);
            let kernel32 = module_handle(&ctx, &mut memory, "kernel32.dll");
            for name in ["WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll"] {
                ctx.shared.borrow_mut().last_error = 0;
                assert_eq!(proc_address(&ctx, &mut memory, kernel32, name), 0, "{name} (x64: {x64})");
                assert_eq!(ctx.shared.borrow().last_error, 127, "ERROR_PROC_NOT_FOUND");
            }
            // KERNEL32's other functions are there, and the condition
            // variables VLC then looks up.
            for name in ["InitializeConditionVariable", "SleepConditionVariableCS", "WakeAllConditionVariable", "GetTickCount"] {
                assert_ne!(proc_address(&ctx, &mut memory, kernel32, name), 0, "{name} (x64: {x64})");
            }
            // KERNELBASE is a module of its own, with both kinds; its
            // KERNEL32 functions are the same as KERNEL32's.
            let kernelbase = module_handle(&ctx, &mut memory, "KERNELBASE.dll");
            assert_ne!(kernelbase, 0);
            assert_ne!(kernelbase, kernel32);
            assert_eq!(module_handle(&ctx, &mut memory, "api-ms-win-core-synch-l1-2-0.dll"), kernelbase);
            assert_eq!(crate::win32::kernel32::system_module_name(kernelbase), Some("KERNELBASE.dll"));
            if x64 {
                assert_ne!(proc_address(&ctx, &mut memory, kernelbase, "WaitOnAddress"), 0);
            }
            assert_eq!(proc_address(&ctx, &mut memory, kernelbase, "GetTickCount"), proc_address(&ctx, &mut memory, kernel32, "GetTickCount"));
            // LoadLibrary of the API set: KERNELBASE too.
            use crate::win32::GuestMemory;
            let _ = memory.write_bytes(0x300, b"api-ms-win-core-synch-l1-2-0.dll\0");
            let load = crate::kernel::pe::ImportName::ByName("LoadLibraryA".into());
            assert_eq!(crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &load, &[0x300], 0).unwrap().value, kernelbase);
        }
    }

    #[test]
    fn kernelbase_has_headers_of_its_own_in_a_64_bit_process() {
        use crate::kernel::memory::{system_images64, KERNEL32_HANDLE64, KERNEL32_SIZE64, KERNELBASE_HANDLE64};
        let images = system_images64();
        let (base, size, headers) = &images[2];
        assert_eq!(*base, KERNELBASE_HANDLE64);
        assert!(KERNEL32_HANDLE64 + KERNEL32_SIZE64 <= *base, "clear of KERNEL32's image");
        assert!(u64::from(*base) + u64::from(*size) <= 1 << 32);
        assert_eq!(&headers[..2], b"MZ");
        let image_base = u64::from_le_bytes(headers[0x98 + 24..0x98 + 32].try_into().unwrap());
        assert_eq!(image_base, u64::from(KERNELBASE_HANDLE64));
    }

    #[test]
    fn parking_lot_finds_nt_keyed_events_in_ntdll() {
        let (ctx, mut memory) = with_thunks(true);
        let ntdll = module_handle(&ctx, &mut memory, "ntdll.dll");
        assert_eq!(ntdll, crate::kernel::memory::NTDLL_HANDLE);
        for name in ["NtCreateKeyedEvent", "NtReleaseKeyedEvent", "NtWaitForKeyedEvent"] {
            assert_ne!(proc_address(&ctx, &mut memory, ntdll, name), 0, "{name}");
        }
    }

    #[test]
    fn the_lookups_give_the_same_answers_from_every_thread() {
        // Issue #92: it failed in one thread of many, while modules
        // loaded. The answers depend on nothing a thread has.
        use crate::win32::GuestMemory;
        struct Thread<'a>(&'a mut crate::win32::nt6::testing::Sparse, u32);
        impl GuestMemory for Thread<'_> {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.0.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 {
                8
            }
            fn current_thread(&self) -> u32 {
                self.1
            }
        }
        let (ctx, mut memory) = with_thunks(true);
        let mut answers = Vec::new();
        for thread in [1, 7, 1, 7] {
            let mut memory = Thread(&mut memory, thread);
            let _ = memory.write_bytes(0x100, b"api-ms-win-core-synch-l1-2-0.dll\0");
            let name = crate::kernel::pe::ImportName::ByName("GetModuleHandleA".into());
            let synch = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &name, &[0x100], 0).unwrap().value;
            let _ = memory.write_bytes(0x10400, b"WaitOnAddress\0");
            let name = crate::kernel::pe::ImportName::ByName("GetProcAddress".into());
            let wait = crate::win32::dispatch_with_memory(&ctx, &mut memory, "KERNEL32.dll", &name, &[synch, 0x10400], 0).unwrap().value;
            answers.push((synch, wait));
        }
        assert!(answers.iter().all(|&answer| answer == answers[0] && answer.1 != 0), "{answers:x?}");
    }

    #[test]
    fn no_io_is_ever_pending_for_a_thread() {
        // .NET's portable thread pool asks GetThreadIOPendingFlag before
        // an idle worker leaves (GHelper died with EntryPointNotFound).
        let (ctx, mut memory) = with_thunks(true);
        use crate::win32::GuestMemory;
        let _ = memory.write_u32(0x500, 0xAAAA_AAAA);
        let current = u64::MAX - 1; // GetCurrentThread()
        assert_eq!(super::call(&ctx, &mut memory, "GetThreadIOPendingFlag", &[current, 0x500]).unwrap().wide, Some(1));
        assert_eq!(memory.read_u32(0x500), Some(0));
        // Not a thread: ERROR_INVALID_HANDLE.
        assert_eq!(super::call(&ctx, &mut memory, "GetThreadIOPendingFlag", &[0x1234, 0x500]).unwrap().wide, Some(0));
        assert_eq!(ctx.shared.borrow().last_error, 6);
        // GetProcAddress finds it in KERNEL32, in both kinds of process.
        let kernel32 = module_handle(&ctx, &mut memory, "kernel32.dll");
        assert_ne!(proc_address(&ctx, &mut memory, kernel32, "GetThreadIOPendingFlag"), 0);
        let (ctx, mut memory) = with_thunks(false);
        let kernel32 = module_handle(&ctx, &mut memory, "kernel32.dll");
        assert_ne!(proc_address(&ctx, &mut memory, kernel32, "GetThreadIOPendingFlag"), 0);
    }

    /// A 32-bit process with its system DLLs' headers, as the kernel maps
    /// them, and the exports the subsystem writes into them as it starts.
    fn process32_with_exports() -> (crate::win32::ApiContext, crate::win32::nt6::testing::Sparse) {
        let (ctx, mut memory) = with_thunks(false);
        for (base, _, headers) in crate::kernel::memory::system_images32() {
            let _ = crate::win32::GuestMemory::write_bytes(&mut memory, base, &headers);
        }
        super::ntdll_exports(&ctx, &mut memory);
        (ctx, memory)
    }

    /// The (DLL, function) a dynamic thunk at `address` calls.
    fn thunk_target(ctx: &crate::win32::ApiContext, address: u32) -> Option<(String, String)> {
        let slot = address.checked_sub(0x7000_0000)? / crate::kernel::iat::THUNK_STRIDE;
        ctx.shared.borrow().dynamic_imports.get(slot as usize).cloned()
    }

    /// The functions 32-bit firefox.exe looks up in NTDLL's export table
    /// for its sandbox (firefox.exe 0x4015c8, #194).
    const FIREFOX32_NT_LOOKUPS: &[&str] = &[
        "NtAllocateVirtualMemory", "NtCreateFile", "NtCreateSection", "NtClose", "NtDuplicateObject",
        "NtFreeVirtualMemory", "NtMapViewOfSection", "NtOpenThread", "NtOpenProcessTokenEx", "NtProtectVirtualMemory",
        "NtQueryAttributesFile", "NtQueryFullAttributesFile", "NtQueryInformationProcess", "NtQueryObject",
        "NtQuerySection", "NtQueryVirtualMemory", "NtSetInformationFile", "NtSignalAndWaitForSingleObject",
        "NtUnmapViewOfSection", "NtWaitForSingleObject", "RtlAllocateHeap", "RtlAnsiStringToUnicodeString",
        "RtlCompareUnicodeString", "RtlCreateHeap", "RtlDestroyHeap", "RtlFreeHeap", "RtlNtStatusToDosError",
        "_strnicmp", "strlen", "wcslen", "memcpy",
    ];

    #[test]
    fn a_32_bit_ntdll_exports_what_32_bit_firefoxs_sandbox_looks_up() {
        // Without an export table the lookups gave NULL and the broker
        // thread called address 0 (#194).
        use crate::kernel::memory::{KERNEL32_HANDLE32, NTDLL_HANDLE};
        let (_ctx, mut memory) = process32_with_exports();
        for name in FIREFOX32_NT_LOOKUPS {
            let rva = export_rva(&mut memory, NTDLL_HANDLE, name);
            assert!(rva.is_some_and(|rva| rva < crate::kernel::memory::SYSTEM_IMAGE32_SIZE), "{name}: {rva:x?}");
        }
        for name in ["FlushInstructionCache", "GetModuleHandleW", "GetSystemInfo", "VirtualProtect"] {
            assert!(export_rva(&mut memory, KERNEL32_HANDLE32, name).is_some(), "{name}");
        }
    }

    #[test]
    fn a_32_bit_nt_function_has_wow64s_system_call_stub_reaching_its_service() {
        // The Chromium sandbox's WOW64 resolver reads 16 bytes of its
        // target's stub and wants `mov eax, n; mov edx, x; call edx;
        // ret 4k`; it copies them to call the function past its
        // interception, so they must work wherever they are.
        use crate::kernel::memory::NTDLL_HANDLE;
        use crate::win32::GuestMemory;
        let (ctx, mut memory) = process32_with_exports();
        for (name, args) in [("NtCreateFile", 11u16), ("NtClose", 1), ("NtAllocateVirtualMemory", 6)] {
            let rva = export_rva(&mut memory, NTDLL_HANDLE, name).unwrap();
            let stub = memory.read_bytes(NTDLL_HANDLE + rva, 16).unwrap();
            assert_eq!((stub[0], stub[5], &stub[10..13]), (0xB8, 0xBA, &[0xFF, 0xD2, 0xC2][..]), "{name}: {stub:02x?}");
            assert_eq!(u16::from_le_bytes([stub[13], stub[14]]), args * 4, "{name} pops its arguments");
            let service = u32::from_le_bytes(stub[1..5].try_into().unwrap());
            let routine = u32::from_le_bytes(stub[6..10].try_into().unwrap());
            // add esp, 4; jmp [table + eax*4]
            let code = memory.read_bytes(routine, 10).unwrap();
            assert_eq!(&code[..6], &[0x83, 0xC4, 0x04, 0xFF, 0x24, 0x85], "{name}");
            let table = u32::from_le_bytes(code[6..10].try_into().unwrap());
            let thunk = memory.read_u32(table + 4 * service).unwrap();
            assert_eq!(thunk_target(&ctx, thunk), Some((super::SERVICE_DLL.to_owned(), name.to_owned())));
            assert_eq!(super::service_thunk(&ctx, service), Some(thunk), "{name}: the service number is its index");
        }
    }

    #[test]
    fn a_sections_basic_information_says_it_may_be_read_and_written_not_run() {
        // #360: Firefox's hook of NtMapViewOfSection asks each section it
        // maps for ObjectBasicInformation, tests SECTION_MAP_EXECUTE in its
        // GrantedAccess, and undoes the mapping if it cannot ask: the
        // sandbox's IPC memory never mapped, the broker never asked.
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        let (ctx, mut memory) = with_thunks(false);
        ctx.shared.borrow_mut().pid = 0x7360;
        let import = |memory: &mut crate::win32::nt6::testing::Sparse, dll: &str, name: &str, args: &[u32]| {
            SystemCalls::call(&ctx, memory, dll, &ImportName::ByName(name.into()), &Args::narrow(args), 0).unwrap().value
        };
        // CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x1000, NULL)
        let section = import(&mut memory, "KERNEL32.dll", "CreateFileMappingW", &[u32::MAX, 0, 4, 0, 0x1000, 0]);
        assert_ne!(section, 0);
        let query = |memory: &mut crate::win32::nt6::testing::Sparse, handle: u32, length: u32| {
            let _ = memory.write_u32(0x900, 0);
            let status = super::call(&ctx, memory, "NtQueryObject", &[handle.into(), 0, 0x800, length.into(), 0x900]).unwrap().value;
            (status, memory.read_u32(0x900).unwrap())
        };
        assert_eq!(query(&mut memory, section, 0x10), (0xC000_0004, 0x38), "STATUS_INFO_LENGTH_MISMATCH, and the size wanted");
        assert_eq!(query(&mut memory, section, 0x38), (0, 0x38));
        let access = memory.read_u32(0x804).unwrap();
        assert_eq!(access & 0x7, 0x7, "query, map for writing and reading: {access:#x}");
        assert_eq!(access & 0x8, 0, "not SECTION_MAP_EXECUTE");
        assert_eq!(memory.read_u32(0x808).unwrap(), 1, "one handle");
        assert_eq!(query(&mut memory, 0x7777_0000, 0x38).0, 0xC000_0002, "a handle it does not know");
        import(&mut memory, "KERNEL32.dll", "CloseHandle", &[section]);
        crate::win32::kobj::with(|k| k.close_all(0x7360));
    }

    #[test]
    fn a_32_bit_service_is_not_handed_to_the_sandboxs_interception_again() {
        // #360: 32-bit Firefox's GPU process writes WebRender's shader
        // cache. CreateFileW is denied its low-integrity token and calls its
        // broker's interception of NtCreateFile; the interception first
        // calls the original stub, a system service. That one, denied too,
        // must fail, not call the interception again (it did, 48 levels
        // deep, until the callbacks ran out: never asking the broker).
        use crate::kernel::{memory::NTDLL_HANDLE, pe::ImportName, syscall::{Args, SystemCalls}};
        use crate::win32::security::{token, Sid, Token};
        let root = crate::win32::crt::TestDir::drive("nt-service-again").kept();
        std::fs::create_dir_all(root.join("profile/shader-cache")).unwrap();
        let (ctx, sparse) = process32_with_exports();
        let user = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
        let mut low = user.restricted(&[], true, &[]);
        assert!(low.set_integrity(token::LOW));
        ctx.shared.borrow_mut().token = low;
        let mut m = crate::win32::nt6::testing::Calls::new(sparse);
        m.result = 0xC000_0022;
        // The broker's patch of NtCreateFile: `mov edx, its thunk; jmp edx`.
        let stub = NTDLL_HANDLE + export_rva(&mut m.memory, NTDLL_HANDLE, "NtCreateFile").unwrap();
        let _ = m.write_bytes(stub + 5, &[0xBA, 0x60, 0x45, 0x23, 0x01, 0xFF, 0xE2]);
        assert_eq!(crate::win32::ntfile::intercepted(&ctx, &mut m, "NtCreateFile"), Some(stub));
        let path = "C:\\profile\\shader-cache\\startup_shaders";
        let units: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let _ = m.write_bytes(0x2000, &units);
        let call = |m: &mut crate::win32::nt6::testing::Calls, dll: &str, name: &str, args: &[u32]| {
            let import = ImportName::ByName(name.into());
            SystemCalls::call(&ctx, m, dll, &import, &Args::narrow(args), 0).unwrap().value
        };
        // The service: NtCreateFile(&handle, GENERIC_WRITE, attributes,
        // &io, 0, 0x80, share, FILE_OPEN_IF, synchronous, 0, 0); the
        // UNICODE_STRING and 24-byte OBJECT_ATTRIBUTES of a 32-bit process.
        let native = format!("\\??\\{path}");
        let name: Vec<u8> = native.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = m.write_bytes(0x3000, &name);
        let _ = m.write_bytes(0x1000, &[&(name.len() as u16).to_le_bytes()[..], &(name.len() as u16 + 2).to_le_bytes(), &0x3000u32.to_le_bytes()].concat());
        let _ = m.write_bytes(0x1010, &[24u32, 0, 0x1000, 0x40, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
        let service = ctx.shared.borrow().nt.services.iter().position(|&n| n == "NtCreateFile").unwrap() as u32;
        let slot = super::service_thunk(&ctx, service).unwrap();
        let index = (slot - 0x7000_0000) / crate::kernel::iat::THUNK_STRIDE;
        let status = call(&mut m, crate::win32::DYNAMIC_DLL, &format!("slot{index}"), &[0x1100, 0x4000_0000, 0x1010, 0x1108, 0, 0x80, 7, 3, 0x60, 0, 0]);
        assert_eq!(status, 0xC000_0022, "denied");
        assert!(m.calls.is_empty(), "the service did not call the interception: {:x?}", m.calls);
        assert!(!ctx.shared.borrow().nt.in_service, "and the mark is gone after it");
        // The program's own CreateFileW: through the interception, once.
        let status = call(&mut m, "KERNEL32.dll", "CreateFileW", &[0x2000, 0x4000_0000, 7, 0, 4, 0x80, 0]);
        assert_eq!(status, u32::MAX);
        assert_eq!(m.calls.len(), 1);
        assert_eq!(m.calls[0].0, u64::from(stub));
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    }

    #[test]
    fn a_32_bit_systems_other_exports_jump_to_their_thunks() {
        use crate::kernel::memory::{KERNEL32_HANDLE32, NTDLL_HANDLE};
        use crate::win32::GuestMemory;
        let (ctx, mut memory) = process32_with_exports();
        for (base, dll, name) in [(NTDLL_HANDLE, "ntdll.dll", "RtlAllocateHeap"), (NTDLL_HANDLE, "msvcrt.dll", "wcslen"), (KERNEL32_HANDLE32, "KERNEL32.dll", "VirtualProtect")] {
            let at = base + export_rva(&mut memory, base, name).unwrap();
            let stub = memory.read_bytes(at, 5).unwrap();
            assert_eq!(stub[0], 0xE9, "{name}: jmp rel32");
            let target = (at + 5).wrapping_add(u32::from_le_bytes(stub[1..5].try_into().unwrap()));
            assert_eq!(thunk_target(&ctx, target), Some((dll.to_owned(), name.to_owned())));
        }
    }

    #[test]
    fn a_32_bit_ntdlls_exports_are_at_the_same_places_in_every_process() {
        // The broker finds a stub at its own NTDLL's address and reads
        // and patches it there in its target.
        let (_, mut first) = process32_with_exports();
        let (second_ctx, mut second) = with_thunks(false);
        let _ = crate::win32::kernel32::dynamic_thunk(&second_ctx, "KERNEL32.dll", "GetTickCount");
        for (base, _, headers) in crate::kernel::memory::system_images32() {
            let _ = crate::win32::GuestMemory::write_bytes(&mut second, base, &headers);
        }
        super::ntdll_exports(&second_ctx, &mut second);
        for name in FIREFOX32_NT_LOOKUPS.iter().filter(|name| name.starts_with("Nt")) {
            let rva = export_rva(&mut first, crate::kernel::memory::NTDLL_HANDLE, name);
            assert_eq!(rva, export_rva(&mut second, crate::kernel::memory::NTDLL_HANDLE, name), "{name}");
            let stub = |memory: &mut crate::win32::nt6::testing::Sparse| crate::win32::GuestMemory::read_bytes(memory, crate::kernel::memory::NTDLL_HANDLE + rva.unwrap(), 16);
            assert_eq!(stub(&mut first), stub(&mut second), "{name}");
        }
    }

    #[test]
    fn a_32_bit_process_keeps_windows_95s_kernel32_handle() {
        let (ctx, mut memory) = with_thunks(false);
        assert_eq!(module_handle(&ctx, &mut memory, "kernel32.dll"), 0xBFF7_0000);
    }

    #[test]
    fn a_32_bit_process_has_headers_at_the_handles_get_module_handle_gives() {
        // The kernel maps a 32-bit process's system DLL headers where
        // GetModuleHandle says the DLLs are (#172).
        let (ctx, mut memory) = with_thunks(false);
        let bases: Vec<u32> = crate::kernel::memory::system_images32().iter().map(|image| image.0).collect();
        let handles: Vec<u32> = ["ntdll.dll", "kernel32.dll", "kernelbase.dll"].iter().map(|name| module_handle(&ctx, &mut memory, name)).collect();
        assert_eq!(handles, bases);
    }

    #[test]
    fn arm64_processes_get_16_byte_export_stubs_and_skip_native_x64() {
        use crate::kernel::memory::{system_images64_for, KERNEL32_HANDLE64, NTDLL_HANDLE};
        use crate::kernel::pe::{ImportName, IMAGE_FILE_MACHINE_ARM64};
        use crate::kernel::syscall::SystemCalls;
        use crate::win32::GuestMemory;

        let (ctx, mut memory) = with_thunks(true);
        ctx.shared.borrow_mut().arm64 = true;
        assert!(ctx.native_x64("ucrtbase.dll", &ImportName::ByName("strlen".into())).is_none());
        assert!(ctx.native_x64("KERNEL32.dll", &ImportName::ByName("GetLastError".into())).is_none());

        for (base, _, headers) in system_images64_for(IMAGE_FILE_MACHINE_ARM64) {
            let _ = memory.write_bytes(base, &headers);
        }
        super::ntdll_exports(&ctx, &mut memory);

        for (base, name) in [(KERNEL32_HANDLE64, "VirtualProtect"), (NTDLL_HANDLE, "NtAllocateVirtualMemory")] {
            let rva = export_rva(&mut memory, base, name).unwrap_or_else(|| panic!("{name} not exported"));
            let stub = memory.read_bytes(base + rva, 16).unwrap();
            assert_eq!(u32::from_le_bytes(stub[0..4].try_into().unwrap()), 0x5800_0050, "{name}");
            assert_eq!(u32::from_le_bytes(stub[4..8].try_into().unwrap()), 0xD61F_0200, "{name}");
            let target = u64::from_le_bytes(stub[8..16].try_into().unwrap());
            assert_ne!(target, 0, "{name}");
        }
    }

    #[test]
    fn rtl_bitmaps_find_clear_runs_and_set_them() {
        use super::call;
        // wpfgfx's handle tables: RtlInitializeBitMap over a buffer, then
        // RtlFindClearBitsAndSet for free slots, RtlClearBits to free (#58).
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let (header, buffer) = (0x5000u64, 0x6000u64);
        memory.write_bytes(buffer as u32, &[0; 8]).unwrap();
        let c = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, a: &[u64]| call(&ctx, memory, name, a).unwrap().wide.unwrap();
        c(&mut memory, "RtlInitializeBitMap", &[header, buffer, 64]);
        assert_eq!(memory.read_u32(header as u32), Some(64));
        assert_eq!(memory.read_u64(header as u32 + 8), Some(buffer));
        assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 3, 0]), 0);
        assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 2, 0]), 3);
        assert_eq!(memory.read_bytes(buffer as u32, 1), Some(vec![0x1F]));
        c(&mut memory, "RtlClearBits", &[header, 1, 1]);
        assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 1, 0]), 1, "the freed slot");
        assert_eq!(c(&mut memory, "RtlFindClearBits", &[header, 4, 62]), 5, "from the hint, then from the start");
        assert_eq!(c(&mut memory, "RtlNumberOfSetBits", &[header]), 5);
        assert_eq!(c(&mut memory, "RtlAreBitsSet", &[header, 0, 5]), 1);
        assert_eq!(c(&mut memory, "RtlAreBitsClear", &[header, 5, 59]), 1);
        c(&mut memory, "RtlSetBits", &[header, 5, 59]);
        assert_eq!(c(&mut memory, "RtlFindClearBitsAndSet", &[header, 1, 0]), u32::MAX as u64, "full");
    }

    #[test]
    fn direct3d_9_is_not_available_and_leaves_no_object() {
        use super::call;
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        memory.write_u64(0x5000, 0xDEAD_BEEF).unwrap();
        assert_eq!(call(&ctx, &mut memory, "Direct3DCreate9Ex", &[32, 0x5000]).unwrap().wide, Some(0x8876_086A));
        assert_eq!(memory.read_u64(0x5000), Some(0), "*ppD3D is NULL");
        assert_eq!(call(&ctx, &mut memory, "Direct3DCreate9", &[32]).unwrap().wide, Some(0));
    }

    #[test]
    fn no_trace_session_enables_a_provider_and_luids_are_new_each_time() {
        // wpfgfx_cor3 registers classic trace providers and asks whether a
        // session enabled them before logging (#58).
        use super::call;
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let wide = |ctx: &crate::win32::ApiContext, memory: &mut crate::win32::nt6::testing::Sparse, name: &str, a: &[u64]| call(ctx, memory, name, a).unwrap().wide;
        assert_eq!(wide(&ctx, &mut memory, "GetTraceLoggerHandle", &[0x5000]), Some(u64::MAX), "no session");
        assert_eq!(ctx.shared.borrow().last_error, 6, "ERROR_INVALID_HANDLE");
        assert_eq!(wide(&ctx, &mut memory, "GetTraceEnableFlags", &[0x1234]), Some(0));
        assert_eq!(wide(&ctx, &mut memory, "GetTraceEnableLevel", &[0x1234]), Some(0));
        assert_eq!(wide(&ctx, &mut memory, "TraceEvent", &[0x1234, 0x5000]), Some(0));
        assert_eq!(wide(&ctx, &mut memory, "DbgPrintEx", &[0, 0, 0x5000]), Some(0));
        assert_eq!(wide(&ctx, &mut memory, "AllocateLocallyUniqueId", &[0x6000]), Some(1));
        assert_eq!(wide(&ctx, &mut memory, "AllocateLocallyUniqueId", &[0x6008]), Some(1));
        let (first, second) = (memory.read_u64(0x6000).unwrap(), memory.read_u64(0x6008).unwrap());
        assert!(first != 0 && second != first, "{first:#x} {second:#x}");
        assert!(wide(&ctx, &mut memory, "GetGuiResources", &[u64::MAX, 0]).unwrap() > 0);
    }

    #[test]
    fn rtl_slist_names_are_the_kernel32_functions() {
        use super::call;
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let (head, entry) = (0x5000u64, 0x6010u64);
        memory.write_bytes(head as u32, &[0; 16]).unwrap();
        call(&ctx, &mut memory, "RtlInterlockedPushEntrySList", &[head, entry]).unwrap();
        assert_eq!(call(&ctx, &mut memory, "RtlQueryDepthSList", &[head]).unwrap().wide, Some(1));
        assert_eq!(call(&ctx, &mut memory, "RtlInterlockedFlushSList", &[head]).unwrap().wide, Some(entry));
        assert_eq!(call(&ctx, &mut memory, "RtlQueryDepthSList", &[head]).unwrap().wide, Some(0));
    }

    #[test]
    fn flush_instruction_cache_handles_null_and_mapped_ranges_safely() {
        struct FlushRecording {
            inner: crate::win32::nt6::testing::Sparse,
            flushes: Vec<(u64, u64)>,
        }
        impl crate::win32::GuestMemory for FlushRecording {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.inner.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.inner.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.inner.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 {
                8
            }
            fn flush_instruction_cache(&mut self, va: u64, size: u64) {
                self.flushes.push((va, size));
            }
        }

        let (ctx, sparse) = with_thunks(true);
        let mut memory = FlushRecording { inner: sparse, flushes: Vec::new() };
        let _ = crate::win32::GuestMemory::write_bytes(&mut memory, 0x0040_1000, &[0xC0, 0x03, 0x5F, 0xD6].repeat(16));
        let current_process = u64::MAX;

        assert_eq!(
            super::call(&ctx, &mut memory, "FlushInstructionCache", &[current_process, 0, 0]).unwrap().wide,
            Some(1)
        );
        assert_eq!(
            super::call(&ctx, &mut memory, "FlushInstructionCache", &[current_process, 0x0040_1000, 64]).unwrap().wide,
            Some(1)
        );
        assert_eq!(
            super::call(&ctx, &mut memory, "NtFlushInstructionCache", &[current_process, 0x0040_1000, 64]).unwrap().wide,
            Some(0)
        );
        assert_eq!(memory.flushes, vec![(0, 0), (0x0040_1000, 64), (0x0040_1000, 64)]);
    }

    #[test]
    fn the_programs_ntdll_imports_are_bound_to_ntdlls_exports() {
        // Firefox's launcher walks firefox.exe's import address table for
        // ntdll.dll and gives up on its child's DLL blocklist unless
        // every entry lies in NTDLL's image (#208).
        use crate::kernel::memory::NTDLL_HANDLE;
        use crate::win32::GuestMemory;
        let (mut ctx, mut memory) = process32_with_exports();
        let base = 0x40_0000;
        ctx.image_base = base;
        memory.write_bytes(base, b"MZ").unwrap();
        memory.write_u32(base + 0x3C, 0x80).unwrap();
        memory.write_bytes(base + 0x80, b"PE\0\0").unwrap();
        memory.write_bytes(base + 0x80 + 0x18, &[0x0B, 0x01]).unwrap();
        memory.write_u32(base + 0x80 + 0x80, 0x2000).unwrap();
        // KERNEL32's descriptor (names 0x2400, slots 0x2500), then
        // NTDLL's (names 0x2100, slots 0x2200), then the end.
        for (at, names, name, slots) in [(0x2000, 0x2400, 0x2320, 0x2500), (0x2014, 0x2100, 0x2300, 0x2200)] {
            memory.write_u32(base + at, names).unwrap();
            memory.write_u32(base + at + 12, name).unwrap();
            memory.write_u32(base + at + 16, slots).unwrap();
        }
        memory.write_bytes(base + 0x2300, b"NTDLL.DLL\0").unwrap();
        memory.write_bytes(base + 0x2320, b"KERNEL32.dll\0").unwrap();
        let functions = ["NtClose", "RtlAllocateHeap", "memcpy", "NoSuchExport"];
        for (i, function) in functions.iter().enumerate() {
            let hint = 0x2600 + 0x20 * i as u32;
            memory.write_bytes(base + hint + 2, &[function.as_bytes(), b"\0"].concat()).unwrap();
            memory.write_u32(base + 0x2100 + 4 * i as u32, hint).unwrap();
            memory.write_u32(base + 0x2200 + 4 * i as u32, 0x1111_0000 + i as u32).unwrap();
        }
        // An import by ordinal, then the end.
        memory.write_u32(base + 0x2110, 0x8000_0005).unwrap();
        memory.write_u32(base + 0x2210, 0x1111_0004).unwrap();
        memory.write_u32(base + 0x2400, 0x2600).unwrap();
        memory.write_u32(base + 0x2500, 0x2222_0000).unwrap();
        super::bind_ntdll_imports(&ctx, &mut memory);
        for (i, function) in functions.iter().take(3).enumerate() {
            let stub = NTDLL_HANDLE + export_rva(&mut memory, NTDLL_HANDLE, function).unwrap();
            assert_eq!(memory.read_u32(base + 0x2200 + 4 * i as u32), Some(stub), "{function}: NTDLL's own stub");
        }
        assert_eq!(memory.read_u32(base + 0x220C), Some(0x1111_0003), "not exported: left alone");
        assert_eq!(memory.read_u32(base + 0x2210), Some(0x1111_0004), "by ordinal: left alone");
        assert_eq!(memory.read_u32(base + 0x2500), Some(0x2222_0000), "another DLL's NtClose: left alone");
        // A 64-bit process's tables are not a PE32 image's.
        memory.write_u32(base + 0x2200, 0x1111_0000).unwrap();
        memory.1 = 8;
        super::bind_ntdll_imports(&ctx, &mut memory);
        assert_eq!(memory.read_u32(base + 0x2200), Some(0x1111_0000));
    }

    #[test]
    fn a_run_once_function_above_4_gib_is_called_at_its_whole_address() {
        // #271: RtlRunOnceExecuteOnce called the low 32 bits of it.
        use crate::win32::nt6::testing::{Calls, HIGH};
        let (ctx, sparse) = x64();
        let mut memory = Calls::new(sparse);
        memory.result = 1;
        let outcome = super::call(&ctx, &mut memory, "RtlRunOnceExecuteOnce", &[0x600, HIGH, 0x1_0000_0042, 0]).unwrap();
        assert_eq!(outcome.value, 0, "STATUS_SUCCESS");
        assert_eq!(memory.calls, vec![(HIGH, vec![0x600, 0x1_0000_0042, 0])]);
    }

    /// Memory anywhere, and what each vectored handler call saw.
    #[derive(Default)]
    struct Handlers {
        bytes: std::collections::BTreeMap<u32, u8>,
        wide: bool,
        /// (handler, code, ExceptionInformation, the strings it points at)
        seen: Vec<(u32, u32, Vec<u64>, Vec<String>)>,
        /// What the handlers return, in turn (then 0, CONTINUE_SEARCH).
        verdicts: Vec<u64>,
        /// (ExceptionAddress, the context's instruction pointer) each saw.
        places: Vec<(u64, u64)>,
    }

    impl GuestMemory for Handlers {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            if self.wide { 8 } else { 4 }
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            // EXCEPTION_POINTERS -> EXCEPTION_RECORD: the code, the count
            // and ExceptionInformation, in the process's pointer size.
            let pointers = args[0] as u32;
            let (record, count_at, info_at, size) = if self.wide {
                (self.read_u64(pointers).unwrap() as u32, 0x18, 0x20, 8)
            } else {
                (self.read_u32(pointers).unwrap(), 16, 20, 4)
            };
            let code = self.read_u32(record).unwrap();
            let count = self.read_u32(record + count_at).unwrap();
            let place = if self.wide {
                let context = self.read_u64(pointers + 8).unwrap() as u32;
                (self.read_u64(record + 0x10).unwrap(), self.read_u64(context + 0xF8).unwrap())
            } else {
                let context = self.read_u32(pointers + 4).unwrap();
                (self.read_u32(record + 12).unwrap() as u64, self.read_u32(context + crate::kernel::eh::CTX_EIP).unwrap() as u64)
            };
            self.places.push(place);
            let info: Vec<u64> = (0..count)
                .map(|i| {
                    let at = record + info_at + i * size;
                    if size == 8 { self.read_u64(at).unwrap() } else { self.read_u32(at).unwrap() as u64 }
                })
                .collect();
            let mut strings = Vec::new();
            for (index, &pointer) in info.iter().enumerate().filter(|(index, _)| index % 2 == 1) {
                let wide = code == super::DBG_PRINTEXCEPTION_WIDE_C && index == 1;
                strings.push(if wide {
                    String::from_utf16_lossy(&crate::win32::unicode::read_wstr(self, pointer as u32))
                } else {
                    String::from_utf8_lossy(&crate::kernel::memory::read_cstr(self, pointer as u32)).into_owned()
                });
            }
            self.seen.push((func, code, info, strings));
            Some(if self.verdicts.is_empty() { 0 } else { self.verdicts.remove(0) })
        }
    }

    const HELLO: u32 = 0x9000;
    const HELLO_W: u32 = 0x9100;
    const CONTINUE_EXECUTION: u64 = 0xFFFF_FFFF;

    fn handlers(wide: bool) -> (crate::win32::ApiContext, Handlers) {
        let mut memory = Handlers { wide, ..Default::default() };
        memory.write_bytes(HELLO, b"Hello World\0").unwrap();
        let units: Vec<u8> = "Hello World\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        memory.write_bytes(HELLO_W, &units).unwrap();
        (crate::win32::ApiContext::default(), memory)
    }

    fn nt(ctx: &crate::win32::ApiContext, memory: &mut Handlers, name: &str, args: &[u64]) -> u64 {
        let outcome = super::call(ctx, memory, name, args).unwrap();
        outcome.wide.unwrap_or(outcome.value as u64)
    }

    #[test]
    fn output_debug_string_a_raises_its_exception_to_the_vectored_handlers() {
        for wide in [true, false] {
            let (ctx, mut memory) = handlers(wide);
            // No vectored handler: nothing to raise to.
            assert_eq!(nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]), 0);
            assert!(memory.seen.is_empty());
            nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, 0x5000]);
            ctx.shared.borrow_mut().last_error = 0xDEAD_BEEF;
            nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
            // DBG_PRINTEXCEPTION_C: the length with its NUL, the string
            // itself.
            assert_eq!(memory.seen, vec![(0x5000, 0x4001_0006, vec![12, HELLO as u64], vec!["Hello World".to_string()])], "{wide}");
            assert_eq!(ctx.shared.borrow().last_error, 0xDEAD_BEEF, "the last error as it was");
            // A null string is an empty one.
            memory.seen.clear();
            nt(&ctx, &mut memory, "OutputDebugStringA", &[0]);
            assert_eq!((memory.seen[0].2[0], memory.seen[0].3[0].as_str()), (1, ""));
        }
    }

    #[test]
    fn output_debug_string_raises_inside_its_own_function_not_at_the_caller() {
        // CoreCLR's vectored handler takes an exception whose context is at
        // managed code for managed code's own and throws it there: ILSpy's
        // first Trace.WriteLine (OutputDebugStringW from a P/Invoke) ended
        // it with an SEHException (#58). On Windows the exception is raised
        // inside KERNELBASE; here inside the function's own thunk.
        for wide in [true, false] {
            let (mut ctx, mut memory) = handlers(wide);
            ctx.builtin = std::rc::Rc::new([("__dynamic_base".to_owned(), 0x7000_0000)].into_iter().collect());
            let thunk = |ctx: &crate::win32::ApiContext, name: &str| crate::win32::kernel32::import_thunk(ctx, "KERNEL32.dll", name).unwrap() as u64;
            nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, 0x5000]);
            nt(&ctx, &mut memory, "OutputDebugStringW", &[HELLO_W as u64]);
            let w = thunk(&ctx, "OutputDebugStringW");
            assert_eq!(memory.places, [(w, w), (w, w)], "{wide}");
            memory.places.clear();
            nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
            let a = thunk(&ctx, "OutputDebugStringA");
            assert_eq!(memory.places, [(a, a)], "{wide}");
            assert!((0x7000_0000..0x7100_0000).contains(&a) && a != w);
        }
    }

    #[test]
    fn output_debug_string_w_raises_the_wide_exception_then_the_ansi_one() {
        for wide in [true, false] {
            let (ctx, mut memory) = handlers(wide);
            nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, 0x5000]);
            nt(&ctx, &mut memory, "OutputDebugStringW", &[HELLO_W as u64]);
            // DBG_PRINTEXCEPTION_WIDE_C: (12, the wide string, 12, its ANSI
            // copy), then DBG_PRINTEXCEPTION_C with the same copy.
            assert_eq!(memory.seen.len(), 2, "{wide}");
            let (_, code, info, strings) = memory.seen[0].clone();
            assert_eq!((code, info[0], info[1], info[2]), (0x4001_000A, 12, HELLO_W as u64, 12));
            assert_eq!(strings, ["Hello World", "Hello World"]);
            let (_, code, a_info, strings) = memory.seen[1].clone();
            assert_eq!((code, a_info, strings), (0x4001_0006, vec![12, info[3]], vec!["Hello World".to_string()]));
            // A handler that continues execution ends it at the wide one.
            memory.seen.clear();
            memory.verdicts = vec![CONTINUE_EXECUTION];
            nt(&ctx, &mut memory, "OutputDebugStringW", &[HELLO_W as u64]);
            assert_eq!(memory.seen.iter().map(|seen| seen.1).collect::<Vec<_>>(), [0x4001_000A]);
            // A null wide string: nothing.
            memory.seen.clear();
            nt(&ctx, &mut memory, "OutputDebugStringW", &[0]);
            assert!(memory.seen.is_empty());
        }
    }

    #[test]
    fn the_vectored_handlers_see_it_in_order_until_one_continues() {
        let (ctx, mut memory) = handlers(true);
        nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[0, 0x5000]);
        nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, 0x6000]);
        let third = nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[0, 0x7000]);
        nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
        assert_eq!(memory.seen.iter().map(|seen| seen.0).collect::<Vec<_>>(), [0x6000, 0x5000, 0x7000]);
        memory.seen.clear();
        memory.verdicts = vec![0, CONTINUE_EXECUTION];
        nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
        assert_eq!(memory.seen.iter().map(|seen| seen.0).collect::<Vec<_>>(), [0x6000, 0x5000]);
        // Removed, it sees no more.
        nt(&ctx, &mut memory, "RemoveVectoredExceptionHandler", &[third]);
        memory.seen.clear();
        nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
        assert_eq!(memory.seen.len(), 2);
    }

    #[test]
    fn continue_handlers_are_a_list_of_their_own_called_after_a_continue() {
        for wide in [true, false] {
            let (ctx, mut memory) = handlers(wide);
            // A continue handler alone: OutputDebugString's own `__except`
            // takes the exception, nothing continues, nothing is called
            // (and the call stays on the path without the lock).
            let first = nt(&ctx, &mut memory, "AddVectoredContinueHandler", &[0, 0x8000]);
            nt(&ctx, &mut memory, "AddVectoredContinueHandler", &[1, 0x8100]);
            assert!(!ctx.shared.borrow().nt.vectored_count.any());
            nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
            assert!(memory.seen.is_empty(), "{wide}");
            // A vectored handler that searches on: no continue.
            nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[0, 0x5000]);
            nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
            assert_eq!(memory.seen.iter().map(|seen| seen.0).collect::<Vec<_>>(), [0x5000]);
            // One that continues: the continue handlers follow, the First
            // one first, with the same exception.
            memory.seen.clear();
            memory.verdicts = vec![CONTINUE_EXECUTION];
            nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
            let calls: Vec<(u32, u32)> = memory.seen.iter().map(|seen| (seen.0, seen.1)).collect();
            assert_eq!(calls, [(0x5000, 0x4001_0006), (0x8100, 0x4001_0006), (0x8000, 0x4001_0006)], "{wide}");
            // Each Remove from its own list; 0 for a handle not there.
            assert_eq!(nt(&ctx, &mut memory, "RemoveVectoredExceptionHandler", &[first]), 0);
            assert_eq!(nt(&ctx, &mut memory, "RemoveVectoredContinueHandler", &[first]), 1);
            assert_eq!(nt(&ctx, &mut memory, "RemoveVectoredContinueHandler", &[first]), 0);
            assert_eq!(super::exception_handlers(&ctx).continue_, [0x8100]);
        }
    }

    #[test]
    fn ntdlls_rtl_names_share_kernel32s_lists() {
        // #311: RtlAddVectoredExceptionHandler and the rest are the same
        // functions as KERNEL32's, on the same lists: a handle from one
        // name is removed by the other.
        let (ctx, mut memory) = handlers(true);
        let rtl = nt(&ctx, &mut memory, "RtlAddVectoredExceptionHandler", &[0, 0x5000]);
        nt(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, 0x6000]);
        let rtl_continue = nt(&ctx, &mut memory, "RtlAddVectoredContinueHandler", &[1, 0x8000]);
        let continue_ = nt(&ctx, &mut memory, "AddVectoredContinueHandler", &[0, 0x8100]);
        let lists = super::exception_handlers(&ctx);
        assert_eq!((lists.exception, lists.continue_), (vec![0x6000, 0x5000], vec![0x8000, 0x8100]));
        assert!(ctx.shared.borrow().nt.vectored_count.any());
        // Each name removes from its own list only.
        assert_eq!(nt(&ctx, &mut memory, "RtlRemoveVectoredContinueHandler", &[rtl]), 0);
        assert_eq!(nt(&ctx, &mut memory, "RemoveVectoredExceptionHandler", &[rtl]), 1);
        assert_eq!(nt(&ctx, &mut memory, "RtlRemoveVectoredExceptionHandler", &[rtl_continue]), 0);
        assert_eq!(nt(&ctx, &mut memory, "RtlRemoveVectoredContinueHandler", &[continue_]), 1);
        assert_eq!(nt(&ctx, &mut memory, "RemoveVectoredContinueHandler", &[rtl_continue]), 1);
        let lists = super::exception_handlers(&ctx);
        assert_eq!((lists.exception, lists.continue_), (vec![0x6000], vec![]));
        // They raise OutputDebugString's exception as KERNEL32's do.
        nt(&ctx, &mut memory, "OutputDebugStringA", &[HELLO as u64]);
        assert_eq!(memory.seen.iter().map(|seen| seen.0).collect::<Vec<_>>(), [0x6000]);
    }

    #[test]
    fn ntdlls_rtl_vectored_names_are_exported_for_both_widths() {
        for (name, count) in [
            ("RtlAddVectoredExceptionHandler", 2),
            ("RtlRemoveVectoredExceptionHandler", 1),
            ("RtlAddVectoredContinueHandler", 2),
            ("RtlRemoveVectoredContinueHandler", 1),
        ] {
            assert_eq!(super::arg_count(name), Some(count), "{name}");
            // In NTDLL's export table (programs that read it themselves).
            assert!(super::NTDLL_EXPORTS.contains(&name), "{name}");
            // And to 32-bit callers through the stdcall path (`x86`).
            assert_eq!(crate::win32::x86::arg_count("ntdll.dll", name), Some(count), "{name}");
        }
    }

    #[test]
    fn flush_process_write_buffers_is_a_barrier_on_every_processor() {
        // CoreCLR sets "a collection waits", calls FlushProcessWriteBuffers,
        // then reads each thread's GC mode; the threads set their mode and
        // read the flag with no fence of their own. The call doing nothing
        // let a thread on another processor run on in cooperative mode
        // while the collector moved its objects (#468): it asks the
        // platform for the barrier (on bare metal an interrupt to every
        // other processor, answered).
        use crate::kernel::pe::ImportName;
        use crate::win32::nt6::testing::Sparse;
        let ctx = crate::win32::ApiContext::default();
        let mut m = Sparse::new(8);
        for dll in ["KERNEL32.dll", "api-ms-win-core-processthreads-l1-1-0.dll"] {
            let before = crate::platform::barrier::count();
            crate::kernel::syscall::SystemCalls::call(&ctx, &mut m, dll, &ImportName::ByName("FlushProcessWriteBuffers".into()), &crate::kernel::syscall::Args::from_wide(&[], true), 0).unwrap();
            assert!(crate::platform::barrier::count() > before, "{dll}: the barrier was asked for");
        }
    }
}
