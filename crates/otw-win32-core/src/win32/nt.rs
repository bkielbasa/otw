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
    win32::{unicode, vmem, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

mod system;
mod debug_string;
mod rtl;
pub(in crate::win32) mod rtl_native;
mod hstring;
mod exports;
pub mod win32u;
mod security;
mod remote;
pub mod own_memory;
mod thread_info;
#[cfg(test)]
pub(crate) mod thread_info_tests;
#[cfg(test)]
mod win32u_tests;
#[cfg(test)]
mod system_tests;
#[cfg(test)]
mod call_tests;
#[cfg(test)]
mod hstring_tests;
#[cfg(test)]
mod security_tests;
#[cfg(test)]
mod exports_tests;
#[cfg(test)]
mod exports_detour_tests;
#[cfg(test)]
mod rtl_tests;
#[cfg(test)]
mod debug_string_tests;
#[cfg(test)]
mod create_file2_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod high_view_tests;

#[cfg(test)]
pub(super) mod va_tests;
#[cfg(test)]
mod alloc_high_tests;
#[cfg(test)]
mod vectored_high_tests;

pub use self::{system::*, debug_string::*, hstring::*, exports::*, security::*};
use self::{rtl::*, remote::*};
pub use self::rtl::dos_error;

const STATUS_SUCCESS: u64 = 0;
const STATUS_NOT_IMPLEMENTED: u64 = 0xC000_0002;
const STATUS_INVALID_INFO_CLASS: u64 = 0xC000_0003;
const STATUS_INFO_LENGTH_MISMATCH: u64 = 0xC000_0004;
const STATUS_ACCESS_DENIED: u64 = 0xC000_0022;
/// What GetQueuedCompletionStatus fails with when its port is closed
/// while it waits.
pub const ERROR_ABANDONED_WAIT_0: u32 = 735;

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
    /// Completion ports' packets (bytes, key, overlapped, when queued,
    /// whether PostQueuedCompletionStatus posted it).
    pub ports: HashMap<u32, VecDeque<(u32, u64, u64, std::time::Instant, bool)>>,
    /// Whether the packet GetQueuedCompletionStatus took last was posted
    /// by PostQueuedCompletionStatus (its status is 0, its OVERLAPPED
    /// the program's: `pipe1518.c x-port-post`, #1544).
    pub taken_posted: bool,
    /// Vectored exception handlers, first to call first.
    pub vectored: Vec<(u32, u64)>,
    /// Vectored continue handlers (AddVectoredContinueHandler), first to
    /// call first: called when a handler goes on at the context (#284).
    pub continue_handlers: Vec<(u32, u64)>,
    /// Their count, for a call made without the lock (`lockless`).
    pub vectored_count: std::sync::Arc<crate::win32::lockless::VectoredHandlers>,
    next_vectored: u32,
    /// Function tables added for generated code.
    pub function_tables: crate::win32::function_tables::FunctionTables,
    /// Where OTW's machine code that makes no frame lies (C runtime and
    /// KERNEL32 leaves placed in the program, `native::placed_at`): [start,
    /// end) ranges. An exception there unwinds as from a leaf (#262).
    pub native_leaves: Vec<(u64, u64)>,
    /// The COM apartment of each thread that joined one: 0 single-threaded,
    /// 1 multithreaded.
    pub apartments: HashMap<u32, u32>,
    /// Each module's delay-loaded imports, (dll in lower case, name).
    pub delay_imports: HashMap<u32, std::collections::HashSet<(String, String)>>,
    /// Object directory handles (NtCreateDirectoryObject) and their
    /// native paths (`ntobject`, #1894).
    pub directories: HashMap<u32, String>,
    /// Symbolic link handles (NtCreateSymbolicLinkObject,
    /// NtOpenSymbolicLinkObject) and the links' names (`ntobject`, #1999).
    pub links: HashMap<u32, String>,
    /// What `ntnames` keeps this process's holds by.
    pub owner: crate::win32::ntnames::Owner,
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
/// (see `locks`), named and owned as [`lock_party`] says.
pub fn lock_range(ctx: &ApiContext, file: u32, start: u64, length: u64, lock: Option<bool>) -> Result<(), u32> {
    let Some((key, owner)) = lock_party(ctx, file) else { return Err(6) }; // ERROR_INVALID_HANDLE
    crate::win32::locks::with(|locks| match lock {
        Some(exclusive) => locks.lock(&key, owner, start, length, exclusive),
        None => locks.unlock(&key, owner, start, length),
    })
}

/// The file a handle's locks are on ([`locked_file`]) and who it is to
/// the lock table: the process and handle, of which the table knows the
/// open file (a duplicate in the process is the same one, #1128). None
/// for a handle that is no file. LockFile, UnlockFile and the check of
/// ReadFile and WriteFile all ask here, so they agree.
fn lock_party(ctx: &ApiContext, file: u32) -> Option<(String, crate::win32::locks::Owner)> {
    let (path, pid) = {
        let shared = ctx.shared.borrow();
        (shared.file_paths.get(&file).cloned()?, shared.pid)
    };
    Some((locked_file(ctx, pid, file, &path), (pid, file)))
}

/// The file an open handle is of, named as its locks name it: two
/// handles of one file (two names of it too) give the same name. None for
/// a handle that is no file. (A file's mapping and its views meet ReadFile
/// and WriteFile of other handles so, #1369.)
pub fn file_key(ctx: &ApiContext, file: u32) -> Option<String> {
    lock_party(ctx, file).map(|(key, _)| key)
}

/// Whether a byte-range lock keeps this handle from reading (`write`
/// false) or writing `length` bytes where its file position is: ReadFile
/// and WriteFile then fail with ERROR_LOCK_VIOLATION (#1126). The owner is
/// named as [`lock_range`] names it. A write of a handle that appends is
/// checked at the end of the file, where it goes, whatever its position
/// or an OVERLAPPED's offset says (#1179, lock1179.c). No bytes meet no
/// lock; the whole length asked is checked, past the end of the file too.
pub fn io_blocked(ctx: &ApiContext, file: u32, length: u64, write: bool) -> bool {
    io_blocked_at(ctx, file, None, length, write)
}

/// [`io_blocked`] of a read or write at `at` (an OVERLAPPED's offset; the
/// handle's position without one: another thread may have moved it since
/// the call took its offset, #2968).
pub fn io_blocked_at(ctx: &ApiContext, file: u32, at: Option<u64>, length: u64, write: bool) -> bool {
    // (Nearly every read and write: no file is locked.)
    if length == 0 || crate::win32::locks::with(|locks| locks.is_empty()) {
        return false;
    }
    let Some((key, owner)) = lock_party(ctx, file) else { return false };
    let start = if write && crate::win32::crt::appends(ctx, file) {
        crate::win32::crt::file_size(ctx, file)
    } else {
        at.or_else(|| crate::win32::crt::seek_file(ctx, file, 0, 1))
    };
    let Some(start) = start else { return false };
    crate::win32::locks::with(|locks| locks.blocks(&key, owner, start, length, write))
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
        Err(_) => crate::win32::shares::path_key(&String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, guest))),
    }
}

pub fn arg_count(name: &str) -> Option<usize> {
    if let Some(count) = crate::win32::ntfile::arg_count(name)
        .or_else(|| crate::win32::ntnative::arg_count(name))
        .or_else(|| crate::win32::ntkey::arg_count(name))
        .or_else(|| crate::win32::ntobject::arg_count(name))
        .or_else(|| rtl_native::arg_count(name))
        .or_else(|| crate::win32::keyed::arg_count(name))
        .or_else(|| crate::win32::workers::arg_count(name))
        .or_else(|| crate::win32::io_routines::arg_count(name))
        .or_else(|| crate::win32::netcfg::watch::arg_count(name))
        .or_else(|| crate::win32::devinfo::arg_count(name))
        .or_else(|| crate::win32::cfgmgr::arg_count(name))
        .or_else(|| crate::win32::delayload::arg_count(name))
        .or_else(|| crate::win32::perfinfo::arg_count(name))
        .or_else(|| crate::win32::discard::arg_count(name))
        .or_else(|| crate::win32::powernotify::arg_count(name))
        .or_else(|| crate::win32::nttimer::arg_count(name))
        .or_else(|| crate::win32::etw::arg_count(name))
        .or_else(|| crate::win32::ntevent::arg_count(name))
        .or_else(|| crate::win32::ntdirectory::arg_count(name))
        .or_else(|| crate::win32::security::api::ntaccess::arg_count(name))
    {
        return Some(count);
    }
    Some(match name {
        "FlushProcessWriteBuffers" | "GetCurrentProcessorNumber" | "SwitchToThread" | "RtlGetLastWin32Error" => 0,
        "GetCurrentProcessorNumberEx" | "RemoveVectoredContinueHandler" | "RoInitialize" => 1,
        "GetThreadId" | "GetProcessIdOfThread" | "QueryUnbiasedInterruptTime" | "QueryUnbiasedInterruptTimePrecise" | "RtlCaptureContext2"
        | "DeleteProcThreadAttributeList" | "InterlockedFlushSList" | "InterlockedPopEntrySList" | "QueryDepthSList"
        | "RemoveVectoredExceptionHandler" | "RtlRemoveVectoredExceptionHandler" | "RtlRemoveVectoredContinueHandler"
        | "OutputDebugStringA" | "OutputDebugStringW" | "NtClose" | "RtlSetLastWin32Error" | "RtlNtStatusToDosError" | "UnregisterWait"
        | "RtlQueryPerformanceCounter" | "RtlFreeUnicodeString" | "RtlFreeAnsiString" | "RtlFormatCurrentUserKeyPath" | "RtlAcquireSRWLockExclusive"
        | "RtlAcquireSRWLockShared" | "RtlReleaseSRWLockExclusive" | "RtlReleaseSRWLockShared" | "RtlInitializeSRWLock"
        | "RtlWakeAllConditionVariable" | "RtlWakeConditionVariable" | "RtlRunOnceInitialize" | "AttachConsole"
        | "WindowsDeleteString" | "SetDefaultDllDirectories"
        | "WakeByAddressAll" | "WakeByAddressSingle" | "RtlInitializeConditionVariable" => 1,
        "AddVectoredExceptionHandler" | "AddVectoredContinueHandler"
        | "RtlAddVectoredExceptionHandler" | "RtlAddVectoredContinueHandler"
        | "InterlockedPushEntrySList" | "RtlInitUnicodeString" | "RtlInitAnsiString" | "GetProcessHandleCount"
        | "GetProcessHeaps" | "IsWow64Process" | "SetThreadAffinityMask" | "GetCurrentApplicationUserModelId"
        | "GetCurrentPackageFullName" | "GetUserDefaultLocaleName"
        | "UnregisterWaitEx" | "GetThreadContext" | "SetThreadContext" | "Wow64GetThreadContext" | "Wow64SetThreadContext"
        | "NtGetContextThread" | "NtSetContextThread"
        | "GetFileInformationByHandle"
        | "WindowsGetStringRawBuffer" | "WerRegisterRuntimeExceptionModule"
        | "WerUnregisterRuntimeExceptionModule" | "GetProcessId" | "GetThreadIOPendingFlag" => 2,
        "FlushInstructionCache" | "NtFlushInstructionCache" | "ZwFlushInstructionCache"
        | "RtlCompareMemory" | "RtlRunOnceComplete" | "RtlCompareUnicodeString" | "RtlEqualUnicodeString"
        | "RtlDuplicateUnicodeString" | "RtlAnsiStringToUnicodeString" | "RtlUnicodeStringToAnsiString"
        | "RtlAllocateHeap" | "RtlFreeHeap" | "CreateHardLinkW" | "CreateHardLinkA" | "CreateSymbolicLinkW" | "CreateSymbolicLinkA"
        | "SetHandleInformation" | "CopyFile2" | "GetLogicalProcessorInformationEx"
        | "RtlAddFunctionTable" | "RoGetActivationFactory" | "WindowsCreateString" => 3,
        "RtlCaptureStackBackTrace" | "RtlRunOnceBeginInitialize" | "RtlRunOnceExecuteOnce" | "RtlReAllocateHeap"
        | "HeapSetInformation" | "EnumSystemLocalesEx" | "WaitOnAddress"
        | "SetThreadInformation" | "CreateEventExW" | "CreateEventExA" | "CreateMutexExW" | "CreateMutexExA" | "CreateWaitableTimerExW"
        | "CreateWaitableTimerExA" | "RtlSleepConditionVariableSRW" | "CreateIoCompletionPort"
        | "InitializeProcThreadAttributeList" | "SetFileInformationByHandle"
        | "PostQueuedCompletionStatus" | "VirtualFreeEx"
        | "WindowsCreateStringReference" => 4,
        "GetProcessTimes" | "VirtualAllocEx" | "VirtualProtectEx" | "WriteProcessMemory" | "ReadProcessMemory"
        | "GetQueuedCompletionStatus" | "CreateFile2" | "NtQueryObject"
        | "NtReadVirtualMemory" | "NtQueryInformationProcess" | "NtWriteVirtualMemory" => 5,
        "CreateSemaphoreExW" | "RegisterWaitForSingleObject"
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
        | "IsValidDpiAwarenessContext" | "GetAwarenessFromDpiAwarenessContext" | "SetProcessDpiAwareness" | "GetWindowDpiAwarenessContext"
        | "GetDpiFromDpiAwarenessContext" => 1,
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
        "NtReadFile" | "NtWriteFile" => 9,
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
        "LCIDToLocaleName" => 4,
        "LocaleNameToLCID" => 2,
        "RoActivateInstance" => 2,
        "VirtualAlloc" | "VirtualProtect" => 4,
        "VirtualFree" | "VirtualQuery" => 3,
        "timeGetTime" => 0,
        "timeBeginPeriod" | "timeEndPeriod" => 1,
        "timeGetDevCaps" => 2,
        "ProcessPrng" | "SystemFunction036" => 2,
        "BCryptGenRandom" => 4,
        "SetThreadStackGuarantee" => 1,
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

/// [`win32`] handed `wide`, a 64-bit program's arguments whole (#2007):
/// the function called finds them (`x64::whole_arg`), not this call's.
fn win32_whole(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &'static str, wide: &[u64]) -> u32 {
    let narrow: Vec<u32> = wide.iter().map(|&value| value as u32).collect();
    crate::win32::x64::as_call(ctx, wide, || win32(ctx, memory, dll, name, &narrow))
}

/// CreateFileW's dwFlagsAndAttributes, lpSecurityAttributes and
/// hTemplateFile for CreateFile2's CREATEFILE2_EXTENDED_PARAMETERS at
/// `params` (#1239): CreateFile2 is CreateFileW with dwFlagsAndAttributes
/// split in three (FILE_ATTRIBUTE_*, FILE_FLAG_*, SECURITY_SQOS_*). The
/// structure is four DWORDs (size, attributes, flags, QoS flags), then
/// two pointers: at 16 and 20 in a 32-bit process, at 16 and 24 in a
/// 64-bit one. No structure: none of them.
fn create_file2_extended(memory: &mut dyn GuestMemory, params: u64) -> [u64; 3] {
    if params == 0 {
        return [0; 3];
    }
    let mut dword = |at: u64| memory.read_u32_at(params + at).unwrap_or(0);
    let flags = dword(4) | dword(8) | dword(12);
    let security = memory.read_ptr_at(params + 16).unwrap_or(0);
    let template = memory.read_ptr_at(params + 16 + u64::from(memory.ptr_size())).unwrap_or(0);
    [u64::from(flags), security, template]
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// The stock fonts at the process's DPI once its awareness is set (#1773,
/// `gdi::stock_font`).
pub(crate) fn stock_fonts_at_process_dpi(shared: &mut crate::win32::SharedState) {
    let dpi = crate::win32::dpi::process(&shared.gui).dpi();
    shared.gdi.set_stock_dpi(dpi);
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

fn alloc(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

/// NTDLL's NtGetContextThread and NtSetContextThread (#1722): the
/// KERNEL32 function whose work each does.
fn context_service(name: &str) -> Option<&'static str> {
    match name {
        "NtGetContextThread" => Some("GetThreadContext"),
        "NtSetContextThread" => Some("SetThreadContext"),
        _ => None,
    }
}

/// `win32`'s work (GetThreadContext or SetThreadContext) as its native
/// call: an NTSTATUS, the thread's last error left alone. The status of
/// each error is the one RtlNtStatusToDosError gives it for.
fn context_status(ctx: &ApiContext, memory: &mut dyn GuestMemory, win32: &str, a: &[u64]) -> Option<ApiOutcome> {
    let before = ctx.shared.borrow().last_error;
    let outcome = call(ctx, memory, win32, a)?;
    let error = std::mem::replace(&mut ctx.shared.borrow_mut().last_error, before);
    let status: u64 = match (outcome.value, error) {
        (0, 5) => 0xC000_0022,   // STATUS_ACCESS_DENIED
        (0, 6) => 0xC000_0008,   // STATUS_INVALID_HANDLE
        (0, 50) => 0xC000_00BB,  // STATUS_NOT_SUPPORTED
        (0, 87) => 0xC000_000D,  // STATUS_INVALID_PARAMETER
        (0, 998) => 0xC000_0005, // STATUS_ACCESS_VIOLATION
        (0, _) => 0xC000_0001,   // STATUS_UNSUCCESSFUL
        _ => 0,
    };
    Some(ApiOutcome::wide(status, outcome.arg_count))
}

/// Whether [`call`] may answer `name`, by the name alone: every way
/// into it starts with one of these (a stage of a call's route,
/// `route::Stage::Nt`).
pub fn serves(name: &str) -> bool {
    arg_count(name).is_some() || context_service(name).is_some() || name == "VirtualAlloc"
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    if crate::win32::ntfile::arg_count(name).is_some() {
        return crate::win32::ntfile::call(ctx, memory, name, a);
    }
    if crate::win32::ntnative::arg_count(name).is_some() {
        return crate::win32::ntnative::call(ctx, memory, name, a);
    }
    if crate::win32::ntkey::arg_count(name).is_some() {
        return crate::win32::ntkey::call(ctx, memory, name, a);
    }
    if crate::win32::ntobject::arg_count(name).is_some() {
        return crate::win32::ntobject::call(ctx, memory, name, a);
    }
    if rtl_native::arg_count(name).is_some() {
        return rtl_native::call(ctx, memory, name, a);
    }
    if crate::win32::keyed::arg_count(name).is_some() {
        return crate::win32::keyed::call(ctx, memory, name, a);
    }
    if crate::win32::workers::arg_count(name).is_some() {
        return crate::win32::workers::call(ctx, memory, name, a);
    }
    if crate::win32::io_routines::arg_count(name).is_some() {
        return crate::win32::io_routines::call(ctx, memory, name, a);
    }
    if crate::win32::netcfg::watch::arg_count(name).is_some() {
        return Some(ApiOutcome::wide(u64::from(crate::win32::netcfg::watch::thread(ctx, memory)), 1));
    }
    if crate::win32::devinfo::arg_count(name).is_some() {
        return crate::win32::devinfo::call(ctx, memory, name, a);
    }
    if crate::win32::cfgmgr::arg_count(name).is_some() {
        return crate::win32::cfgmgr::call(ctx, memory, name, a);
    }
    if crate::win32::delayload::arg_count(name).is_some() {
        return crate::win32::delayload::call(ctx, memory, name, a);
    }
    if crate::win32::perfinfo::arg_count(name).is_some() { return crate::win32::perfinfo::call(ctx, memory, name, a); }
    if crate::win32::discard::arg_count(name).is_some() { return crate::win32::discard::call(ctx, memory, name, a); }
    if crate::win32::powernotify::arg_count(name).is_some() { return crate::win32::powernotify::call(ctx, memory, name, a); }
    if crate::win32::nttimer::arg_count(name).is_some() { return crate::win32::nttimer::call(ctx, memory, name, a); }
    if crate::win32::etw::arg_count(name).is_some() { return crate::win32::etw::call(ctx, memory, name, a); }
    if crate::win32::ntevent::arg_count(name).is_some() { return crate::win32::ntevent::call(ctx, memory, name, a); }
    if crate::win32::ntdirectory::arg_count(name).is_some() { return crate::win32::ntdirectory::call(ctx, memory, name, a); }
    if crate::win32::security::api::ntaccess::arg_count(name).is_some() { return crate::win32::security::api::ntaccess::call(ctx, memory, name, a); }
    if let Some(win32) = context_service(name) {
        return context_status(ctx, memory, win32, a);
    }
    // MEM_RESET and MEM_RESET_UNDO, at any address (#2340).
    if name == "VirtualAlloc" && crate::win32::reset::asked(a) { return crate::win32::reset::call(ctx, memory, a); }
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
        // (Every address whole: a 64-bit program's may be above 4 GiB,
        // #2007.)
        "memcpy" | "memmove" => {
            let bytes = memory.read_bytes_at(arg(1), arg(2) as usize).unwrap_or_default();
            let _ = memory.write_bytes_at(arg(0), &bytes);
            ok(arg(0))
        }
        "memset" => {
            let _ = memory.fill_bytes_at(arg(0), p(1) as u8, arg(2).min(usize::MAX as u64) as usize);
            ok(arg(0))
        }
        "memcmp" => {
            let x = memory.read_bytes_at(arg(0), arg(2) as usize).unwrap_or_default();
            let y = memory.read_bytes_at(arg(1), arg(2) as usize).unwrap_or_default();
            ok(match x.cmp(&y) {
                std::cmp::Ordering::Less => u32::MAX as u64,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            })
        }
        "RtlCompareMemory" => {
            let x = memory.read_bytes_at(arg(0), arg(2) as usize).unwrap_or_default();
            let y = memory.read_bytes_at(arg(1), arg(2) as usize).unwrap_or_default();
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
        "GetCurrentProcessorNumber" => ok(crate::win32::procs::affinity::current(ctx, memory).into()),
        "GetCurrentProcessorNumberEx" => {
            // PROCESSOR_NUMBER: the group (0), the number, a reserved byte.
            let number = crate::win32::procs::affinity::current(ctx, memory) as u8;
            let _ = memory.write_bytes_at(arg(0), &[0, 0, number, 0]);
            ok(0)
        }
        // A handle that names no thread (a process's, NULL, a closed one, a
        // file): 0 with ERROR_INVALID_HANDLE, as on Windows (#1327).
        "GetThreadId" | "GetProcessIdOfThread" => {
            let id = if name == "GetThreadId" {
                crate::win32::sync::thread_id_of(ctx, memory, p(0))
            } else {
                crate::win32::sync::thread_process_of(ctx, p(0))
            };
            if id.is_none() {
                set_error(ctx, 6);
            } else if crate::win32::sync::access::denies(ctx, p(0), crate::win32::sync::access::THREAD_QUERY_LIMITED_INFORMATION) {
                // A handle without the right (#1336).
                set_error(ctx, 5); // ERROR_ACCESS_DENIED
                return ok(0);
            }
            ok(u64::from(id.unwrap_or(0)))
        }
        // (thread, &pending): OTW finishes every I/O request before the
        // call that made it returns, so no thread ever has one pending
        // (.NET's thread pool asks before letting an idle worker go).
        "GetThreadIOPendingFlag" => {
            if crate::win32::sync::thread_id_of(ctx, memory, p(0)).is_none() {
                set_error(ctx, 6); // ERROR_INVALID_HANDLE
                return ok(0);
            }
            if arg(1) == 0 {
                set_error(ctx, 998); // ERROR_NOACCESS
                return ok(0);
            }
            let _ = memory.write_u32_at(arg(1), 0);
            ok(1)
        }
        "GetProcessId" => {
            let pid = if p(0) == u32::MAX { Some(ctx.shared.borrow().pid) } else { crate::win32::sync::process_id(ctx, p(0)) };
            if pid.is_none() {
                set_error(ctx, 6);
            } else if crate::win32::sync::access::denies(ctx, p(0), crate::win32::sync::access::PROCESS_QUERY_LIMITED_INFORMATION) {
                // A handle without the right (#1336).
                set_error(ctx, 5); // ERROR_ACCESS_DENIED
                return ok(0);
            }
            ok(u64::from(pid.unwrap_or(0)))
        }
        // (process, module, buffer, size): this process's modules.
        "K32GetModuleFileNameExW" => {
            let me = p(0) == u32::MAX || crate::win32::sync::process_id(ctx, p(0)) == Some(ctx.shared.borrow().pid);
            if !me {
                set_error(ctx, 5);
                return ok(0);
            }
            ok(win32_whole(ctx, memory, "KERNEL32.dll", "GetModuleFileNameW", &[arg(1), arg(2), arg(3)]) as u64)
        }
        "QueryUnbiasedInterruptTime" | "QueryUnbiasedInterruptTimePrecise" => {
            let ticks = ctx.shared.borrow().ticks();
            let _ = memory.write_u64_at(arg(0), ticks * 10_000);
            ok(1)
        }
        // (process, &creation, &exit, &kernel, &user): the four FILETIMEs
        // whole (#2007).
        "GetProcessTimes" => {
            for index in 2..5 {
                let _ = memory.write_u64_at(arg(index), 0);
            }
            let start = crate::win32::clock::now_filetime().saturating_sub(ctx.shared.borrow().started.elapsed().as_micros() as u64 * 10);
            let _ = memory.write_u64_at(arg(1), start);
            ok(1)
        }
        "GetProcessHandleCount" => {
            let _ = memory.write_u32_at(arg(1), 32);
            ok(1)
        }
        "GetProcessHeaps" => {
            let heap = win32(ctx, memory, "KERNEL32.dll", "GetProcessHeap", &[]);
            if arg(0) >= 1 && arg(1) != 0 {
                let _ = memory.write_ptr_at(arg(1), crate::kernel::syscall::widen(heap));
            }
            ok(1)
        }
        // A 32-bit program told it runs on Windows 7 runs under WOW64 on a
        // 64-bit Windows (OTW runs 64-bit programs): installers of 64-bit
        // programs check.
        "IsWow64Process" => {
            let wow64 = { let shared = ctx.shared.borrow(); !shared.x64 && shared.needs_nt };
            let _ = memory.write_u32_at(arg(1), u32::from(wow64));
            ok(1)
        }
        "SetThreadAffinityMask" => crate::win32::procs::affinity::call(ctx, memory, name, &[arg(0), arg(1)]),
        "SetThreadInformation" | "HeapSetInformation" | "SetDefaultDllDirectories"
        | "SetHandleInformation"
        | "EnumSystemLocalesEx" => ok(1),
        // (file, class, buffer, size): FileBasicInfo (0) sets the file's
        // times (#738); FileDispositionInfo (4) makes the file's deletion
        // pending, or not (#1241); FileRenameInfo(Ex) (3, 22) renames it
        // (#1887); the rest is taken as done.
        "SetFileInformationByHandle" => {
            // FileDispositionInfo (a BOOLEAN) and FileDispositionInfoEx
            // (flags: DELETE 1, POSIX_SEMANTICS 2, IGNORE_READONLY_ATTRIBUTE
            // 0x10), as Rust's std::fs::remove_dir_all deletes each entry
            // (#1819): a read-only file is ERROR_ACCESS_DENIED unless
            // ignored, a folder with anything in it ERROR_DIR_NOT_EMPTY.
            if (p(1) == 4 && p(3) >= 1) || (p(1) == 21 && p(3) >= 4) {
                // (The information whole, #2007.)
                let (delete, posix, ignore_read_only) = if p(1) == 4 {
                    (memory.read_bytes_at(arg(2), 1).is_some_and(|b| b[0] != 0), false, false)
                } else {
                    let flags = memory.read_u32_at(arg(2)).unwrap_or(0);
                    (flags & 1 != 0, flags & 2 != 0, flags & 0x10 != 0)
                };
                let pid = ctx.shared.borrow().pid;
                if delete {
                    if let Some(host) = crate::win32::shares::with(|s| s.host_path_of((pid, p(0)))) {
                        let host = std::path::Path::new(&host);
                        if let Some(code) = crate::win32::file_errors::disposition(host, ignore_read_only) {
                            set_error(ctx, code);
                            return ok(0);
                        }
                    }
                    // A running program's or a loaded DLL's file (#2451).
                    use crate::win32::shares::loaded::Removal;
                    let how = if p(1) == 4 { Removal::Disposition } else { Removal::DispositionEx(memory.read_u32_at(arg(2)).unwrap_or(0)) };
                    if let Err(code) = crate::win32::shares::with(|s| s.may_dispose((pid, p(0)), how)) {
                        set_error(ctx, code);
                        return ok(0);
                    }
                }
                return match crate::win32::shares::with(|s| s.set_disposition_ex((pid, p(0)), delete, posix)) {
                    Some(Err(code)) => {
                        set_error(ctx, code);
                        ok(0)
                    }
                    _ => ok(1),
                };
            }
            // FileAllocationInfo, FileEndOfFileInfo (a LARGE_INTEGER): as
            // NtSetInformationFile's 19 and 20, refused at the call with
            // ERROR_DISK_FULL when the drive has no room (#1828).
            if matches!(p(1), 5 | 6) {
                if p(3) < 8 {
                    set_error(ctx, 24); // ERROR_BAD_LENGTH
                    return ok(0);
                }
                let size = memory.read_u64_at(arg(2)).unwrap_or(0);
                return match crate::win32::crt::set_size(ctx, p(0), size, p(1) == 5) {
                    Ok(()) => ok(1),
                    Err(code) => {
                        set_error(ctx, code);
                        ok(0)
                    }
                };
            }
            // FileRenameInfo, FileRenameInfoEx: the open file renamed
            // through its handle, as Qt's QSaveFile commits (#1887).
            if matches!(p(1), 3 | 22) {
                return match crate::win32::ntfile::rename::set_by_handle(ctx, memory, p(0), p(1) == 22, arg(2), p(3)) {
                    Ok(()) => ok(1),
                    Err(code) => {
                        set_error(ctx, code);
                        ok(0)
                    }
                };
            }
            if p(1) != 0 {
                return ok(1);
            }
            if p(3) < 40 {
                set_error(ctx, 24); // ERROR_BAD_LENGTH
                return ok(0);
            }
            match crate::win32::kernel32::set_basic_information(ctx, memory, p(0), arg(2)) {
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
            crate::win32::waits::unregister(ctx, memory, p(0), completion); // guard: values (OTW's wait handle, an event)
            ok(1)
        }
        // ── Another process's memory (a sandbox's broker and its target) ──
        "ReadProcessMemory" | "WriteProcessMemory" | "NtReadVirtualMemory" | "NtWriteVirtualMemory" | "VirtualAllocEx"
        | "VirtualFreeEx" | "VirtualProtectEx" | "VirtualQueryEx" | "NtQueryVirtualMemory"
            if other_process(ctx, p(0)).is_some() || writes_nowhere(ctx, memory, name, a) =>
        {
            // (Or no bytes written where none could be, #2406.)
            memory_call(ctx, memory, name, a)
        }
        "GetLogicalProcessorInformationEx" => {
            // (relationship, buffer, &length)
            let records = processor_information(p(0), size == 8, crate::win32::processor_count(ctx, size == 8));
            let length = memory.read_u32_at(arg(2)).unwrap_or(0);
            let _ = memory.write_u32_at(arg(2), records.len() as u32);
            if arg(1) == 0 || (length as usize) < records.len() {
                set_error(ctx, 122); // ERROR_INSUFFICIENT_BUFFER
                return ok(0);
            }
            let _ = memory.write_bytes_at(arg(1), &records);
            ok(1)
        }
        // (thread, &context): the registers of a thread of this process
        // off the CPU or in a call, or the caller's where this call
        // returns (#508); one on a CPU of its own once it has stopped
        // (suspended, or stopped for the read and let go on, as on
        // Windows: #642). Only the parts ContextFlags names are written.
        // Another process's thread (#1108): asked of that process, the
        // thread suspended meanwhile; the first thread of a program
        // created suspended has its initial context. The WOW64 forms give
        // and take a 32-bit thread's x86 CONTEXT; of a 64-bit process's
        // thread they fail with ERROR_INVALID_PARAMETER (ctx1108.c).
        "GetThreadContext" | "SetThreadContext" | "Wow64GetThreadContext" | "Wow64SetThreadContext" => {
            let get = name.ends_with("GetThreadContext");
            let wow64 = name.starts_with("Wow64");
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
            let other = crate::win32::sync::remote_thread_process(ctx, p(0));
            // (The CONTEXT's layout: the caller's, x86's for WOW64's.)
            let (x64, arm64) = if wow64 { (false, false) } else { (size == 8, memory.is_arm64()) };
            // (ContextFlags it refuses: CONTEXT_XSTATE with no CONTEXT_EX,
            // x64's CONTEXT_KERNEL_CET, #1105.)
            // (The CONTEXT whole: Chromium's crash handler and CoreCLR
            // keep theirs on heaps above 4 GiB, #2007.)
            let context = arg(1);
            let flags = memory.read_u32_at(context + if x64 && !arm64 { 0x30 } else { 0 }).unwrap_or(0);
            if let Err(error) = crate::win32::nt6::thread_ctx::check_flags(memory, context, flags, x64, arm64, get) {
                set_error(ctx, error);
                return ok(0);
            }
            let done = match other {
                Some(pid) if get => crate::win32::sync::other_registers(ctx, memory, pid, id, wow64).and_then(|mut full| {
                    // (Its debug registers, kept by thread id, #1106.)
                    crate::win32::nt6::ctx_state::load_debug(&mut full, id, x64 || arm64, false);
                    if crate::win32::nt6::write_context(memory, &full, context, x64, arm64, false) { Ok(()) } else { Err(998) }
                }),
                Some(pid) => match crate::win32::nt6::given_context(memory, context, x64, arm64) {
                    Some((context, parts)) => {
                        let debug = (!arm64 && flags & crate::win32::nt6::ctx_state::CONTEXT_DEBUG_REGISTERS != 0).then(|| context.clone());
                        let done = crate::win32::sync::set_other_registers(ctx, memory, pid, id, context, parts, x64, arm64, wow64);
                        if let (Ok(()), Some(given)) = (&done, debug) {
                            crate::win32::nt6::ctx_state::store_debug(id, &given, x64, crate::kernel::suspend::count(id) == 0);
                        }
                        done
                    }
                    None => Err(998), // ERROR_NOACCESS
                },
                // (WOW64's of its own 64-bit thread.)
                None if wow64 && size == 8 => Err(87), // ERROR_INVALID_PARAMETER
                None if get => crate::win32::nt6::thread_context(ctx, memory, id, context).then_some(()).ok_or(50),
                // The calling thread itself goes on from the context as
                // Windows has it (#1105).
                None if id == memory.current_thread() => crate::win32::nt6::thread_ctx::set_own(ctx, memory, context),
                None => crate::win32::nt6::set_thread_context(ctx, memory, id, context).then_some(()).ok_or(50),
            };
            match done {
                Ok(()) => ok(1),
                Err(error) => {
                    set_error(ctx, error); // ERROR_NOT_SUPPORTED, ERROR_INVALID_PARAMETER
                    ok(0)
                }
            }
        }
        // (new name, existing file, security attributes), #1657.
        "CreateHardLinkW" | "CreateHardLinkA" => ok(u64::from(crate::win32::ntfile::link::create_hard_link(ctx, memory, name == "CreateHardLinkW", arg(0), arg(1)))),
        // (link, target, flags), #1680.
        "CreateSymbolicLinkW" | "CreateSymbolicLinkA" => {
            ok(u64::from(crate::win32::ntfile::symlink::create_symbolic_link(ctx, memory, name == "CreateSymbolicLinkW", arg(0), arg(1), p(2))))
        }
        "AttachConsole"
        => {
            set_error(ctx, 50); // ERROR_NOT_SUPPORTED
            ok(0)
        }
        // A thread in the calling process; another's stays refused
        // (`nt6::remotethread`, #2197).
        "CreateRemoteThread" => ok(crate::win32::nt6::remotethread::create(ctx, memory, a, false)),
        // (&length, buffer): a program not run as a packaged app has no
        // package and no application user model ID of its own (Firefox's
        // uninstall task).
        "GetCurrentPackageFullName" | "GetCurrentApplicationUserModelId" => ok(crate::win32::nt6::appmodel::call(ctx, memory, name, a)?),
        "GetUserDefaultLocaleName" => {
            let name: Vec<u16> = "en-US".encode_utf16().collect();
            if (arg(1) as usize) <= name.len() {
                return ok(0);
            }
            unicode::write_wide_at(memory, arg(0), &name, true);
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
            // (The list and the size's out whole, #2028.)
            let needed = 48 + 24 * p(1).max(1);
            if arg(0) == 0 {
                let _ = memory.write_ptr_at(arg(3), needed as u64);
                set_error(ctx, 122); // ERROR_INSUFFICIENT_BUFFER
                return ok(0);
            }
            let _ = memory.write_bytes_at(arg(0), &vec![0; needed as usize]);
            ok(1)
        }
        "UpdateProcThreadAttribute" => {
            // (list, flags, attribute, value, size, ...): kept as a count
            // and (attribute, value, size) entries after the list's
            // first 8 bytes, for CreateProcess to read (the list whole,
            // #2028).
            let entries = memory.read_u32_at(arg(0) + 4).unwrap_or(0);
            let entry = arg(0) + 8 + u64::from(entries) * 24;
            let _ = memory.write_u64_at(entry, arg(2));
            let _ = memory.write_u64_at(entry + 8, arg(3));
            let _ = memory.write_u64_at(entry + 16, arg(4));
            let _ = memory.write_u32_at(arg(0), 0x4C57_544F);
            let _ = memory.write_u32_at(arg(0) + 4, entries + 1);
            ok(1)
        }
        "DeleteProcThreadAttributeList" => ok(0),
        "WerRegisterRuntimeExceptionModule" | "WerUnregisterRuntimeExceptionModule" => ok(0),
        "RoInitialize" => ok(crate::win32::nt6::apartment::ro_initialize(ctx, memory.current_thread(), p(0))),
        // ── Memory of a process (only this one) ──
        // (As this process's VirtualAlloc, with the address and the size
        // whole: one above 4 GiB was the low half's, #2028.)
        "VirtualAllocEx" => ok(call(ctx, memory, "VirtualAlloc", &[arg(1), arg(2), arg(3), arg(4)]).map_or(0, |o| o.wide.unwrap_or(u64::from(o.value)))),
        // (As this process's VirtualFree and VirtualProtect, with the
        // addresses and the old protection's out whole, #2007.)
        "VirtualFreeEx" => ok(call(ctx, memory, "VirtualFree", &[arg(1), arg(2), arg(3)]).map_or(0, |o| o.wide.unwrap_or(u64::from(o.value)))),
        "VirtualProtectEx" => ok(call(ctx, memory, "VirtualProtect", &[arg(1), arg(2), arg(3), arg(4)]).map_or(0, |o| o.wide.unwrap_or(u64::from(o.value)))),
        "WriteProcessMemory" | "NtWriteVirtualMemory" | "NtReadVirtualMemory" | "ReadProcessMemory" => {
            // (process, base, buffer, size, &done): this process only,
            // every address whole (#2007); a read all or nothing (#2299).
            ok(own_memory::call(ctx, memory, name, a))
        }
        "NtQueryVirtualMemory" => {
            // (process, address, class, buffer, length, &returned)
            if arg(2) == 2 {
                use crate::win32::vmem::mapped_name;
                let name = mapped_name::of_process(ctx, memory, arg(0), arg(1));
                return ok(mapped_name::information(memory, name, arg(3), p(4), arg(5)).into());
            }
            if arg(2) != 0 {
                return ok(STATUS_INVALID_INFO_CLASS);
            }
            let returned = call(ctx, memory, "VirtualQuery", &[arg(1), arg(3), arg(4)]).map(|o| o.value).unwrap_or(0);
            if arg(5) != 0 {
                let _ = memory.write_ptr_at(arg(5), returned as u64);
            }
            ok(if returned != 0 { STATUS_SUCCESS } else { 0xC000_000D })
        }
        // The debug classes: no process of OTW's is debugged (#1613).
        "NtQueryInformationProcess" if matches!(p(1), 7 | 30 | 31) => {
            let status = crate::win32::dbghelp::debug::query_process(ctx, memory, arg(0), p(1), arg(2), p(3), arg(4));
            ok(u64::from(status.unwrap_or(0xC000_0008))) // STATUS_INVALID_HANDLE
        }
        // A process handle without PROCESS_QUERY_LIMITED_INFORMATION (#1336).
        "NtQueryInformationProcess"
            if arg(1) == 0
                && crate::win32::sync::access::kind_of(ctx, p(0)) == Some(crate::win32::sync::access::Kind::Process)
                && crate::win32::sync::access::denies(ctx, p(0), crate::win32::sync::access::PROCESS_QUERY_LIMITED_INFORMATION) =>
        {
            ok(STATUS_ACCESS_DENIED)
        }
        // Another process's basic information: its PEB, as it says.
        "NtQueryInformationProcess" if arg(1) == 0 && other_process(ctx, p(0)).is_some() => {
            let target = other_process(ctx, p(0)).expect("checked");
            let Some(crate::win32::remote::Reply::Value(peb)) = crate::win32::remote::ask(ctx, memory, target, crate::win32::remote::Request::Peb) else {
                return ok(0xC000_010A); // STATUS_PROCESS_IS_TERMINATING
            };
            // ExitStatus (STATUS_PENDING while it runs), PebBaseAddress, AffinityMask, BasePriority,
            // UniqueProcessId (its own id, #1327), InheritedFromUniqueProcessId (its parent's, #1786).
            let mask = crate::win32::procs::affinity::of_process(ctx, target, size == 8);
            let parent = crate::win32::spawn::parent_of(target).unwrap_or(ctx.shared.borrow().pid);
            for (index, value) in [0x103u64, peb, mask, 8, u64::from(target), u64::from(parent)].into_iter().enumerate() {
                let _ = memory.write_ptr_at(arg(2) + u64::from(index as u32 * size), value);
            }
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), 6 * size);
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
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), bytes.len() as u32);
            }
            if (p(3) as usize) < bytes.len() {
                return ok(0xC000_0004); // STATUS_INFO_LENGTH_MISMATCH
            }
            let _ = memory.write_bytes_at(arg(2), &bytes);
            ok(STATUS_SUCCESS)
        }
        "NtQueryInformationProcess" => {
            // (process, class, buffer, length, &returned): basic information.
            if arg(1) != 0 {
                return ok(STATUS_INVALID_INFO_CLASS);
            }
            let teb = memory.current_tib();
            let peb = if size == 8 { memory.read_u64(teb + 0x60).unwrap_or(0) } else { memory.read_u32(teb + 0x30).unwrap_or(0) as u64 };
            // (The same of this process: its id, #1327; its parent's, #1786.)
            let mask = crate::win32::procs::affinity::of_process(ctx, ctx.shared.borrow().pid, size == 8);
            let values = [0x103u64, peb, mask, 8, u64::from(ctx.shared.borrow().pid), u64::from(crate::win32::spawn::parent_of(ctx.shared.borrow().pid).unwrap_or(0))];
            for (index, value) in values.into_iter().enumerate() {
                let _ = memory.write_ptr_at(arg(2) + u64::from(index as u32 * size), value);
            }
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), 6 * size);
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
            if p(0) == 0 || crate::win32::sync::was_closed(ctx, p(0)) {
                // No handle (xproc1380.c: the NULL a refused DuplicateHandle
                // left).
                return ok(0xC000_0008); // STATUS_INVALID_HANDLE
            }
            let me = ctx.shared.borrow().pid;
            // A process's, thread's or file mapping's: what it was made,
            // opened or duplicated with (#1336, #1368; a section's has
            // SECTION_QUERY unless it was asked for without, which the hook
            // needs to learn the section is no image).
            use crate::win32::sync::access;
            // An event's, mutex's, semaphore's or timer's within the
            // kind's every right (#1380).
            // (An object directory's: `ntnames`, #2334.)
            let access = crate::win32::ntnames::granted(ctx, p(0))
                .or_else(|| access::kind_of(ctx, p(0)).map(|kind| access::of_kind(ctx, kind, p(0))))
                .or_else(|| access::object_granted(ctx, p(0)))
                // A file's (#1400).
                .or_else(|| access::file_of(ctx, p(0)))
                // A pipe end's (#2495).
                .or_else(|| crate::win32::ntfile::query::pipe_access(ctx, p(0)))
                // A token's (#2335).
                .or_else(|| crate::win32::security::tokaccess::granted(ctx, p(0)))
                .or_else(|| crate::win32::kobj::with(|k| k.get(me, p(0)).map(|_| 0x001F_FFFF)));
            let Some(access) = access else { return ok(STATUS_NOT_IMPLEMENTED) };
            // (The buffer and the out whole, #2007.)
            if arg(4) != 0 {
                let _ = memory.write_u32_at(arg(4), SIZE);
            }
            if p(3) < SIZE {
                return ok(STATUS_INFO_LENGTH_MISMATCH);
            }
            let mut info = vec![0u8; SIZE as usize];
            info[4..8].copy_from_slice(&access.to_le_bytes());
            info[8..12].copy_from_slice(&1u32.to_le_bytes()); // HandleCount
            info[12..16].copy_from_slice(&1u32.to_le_bytes()); // PointerCount
            let _ = memory.write_bytes_at(arg(2), &info);
            ok(STATUS_SUCCESS)
        }
        "NtDuplicateObject" | "NtMapViewOfSection" | "NtUnmapViewOfSection" | "NtOpenFile" | "NtQueryObject" => {
            ok(STATUS_NOT_IMPLEMENTED)
        }
        // ── Heaps, errors, strings of the native API ──
        "RtlAllocateHeap" => ok(win32(ctx, memory, "KERNEL32.dll", "HeapAlloc", &[p(0), p(1), p(2)]) as u64),
        // (The block whole: HeapFree and HeapReAlloc are not to take the
        // heap's block at the low half of one above 4 GiB, #2028.)
        "RtlFreeHeap" => ok(win32_whole(ctx, memory, "KERNEL32.dll", "HeapFree", &[arg(0), arg(1), arg(2)]) as u64),
        "RtlReAllocateHeap" => ok(win32_whole(ctx, memory, "KERNEL32.dll", "HeapReAlloc", &[arg(0), arg(1), arg(2), arg(3)]) as u64),
        "RtlGetLastWin32Error" => ok(ctx.shared.borrow().last_error as u64),
        "RtlSetLastWin32Error" => {
            set_error(ctx, p(0));
            ok(0)
        }
        "RtlNtStatusToDosError" => ok(u64::from(dos_error(p(0)))),
        // (QueryPerformanceCounter's microseconds, at the whole address,
        // #2007.)
        "RtlQueryPerformanceCounter" => {
            let _ = memory.write_u64_at(arg(0), crate::win32::clock::uptime_us());
            ok(1)
        }
        // The strings and their buffers at whole addresses: the MSYS2
        // runtime's are above 4 GiB (#1919).
        "RtlInitUnicodeString" | "RtlInitAnsiString" => {
            let length = if arg(1) == 0 {
                0
            } else if name == "RtlInitUnicodeString" {
                unicode::read_wstr_at(memory, arg(1)).len() * 2
            } else {
                crate::win32::read_cstr_at(memory, arg(1)).len()
            };
            let unit = if name == "RtlInitUnicodeString" { 2 } else { 1 };
            let maximum = if arg(1) == 0 { 0 } else { length + unit };
            write_counted(memory, arg(0), length as u16, maximum as u16, arg(1));
            ok(0)
        }
        "RtlFreeUnicodeString" | "RtlFreeAnsiString" => {
            let (_, _, buffer) = read_counted(memory, arg(0));
            // (Only OTW's heap blocks, below 4 GiB, are freed here.)
            if let Ok(buffer) = u32::try_from(buffer) {
                if buffer != 0 {
                    ctx.shared.borrow_mut().heap.free(buffer);
                }
            }
            write_counted(memory, arg(0), 0, 0, 0);
            ok(0)
        }
        // (UNICODE_STRING*): "\REGISTRY\USER\<the user's SID>", in a
        // buffer of the process heap that RtlFreeUnicodeString frees,
        // NUL-terminated (`qt1916-windows.txt` `fcukp`; Windows leaves
        // more room after it). Chromium's chrome_elf.dll (OBS Studio's
        // browser plugin) reads it: the stub's untouched string was a
        // NULL buffer it read (#1916).
        "RtlFormatCurrentUserKeyPath" => {
            let sid = crate::win32::security::handles::effective(ctx).user.sid.to_string();
            let text: Vec<u16> = format!("\\REGISTRY\\USER\\{sid}").encode_utf16().collect();
            let bytes = text.len() as u32 * 2;
            let buffer = alloc(ctx, bytes + 2);
            if buffer == 0 {
                return ok(0xC000_0017); // STATUS_NO_MEMORY
            }
            unicode::write_wide(memory, buffer, &text, true);
            write_counted(memory, arg(0), bytes as u16, (bytes + 2) as u16, u64::from(buffer));
            ok(STATUS_SUCCESS)
        }
        "RtlDuplicateUnicodeString" => {
            // (flags, source, destination): 1 = terminate.
            let text = unicode_string(memory, arg(1));
            let terminate = arg(0) & 1 != 0;
            let bytes = text.len() as u32 * 2 + if terminate { 2 } else { 0 };
            let buffer = alloc(ctx, bytes.max(2));
            unicode::write_wide(memory, buffer, &text, terminate);
            write_counted(memory, arg(2), (text.len() * 2) as u16, bytes as u16, u64::from(buffer));
            ok(STATUS_SUCCESS)
        }
        "RtlAnsiStringToUnicodeString" => {
            // (destination, source, allocate)
            let (length, _, buffer) = read_counted(memory, arg(1));
            let bytes = memory.read_bytes_at(buffer, length as usize).unwrap_or_default();
            let text = unicode::ansi_to_wide(&bytes);
            let target = if arg(2) != 0 {
                let block = u64::from(alloc(ctx, text.len() as u32 * 2 + 2));
                write_counted(memory, arg(0), (text.len() * 2) as u16, (text.len() * 2 + 2) as u16, block);
                block
            } else {
                let (_, maximum, block) = read_counted(memory, arg(0));
                if (maximum as usize) < text.len() * 2 {
                    return ok(0x8000_0005); // STATUS_BUFFER_OVERFLOW
                }
                let _ = memory.write_bytes_at(arg(0), &((text.len() * 2) as u16).to_le_bytes());
                block
            };
            unicode::write_wide_at(memory, target, &text, true);
            ok(STATUS_SUCCESS)
        }
        "RtlUnicodeStringToAnsiString" => {
            // (As RtlUnicodeToMultiByteN: best fits, #777.)
            let text = unicode::wide_to_cp(unicode::ACP, &unicode_string(memory, arg(1)));
            let target = if arg(2) != 0 {
                let block = u64::from(alloc(ctx, text.len() as u32 + 1));
                write_counted(memory, arg(0), text.len() as u16, text.len() as u16 + 1, block);
                block
            } else {
                let (_, _, block) = read_counted(memory, arg(0));
                let _ = memory.write_bytes_at(arg(0), &(text.len() as u16).to_le_bytes());
                block
            };
            let mut bytes = text;
            bytes.push(0);
            let _ = memory.write_bytes_at(target, &bytes);
            ok(STATUS_SUCCESS)
        }
        "RtlCompareUnicodeString" | "RtlEqualUnicodeString" => {
            let fold = |u: u16| if arg(2) != 0 { unicode_upper(u) } else { u };
            let x: Vec<u16> = unicode_string(memory, arg(0)).into_iter().map(fold).collect();
            let y: Vec<u16> = unicode_string(memory, arg(1)).into_iter().map(fold).collect();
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
        // (Each lock and condition variable at its whole address: a 64-bit
        // program's may be above 4 GiB, #1982.)
        "RtlAcquireSRWLockExclusive" | "RtlAcquireSRWLockShared" => {
            crate::win32::sync::srw_acquire(ctx, memory, arg(0), name.ends_with("Exclusive"));
            ok(0)
        }
        "RtlReleaseSRWLockExclusive" | "RtlReleaseSRWLockShared" => {
            crate::win32::sync::srw_release(ctx, memory, arg(0), name.ends_with("Exclusive"));
            ok(0)
        }
        "RtlWakeAllConditionVariable" | "RtlWakeConditionVariable" | "WakeByAddressAll" | "WakeByAddressSingle" => {
            if trace_address() == Some(p(0)) {
                eprintln!("[addr] {name} {:#x} by thread {} value {:x?}", arg(0), memory.current_thread(), memory.read_bytes_at(arg(0), 4));
            }
            crate::win32::sync::wake(ctx, arg(0), name.ends_with("All") || name == "RtlWakeAllConditionVariable");
            ok(0)
        }
        "RtlInitializeSRWLock" | "RtlInitializeConditionVariable" | "RtlRunOnceInitialize" => {
            let _ = memory.write_ptr_at(arg(0), 0);
            ok(0)
        }
        "RtlSleepConditionVariableSRW" => {
            // (condition, lock, timeout*, flags)
            let timeout = if arg(2) == 0 { u32::MAX } else { ((memory.read_u64_at(arg(2)).unwrap_or(0) as i64).unsigned_abs() / 10_000).min(u32::MAX as u64 - 1) as u32 };
            let exclusive = p(3) & 1 == 0;
            let lock = arg(1);
            // (Off the CPU, the call is made again: see `sleep_condition`.)
            let key = [arg(0), lock, u64::from(timeout), u64::from(exclusive)];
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
            match crate::win32::once::begin(ctx, memory, arg(0), arg(1) as u32) {
                Begin::Done(context) => {
                    if arg(2) != 0 {
                        let _ = memory.write_ptr_at(arg(2), context);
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
            match crate::win32::once::complete(ctx, memory, arg(0), arg(1) as u32, arg(2)) {
                Ok(()) => ok(STATUS_SUCCESS),
                Err(true) => ok(0xC000_0035), // STATUS_OBJECT_NAME_COLLISION
                Err(false) => ok(0xC000_000D),
            }
        }
        "RtlRunOnceExecuteOnce" => {
            // (once, function, parameter, &context)
            use crate::win32::once::Begin;
            match crate::win32::once::begin(ctx, memory, arg(0), 0) {
                Begin::Done(context) => {
                    if arg(3) != 0 {
                        let _ = memory.write_ptr_at(arg(3), context);
                    }
                    return ok(STATUS_SUCCESS);
                }
                Begin::Pending => {}
                Begin::OffCpu => return ok(STATUS_SUCCESS),
                _ => return ok(0xC000_0001),
            }
            let result = memory.call_guest_at(arg(1), &[arg(0), arg(2), arg(3)]).unwrap_or(0) as u32;
            if crate::win32::sync::leaving(memory) {
                return ok(0); // (Under way for good, #2655.)
            }
            let context = if result != 0 && arg(3) != 0 { memory.read_ptr_at(arg(3)).unwrap_or(0) & !3 } else { 0 };
            let flags = if result != 0 { 0 } else { crate::win32::once::INIT_FAILED };
            let _ = crate::win32::once::complete(ctx, memory, arg(0), flags, context);
            if result != 0 {
                ok(STATUS_SUCCESS)
            } else {
                ok(0xC000_0001)
            }
        }
        "WaitOnAddress" => {
            // (address, compare, size, timeout): until the value differs.
            // (The address and the value compared whole, #1982.)
            let (address, compare, length, timeout) = (arg(0), arg(1), arg(2) as usize, p(3));
            // The thread waits until the value changes (WakeByAddress* need
            // do nothing: the waiting thread looks at the value).
            let expected = memory.read_bytes_at(compare, length).unwrap_or_default();
            if trace_address() == Some(address as u32) {
                eprintln!("[addr] WaitOnAddress {address:#x} by thread {} expecting {expected:x?} now {:x?}", memory.current_thread(), memory.read_bytes_at(address, length));
            }
            if memory.read_bytes_at(address, length).unwrap_or_default() != expected {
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
        // (The header and the entries whole, #1963.)
        "InterlockedPushEntrySList" => {
            let (first, depth) = slist(memory, arg(0));
            let _ = memory.write_ptr_at(arg(1), first);
            set_slist(memory, arg(0), arg(1), depth.wrapping_add(1));
            ok(first)
        }
        "InterlockedPopEntrySList" => {
            let (first, depth) = slist(memory, arg(0));
            if first == 0 {
                return ok(0);
            }
            let next = memory.read_ptr_at(first).unwrap_or(0);
            set_slist(memory, arg(0), next, depth.saturating_sub(1));
            ok(first)
        }
        "InterlockedFlushSList" => {
            let (first, _) = slist(memory, arg(0));
            set_slist(memory, arg(0), 0, 0);
            ok(first)
        }
        "QueryDepthSList" => ok(slist(memory, arg(0)).1 as u64),
        "RtlInterlockedFlushSList" | "RtlInterlockedPopEntrySList" | "RtlQueryDepthSList" | "RtlInterlockedPushEntrySList" => {
            let name = &name[3..];
            call(ctx, memory, name, a)
        }
        // ── RTL bitmaps: RTL_BITMAP { ULONG SizeOfBitMap; PULONG Buffer } ──
        // (The header and the buffer whole, #2007.)
        "RtlInitializeBitMap" => {
            let _ = memory.write_u32_at(arg(0), p(2));
            let _ = memory.write_ptr_at(arg(0) + u64::from(memory.ptr_size()), arg(1));
            ok(0)
        }
        "RtlClearAllBits" | "RtlSetAllBits" => {
            let bitmap = RtlBitmap::read(memory, arg(0));
            bitmap.fill(memory, 0, bitmap.size, name == "RtlSetAllBits");
            ok(0)
        }
        "RtlClearBits" | "RtlSetBits" => {
            let bitmap = RtlBitmap::read(memory, arg(0));
            bitmap.fill(memory, p(1), p(2), name == "RtlSetBits");
            ok(0)
        }
        "RtlAreBitsSet" | "RtlAreBitsClear" => {
            let bitmap = RtlBitmap::read(memory, arg(0));
            let want = name == "RtlAreBitsSet";
            let (start, count) = (p(1), p(2));
            let all = count != 0 && start.checked_add(count).is_some_and(|end| end <= bitmap.size) && (start..start + count).all(|i| bitmap.get(memory, i) == want);
            ok(all as u64)
        }
        "RtlNumberOfSetBits" => {
            let bitmap = RtlBitmap::read(memory, arg(0));
            ok((0..bitmap.size).filter(|&i| bitmap.get(memory, i)).count() as u64)
        }
        "RtlFindClearBits" | "RtlFindClearBitsAndSet" => {
            let bitmap = RtlBitmap::read(memory, arg(0));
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
            ok(memory.write_u64_at(arg(0), luid).is_some() as u64)
        }
        "GetGuiResources" => ok(16),
        // ── Synchronisation objects with the Vista signatures ──
        "CreateEventExW" | "CreateEventExA" => {
            // (security, name, flags: 1 manual reset, 2 initially set, access)
            // (The attributes and the name whole, #2019.)
            let function = if name.ends_with('W') { "CreateEventW" } else { "CreateEventA" };
            ok(win32_whole(ctx, memory, "KERNEL32.dll", function, &[arg(0), u64::from(p(2) & 1), u64::from((p(2) >> 1) & 1), arg(1)]) as u64)
        }
        // (security, name, flags: 1 CREATE_MUTEX_INITIAL_OWNER, access):
        // .NET's Mutex (ILSpy's settings lock, #58).
        "CreateMutexExW" | "CreateMutexExA" => {
            let function = if name.ends_with('W') { "CreateMutexW" } else { "CreateMutexA" };
            ok(win32_whole(ctx, memory, "KERNEL32.dll", function, &[arg(0), u64::from(p(2) & 1), arg(1)]) as u64)
        }
        // (security, initial, maximum, name, flags, access)
        "CreateSemaphoreExW" => {
            ok(win32_whole(ctx, memory, "KERNEL32.dll", "CreateSemaphoreW", &[arg(0), u64::from(p(1)), u64::from(p(2)), arg(3)]) as u64)
        }
        // (security, name, flags: 1 manual reset, access)
        // A name makes it the session's; SECURITY_ATTRIBUTES' bInheritHandle
        // hands it to a child (#306).
        "CreateWaitableTimerExW" | "CreateWaitableTimerExA" => {
            // (The name and the attributes whole, #2007.)
            let timer = crate::win32::sync::timer_name(memory, arg(1), name.ends_with('W'));
            let inherit = crate::win32::sync::inherits(memory, arg(0));
            ok(crate::win32::sync::create_timer(ctx, p(2) & 1 != 0, timer, inherit) as u64)
        }
        "CreateWaitableTimerW" | "CreateWaitableTimerA" => {
            let timer = crate::win32::sync::timer_name(memory, arg(2), name.ends_with('W'));
            let inherit = crate::win32::sync::inherits(memory, arg(0));
            ok(crate::win32::sync::create_timer(ctx, p(1) != 0, timer, inherit) as u64)
        }
        // (access, inherit, name)
        "OpenWaitableTimerW" | "OpenWaitableTimerA" => {
            let timer = crate::win32::sync::timer_name(memory, arg(2), name.ends_with('W'));
            ok(crate::win32::sync::open_timer(ctx, timer, p(1) != 0) as u64)
        }
        "CancelWaitableTimer" => {
            crate::win32::sync::cancel_timer_routine(ctx, p(0));
            ok(u64::from(crate::win32::sync::cancel_timer(ctx, p(0))))
        }
        "SetWaitableTimerEx" | "SetWaitableTimer" => {
            // (timer, &due time, period ms, ...): a negative due time is
            // relative in 100 ns units, a positive one a FILETIME.
            let due = memory.read_u64_at(arg(1)).unwrap_or(0) as i64;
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
            // (handle, existing port, key, threads). Files and pipe ends
            // were bound in `ipc`; here a new port, or what else binds
            // (`eof1191.c bind1247`, #1247).
            let (handle, existing) = (p(0), p(1));
            let mut leaf_bound = None;
            if handle == u32::MAX {
                if existing != 0 {
                    set_error(ctx, 87); // ERROR_INVALID_PARAMETER
                    return ok(0);
                }
            } else {
                // A socket (whose overlapped I/O posts there, #1517),
                // a console handle, the NUL device: bound, with no
                // packets. One opened without overlapped I/O (a console or
                // NUL by CreateFile without FILE_FLAG_OVERLAPPED, a
                // WSASocket without WSA_FLAG_OVERLAPPED) or a socket bound
                // already is ERROR_INVALID_PARAMETER, before the port is
                // looked at (#1251). Anything else (no handle, NULL, an
                // event, a thread, a process, a port, a section, a job,
                // ...) is ERROR_INVALID_HANDLE, as is a port that is none.
                let port_exists = existing == 0 || ctx.shared.borrow().nt.ports.contains_key(&existing);
                let leaf = crate::win32::dlls::bind_to_port(ctx, handle, port_exists);
                let answer = match leaf {
                    Some(answer) => answer,
                    None if crate::win32::dlls::registry::console().is_synchronous_console(ctx, handle) => Err(87),
                    None if crate::win32::crt::is_null_handle(ctx, handle) && crate::win32::kernel32::is_synchronous_nul(ctx, handle) => Err(87),
                    // A console or NUL handle bound once (through it or,
                    // a console's, a duplicate) is refused another binding
                    // (`eof1191.c share1258`, #1258).
                    None if crate::win32::dlls::registry::console().is_console(ctx, handle) => {
                        if crate::win32::dlls::registry::console().is_port_bound(ctx, handle) {
                            Err(87)
                        } else if port_exists {
                            crate::win32::dlls::registry::console().set_port_bound(ctx, handle);
                            Ok(())
                        } else {
                            Err(6)
                        }
                    }
                    None if crate::win32::crt::is_null_handle(ctx, handle) => {
                        if crate::win32::kernel32::is_bound_nul(ctx, handle) {
                            Err(87)
                        } else if port_exists {
                            crate::win32::kernel32::set_bound_nul(ctx, handle, true);
                            Ok(())
                        } else {
                            Err(6)
                        }
                    }
                    None => Err(6),
                };
                if let Err(error) = answer {
                    set_error(ctx, error);
                    return ok(0);
                }
                // A leaf's socket posts its I/O's packets there (#1517).
                leaf_bound = leaf.is_some().then_some(handle);
                if existing != 0 {
                    if let Some(handle) = leaf_bound {
                        crate::win32::kernel32::bind_handle_port(ctx, handle, existing, arg(2));
                    }
                    return ok(arg(1));
                }
            }
            // (Closed ports nothing holds any more go first: #1490.)
            crate::win32::kernel32::let_go_closed_ports(ctx);
            let before = ctx.shared.borrow().last_error;
            let port = win32(ctx, memory, "KERNEL32.dll", "CreateEventW", &[0, 1, 0, 0]);
            if port == 0 {
                // Every handle value in use (#1466).
                return ok(0);
            }
            // A port made leaves the last error as it was (`bind1246.c
            // file-port-before`, #1246), the event's 0 not.
            set_error(ctx, before);
            ctx.shared.borrow_mut().nt.ports.insert(port, VecDeque::new());
            if let Some(handle) = leaf_bound {
                crate::win32::kernel32::bind_handle_port(ctx, handle, port, arg(2));
            }
            ok(port as u64)
        }
        "PostQueuedCompletionStatus" => {
            // (port, bytes, key, overlapped)
            let queued = {
                let mut shared = ctx.shared.borrow_mut();
                // (A closed port's queue stays while something holds it,
                // #1490; it takes no packet.)
                let closed = crate::win32::sync::closed_in(&shared.sync, p(0));
                match shared.nt.ports.get_mut(&p(0)).filter(|_| !closed) {
                    Some(queue) => {
                        queue.push_back((p(1), arg(2), arg(3), std::time::Instant::now(), true));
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
            let port_error = crate::win32::kernel32::await_packet(ctx, memory, port, p(4));
            if let Some(error) = port_error {
                // (Closed while the call waited: no packet, #1490.)
                if error == ERROR_ABANDONED_WAIT_0 {
                    let _ = memory.write_ptr_at(arg(3), 0);
                }
                set_error(ctx, error);
                return ok(0);
            }
            let packet = ctx.shared.borrow_mut().nt.ports.get_mut(&port).and_then(VecDeque::pop_front);
            match packet {
                // The outs whole, and the key and the OVERLAPPED as they
                // were given, whole: a 64-bit program's are often pointers
                // above 4 GiB (#1961).
                Some((bytes, key, overlapped, queued, posted)) => {
                    crate::win32::kobj::note_port_wait(queued);
                    ctx.shared.borrow_mut().nt.taken_posted = posted;
                    let _ = memory.write_u32_at(arg(1), bytes);
                    let _ = memory.write_ptr_at(arg(2), key);
                    let _ = memory.write_ptr_at(arg(3), overlapped);
                    ok(1)
                }
                None => {
                    let _ = memory.write_ptr_at(arg(3), 0);
                    set_error(ctx, 258); // WAIT_TIMEOUT
                    ok(0)
                }
            }
        }
        // (&wait, object, callback, context, timeout, flags): a thread of
        // its own waits and calls back (`waits`), in 32-bit processes too
        // (#237). NULL is ERROR_INVALID_PARAMETER (#1373, measured). A
        // handle the pool cannot wait on (`waits::refused`): the wait is
        // made and handed out, then STATUS_THREADPOOL_HANDLE_EXCEPTION is
        // raised in the caller (#1382, measured): unhandled, it ends the
        // process; continued, the call returns TRUE with a wait that never
        // calls back.
        "RegisterWaitForSingleObject" if p(1) == 0 => {
            set_error(ctx, 87);
            ok(0)
        }
        "RegisterWaitForSingleObject" if crate::win32::waits::refused(ctx, p(1)).is_some() => {
            let status = crate::win32::waits::refused(ctx, p(1)).unwrap_or(0);
            let wait = crate::win32::waits::register_dead(ctx, memory, arg(2), arg(3)).unwrap_or(0);
            let _ = memory.write_ptr_at(arg(0), u64::from(wait));
            let raised = crate::win32::waits::HandleException { status, handle: p(1), wait, callback: arg(2) };
            Some(crate::win32::waits::raise_in_call(ctx, memory, raised, 1, count))
        }
        "RegisterWaitForSingleObject" => match crate::win32::waits::register(ctx, memory, p(1), arg(2), arg(3), p(4), p(5)) {
            Some(wait) => {
                let _ = memory.write_ptr_at(arg(0), u64::from(wait));
                ok(1)
            }
            None => {
                set_error(ctx, 8);
                ok(0)
            }
        },
        // ── Files ──
        "CreateFile2" => {
            // (name, access, share, disposition, parameters): CreateFileW
            // with its flags and attributes given apart (#1239).
            // The name, the parameters and what they point at whole
            // (#1963): CreateFileW is handed its own call's arguments.
            let [flags, security, template] = create_file2_extended(memory, arg(4));
            let wide = [arg(0), arg(1), arg(2), security, arg(3), flags, template];
            let narrow = wide.map(|value| value as u32);
            let handle = crate::win32::x64::as_call(ctx, &wide, || win32(ctx, memory, "KERNEL32.dll", "CreateFileW", &narrow));
            ok(crate::kernel::syscall::widen(handle))
        }
        // (from, to, COPYFILE2_EXTENDED_PARAMETERS or NULL): the paths and
        // the parameters whole (#2019); of these, dwCopyFlags'
        // COPY_FILE_FAIL_IF_EXISTS (1, at 4) counts (the progress routine
        // is not called).
        "CopyFile2" => {
            let fail_if_exists = if arg(2) != 0 { memory.read_u32_at(arg(2) + 4).unwrap_or(0) & 1 } else { 0 };
            let done = win32_whole(ctx, memory, "KERNEL32.dll", "CopyFileW", &[arg(0), arg(1), u64::from(fail_if_exists)]);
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
            // The file's names (hard links) and its index: the file
            // itself, the same through every name and handle of it, so a
            // program can tell that two handles are one file (#1127).
            // Where the host does not say, each handle is a file of its
            // own.
            let index = metadata.as_ref().and_then(crate::win32::shares::identity).map_or(u64::from(p(0)), |(_, file)| file);
            let links = metadata.as_ref().filter(|_| !directory).map_or(1, crate::win32::shares::links);
            bytes.extend_from_slice(&links.to_le_bytes());
            bytes.extend_from_slice(&((index >> 32) as u32).to_le_bytes());
            bytes.extend_from_slice(&(index as u32).to_le_bytes());
            // (At the whole address: a 64-bit program's buffer may be
            // above 4 GiB, #1919.)
            let _ = memory.write_bytes_at(arg(1), &bytes);
            ok(1)
        }
        "K32EnumProcessModules" | "EnumProcessModules" => {
            // (process, modules, bytes, &needed)
            let mut bases: Vec<u32> = vec![ctx.image_base];
            bases.extend(ctx.modules.borrow().iter().filter(|m| !m.going).map(|m| m.image_base).filter(|&b| b != ctx.image_base));
            let needed = bases.len() as u32 * size;
            for (index, base) in bases.iter().enumerate() {
                if (index as u32 + 1) * size <= p(2) {
                    let _ = memory.write_ptr_at(arg(1) + u64::from(index as u32 * size), *base as u64);
                }
            }
            let _ = memory.write_u32_at(arg(3), needed);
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
            // Each from its own list; nonzero if it was there. (The handle
            // whole: OTW's are small numbers, and one above 4 GiB removed
            // the handler at its low half, #2247.)
            let mut shared = ctx.shared.borrow_mut();
            let nt = &mut shared.nt;
            let list = if name.ends_with("RemoveVectoredExceptionHandler") { &mut nt.vectored } else { &mut nt.continue_handlers };
            let before = list.len();
            list.retain(|(h, _)| u64::from(*h) != arg(0));
            let removed = list.len() != before;
            nt.vectored_count.set(nt.vectored.len());
            ok(removed as u64)
        }
        "RtlAddFunctionTable" => {
            // (table, entry count, base)
            ctx.shared.borrow_mut().nt.function_tables.add(arg(2), arg(0), p(1));
            ok(1)
        }
        // (skip, count, frames, &hash), #1613.
        "RtlCaptureStackBackTrace" => ok(crate::win32::dbghelp::walk::capture_back_trace(ctx, memory, p(0), p(1), arg(2), arg(3))),
        "RtlAddGrowableFunctionTable" => {
            // (&handle, table, count, maximum, base, limit)
            let handle = ctx.shared.borrow_mut().nt.function_tables.add_growable(arg(4), arg(5), arg(1), p(2));
            let _ = memory.write_ptr_at(arg(0), handle);
            ok(STATUS_SUCCESS)
        }
        "RtlGrowFunctionTable" => {
            ctx.shared.borrow_mut().nt.function_tables.grow(arg(0), p(1));
            ok(0)
        }
        "RtlDeleteGrowableFunctionTable" => {
            ctx.shared.borrow_mut().nt.function_tables.delete_growable(arg(0));
            ok(0)
        }
        // (A table installed with a callback by its identifier.)
        "RtlDeleteFunctionTable" => {
            let deleted = crate::win32::nt6::clr::delete_table_callback(ctx, arg(0)) || ctx.shared.borrow_mut().nt.function_tables.delete(arg(0));
            ok(deleted.into())
        }
        // (descriptor, &control, &revision)
        "GetSecurityDescriptorControl" => {
            let Some(head) = memory.read_bytes_at(arg(0), 4).filter(|h| h[0] == 1) else {
                set_error(ctx, 1338); // ERROR_INVALID_SECURITY_DESCR
                return ok(0);
            };
            let _ = memory.write_bytes_at(arg(1), &head[2..4]);
            let _ = memory.write_u32_at(arg(2), head[0] as u32);
            ok(1)
        }
        "RegisterTraceGuidsW" => {
            let _ = memory.write_u64_at(arg(7), 0);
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
        "SetThreadStackGuarantee" => ok(vmem::guard::set_stack_guarantee(ctx, memory, arg(0))),
        // (file, buffer, length, flags): \\?\C:\... for a file OTW opened.
        "GetFinalPathNameByHandleW" => {
            let Some(path) = ctx.shared.borrow().file_paths.get(&p(0)).cloned() else {
                set_error(ctx, 6);
                return ok(0);
            };
            // (Through links: the target's, #1680.)
            let absolute = crate::win32::ntfile::symlink::final_path(ctx, p(0), crate::win32::crt::absolute(ctx, &path));
            let mut text: Vec<u16> = if p(3) & 0xF == 0 { r"\\?\".encode_utf16().collect() } else { Vec::new() };
            // (OTW's paths are UTF-8: the name whole, #706.)
            text.extend(crate::win32::crt::path_wide(&absolute));
            if (p(2) as usize) <= text.len() {
                return ok(text.len() as u64 + 1);
            }
            unicode::write_wide_at(memory, arg(1), &text, true);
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
            // A handle on a link itself: 0 bytes, its tag (#1680).
            let link = crate::win32::ntfile::symlink::own_of_handle(ctx, p(0));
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
                    let size = if metadata.is_dir() || link.is_some() { 0 } else { metadata.len() };
                    bytes.extend_from_slice(&((size + 4095) & !4095).to_le_bytes());
                    bytes.extend_from_slice(&size.to_le_bytes());
                    // A file being deleted (FILE_FLAG_DELETE_ON_CLOSE,
                    // DeleteFile, FileDispositionInfo): DeletePending, and
                    // no names left (`delete1241.c`, #1241).
                    let pid = ctx.shared.borrow().pid;
                    let deleting = crate::win32::shares::with(|s| s.delete_pending((pid, p(0))));
                    let links = if deleting {
                        0
                    } else if metadata.is_dir() {
                        1
                    } else {
                        crate::win32::shares::links(&metadata)
                    };
                    bytes.extend_from_slice(&links.to_le_bytes());
                    bytes.extend_from_slice(&[u8::from(deleting), u8::from(metadata.is_dir()), 0, 0]);
                }
                9 => {
                    bytes.extend_from_slice(&attributes.to_le_bytes());
                    bytes.extend_from_slice(&link.as_ref().map_or(0, |link| link.tag()).to_le_bytes());
                }
                18 => {
                    let inode = crate::win32::shares::identity(&metadata).map_or(metadata.len() ^ 0x5A5A, |(_, file)| file);
                    bytes.extend_from_slice(&0x4F54_5700u64.to_le_bytes());
                    bytes.extend_from_slice(&inode.to_le_bytes());
                    bytes.extend_from_slice(&0u64.to_le_bytes());
                }
                // A folder's entries, as many as fit, as NtQueryDirectoryFile
                // gives them: FileIdBothDirectoryInfo (10) and
                // FileFullDirectoryInfo (14), from the start again with
                // their Restart classes (11, 15). Rust's
                // std::fs::remove_dir_all walks a tree so (#1819); the end
                // is ERROR_NO_MORE_FILES.
                10 | 11 | 14 | 15 => {
                    let (class, restart) = match p(1) {
                        10 => (37, 0),
                        11 => (37, 1),
                        14 => (2, 0),
                        _ => (2, 1),
                    };
                    let status = crate::win32::ntfile::query_directory(ctx, memory, &[u64::from(p(0)), 0, 0, 0, 0, arg(2), u64::from(p(3)), class, 0, 0, restart]);
                    let code = match status {
                        0 => return ok(1),
                        0x8000_0006 | 0xC000_000F => 18,
                        0x8000_0005 => 234,
                        0xC000_0008 => 6,
                        0xC000_0022 => 5,
                        _ => 87,
                    };
                    set_error(ctx, code);
                    return ok(0);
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
            let _ = memory.write_bytes_at(arg(2), &bytes);
            ok(1)
        }
        // The screen's scale (#23, `dpi`): an unaware thread or window is
        // told 96, an aware one the system DPI (one display: its DPI too).
        "GetDpiForMonitor" => {
            let dpi = crate::win32::dpi::thread_dpi(&ctx.shared.borrow(), memory.current_thread());
            let _ = memory.write_u32_at(arg(2), dpi);
            let _ = memory.write_u32_at(arg(3), dpi);
            ok(0)
        }
        "GetDpiForSystem" => ok(u64::from(crate::win32::dpi::thread_dpi(&ctx.shared.borrow(), memory.current_thread()))),
        // (Another process's window, or none: as the process's own.)
        "GetDpiForWindow" => {
            let context = crate::win32::dpi::window_context(&ctx.shared.borrow().gui, p(0) as u32);
            ok(u64::from(crate::win32::dpi::dpi_for(context)))
        }
        "EnableNonClientDpiScaling" => ok(1),
        // TRUE always; system aware unless the awareness is fixed already.
        "SetProcessDPIAware" => {
            ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::dpi::ProcessDpi>().set_aware();
            stock_fonts_at_process_dpi(&mut ctx.shared.borrow_mut());
            // (Its screen is the physical one now, #1771.)
            crate::win32::virtualized::refresh(&mut ctx.shared.borrow_mut().gui);
            ok(1)
        }
        // The calling thread's awareness, as Windows answers it.
        "IsProcessDPIAware" => {
            let context = crate::win32::dpi::thread_context(&ctx.shared.borrow(), memory.current_thread());
            ok(u64::from(crate::win32::dpi::awareness_of(context) != 0))
        }
        "SetProcessDpiAwarenessContext" => {
            let Some(context) = dpi_context(arg(0)) else {
                set_error(ctx, 87); // ERROR_INVALID_PARAMETER
                return ok(0);
            };
            let set = ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::dpi::ProcessDpi>().set_context(context);
            stock_fonts_at_process_dpi(&mut ctx.shared.borrow_mut());
            crate::win32::virtualized::refresh(&mut ctx.shared.borrow_mut().gui);
            match set {
                Ok(()) => ok(1),
                Err(code) => {
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        // The contexts are the pseudo-handles -1 (unaware) to -5 (unaware,
        // GDI scaled); anything else (0 among them) is none. WinForms
        // refuses to enter a scope for no context.
        "IsValidDpiAwarenessContext" => ok(u64::from(dpi_context(arg(0)).is_some())),
        "AreDpiAwarenessContextsEqual" => ok(u64::from(dpi_context(arg(0)).is_some() && dpi_context(arg(0)) == dpi_context(arg(1)))),
        // Windows of a thread are hosted as its own (DPI_HOSTING_BEHAVIOR_DEFAULT).
        "GetThreadDpiHostingBehavior" | "SetThreadDpiHostingBehavior" => ok(0),
        // A window's context: its thread's when it was made (#23).
        "GetWindowDpiAwarenessContext" => {
            let context = crate::win32::dpi::window_context(&ctx.shared.borrow().gui, p(0) as u32);
            ok(context as i64 as u64)
        }
        // A thread's own context: the process's until it sets another, and
        // what it set afterwards. WPF's render thread enumerates the
        // monitors once in each context, keeping each pass's bounds under
        // the context the thread then reports: told the same every time,
        // its second pass found bounds there already, took it for a
        // display change and never made its render target (#462).
        "GetThreadDpiAwarenessContext" => {
            let context = crate::win32::dpi::thread_context(&ctx.shared.borrow(), memory.current_thread());
            ok(context as i64 as u64)
        }
        // (context): the thread's previous context; NULL for no context.
        "SetThreadDpiAwarenessContext" => {
            let Some(context) = dpi_context(arg(0)) else {
                set_error(ctx, 87); // ERROR_INVALID_PARAMETER
                return ok(0);
            };
            let thread = memory.current_thread();
            let old = crate::win32::dpi::thread_context(&ctx.shared.borrow(), thread);
            ctx.shared.borrow_mut().dpi_contexts.insert(thread, context);
            ok(old as i64 as u64)
        }
        // DPI_AWARENESS: unaware 0, system 1, per monitor 2; invalid -1.
        "GetAwarenessFromDpiAwarenessContext" => ok(match dpi_context(arg(0)) {
            Some(context) => u64::from(crate::win32::dpi::awareness_of(context)),
            None => u32::MAX as u64,
        }),
        // (value): S_OK, E_ACCESSDENIED once the awareness is fixed.
        "SetProcessDpiAwareness" => {
            let result = ctx.shared.borrow_mut().gui.ext.get_mut::<crate::win32::dpi::ProcessDpi>().set_awareness(p(0) as u32);
            stock_fonts_at_process_dpi(&mut ctx.shared.borrow_mut());
            crate::win32::virtualized::refresh(&mut ctx.shared.borrow_mut().gui);
            ok(u64::from(result))
        }
        // The DPI of a DPI_AWARENESS_CONTEXT (dpi23.c): 96 unaware, the
        // system DPI system aware, 0 per monitor; 0 for no context.
        "GetDpiFromDpiAwarenessContext" => ok(dpi_context(arg(0)).map_or(0, |context| u64::from(crate::win32::dpi::dpi_from_context(context)))),
        // (process, &value): the calling thread's awareness for this
        // process (NULL or its own handle), else the process's.
        "GetProcessDpiAwareness" => {
            let shared = ctx.shared.borrow();
            let context = crate::win32::dpi::thread_context(&shared, memory.current_thread());
            drop(shared);
            if arg(1) == 0 {
                return ok(u64::from(crate::win32::dpi::E_INVALIDARG));
            }
            let _ = memory.write_u32_at(arg(1), crate::win32::dpi::awareness_of(context));
            ok(0)
        }
        "GetSystemMetricsForDpi" => {
            let index = p(0) as u32;
            ok(crate::win32::user::system_metric_for_dpi(&ctx.shared.borrow().gui, index, p(1) as u32) as u32 as u64)
        }
        // (&rect, style, menu, ex style, dpi): the frame's sizes at `dpi`.
        "AdjustWindowRectExForDpi" => {
            let own = crate::win32::dpi::process(&ctx.shared.borrow().gui).dpi();
            // (The RECT whole, #2019.)
            if p(4) == own {
                return ok(win32_whole(ctx, memory, "USER32.dll", "AdjustWindowRectEx", &[arg(0), arg(1), arg(2), arg(3)]) as u64);
            }
            ok(u64::from(crate::win32::user::adjust_window_rect_for_dpi(memory, arg(0), p(1), p(2) != 0, p(3), p(4))))
        }
        // NtQuerySection(section, class, buffer, length, &returned): basic
        // information (base, attributes SEC_COMMIT, maximum size).
        "NtQuerySection" if p(1) == 0 => {
            let Some((_, size)) = ctx.shared.borrow().file_mappings.get(&p(0)).copied() else {
                return ok(0xC000_0008); // STATUS_INVALID_HANDLE
            };
            ok(crate::win32::ipc::section_basic_information(memory, arg(2), p(3), arg(4), size as u64))
        }
        // NtReadFile/NtWriteFile(file, event, APC, its context, &IO status,
        // buffer, length, &offset, key): ReadFile/WriteFile, at once (Rust
        // programs write their standard output and errors this way).
        "NtReadFile" | "NtWriteFile" => {
            let write = name == "NtWriteFile";
            // The buffer, the status block and the offset whole: the
            // MSYS2 runtime's are on its heap and stacks above 4 GiB
            // (#1960).
            let offset = if arg(7) != 0 { memory.read_u64_at(arg(7)).map(|o| o as i64).unwrap_or(-2) } else { -2 };
            // Where a read at an offset found the position (a handle that
            // has moved bytes goes back there from the end of the file).
            let before = if !write && offset >= 0 { crate::win32::crt::seek_file(ctx, p(0), 0, 1) } else { None };
            if offset == -1 && write {
                // FILE_WRITE_TO_END_OF_FILE (0xFFFFFFFF:FFFFFFFF): at the
                // end of the file (#580). (-2, FILE_USE_FILE_POINTER_POSITION:
                // where the file's position is.)
                let high = alloc(ctx, 4);
                let _ = memory.write_u32(high, 0);
                win32(ctx, memory, "KERNEL32.dll", "SetFilePointer", &[p(0), 0, high, 2]); // guard: values (the file's handle; `high` is OTW's)
                ctx.shared.borrow_mut().heap.free(high);
            } else if offset >= 0 && (write || p(6) != 0) {
                // (A read of no bytes leaves the position where it was,
                // whatever the offset: eof1191.c, #1191.)
                let high = alloc(ctx, 4);
                let _ = memory.write_u32(high, (offset >> 32) as u32);
                win32(ctx, memory, "KERNEL32.dll", "SetFilePointer", &[p(0), offset as u32, high, 0]); // guard: values (the file's handle; `high` is OTW's)
                ctx.shared.borrow_mut().heap.free(high);
            }
            let done = alloc(ctx, 4);
            let _ = memory.write_u32(done, 0);
            let function = if write { "WriteFile" } else { "ReadFile" };
            let whole = [arg(0), arg(5), u64::from(p(6)), u64::from(done), 0];
            // The transfer is at the ByteOffset itself, whatever another
            // thread does to the position after it was moved there
            // (#2968).
            if offset >= 0 && p(6) != 0 {
                crate::win32::kernel32::nt_transfer_at(Some(offset as u64));
            }
            // (A pipe's end is `ipc`'s: KERNEL32's plain ReadFile read it
            // as an empty file, STATUS_END_OF_FILE, #2131.)
            let succeeded = crate::win32::x64::with_whole(ctx, &whole, || match crate::win32::ipc::call(ctx, memory, function, &whole) {
                Some(outcome) => outcome.wide.map_or(outcome.value, |w| w as u32),
                None => win32(ctx, memory, "KERNEL32.dll", function, &[p(0), p(5), p(6), done, 0]),
            }) != 0;
            crate::win32::kernel32::nt_transfer_at(None);
            let count = memory.read_u32(done).unwrap_or(0);
            ctx.shared.borrow_mut().heap.free(done);
            let status = match (succeeded, write) {
                (true, false) if count == 0 && p(6) != 0 => 0xC000_0011, // STATUS_END_OF_FILE
                (true, _) => STATUS_SUCCESS,
                (false, _) if ctx.shared.borrow().last_error == 109 => 0xC000_014B, // STATUS_PIPE_BROKEN
                (false, _) if ctx.shared.borrow().last_error == 33 => 0xC000_0054, // STATUS_FILE_LOCK_CONFLICT
                // A message pipe's message longer than the buffer: what
                // fitted, counted (#1518).
                (false, false) if ctx.shared.borrow().last_error == 234 => 0x8000_0005, // STATUS_BUFFER_OVERFLOW
                // No room on the drive for what it adds (#1834).
                (false, true) if ctx.shared.borrow().last_error == 112 => 0xC000_007F, // STATUS_DISK_FULL
                (false, _) => 0xC000_0185, // STATUS_IO_DEVICE_ERROR
            };
            if let Some(before) = before.filter(|_| status == 0xC000_0011 && crate::win32::kernel32::moved_bytes(ctx, p(0))) {
                // (eof1191.c measured ReadFile so; NtReadFile is what it calls.)
                crate::win32::crt::seek_file(ctx, p(0), before as i64, 0);
            }
            // IO_STATUS_BLOCK: the status (pointer-sized), the bytes moved;
            // a pipe whose other end closed leaves it as it was
            // (`pipe2131.c` ntread).
            if arg(4) != 0 && status != 0xC000_014B {
                crate::win32::ntfile::query::write_io_status_at(memory, arg(4), status as u32, u64::from(count));
            }
            ok(status)
        }
        "NtQueryInformationThread" => ok(u64::from(thread_info::query(ctx, memory, a))),
        // Reparse points' FSCTLs (#1680); the others are not offered.
        // (And a pipe's peek, #2491.)
        "NtFsControlFile" => ok(crate::win32::ipc::impersonate::fs_control(ctx, memory, a).or_else(|| crate::win32::ipc::peek::fs_control(ctx, memory, a)).or_else(|| crate::win32::ntfile::symlink::fs_control(ctx, memory, a)).map_or(STATUS_NOT_IMPLEMENTED, u64::from)),
        // Native calls for what OTW does not offer through them.
        "NtQuerySection" | "NtSetInformationProcess" | "NtQuerySystemInformation"
        | "NtCreateFile" => ok(STATUS_NOT_IMPLEMENTED),
        // (A leaf's: the poll of `\Device\Afd` and its cancelling, #2289.)
        "NtDeviceIoControlFile" | "NtCancelIoFileEx" => ok(crate::win32::ntfile::query::leaf_answer(ctx, memory, name, a).map_or(STATUS_NOT_IMPLEMENTED, |outcome| u64::from(outcome.value))),
        "RtlGetLastNtStatus" => ok(0),
        "LdrLoadDll" => {
            // (search path, flags, &name, &handle)
            let name = unicode_string(memory, arg(2));
            let text = alloc(ctx, name.len() as u32 * 2 + 2);
            unicode::write_wide(memory, text, &name, true);
            let handle = win32(ctx, memory, "KERNEL32.dll", "LoadLibraryW", &[text]);
            ctx.shared.borrow_mut().heap.free(text);
            let _ = memory.write_ptr_at(arg(3), handle as u64);
            ok(if handle != 0 { STATUS_SUCCESS } else { 0xC000_0135 })
        }
        "LdrUnloadDll" => {
            let base = crate::win32::vmem::images::internal_address(ctx, memory, arg(0));
            // (STATUS_DLL_NOT_FOUND: `unload2599.c`.)
            ok(if crate::win32::modrefs::release(ctx, memory, base) { STATUS_SUCCESS } else { 0xC000_0135 })
        }
        // No Direct3D or DXGI: programs draw in software.
        "CreateDXGIFactory" | "CreateDXGIFactory1" | "CreateDXGIFactory2" => {
            let out = if name == "CreateDXGIFactory2" { arg(2) } else { arg(1) };
            let _ = memory.write_ptr_at(out, 0);
            ok(0x887A_0004) // DXGI_ERROR_UNSUPPORTED
        }
        "D3D11CreateDevice" => {
            for index in [7, 9] {
                if arg(index) != 0 {
                    let _ = memory.write_ptr_at(arg(index), 0);
                }
            }
            ok(0x887A_0004)
        }
        "D3D10CreateDevice1" | "D2D1CreateFactory" => ok(0x8000_4005),
        // No Direct3D 9 adapter: Direct3DCreate9Ex says so and leaves no
        // object, Direct3DCreate9 gives none, and WPF's composition
        // engine draws in software (#58).
        "Direct3DCreate9Ex" => {
            if arg(1) != 0 {
                let _ = memory.write_ptr_at(arg(1), 0);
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
            let size = memory.read_u32_at(arg(1)).unwrap_or(0).clamp(0, 0x120) as usize;
            let _ = memory.write_bytes_at(arg(1), &bytes[..size.max(44)]);
            ok(0)
        }
        // The next frame of a 60 Hz display.
        "DwmFlush" => {
            crate::win32::sync::blank::wait_for_blank(ctx, memory);
            ok(0)
        }
        // (count, handles, timeout, wake mask, flags: 1 = wait for all)
        "MsgWaitForMultipleObjectsEx" => {
            // (The handles' array whole, #2019.)
            ok(win32_whole(ctx, memory, "USER32.dll", "MsgWaitForMultipleObjectsEx", &[arg(0), arg(1), arg(2), arg(3), arg(4)]) as u64)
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
            // (The OVERLAPPED whole, #2007.)
            let overlapped = arg(first + 2);
            if overlapped == 0 {
                set_error(ctx, 87);
                return ok(0);
            }
            let at = overlapped + u64::from(2 * size);
            let start = memory.read_u32_at(at).unwrap_or(0) as u64 | (memory.read_u32_at(at + 4).unwrap_or(0) as u64) << 32;
            let exclusive = locking && p(1) & 2 != 0;
            match lock_range(ctx, p(0), start, length, locking.then_some(exclusive)) {
                Ok(()) => ok(1),
                Err(code) => {
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        // (All 64 bits of the address: memory above 4 GiB, #1449.)
        "VirtualQueryEx" => call(ctx, memory, "VirtualQuery", &[arg(1), arg(2), arg(3)]),
        "GetNamedSecurityInfoW" => {
            // (The name and the outs whole, #2007.)
            let name = String::from_utf16_lossy(&unicode::read_wstr_at(memory, arg(0)));
            let object = crate::win32::security::api::named_object(ctx, &name, p(1));
            ok(security_info(ctx, memory, object.as_ref(), p(2), [arg(3), arg(4), arg(5), arg(6), arg(7)]) as u64)
        }
        "SetWinEventHook" => ok(0x3E70),
        // No hook is ever called (SetWinEventHook's are not), so none
        // listens for any event: WPF asks before it makes a popup's
        // accessibility bridge (opening a menu, #58).
        "IsWinEventHookInstalled" => ok(0),
        "UnhookWinEvent" | "UnregisterDeviceNotification" => ok(1),
        "RegisterDeviceNotificationW" => ok(0xDE70),
        // (device, index, DISPLAY_DEVICEW, flags): the display adapter, a
        // display's monitor (`nt6::dispconfig`, #2160). (The structure
        // and the name whole, #2007.) DXGI's renderer, the Basic Render
        // Driver, is no display device, as on Windows.
        "EnumDisplayDevicesW" => ok(crate::win32::nt6::dispconfig::enum_display_devices(ctx, memory, true, arg(0), p(1), arg(2), p(3))),
        "SHGetPropertyStoreForWindow" => {
            let _ = memory.write_ptr_at(arg(2), 0);
            ok(0x8000_4001)
        }
        // (path, bind context, flags, interface, &store): a file's
        // properties (a shortcut's AppUserModelID, set by Firefox's
        // installer) are not kept; E_NOTIMPL, as for a window's.
        "SHGetPropertyStoreFromParsingName" => {
            let _ = memory.write_ptr_at(arg(4), 0);
            ok(0x8000_4001)
        }
        // (text, &copy): a copy in CoTaskMemAlloc'd memory, UTF-16. (The
        // text and the out whole, #2007.)
        "SHStrDupW" | "SHStrDupA" => {
            if arg(0) == 0 || arg(1) == 0 {
                return ok(0x8007_0057); // E_INVALIDARG
            }
            let units = if name == "SHStrDupW" {
                unicode::read_wstr_at(memory, arg(0))
            } else {
                unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, arg(0)))
            };
            let copy = alloc(ctx, units.len() as u32 * 2 + 2);
            if copy == 0 {
                let _ = memory.write_ptr_at(arg(1), 0);
                return ok(0x8007_000E); // E_OUTOFMEMORY
            }
            unicode::write_wide(memory, copy, &units, true);
            let _ = memory.write_ptr_at(arg(1), u64::from(copy));
            ok(0)
        }
        // (id): kept for the process (its toasts' sender, #584).
        "SetCurrentProcessExplicitAppUserModelID" => {
            let units = if arg(0) == 0 { Vec::new() } else { unicode::read_wstr_at(memory, arg(0)) };
            if arg(0) == 0 || units.is_empty() {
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
                let _ = memory.write_ptr_at(arg(0), 0);
                return ok(0x8000_4005);
            };
            let units: Vec<u16> = id.encode_utf16().collect();
            let copy = alloc(ctx, units.len() as u32 * 2 + 2);
            if copy == 0 {
                let _ = memory.write_ptr_at(arg(0), 0);
                return ok(0x8007_000E); // E_OUTOFMEMORY
            }
            unicode::write_wide(memory, copy, &units, true);
            let _ = memory.write_ptr_at(arg(0), u64::from(copy));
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
            // (The buffer and the size whole, #2007.)
            let capacity = memory.read_u32_at(arg(2)).unwrap_or(0);
            let _ = memory.write_u32_at(arg(2), if (capacity as usize) > text.len() { text.len() } else { text.len() + 1 } as u32);
            if arg(1) == 0 || (capacity as usize) <= text.len() {
                set_error(ctx, 234); // ERROR_MORE_DATA
                return ok(0);
            }
            if name.ends_with('W') {
                unicode::write_wide_at(memory, arg(1), &text.encode_utf16().collect::<Vec<_>>(), true);
            } else {
                let _ = memory.write_bytes_at(arg(1), &[text.as_bytes(), &[0]].concat());
            }
            ok(1)
        }
        // No size, an address below 64 KiB, or a range that does not end
        // in user space (#1995, `va1995-windows-x64.txt`).
        // Placeholders are VirtualAlloc2's (#2801).
        "VirtualAlloc"
            if arg(1) == 0
                || (arg(0) != 0 && arg(0) < 0x1_0000)
                || arg(0).checked_add(arg(1)).is_none_or(|end| end > vmem::USER_END64)
                || p(2) & (vmem::placeholders::MEM_RESERVE_PLACEHOLDER | vmem::placeholders::MEM_REPLACE_PLACEHOLDER) != 0 =>
        {
            set_error(ctx, 87);
            ok(0)
        }
        // A 64-bit request: reservations of 4 GiB or more go above 4 GiB,
        // and so do those asked for at an address there (SpiderMonkey's
        // 2 GiB of JIT code, which in the low 4 GiB left too little room
        // for the workers Firefox starts later).
        "VirtualAlloc" => {
            let trace = std::env::var_os("OTW_TRACE_VMEM").is_some();
            let committing = vmem::owns_high(ctx, arg(0));
            let reserving = p(2) & 0x2000 != 0;
            let high = if committing && reserving {
                // Reserving what is reserved: ERROR_INVALID_ADDRESS.
                Some(Err(487))
            } else if committing {
                Some(vmem::commit_high(ctx, memory, arg(0), arg(1)))
            } else if arg(0) > u64::from(u32::MAX) && !reserving {
                // Committing free memory above 4 GiB (#1995).
                Some(Err(487))
            } else if (arg(1) >= vmem::HIGH_THRESHOLD || arg(0) >= vmem::HIGH_THRESHOLD) && reserving {
                Some(vmem::reserve_high(ctx, memory, arg(0), arg(1), p(2), p(3)))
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
                    // (A stack's guard pages, #2073.)
                    vmem::guard::mark(ctx, memory, *address, arg(0).saturating_add(arg(1)), p(3) as u32);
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
            let result = win32(ctx, memory, "KERNEL32.dll", "VirtualAlloc", &[p(0), p(1), p(2), p(3)]);
            if trace {
                eprintln!("[vmem] alloc {:#x} size {:#x} type {:#x} -> {result:#x} (error {})", arg(0), arg(1), p(2), ctx.shared.borrow().last_error);
            }
            // No room left low for a reservation at no address: above 4 GiB,
            // where Windows puts every one of a 64-bit process's (#1995:
            // V8's 512 MiB tables, after its cages' windows took the low
            // space apart).
            if result == 0 && arg(0) == 0 && reserving && ctx.shared.borrow().last_error == 8 {
                let high = vmem::reserve_high(ctx, memory, 0, arg(1), p(2), p(3));
                if trace {
                    eprintln!("[vmem] no room low: high alloc size {:#x} -> {high:x?}", arg(1));
                }
                return match high {
                    Ok(address) => ok(address),
                    Err(code) => {
                        set_error(ctx, code);
                        ok(0)
                    }
                };
            }
            ok(result as u64)
        }
        // A placeholder made, split, joined, or freed the wrong way
        // (#2801), above 4 GiB; below, `vmem::free` sees to it.
        "VirtualFree" if arg(0) > u64::from(u32::MAX) && vmem::placeholders::frees(ctx, arg(0), p(2)) && !(p(2) == 0x8000 && arg(1) == 0) => {
            let result = vmem::placeholders::free(ctx, memory, arg(0), arg(1), p(2)).unwrap_or(Err(487));
            if std::env::var_os("OTW_TRACE_VMEM").is_some() {
                eprintln!("[vmem] placeholder free {:#x} size {:#x} type {:#x} -> {result:?}", arg(0), arg(1), p(2));
            }
            if let Err(code) = result {
                set_error(ctx, code);
            }
            ok(u64::from(result.is_ok()))
        }
        "VirtualFree" if vmem::owns_high(ctx, arg(0)) => {
            // Decommitting leaves the pages mapped (no code may run there
            // any more); releasing unmaps them.
            // MEM_RELEASE takes the whole reservation, with no size (#1995).
            // (A view is neither decommitted nor released, #2525.)
            if (p(2) != 0x4000 && p(2) != 0x8000) || (p(2) == 0x8000 && arg(1) != 0) || vmem::high_views::refuses_free(ctx, arg(0), p(2)) {
                set_error(ctx, 87);
                return ok(0);
            }
            if p(2) == 0x4000 {
                match vmem::checked_decommit_high(ctx, memory, arg(0), arg(1)) {
                    Ok((start, end)) => high_protection_changed(memory, start, end - start),
                    Err(code) => {
                        set_error(ctx, code);
                        return ok(0);
                    }
                }
            }
            if std::env::var_os("OTW_TRACE_VMEM").is_some() {
                eprintln!("[vmem] high free {:#x} size {:#x} type {:#x}", arg(0), arg(1), p(2));
            }
            if p(2) == 0x8000 {
                if let Err(code) = vmem::release_high(ctx, memory, arg(0)) {
                    set_error(ctx, code);
                    return ok(0);
                }
            }
            ok(1)
        }
        // Above 4 GiB and in no reservation: ERROR_INVALID_ADDRESS (not the
        // low half's, #1995).
        "VirtualFree" if arg(0) > u64::from(u32::MAX) => {
            set_error(ctx, if p(2) != 0x4000 && p(2) != 0x8000 { 87 } else { 487 });
            ok(0)
        }
        "VirtualFree" if arg(1) > u64::from(u32::MAX) => {
            set_error(ctx, 87);
            ok(0)
        }
        "VirtualFree" => {
            let result = win32(ctx, memory, "KERNEL32.dll", "VirtualFree", &[p(0), p(1), p(2)]);
            if std::env::var_os("OTW_TRACE_VMEM").is_some() {
                eprintln!("[vmem] free {:#x} size {:#x} type {:#x} -> {result}", arg(0), arg(1), p(2));
            }
            ok(result as u64)
        }
        // (A placeholder has no protection to change, #2801.)
        "VirtualProtect" if arg(0) > u64::from(u32::MAX) && vmem::placeholders::contains(ctx, arg(0)) => {
            set_error(ctx, 487);
            ok(0)
        }
        // Memory above 4 GiB keeps no protection of its own, but the
        // change still reaches the CPUs (#522): SpiderMonkey's JIT code
        // lives there, made writable, rewritten (by any thread, for any
        // of them) and made executable again; no other CPU would drop
        // what it translated of the old code.
        "VirtualProtect" if vmem::owns_high(ctx, arg(0)) => {
            high_protection_changed(memory, arg(0), arg(1));
            vmem::guard::mark(ctx, memory, arg(0), arg(0).saturating_add(arg(1)), p(2) as u32);
            crate::win32::discard::protected(ctx, memory, arg(0), arg(0).saturating_add(arg(1).max(1)), p(2) as u32);
            let _ = memory.write_u32_at(arg(3), 4);
            ok(1)
        }
        // (The old protection's DWORD whole, #1919.)
        "VirtualProtect" => ok(crate::win32::x64::with_whole(ctx, &a[..4.min(a.len())], || win32(ctx, memory, "KERNEL32.dll", "VirtualProtect", &[p(0), p(1), p(2), p(3)])) as u64),
        // A high reservation, or the high view of a program mapped at its
        // base above 4 GiB as well as low (#129, #1449). (VirtualProtect
        // there reaches the image through the low view, which gives the
        // rights at both.)
        // Past the end of user space: ERROR_INVALID_PARAMETER (#1995).
        "VirtualQuery" if arg(0) >= vmem::USER_END64 => {
            set_error(ctx, 87);
            ok(0)
        }
        // A free address above 4 GiB: MEM_FREE up to what is next (#1995).
        "VirtualQuery" => match vmem::query_high(ctx, arg(0)).or_else(|| vmem::image_query_high(ctx, memory, arg(0))).or_else(|| vmem::free_query_high(ctx, memory, arg(0))).or_else(|| vmem::free_query_low(ctx, memory, arg(0))) {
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
                let _ = memory.write_bytes_at(arg(1), &bytes);
                ok(48)
            }
            // (The MEMORY_BASIC_INFORMATION's address whole, #1919.)
            None => ok(crate::win32::x64::with_whole(ctx, &[arg(0), arg(1), arg(2), 0], || win32(ctx, memory, "KERNEL32.dll", "VirtualQuery", &[p(0), p(1), p(2), 0])) as u64),
        },
        "GlobalMemoryStatusEx" => {
            let (total, free) = crate::platform::load::memory().unwrap_or((2 << 30, 1 << 30));
            // (At its whole address: a 64-bit program's may be above 4 GiB.)
            let top = if size == 8 { 0x7FFF_FFFE_FFFF } else if ctx.shared.borrow().large_address_aware { 0xFFFE_FFFF } else { 0x7FFE_FFFF };
            let _ = memory.write_bytes_at(arg(0), &memory_status_ex(total, free, top));
            ok(1)
        }
        "IsValidSecurityDescriptor" => ok(1),
        "GetSystemCpuSetInformation" => {
            // (buffer, length, &returned, process, flags): a CPU set for
            // each processor OTW reports (#468; SYSTEM_CPU_SET_INFORMATION,
            // 32 bytes each). Callers ask for the size first: they get it,
            // with ERROR_INSUFFICIENT_BUFFER, and allocate that much.
            const SIZE: u32 = 32;
            let processors = crate::win32::processor_count(ctx, size == 8);
            let total = SIZE * processors;
            if arg(2) != 0 {
                let _ = memory.write_u32_at(arg(2), total);
            }
            if arg(0) == 0 || (p(1) as u32) < total {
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
            let _ = memory.write_bytes_at(arg(0), &sets);
            ok(1)
        }
        // (lcid, buffer, capacity, flags) and (name, flags): `nt6::locales` (#2298).
        "LCIDToLocaleName" => ok(crate::win32::nt6::locales::lcid_to_locale_name(ctx, memory, p(0), arg(1), p(2), p(3))),
        "LocaleNameToLCID" => ok(crate::win32::nt6::locales::locale_name_to_lcid(ctx, memory, arg(0), p(1))),
        "RoActivateInstance" => {
            // (class, &instance): out pointer whole, then apartment, then
            // class name (roinit2721.cpp, #2721).
            if arg(1) == 0 {
                return ok(0x8000_4003); // E_POINTER
            }
            let _ = memory.write_ptr_at(arg(1), 0);
            if crate::win32::nt6::apartment::apartment_type(ctx, memory.current_thread()).is_none() {
                return ok(0x8004_01F0); // CO_E_NOTINITIALIZED
            }
            if hstring_text(memory, arg(0)).is_empty() {
                return ok(0x8007_0057); // E_INVALIDARG
            }
            ok(0x8004_0154) // REGDB_E_CLASSNOTREG
        }
        // WINMM's timer: milliseconds since start.
        "timeGetTime" => ok(ctx.shared.borrow().ticks() & 0xFFFF_FFFF),
        "timeBeginPeriod" | "timeEndPeriod" => ok(0),
        "timeGetDevCaps" => {
            let _ = memory.write_u32_at(arg(0), 1);
            let _ = memory.write_u32_at(arg(0) + 4, 1_000_000);
            ok(0)
        }
        // (object, type, information, &owner, &group, &dacl, &sacl, &descriptor)
        "GetSecurityInfo" => {
            let object = crate::win32::security::api::handle_object(ctx, p(0), p(1));
            ok(security_info(ctx, memory, object.as_ref(), p(2), [arg(3), arg(4), arg(5), arg(6), arg(7)]) as u64)
        }
        "CommandLineToArgvW" => {
            // (line, &count): one block of pointers then the strings.
            let line = if arg(0) == 0 { Vec::new() } else { unicode::read_wstr_at(memory, arg(0)) };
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
            let _ = memory.write_u32_at(arg(1), args.len() as u32);
            ok(block as u64)
        }
        "CoGetApartmentType" => {
            // (The type and qualifier: `nt6::apartment`'s, #1669.)
            let (kind, qualifier, hr) = match crate::win32::nt6::apartment::apartment_type(ctx, memory.current_thread()) {
                Some((kind, qualifier)) => (kind, qualifier, 0),
                None => (u32::MAX, 0, 0x8004_01F0), // CO_E_NOTINITIALIZED
            };
            let _ = memory.write_u32_at(arg(0), kind);
            let _ = memory.write_u32_at(arg(1), qualifier);
            ok(hr)
        }
        // ── Security: descriptors are accepted, nothing is enforced ──
        "InitializeAcl" => {
            // ACL header: revision, size, ACE count.
            let mut header = vec![p(2) as u8, 0];
            header.extend_from_slice(&(p(1) as u16).to_le_bytes());
            header.extend_from_slice(&[0, 0, 0, 0]);
            let _ = memory.write_bytes_at(arg(0), &header);
            ok(1)
        }
        // (acl, revision, [flags,] mask or policy, sid): the entry added at
        // the end of the ACL, if it has room.
        "AddAccessAllowedAce" | "AddAccessDeniedAce" | "AddAccessAllowedAceEx" | "AddMandatoryAce" => {
            let (kind, flags, mask, sid) = match name {
                "AddAccessAllowedAce" => (0u8, 0u8, p(2), arg(3)),
                "AddAccessDeniedAce" => (1, 0, p(2), arg(3)),
                "AddAccessAllowedAceEx" => (0, p(2) as u8, p(3), arg(4)),
                _ => (0x11, p(2) as u8, p(3), arg(4)), // SYSTEM_MANDATORY_LABEL_ACE
            };
            match append_ace(memory, arg(0), kind, flags, mask, sid) {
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
            let head = memory.read_bytes_at(arg(0), 4).unwrap_or_default();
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
            let _ = memory.write_bytes_at(arg(0) + 2, &control.to_le_bytes());
            let _ = memory.write_ptr_at(arg(0) + field, arg(1));
            ok(1)
        }
        "IsValidSid" => ok(1),
        "GetLengthSid" => {
            let count = memory.read_bytes_at(arg(0) + 1, 1).and_then(|b| b.first().copied()).unwrap_or(0) as u64;
            ok(8 + 4 * count)
        }
        "CopySid" => {
            let count = memory.read_bytes_at(arg(2) + 1, 1).and_then(|b| b.first().copied()).unwrap_or(0) as u32;
            let length = 8 + 4 * count;
            if p(0) < length {
                set_error(ctx, 122);
                return ok(0);
            }
            let bytes = memory.read_bytes_at(arg(2), length as usize).unwrap_or_default();
            let _ = memory.write_bytes_at(arg(1), &bytes);
            ok(1)
        }
        // ── Windows Runtime: not there ──
        // HSTRING: a header holding the length (at 4) and the characters'
        // address (at 16), as Windows lays it out: C++/WinRT makes its own
        // strings and hands them over.
        "WindowsCreateStringReference" | "WindowsCreateString" => {
            // (text, length, header, &string) / (text, length, &string)
            // (The text, a caller's header and the out whole: a 64-bit
            // program's may be above 4 GiB, #2007.)
            let (header, out) = if name == "WindowsCreateString" {
                let block = alloc(ctx, 32 + p(1) * 2 + 2);
                let text = memory.read_bytes_at(arg(0), p(1) as usize * 2).unwrap_or_default();
                let _ = memory.write_bytes(block + 32, &text);
                let _ = memory.write_bytes(block + 32 + p(1) * 2, &[0, 0]);
                let _ = memory.write_u32(block + 4, p(1));
                let _ = memory.write_ptr(block + HSTRING_TEXT, (block + 32) as u64);
                (u64::from(block), arg(2))
            } else {
                let _ = memory.write_u32_at(arg(2), 1);
                let _ = memory.write_u32_at(arg(2) + 4, p(1));
                let _ = memory.write_ptr_at(arg(2) + u64::from(HSTRING_TEXT), arg(0));
                (arg(2), arg(3))
            };
            let _ = memory.write_ptr_at(out, if p(1) == 0 { 0 } else { header });
            ok(0)
        }
        "WindowsGetStringRawBuffer" => {
            if arg(0) == 0 {
                if arg(1) != 0 {
                    let _ = memory.write_u32_at(arg(1), 0);
                }
                return ok(static_empty(ctx, memory) as u64);
            }
            if arg(1) != 0 {
                let length = memory.read_u32_at(arg(0) + 4).unwrap_or(0);
                let _ = memory.write_u32_at(arg(1), length);
            }
            ok(memory.read_ptr_at(arg(0) + u64::from(HSTRING_TEXT)).unwrap_or(0))
        }
        "WindowsDeleteString" => ok(0),
        // (class, iid, &factory): the classes OTW has (winrt), once the
        // thread is in an apartment or the implicit MTA (#2721).
        "RoGetActivationFactory" => {
            if arg(2) == 0 {
                return ok(0x8000_4003); // E_POINTER
            }
            // (The IID and out pointer whole: a 64-bit program's may be
            // above 4 GiB, #1653.)
            crate::win32::nt6::typeinfo::write_ptr(memory, arg(2), 0);
            if crate::win32::nt6::apartment::apartment_type(ctx, memory.current_thread()).is_none() {
                return ok(0x8004_01F0); // CO_E_NOTINITIALIZED
            }
            let class = hstring_text(memory, arg(0));
            if class.is_empty() {
                return ok(0x8007_0057); // E_INVALIDARG
            }
            if std::env::var_os("OTW_TRACE_COM").is_some() {
                eprintln!("[winrt] RoGetActivationFactory {class}");
            }
            ok(crate::win32::dlls::registry::activation_factory(ctx, memory, &class, arg(1), arg(2)).unwrap_or(0x8004_0154))
        }
        _ => None,
    }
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

/// OTW_TRACE_ADDRESS=0x...: trace waits and wakes on that address.
fn trace_address() -> Option<u32> {
    static ADDRESS: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *ADDRESS.get_or_init(|| std::env::var("OTW_TRACE_ADDRESS").ok().and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok()))
}
