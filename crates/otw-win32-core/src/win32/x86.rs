//! The functions OTW first wrote for 64-bit programs (`nt`, `nt6`, `ipc`:
//! the native API, the KERNEL32 additions of Vista and later, completion
//! ports and pipes), for 32-bit callers too (#166).
//!
//! The 64-bit path reaches every function those modules have, by name. The
//! 32-bit path reached only the ones on short lists of its own
//! (`NT_FOR_32_BIT`, `NT6_FOR_32_BIT`, ...), each added when a program
//! stopped at one: 32-bit Firefox imports 206 functions the 64-bit path
//! had and the 32-bit one did not, `QueryUnbiasedInterruptTime` the first
//! it called. The implementations already lay out their structures by
//! the process's pointer size (`GuestMemory::ptr_size`, `write_ptr`), so
//! a function the 32-bit tables do not have comes here last, after every
//! 32-bit handler, and gets the same code.
//!
//! What differs is the stack: each argument is one 4-byte slot, except a
//! 64-bit integer passed by value, which takes two (`joined`); the callee
//! removes them (`stdcall`), except for the C library's functions NTDLL
//! exports (`cdecl`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

/// What only 64-bit Windows exports: the function tables of generated
/// code. A 32-bit NTDLL has none of them, so neither does OTW's.
const ONLY_X64: &[&str] = &[
    "RtlAddFunctionTable",
    "RtlDeleteFunctionTable",
    "RtlAddGrowableFunctionTable",
    "RtlGrowFunctionTable",
    "RtlDeleteGrowableFunctionTable",
    "RtlInstallFunctionTableCallback",
    "RtlLookupFunctionEntry",
    "RtlVirtualUnwind",
];

/// The arguments that are 64-bit integers passed by value: two stack
/// slots each, low half first. Event tracing's REGHANDLE is a ULONGLONG.
fn joined(name: &str) -> &'static [usize] {
    match name {
        "EventWrite" | "EventUnregister" | "EventSetInformation" | "EventWriteTransfer" | "EventWriteEx"
        | "EventEnabled" | "EventProviderEnabled" => &[0],
        // NTDLL's names of the same functions (#2198).
        "EtwEventWrite" | "EtwEventUnregister" | "EtwEventSetInformation" | "EtwEventWriteTransfer" | "EtwEventEnabled" => &[0],
        // The view's offset in the section (a ULONG64).
        "MapViewOfFileNuma2" | "MapViewOfFile2" => &[2],
        "MapViewOfFile3" | "MapViewOfFile3FromApp" => &[3],
        // The same and a section's size (#2260).
        _ if !crate::win32::nt6::from_app::joined(name).is_empty() => crate::win32::nt6::from_app::joined(name),
        // NTDLL's 64-bit values (#2255).
        _ if !crate::win32::ntdll_more::joined(name).is_empty() => crate::win32::ntdll_more::joined(name),
        // DBGHELP's addresses (DWORD64), #1613.
        _ => crate::win32::dbghelp::joined(name),
    }
}

/// The caller removes the arguments: NTDLL's C library functions.
fn cdecl(name: &str) -> bool {
    matches!(name, "memcpy" | "memmove" | "memset" | "memcmp")
}

/// The function's argument count as the shared code reads them (one per
/// argument, whatever its width), if the shared modules have it.
fn wide_count(name: &str) -> Option<usize> {
    if ONLY_X64.contains(&name) {
        return None;
    }
    crate::win32::ipc::arg_count(name)
        .or_else(|| crate::win32::nt::arg_count(name))
        .or_else(|| crate::win32::nt6::arg_count(name))
}

/// Whether a 32-bit import of `dll!name` comes here: the shared modules
/// have it, and it is not the C runtime's (`msvcrt`, `ucrt`: their own
/// 32-bit paths).
pub fn serves(dll: &str, name: &str) -> bool {
    let host = crate::win32::api_set_host(dll).unwrap_or(dll);
    !crate::win32::crt_base::is_msvcrt(host) && !crate::win32::is_ucrt(host) && wide_count(name).is_some()
}

/// The 32-bit stack slots the function's arguments take.
pub fn arg_count(dll: &str, name: &str) -> Option<usize> {
    if !serves(dll, name) {
        return None;
    }
    wide_count(name).map(|count| count + joined(name).len())
}

/// The arguments as the shared code reads them: the slots of a 64-bit
/// argument joined.
fn widen(name: &str, count: usize, slots: &[u32]) -> Vec<u64> {
    let joined = joined(name);
    let slot = |i: usize| u64::from(slots.get(i).copied().unwrap_or(0));
    let mut wide = Vec::with_capacity(count);
    let mut at = 0;
    for index in 0..count {
        if joined.contains(&index) {
            wide.push(slot(at) | slot(at + 1) << 32);
            at += 2;
        } else {
            wide.push(slot(at));
            at += 1;
        }
    }
    wide
}

/// Call `name` for a 32-bit caller (`args`: its stack slots). In the
/// order the 64-bit path tries them: pipes and ports (`ipc`, which
/// answers only for its own handles), then `nt`, then `nt6`.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let slots = arg_count(dll, name)?;
    let count = wide_count(name)?;
    let wide = widen(name, count, args);
    crate::win32::ipc::adopt_files(ctx, &wide);
    let outcome = crate::win32::ipc::call(ctx, memory, name, &wide)
        .or_else(|| crate::win32::nt::call(ctx, memory, name, &wide))
        .or_else(|| crate::win32::nt6::call(ctx, memory, name, &wide))?;
    // (A proxy's method takes off as many slots as the method has, #1622.)
    let pops = if cdecl(name) { 0 } else if crate::win32::nt6::proxy::is_method(name) { outcome.arg_count } else { slots };
    if std::env::var_os("OTW_TRACE_X86").is_some() {
        eprintln!("[x86] {dll}!{name}{:x?} = {:#x}", &args[..slots.min(args.len())], outcome.value);
    }
    Some(ApiOutcome { arg_count: pops, ..outcome })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use crate::kernel::pe::ImportName;
    use crate::kernel::syscall::{Args, SystemCalls};
    use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

    fn import(name: &str) -> ImportName {
        ImportName::ByName(name.into())
    }

    /// A 32-bit call through the subsystem's entry point, as the CPU
    /// backends make it: the value and the slots the callee removes.
    fn call32(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> (u32, usize) {
        let count = SystemCalls::arg_count(ctx, dll, &import(name)).unwrap_or_else(|| panic!("{dll}!{name} is missing for 32-bit callers"));
        assert_eq!(count, args.len(), "{name}'s slots");
        let outcome = SystemCalls::call(ctx, memory, dll, &import(name), &Args::narrow(args), 0).unwrap_or_else(|| panic!("{dll}!{name} was not dispatched"));
        (outcome.value, outcome.arg_count)
    }

    #[test]
    fn map_generic_mask_reaches_32_bit_callers() {
        // Thunderbird imports it (#1885): two stack slots, the mask mapped.
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        for (i, word) in [0x0012_0089u32, 0x0012_0116, 0x0012_00A0, 0x001F_01FF].into_iter().enumerate() {
            m.write_u32(0x200 + 4 * i as u32, word).unwrap();
        }
        m.write_u32(0x100, 0xFFFF_FFFF).unwrap();
        assert_eq!(call32(&ctx, &mut m, "ADVAPI32.dll", "MapGenericMask", &[0x100, 0x200]).1, 2);
        assert_eq!(m.read_u32(0x100), Some(0x0FFF_FFFF));
    }

    #[test]
    fn query_unbiased_interrupt_time_reaches_32_bit_firefox() {
        // #166: mozglue's initialiser, through the API set and KERNEL32.
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        for dll in ["api-ms-win-core-realtime-l1-1-0.dll", "KERNEL32.dll"] {
            m.write_bytes(0x100, &[0xEE; 8]).unwrap();
            assert_eq!(call32(&ctx, &mut m, dll, "QueryUnbiasedInterruptTime", &[0x100]), (1, 1));
            let time = m.read_u64(0x100).unwrap();
            assert_eq!(time % 10_000, 0, "100 ns units of whole milliseconds: {time:#x}");
            assert_ne!(time, 0xEEEE_EEEE_EEEE_EEEE);
        }
        assert_eq!(call32(&ctx, &mut m, "api-ms-win-core-realtime-l1-1-1.dll", "QueryUnbiasedInterruptTimePrecise", &[0x100]), (1, 1));
    }

    #[test]
    fn every_import_of_32_bit_firefox_the_64_bit_path_had_reaches_32_bit_callers() {
        // The audit's list (#166): every import of 32-bit Firefox 161.0's
        // folder the 64-bit path had and the 32-bit path did not, with the
        // stack slots a 32-bit caller pushes (and a stdcall callee
        // removes), as Windows' prototypes have them. (RtlCaptureContext
        // is left out: OTW's fills in an x64 CONTEXT.)
        let ctx = ApiContext::default();
        for (dll, name, slots) in [
            ("ADVAPI32.dll", "AddAccessAllowedAce", 4), ("KERNEL32.dll", "AddDllDirectory", 1),
            ("ADVAPI32.dll", "AddMandatoryAce", 5), ("kernel32.dll", "AddVectoredExceptionHandler", 2),
            ("ext-ms-win-rtcore-ntuser-dpi-l1-2-0.dll", "AreDpiAwarenessContextsEqual", 2),
            ("kernel32.dll", "CancelIoEx", 2),
            ("api-ms-win-core-threadpool-l1-2-0.dll", "CloseThreadpoolTimer", 1),
            ("api-ms-win-core-threadpool-l1-2-0.dll", "CloseThreadpoolWait", 1),
            ("OLE32.dll", "CoCreateFreeThreadedMarshaler", 2), ("ole32.dll", "CoGetApartmentType", 2),
            ("ole32.dll", "CoGetObjectContext", 2), ("KERNEL32.dll", "CopyFile2", 3), ("ADVAPI32.dll", "CopySid", 3),
            ("OLE32.dll", "CoReleaseMarshalData", 1), ("api-ms-win-core-synch-l1-1-0.dll", "CreateEventExW", 4),
            ("api-ms-win-core-file-l1-2-0.dll", "CreateFile2", 5), ("kernel32.dll", "CreateIoCompletionPort", 4),
            ("kernel32.dll", "CreateMemoryResourceNotification", 1), ("kernel32.dll", "CreateRemoteThread", 7),
            ("api-ms-win-core-synch-l1-1-0.dll", "CreateSemaphoreExW", 6),
            ("KERNEL32.dll", "CreateSymbolicLinkW", 3), ("KERNEL32.dll", "CreateSymbolicLinkA", 3),
            ("api-ms-win-core-threadpool-l1-2-0.dll", "CreateThreadpoolTimer", 3),
            ("api-ms-win-core-threadpool-l1-2-0.dll", "CreateThreadpoolWait", 3),
            ("kernel32.dll", "CreateWaitableTimerExA", 4), ("kernel32.dll", "CreateWaitableTimerExW", 4),
            ("KERNEL32.dll", "DeleteProcThreadAttributeList", 1), ("dwmapi.dll", "DwmExtendFrameIntoClientArea", 2),
            ("dwmapi.dll", "DwmFlush", 0), ("dwmapi.dll", "DwmGetCompositionTimingInfo", 2),
            ("user32.dll", "EnumDisplayDevicesW", 4), ("KERNEL32.dll", "EnumSystemLocalesEx", 4),
            ("advapi32.dll", "EventRegister", 4), ("advapi32.dll", "EventSetInformation", 5),
            ("advapi32.dll", "EventUnregister", 2), ("advapi32.dll", "EventWrite", 5),
            ("advapi32.dll", "EventWriteTransfer", 7),
            ("api-ms-win-core-processthreads-l1-1-1.dll", "FlushInstructionCache", 3),
            ("KERNEL32.dll", "FlushProcessWriteBuffers", 0), ("GDI32.dll", "GdiFlush", 0),
            ("ext-ms-win-rtcore-ntuser-dpi-l1-2-0.dll", "GetAwarenessFromDpiAwarenessContext", 1),
            ("kernel32.dll", "GetComputerNameExA", 3), ("kernel32.dll", "GetCurrentApplicationUserModelId", 2),
            ("api-ms-win-appmodel-runtime-l1-1-0.dll", "GetCurrentPackageFullName", 2),
            ("shell32.dll", "GetCurrentProcessExplicitAppUserModelID", 1),
            ("kernel32.dll", "GetCurrentProcessorNumber", 0), ("user32.dll", "GetDisplayConfigBufferSizes", 3),
            ("api-ms-win-shcore-scaling-l1-1-1.dll", "GetDpiForMonitor", 4),
            ("ext-ms-win-rtcore-ntuser-dpi-l1-2-0.dll", "GetDpiForSystem", 0), ("user32.dll", "GetDpiForWindow", 1),
            ("kernel32.dll", "GetGeoInfoW", 5), ("user32.dll", "GetGUIThreadInfo", 2),
            ("GDI32.dll", "GetICMProfileW", 3), ("user32.dll", "GetLastInputInfo", 1),
            ("ADVAPI32.dll", "GetLengthSid", 1), ("kernel32.dll", "GetLogicalProcessorInformation", 2),
            ("KERNEL32.dll", "GetLogicalProcessorInformationEx", 3), ("KERNEL32.dll", "GetMaximumProcessorCount", 1),
            ("user32.dll", "GetMessageExtraInfo", 0), ("kernel32.dll", "GetOverlappedResult", 4),
            ("kernel32.dll", "GetOverlappedResultEx", 5), ("KERNEL32.dll", "GetProcessHeaps", 2),
            ("kernel32.dll", "GetQueuedCompletionStatus", 5), ("kernel32.dll", "GetQueuedCompletionStatusEx", 6),
            ("GDI32.dll", "GetRandomRgn", 3), ("ADVAPI32.dll", "GetSecurityDescriptorControl", 3),
            ("ADVAPI32.dll", "GetSecurityInfo", 8), ("kernel32.dll", "GetSystemCpuSetInformation", 5),
            ("USER32.dll", "GetSystemMetricsForDpi", 2),
            ("api-ms-win-core-processthreads-l1-1-1.dll", "GetThreadContext", 2),
            ("ext-ms-win-rtcore-ntuser-dpi-l1-2-0.dll", "GetThreadDpiAwarenessContext", 0),
            ("kernel32.dll", "GetThreadGroupAffinity", 2),
            ("api-ms-win-core-processthreads-l1-1-0.dll", "GetThreadId", 1), ("kernel32.dll", "GetThreadTimes", 5),
            ("KERNEL32.dll", "GetUserDefaultLocaleName", 2), ("kernel32.dll", "GetUserGeoID", 1),
            ("ext-ms-win-rtcore-ntuser-dpi-l1-2-0.dll", "GetWindowDpiAwarenessContext", 1),
            ("IMM32.dll", "ImmGetDescriptionW", 3), ("IMM32.dll", "ImmGetIMEFileNameW", 3),
            ("KERNEL32.dll", "InitializeProcThreadAttributeList", 4), ("secur32.dll", "InitSecurityInterfaceW", 0),
            ("user32.dll", "InSendMessageEx", 1), ("kernel32.dll", "InterlockedPopEntrySList", 1),
            ("api-ms-win-core-interlocked-l1-1-0.dll", "InterlockedPushEntrySList", 2),
            ("ADVAPI32.dll", "IsValidSecurityDescriptor", 1), ("ADVAPI32.dll", "IsValidSid", 1),
            ("KERNEL32.dll", "IsWow64Process2", 3), ("kernel32.dll", "K32QueryWorkingSet", 3),
            ("kernel32.dll", "LockFileEx", 6), ("ntdll.dll", "memcmp", 3), ("ntdll.dll", "memcpy", 3),
            ("ntdll.dll", "memmove", 3), ("ntdll.dll", "memset", 3), ("ntdll.dll", "NtCancelIoFileEx", 3),
            ("ntdll.dll", "NtClose", 1), ("ntdll.dll", "NtDeviceIoControlFile", 10),
            ("ntdll.dll", "NtDuplicateObject", 7), ("ntdll.dll", "NtMapViewOfSection", 10),
            ("ntdll.dll", "NtOpenDirectoryObject", 3), ("ntdll.dll", "NtOpenFile", 6), ("ntdll.dll", "NtOpenKey", 3),
            ("ntdll.dll", "NtQueryDirectoryObject", 7), ("ntdll.dll", "NtQueryInformationProcess", 5),
            ("ntdll.dll", "NtQueryInformationThread", 5), ("ntdll.dll", "NtQueryObject", 5), ("ntdll.dll", "NtQueryVirtualMemory", 6),
            ("ntdll.dll", "NtReadFile", 9), ("ntdll.dll", "NtReadVirtualMemory", 5),
            ("ntdll.dll", "NtUnmapViewOfSection", 2), ("ntdll.dll", "NtWriteFile", 9),
            ("api-ms-win-core-path-l1-1-0.dll", "PathCchCanonicalize", 3),
            ("api-ms-win-core-path-l1-1-0.dll", "PathCchCombine", 4),
            ("api-ms-win-core-path-l1-1-0.dll", "PathCchRemoveBackslash", 2),
            ("api-ms-win-core-path-l1-1-0.dll", "PathCchRemoveFileSpec", 2),
            ("kernel32.dll", "PostQueuedCompletionStatus", 4), ("bcryptprimitives.dll", "ProcessPrng", 2),
            ("KERNEL32.dll", "QueryDepthSList", 1), ("kernel32.dll", "QueryProcessCycleTime", 2),
            ("kernel32.dll", "QueryThreadCycleTime", 2),
            ("api-ms-win-core-realtime-l1-1-0.dll", "QueryUnbiasedInterruptTime", 1),
            ("api-ms-win-core-realtime-l1-1-1.dll", "QueryUnbiasedInterruptTimePrecise", 1),
            ("api-ms-win-core-errorhandling-l1-1-2.dll", "RaiseFailFastException", 3),
            ("user32.dll", "RegisterDeviceNotificationW", 3), ("user32.dll", "RegisterPowerSettingNotification", 3),
            ("user32.dll", "RegisterTouchWindow", 2), ("advapi32.dll", "RegisterTraceGuidsW", 8),
            ("kernel32.dll", "RegisterWaitForSingleObject", 6), ("KERNEL32.dll", "RemoveDllDirectory", 1),
            ("kernel32.dll", "RemoveVectoredExceptionHandler", 1), ("kernel32.dll", "ResolveLocaleName", 3),
            ("api-ms-win-core-winrt-l1-1-0.dll", "RoActivateInstance", 2),
            ("api-ms-win-core-winrt-l1-1-0.dll", "RoUninitialize", 0),
            ("ntdll.dll", "RtlAcquireSRWLockExclusive", 1), ("ntdll.dll", "RtlAcquireSRWLockShared", 1),
            ("ntdll.dll", "RtlAllocateHeap", 3), ("ntdll.dll", "RtlAnsiStringToUnicodeString", 3),
            ("api-ms-win-core-rtlsupport-l1-1-0.dll", "RtlCaptureStackBackTrace", 4),
            ("api-ms-win-core-rtlsupport-l1-2-0.dll", "RtlCompareMemory", 3),
            ("ntdll.dll", "RtlCompareUnicodeString", 3), ("ntdll.dll", "RtlDuplicateUnicodeString", 3),
            ("ntdll.dll", "RtlEqualUnicodeString", 3), ("ntdll.dll", "RtlFreeHeap", 3),
            ("ntdll.dll", "RtlFreeUnicodeString", 1), ("ntdll.dll", "RtlGetLastWin32Error", 0),
            ("ntdll.dll", "RtlInitAnsiString", 2), ("ntdll.dll", "RtlInitUnicodeString", 2),
            ("ntdll.dll", "RtlNtStatusToDosError", 1), ("ntdll.dll", "RtlQueryPerformanceCounter", 1),
            ("ntdll.dll", "RtlReAllocateHeap", 4), ("ntdll.dll", "RtlReleaseSRWLockExclusive", 1),
            ("ntdll.dll", "RtlReleaseSRWLockShared", 1), ("ntdll.dll", "RtlRunOnceExecuteOnce", 4),
            ("ntdll.dll", "RtlRunOnceInitialize", 1), ("ntdll.dll", "RtlSetLastWin32Error", 1),
            ("ntdll.dll", "RtlSleepConditionVariableSRW", 4), ("ntdll.dll", "RtlWakeAllConditionVariable", 1),
            ("api-ms-win-core-processenvironment-l1-1-0.dll", "SearchPathW", 6),
            ("shell32.dll", "SetCurrentProcessExplicitAppUserModelID", 1),
            ("KERNEL32.dll", "SetDefaultDllDirectories", 1), ("kernel32.dll", "SetFileInformationByHandle", 4),
            ("kernel32.dll", "SetProcessShutdownParameters", 2), ("KERNEL32.dll", "SetThreadAffinityMask", 2),
            ("KERNEL32.dll", "SetThreadContext", 2),
            ("api-ms-win-core-processthreads-l1-1-3.dll", "SetThreadDescription", 2),
            ("ext-ms-win-rtcore-ntuser-dpi-l1-2-0.dll", "SetThreadDpiAwarenessContext", 1),
            ("kernel32.dll", "SetThreadErrorMode", 2), ("KERNEL32.dll", "SetThreadGroupAffinity", 3),
            ("KERNEL32.dll", "SetThreadInformation", 4),
            ("api-ms-win-core-threadpool-l1-2-0.dll", "SetThreadpoolTimer", 4),
            ("api-ms-win-core-threadpool-l1-2-0.dll", "SetThreadpoolWait", 3),
            ("kernel32.dll", "SetThreadStackGuarantee", 1), ("setupapi.dll", "SetupDiDestroyDeviceInfoList", 1),
            ("setupapi.dll", "SetupDiEnumDeviceInfo", 3), ("setupapi.dll", "SetupDiGetClassDevsW", 4),
            ("api-ms-win-core-synch-l1-1-0.dll", "SetWaitableTimerEx", 7), ("user32.dll", "SetWinEventHook", 7),
            ("shell32.dll", "SHGetPropertyStoreForWindow", 3), ("kernel32.dll", "SignalObjectAndWait", 4),
            ("api-ms-win-core-processthreads-l1-1-0.dll", "SwitchToThread", 0),
            ("ADVAPI32.dll", "SystemFunction036", 2), ("winmm.dll", "timeBeginPeriod", 1),
            ("winmm.dll", "timeEndPeriod", 1), ("winmm.dll", "timeGetDevCaps", 2), ("winmm.dll", "timeGetTime", 0),
            ("user32.dll", "UnhookWinEvent", 1), ("kernel32.dll", "UnlockFileEx", 5),
            ("user32.dll", "UnregisterDeviceNotification", 1),
            ("user32.dll", "UnregisterPowerSettingNotification", 1), ("kernel32.dll", "UnregisterWait", 1),
            ("kernel32.dll", "UnregisterWaitEx", 2), ("KERNEL32.dll", "UpdateProcThreadAttribute", 7),
            ("KERNEL32.dll", "VirtualAllocEx", 5), ("KERNEL32.dll", "VirtualFreeEx", 4),
            ("kernel32.dll", "VirtualProtectEx", 5), ("kernel32.dll", "VirtualQueryEx", 4),
            ("kernel32.dll", "VirtualUnlock", 2),
            ("api-ms-win-core-threadpool-l1-2-0.dll", "WaitForThreadpoolTimerCallbacks", 2),
            ("api-ms-win-core-threadpool-l1-2-0.dll", "WaitForThreadpoolWaitCallbacks", 2),
            ("api-ms-win-core-synch-l1-2-0.dll", "WaitOnAddress", 4),
            ("api-ms-win-core-synch-l1-2-0.dll", "WakeByAddressAll", 1),
            ("api-ms-win-core-synch-l1-2-0.dll", "WakeByAddressSingle", 1),
            ("KERNEL32.dll", "WerRegisterRuntimeExceptionModule", 2),
            ("KERNEL32.dll", "WerUnregisterRuntimeExceptionModule", 2), ("kernel32.dll", "WriteProcessMemory", 5),
            ("WTSAPI32.dll", "WTSRegisterSessionNotification", 2),
            ("WTSAPI32.dll", "WTSUnRegisterSessionNotification", 1),
        ] {
            assert_eq!(SystemCalls::arg_count(&ctx, dll, &import(name)), Some(slots), "{dll}!{name}");
        }
        // What only 64-bit Windows exports stays missing; the C runtimes
        // keep their own paths.
        assert_eq!(SystemCalls::arg_count(&ctx, "ntdll.dll", &import("RtlAddFunctionTable")), None);
        assert!(!super::serves("msvcrt.dll", "memcpy"));
        assert!(!super::serves("api-ms-win-crt-string-l1-1-0.dll", "memcpy"));
    }

    #[test]
    fn structures_are_laid_out_for_32_bit_callers() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        // UNICODE_STRING: lengths, then a 4-byte buffer pointer at +4.
        let text: Vec<u8> = "abc\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        m.write_bytes(0x200, &text).unwrap();
        m.write_bytes(0x100, &[0xEE; 16]).unwrap();
        assert_eq!(call32(&ctx, &mut m, "ntdll.dll", "RtlInitUnicodeString", &[0x100, 0x200]), (0, 2));
        assert_eq!(m.read_bytes(0x100, 12).unwrap(), [6, 0, 8, 0, 0x00, 0x02, 0, 0, 0xEE, 0xEE, 0xEE, 0xEE]);
        // SLIST_HEADER: the first entry, then the depth (8 bytes in all);
        // an entry's link is 4 bytes.
        m.write_bytes(0x300, &[0; 8]).unwrap();
        assert_eq!(call32(&ctx, &mut m, "kernel32.dll", "InterlockedPushEntrySList", &[0x300, 0x400]), (0, 2));
        assert_eq!(call32(&ctx, &mut m, "kernel32.dll", "InterlockedPushEntrySList", &[0x300, 0x410]), (0x400, 2));
        assert_eq!(m.read_u32(0x300), Some(0x410));
        assert_eq!(m.read_bytes(0x304, 2).unwrap(), [2, 0]);
        assert_eq!(m.read_u32(0x410), Some(0x400));
        assert_eq!(call32(&ctx, &mut m, "kernel32.dll", "QueryDepthSList", &[0x300]), (2, 1));
    }

    #[test]
    fn is_wow64_process2_agrees_with_is_wow64_process_for_a_32_bit_process() {
        // Firefox's 32-bit maintenance service installer (NSIS) asks
        // IsWow64Process2 where it is there; with "not under WOW64" it
        // took itself for a 32-bit Windows and installed nothing.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        let mut m = Sparse::new(4);
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "IsWow64Process", &[u32::MAX, 0x100]), (1, 2));
        assert_eq!(m.read_u32(0x100), Some(1));
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "IsWow64Process2", &[u32::MAX, 0x200, 0x204]), (1, 3));
        assert_eq!(m.read_bytes(0x200, 2).unwrap(), 0x014Cu16.to_le_bytes(), "IMAGE_FILE_MACHINE_I386");
        assert_eq!(m.read_bytes(0x204, 2).unwrap(), 0x8664u16.to_le_bytes(), "IMAGE_FILE_MACHINE_AMD64");
    }

    #[test]
    fn a_64_bit_handle_by_value_takes_two_slots_and_the_c_library_is_cdecl() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        // EventRegister writes the 64-bit REGHANDLE; EventWrite and
        // EventUnregister take it in two slots and remove all of them.
        assert_eq!(call32(&ctx, &mut m, "advapi32.dll", "EventRegister", &[0x100, 0, 0, 0x200]), (0, 4));
        let handle = m.read_u64(0x200).unwrap();
        assert_ne!(handle, 0);
        assert_eq!(call32(&ctx, &mut m, "advapi32.dll", "EventWrite", &[handle as u32, (handle >> 32) as u32, 0x300, 0, 0]), (0, 5));
        assert_eq!(call32(&ctx, &mut m, "advapi32.dll", "EventUnregister", &[handle as u32, (handle >> 32) as u32]), (0, 2));
        assert_eq!(super::widen("EventWrite", 4, &[1, 2, 3, 4, 5]), [0x2_0000_0001, 3, 4, 5]);
        // memcpy: the caller removes its three arguments.
        m.write_bytes(0x400, b"otw!").unwrap();
        assert_eq!(call32(&ctx, &mut m, "ntdll.dll", "memcpy", &[0x500, 0x400, 4]), (0x500, 0));
        assert_eq!(m.read_bytes(0x500, 4).unwrap(), b"otw!");
    }

    #[test]
    fn read_process_memory_reads_for_a_32_bit_caller() {
        // Win95's answer (one process, nothing to read: ERROR_NO_MORE_FILES)
        // stopped 32-bit Firefox's broker reading its child's PEB, and
        // its GPU process failed to start with 0x80070012 (#194).
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        let mut m = Sparse::new(4);
        m.write_bytes(0x300, b"MZ").unwrap();
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "ReadProcessMemory", &[u32::MAX, 0x300, 0x400, 2, 0x500]), (1, 5));
        assert_eq!(m.read_bytes(0x400, 2).unwrap(), b"MZ");
        assert_eq!(m.read_u32(0x500), Some(2));
    }

    #[test]
    fn a_32_bit_nt_programs_peb_names_its_image() {
        // 32-bit Firefox's broker reads ImageBaseAddress (PEB + 8) in its
        // child and checks `MZ` there before it intercepts anything (#194).
        let mut ctx = ApiContext::default();
        ctx.image_base = 0x40_0000;
        ctx.shared.borrow_mut().needs_nt = true;
        let pid = ctx.shared.borrow().pid;
        let mut m = Sparse::new(4);
        let peb = 0x7FFE_A000;
        m.write_u32(crate::kernel::layout::TIB_BASE + 0x30, peb).unwrap();
        assert_eq!(SystemCalls::starting(&ctx, &mut m), None);
        crate::win32::remote::close(pid);
        assert_eq!(m.read_u32(peb + 8), Some(0x40_0000));
    }

    #[test]
    fn a_32_bit_wait_goes_to_a_thread_of_its_own() {
        // A 32-bit process's RegisterWaitForSingleObject makes a thread to
        // wait and call back, as a 64-bit one's does (#237); before, it
        // handed back a wait that never fired. Without a CPU no thread can
        // be made here: the call fails, and removes its 6 slots (stdcall).
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        let mut m = Sparse::new(4);
        let (event, _) = call32(&ctx, &mut m, "KERNEL32.dll", "CreateEventW", &[0, 1, 0, 0]);
        assert_ne!(event, 0);
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "RegisterWaitForSingleObject", &[0x100, event, 0x1000, 0, u32::MAX, 0]), (0, 6));
        // Firefox's launcher unregisters its wait on the browser process
        // with UnregisterWaitEx(wait, event) (#207): both forms reach the
        // waits, a wait this process does not have is gone already.
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "UnregisterWaitEx", &[0x5A17, event]), (1, 2));
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "UnregisterWaitEx", &[0x5A17, u32::MAX]), (1, 2));
        assert_eq!(call32(&ctx, &mut m, "KERNEL32.dll", "UnregisterWait", &[0x5A17]), (1, 1));
    }

    #[test]
    fn a_32_bit_programs_section_basic_information_is_16_bytes() {
        // Chromium's IsSectionSafeToMap in 32-bit Firefox: NtQuerySection
        // with a 16-byte SECTION_BASIC_INFORMATION (base, attributes,
        // size), attributes SEC_COMMIT. Asked for 24 bytes, every shared
        // memory handle was "not safe to map" and the process ended (#207).
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().needs_nt = true;
        let mut m = Sparse::new(4);
        let (section, _) = call32(&ctx, &mut m, "KERNEL32.dll", "CreateFileMappingW", &[u32::MAX, 0, 4, 0, 0x10000, 0]);
        assert_ne!(section, 0);
        m.write_bytes(0x100, &[0xEE; 24]).unwrap();
        assert_eq!(call32(&ctx, &mut m, "ntdll.dll", "NtQuerySection", &[section, 0, 0x100, 16, 0x200]), (0, 5));
        assert_eq!(m.read_u32(0x104), Some(0x0800_0000), "SEC_COMMIT, right after a 4-byte base");
        assert_eq!(m.read_u64(0x108), Some(0x10000));
        assert_eq!(m.read_u32(0x200), Some(16));
        assert_eq!(m.read_u32(0x110), Some(0xEEEE_EEEE), "nothing past the 16 bytes");
        assert_eq!(call32(&ctx, &mut m, "ntdll.dll", "NtQuerySection", &[section, 0, 0x100, 12, 0x200]).0, 0xC000_0004);
        // A 64-bit process's is 24 bytes: the attributes after an 8-byte
        // base.
        let mut wide = Sparse::new(8);
        assert_eq!(crate::win32::ipc::section_basic_information(&mut wide, 0x100, 24, 0x200, 0x2000), 0);
        assert_eq!((wide.read_u32(0x108), wide.read_u64(0x110), wide.read_u32(0x200)), (Some(0x0800_0000), Some(0x2000), Some(24)));
        assert_eq!(crate::win32::ipc::section_basic_information(&mut wide, 0x100, 16, 0, 0x2000), 0xC000_0004);
    }
}
