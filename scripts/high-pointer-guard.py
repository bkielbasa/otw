#!/usr/bin/env python3
"""Guard the API functions that take a 64-bit program's pointers whole.

A 64-bit program's buffers may be above 4 GiB with a low half of 0 (the
64-bit MSYS2 runtime's heap is at 0x8_0000_0000, #1919). The 32-bit
handlers see each argument cut to 32 bits (`args[N]`, `p(N)`); used as a
guest address that writes the program's data at the wrong place. The
functions listed in GUARDED were made to take their pointers whole
(`x64::whole_arg`, `arg(N)` and the `GuestMemoryAt` / `*_at` helpers).
This script fails when one of their match arms uses a cut argument as an
address again: `memory.read_u32(args[2])`, `write_wide(memory, p(1), ..)`.

Usage:
  scripts/high-pointer-guard.py [--root DIR]   check the tree
  scripts/high-pointer-guard.py --self-test    check the checker
"""

import argparse
import os
import re
import sys

# The functions whose pointer arguments are whole (#1919).
GUARDED = {
    # KERNEL32: modules, paths, files, the environment, conversions.
    "GetModuleFileNameW", "GetModuleHandleExW", "GetModuleHandleExA",
    "GetEnvironmentVariableW", "GetEnvironmentVariableA",
    "SetEnvironmentVariableW", "SetEnvironmentVariableA",
    "GetCurrentDirectoryW", "GetTempPathW", "GetFullPathNameW",
    "GetTempFileNameW", "FindFirstFileW", "FindNextFileW",
    "GetFileAttributesExW", "GetCompressedFileSizeW", "GetFinalPathNameByHandleW",
    "GetFileInformationByHandle", "GetFileInformationByHandleEx",
    "ReadFile", "WriteFile", "MultiByteToWideChar", "WideCharToMultiByte",
    "VirtualQuery", "VirtualProtect", "K32EnumProcessModules", "EnumProcessModules",
    "CreatePipe",
    # ntdll: counted strings, objects, memory, times, SIDs and ACLs.
    "RtlInitUnicodeString", "RtlInitAnsiString", "RtlDuplicateUnicodeString",
    "RtlAnsiStringToUnicodeString", "RtlUnicodeStringToAnsiString",
    "RtlCompareUnicodeString", "RtlEqualUnicodeString", "RtlCopyUnicodeString",
    "RtlAppendUnicodeToString", "RtlAppendUnicodeStringToString",
    "RtlPrefixUnicodeString", "RtlCreateUnicodeStringFromAsciiz",
    "RtlLengthSid", "RtlCopySid", "RtlEqualSid", "RtlConvertSidToUnicodeString",
    "RtlGetAce", "RtlFirstFreeAce", "RtlGetControlSecurityDescriptor",
    "LdrLoadDll", "NtAllocateLocallyUniqueId", "NtQuerySystemTime",
    "RtlGetNtVersionNumbers", "NtCreateDirectoryObject", "NtCreateSection",
    "NtCreateEvent", "NtOpenEvent", "NtOpenProcess", "NtOpenThread",
    "NtOpenKey", "NtOpenKeyEx", "NtCreateKey", "NtOpenSection",
    "NtAllocateVirtualMemory", "NtFreeVirtualMemory", "NtProtectVirtualMemory",
    # ntdll: the native file calls (#1960).
    "NtCreateFile", "NtOpenFile", "NtReadFile", "NtWriteFile",
    "NtQueryInformationFile", "NtSetInformationFile", "NtQueryDirectoryFile",
    "NtQueryVolumeInformationFile", "NtQueryAttributesFile", "NtQueryFullAttributesFile",
    "NtFsControlFile", "NtFlushBuffersFile", "NtMapViewOfSection", "NtDuplicateObject",
    "NtSignalAndWaitForSingleObject",
    # KERNEL32: OVERLAPPED structures and completion ports (#1961).
    "GetOverlappedResult", "GetOverlappedResultEx", "GetQueuedCompletionStatus",
    "GetQueuedCompletionStatusEx", "ConnectNamedPipe", "TransactNamedPipe",
    "PostQueuedCompletionStatus", "CreateIoCompletionPort", "DuplicateHandle",
    # KERNEL32: the lock initialisers (Chromium's locks above 4 GiB).
    "InitializeCriticalSection", "InitializeCriticalSectionEx",
    "InitializeSRWLock", "InitializeConditionVariable", "InitOnceInitialize",
    "InitializeSListHead",
    # KERNEL32 / ntdll: the locks' waits, wake-ups and give-backs (#1982).
    "EnterCriticalSection", "TryEnterCriticalSection", "LeaveCriticalSection",
    "AcquireSRWLockExclusive", "AcquireSRWLockShared", "ReleaseSRWLockExclusive",
    "ReleaseSRWLockShared", "TryAcquireSRWLockExclusive", "TryAcquireSRWLockShared",
    "SleepConditionVariableCS", "SleepConditionVariableSRW",
    "WakeConditionVariable", "WakeAllConditionVariable",
    "RtlAcquireSRWLockExclusive", "RtlAcquireSRWLockShared",
    "RtlReleaseSRWLockExclusive", "RtlReleaseSRWLockShared",
    "RtlWakeConditionVariable", "RtlWakeAllConditionVariable",
    "RtlSleepConditionVariableSRW", "RtlInitializeSRWLock",
    "RtlInitializeConditionVariable", "RtlRunOnceInitialize",
    "WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll", "CreateThread",
    # ADVAPI32: the registry (#1962).
    "RegCreateKeyExW", "RegOpenKeyExW", "RegSetValueExW", "RegQueryValueExW",
    "RegEnumValueW", "RegEnumKeyExW", "RegQueryInfoKeyW", "RegGetValueW",
    # ADVAPI32: the token, SIDs, accounts.
    "OpenProcessToken", "OpenThreadToken", "GetTokenInformation",
    "AdjustTokenPrivileges", "LookupPrivilegeValueW", "LookupPrivilegeValueA",
    "GetUserNameW", "GetUserNameA", "LookupAccountSidW", "LookupAccountSidA",
    "LookupAccountNameW", "LookupAccountNameA", "CopySid", "GetLengthSid",
    "SetSecurityDescriptorOwner", "SetSecurityDescriptorGroup",
    # KERNEL32: the timer queues, registered waits and the thread pool (#1963).
    "QueueUserAPC", "QueueUserWorkItem", "CreateTimerQueueTimer", "RegisterWaitForSingleObject",
    "CreateThreadpoolWork", "SubmitThreadpoolWork", "TrySubmitThreadpoolCallback",
    "CreateThreadpoolTimer", "SetThreadpoolTimer", "CreateThreadpoolWait", "SetThreadpoolWait",
    "LeaveCriticalSectionWhenCallbackReturns",
    # KERNEL32 / ntdll: one-time initialisation (#1963).
    "InitOnceBeginInitialize", "InitOnceComplete", "InitOnceExecuteOnce",
    "RtlRunOnceBeginInitialize", "RtlRunOnceComplete", "RtlRunOnceExecuteOnce",
    # KERNEL32: thread descriptions, the machine, locale names and strings (#1963).
    "SetThreadDescription", "GetThreadDescription", "IsWow64Process2", "GetMachineTypeAttributes",
    "IsWow64GuestMachineSupported", "GetSystemWow64Directory2W", "IsValidLocaleName",
    "ResolveLocaleName", "FindNLSStringEx", "FindNLSString", "FindStringOrdinal", "NormalizeString",
    "GetNLSVersionEx", "GetCalendarInfoEx", "EnumCalendarInfoExEx",
    # KERNEL32 / api-ms-win-core-path: CreateFile2 and the PathCch functions (#1963).
    "CreateFile2", "PathCchSkipRoot", "PathCchIsRoot", "PathIsUNCEx", "PathCchCombine",
    "PathCchCombineEx", "PathCchAppend", "PathCchAppendEx", "PathCchCanonicalize",
    "PathCchCanonicalizeEx", "PathCchRemoveBackslash", "PathCchAddBackslash",
    "PathCchStripToRoot", "PathCchRemoveFileSpec",
    # ntdll / KERNEL32: unwinding, contexts and function tables (#1963).
    "RtlCaptureContext", "RtlLookupFunctionEntry", "RtlVirtualUnwind", "RtlRestoreContext",
    "RtlRaiseException", "InitializeContext", "CopyContext", "LocateXStateFeature",
    "RtlAddGrowableFunctionTable",
    # KERNEL32 / PSAPI / ntdll: the process, processor and clock queries (#1963).
    "GetCurrentThreadStackLimits", "QueryInterruptTime", "QueryInterruptTimePrecise",
    "ApiSetQueryApiSetPresence", "ApiSetQueryApiSetPresenceEx", "IsApiSetImplemented",
    "GetNumaHighestNodeNumber", "GetNumaNodeProcessorMask", "GetNumaProcessorNode",
    "IsProcessInJob", "GetSystemTimeAdjustment", "GetThreadTimes",
    "K32GetProcessMemoryInfo", "GetProcessMemoryInfo", "K32QueryWorkingSet", "QueryWorkingSet",
    "GetProcessShutdownParameters", "GetVolumePathNameW", "GetVolumePathNameA",
    "GetLogicalProcessorInformation", "QueryMemoryResourceNotification",
    # KERNEL32 / ntdll: interlocked singly linked lists (#1963).
    "InterlockedPushEntrySList", "InterlockedPopEntrySList", "InterlockedFlushSList", "QueryDepthSList",
    "RtlInterlockedPushEntrySList", "RtlInterlockedPopEntrySList", "RtlInterlockedFlushSList",
    "RtlQueryDepthSList",
    # KERNEL32: completion routines' and folder watches' OVERLAPPEDs (#1979).
    "ReadFileEx", "WriteFileEx", "ReadDirectoryChangesW",
    # KERNEL32 / ntdll / PSAPI: thread contexts, process and thread
    # queries, processor groups and cycle times (#2007).
    "GetThreadContext", "SetThreadContext", "Wow64GetThreadContext", "Wow64SetThreadContext",
    "GetProcessTimes", "GetThreadIOPendingFlag", "GetCurrentProcessorNumberEx",
    "QueryUnbiasedInterruptTime", "QueryUnbiasedInterruptTimePrecise", "GetProcessHandleCount",
    "GetProcessHeaps", "IsWow64Process", "GetLogicalProcessorInformationEx",
    "NtQueryInformationProcess", "GetSystemCpuSetInformation", "K32GetModuleFileNameExW",
    "GetProcessGroupAffinity", "GetThreadGroupAffinity", "SetThreadGroupAffinity",
    "GetThreadIdealProcessorEx", "SetThreadIdealProcessorEx", "GetNumaProcessorNodeEx",
    "QueryThreadCycleTime", "QueryProcessCycleTime", "QueryFullProcessImageNameW",
    "QueryFullProcessImageNameA", "EnumProcesses", "K32EnumProcesses", "Process32First",
    "Process32Next", "Process32FirstW", "Process32NextW", "Thread32First", "Thread32Next",
    "Module32First", "Module32Next", "Module32FirstW", "Module32NextW",
    "GetModuleFileNameExW", "GetModuleFileNameExA", "GetModuleBaseNameW", "GetModuleBaseNameA",
    "GetMappedFileNameW", "GetMappedFileNameA", "GetProcessImageFileNameW", "GetProcessImageFileNameA",
    "GetModuleInformation", "K32GetModuleInformation", "EnumDeviceDrivers", "GetSystemTimes",
    # KERNEL32 / ntdll: a process's memory read, written and queried (#2007).
    "ReadProcessMemory", "WriteProcessMemory", "NtReadVirtualMemory", "NtWriteVirtualMemory",
    "NtQueryVirtualMemory", "VirtualQueryEx", "VirtualProtectEx", "VirtualFreeEx",
    # ntdll / ADVAPI32 / KERNEL32: objects, sections, descriptors, timers (#2007).
    "NtQueryObject", "NtQuerySection", "GetSecurityDescriptorControl", "InitializeAcl",
    "GetSecurityInfo", "GetNamedSecurityInfoW", "CreateWaitableTimerExW", "CreateWaitableTimerExA",
    "CreateWaitableTimerW", "CreateWaitableTimerA", "OpenWaitableTimerW", "OpenWaitableTimerA",
    "SetWaitableTimer", "SetWaitableTimerEx", "EventRegister", "RegisterTraceGuidsW",
    # KERNEL32: a file's information, links and locks (#2007).
    "SetFileInformationByHandle", "CreateHardLinkW", "CreateHardLinkA", "CreateSymbolicLinkW",
    "CreateSymbolicLinkA", "LockFileEx", "UnlockFileEx",
    # The clock, the DPI, the displays, the devices, names and locales (#2007).
    "RtlQueryPerformanceCounter", "GetUserDefaultLocaleName", "LCIDToLocaleName",
    "GetDpiForMonitor", "GetProcessDpiAwareness", "DwmGetCompositionTimingInfo",
    "EnumDisplayDevicesW", "SetupDiGetClassDevsW", "SetupDiEnumDeviceInfo",
    "SetupDiGetDeviceRegistryPropertyW", "GetComputerNameExW", "GetComputerNameExA",
    "timeGetDevCaps", "CoGetApartmentType",
    # Strings, bitmaps and HSTRINGs (#2007).
    "memcpy", "memmove", "memcmp", "RtlCompareMemory", "RtlInitializeBitMap",
    "RtlClearAllBits", "RtlSetAllBits", "RtlClearBits", "RtlSetBits", "RtlAreBitsSet",
    "RtlAreBitsClear", "RtlNumberOfSetBits", "RtlFindClearBits", "RtlFindClearBitsAndSet",
    "WindowsCreateStringReference", "WindowsCreateString", "WindowsGetStringRawBuffer",
    "RoGetActivationFactory", "DllGetActivationFactory", "RoActivateInstance",
    "SHStrDupW", "SHStrDupA", "SetCurrentProcessExplicitAppUserModelID",
    "GetCurrentProcessExplicitAppUserModelID", "CommandLineToArgvW",
    "SHGetPropertyStoreForWindow", "SHGetPropertyStoreFromParsingName",
    "CreateDXGIFactory", "CreateDXGIFactory1", "CreateDXGIFactory2", "D3D11CreateDevice",
    "Direct3DCreate9Ex",
    # nt6::display and nt6::url (#2007).
    "EnumDisplaySettingsW", "EnumDisplaySettingsA", "EnumDisplaySettingsExW",
    "EnumDisplaySettingsExA", "ChangeDisplaySettingsW", "ChangeDisplaySettingsA",
    "ChangeDisplaySettingsExW", "ChangeDisplaySettingsExA", "GetLastInputInfo",
    "IsTouchWindow", "GetGUIThreadInfo", "RegisterPowerSettingNotification",
    "WTSQuerySessionInformationW", "WTSQuerySessionInformationA", "GetICMProfileW",
    "GetICMProfileA", "DwmExtendFrameIntoClientArea",
    "PathIsURLW", "StrCmpW", "StrCmpIW", "StrCmpNW", "StrCmpNIW", "StrCmpLogicalW",
    "StrChrW", "StrChrIW", "StrRChrW", "PathRemoveBackslashW", "UrlCanonicalizeW",
    "UrlEscapeW", "UrlUnescapeW", "UrlCombineW", "UrlGetPartW", "PathCreateFromUrlW",
    "UrlCreateFromPathW",
}

# Where they are answered (the 32-bit subsystem's Win32 layer).
ROOTS = ["crates/otw-win32-core/src/win32"]

CUT = r"(?:p\(\d+\)|args\[\d+\]|arg\(\d+\)\s+as\s+u32)"
# A cut argument as the address of a memory access or of a string helper.
PATTERNS = [
    re.compile(r"memory\.(?:read|write|fill)_(?:u8|u16|u32|u64|ptr|bytes)\(\s*" + CUT + r"\s*[,)+]"),
    re.compile(r"\b(?:read_wstr|read_wide_n|write_wide|store_wide|read_cstr|read_long_cstr|write_cstr"
               r"|unicode_string|read_counted|write_counted|write_struct|read_sid|sid_bytes|units|text|put)\(\s*memory\s*,\s*" + CUT + r"\s*[,)+]"),
    # The lock calls, which take a lock's address (#1982).
    re.compile(r"\b(?:srw_acquire|srw_release|srw_try|enter_section|leave_section|wake|wait_on_address)"
               r"\(\s*(?:ctx\s*,\s*)?(?:memory\s*,\s*)?" + CUT + r"\s*[,)+]"),
    # A thread-pool due time, a one-time initialisation (#1963).
    re.compile(r"\b(?:due_at|once::begin|once::complete)\(\s*ctx\s*,\s*memory\s*,\s*" + CUT + r"\s*[,)+]"),
    # A CONTEXT and the context pointers (#1963).
    re.compile(r"\b(?:ctx_read|ctx_write|write_captured|write_unwound|rd_bytes|rd32|rd64)\(\s*memory\s*,\s*" + CUT + r"\s*[,)+]"),
    re.compile(r"\.write_pointers\(\s*memory\s*,\s*" + CUT + r"\s*[,)+]"),
    # An SList header (#1963).
    re.compile(r"\b(?:slist|set_slist)\(\s*memory\s*,\s*" + CUT + r"\s*[,)+]"),
    # A thread's CONTEXT, a text cut to fit, a GROUP_AFFINITY (#2007).
    re.compile(r"\b(?:check_flags|given_context|write_cut|write_group_affinity|section_basic_information|timer_name|inherits)"
               r"\(\s*memory\s*,\s*" + CUT + r"\s*[,)+]"),
    re.compile(r"\bwrite_context\(\s*memory\s*,\s*&\w+\s*,\s*" + CUT + r"\s*[,)+]"),
    re.compile(r"\b(?:thread_context|set_thread_context)\(\s*ctx\s*,\s*memory\s*,\s*\w+\s*,\s*" + CUT + r"\s*[,)+]"),
    re.compile(r"\bset_own\(\s*ctx\s*,\s*memory\s*,\s*" + CUT + r"\s*[,)+]"),
    # A mapped file's name (#2007).
    re.compile(r"\binformation\(\s*memory\s*,\s*name\s*,\s*" + CUT + r"\s*[,)+]"),
    # A bitmap's header, an HSTRING, a result string's buffer, a device
    # name, a DEVMODE (#2007).
    re.compile(r"\b(?:RtlBitmap::read|hstring_text|deliver|text_at|write_text|read_text)\(\s*memory\s*,\s*" + CUT + r"\s*[,)+]"),
    re.compile(r"\bchange_display\(\s*ctx\s*,\s*memory\s*,\s*&\w+\s*,\s*" + CUT + r"\s*[,)+]"),
]

ARM = re.compile(r'^(\s*)((?:"[A-Za-z0-9_]+"\s*\|\s*)*"[A-Za-z0-9_]+")\s*(?:if\b.*)?=>')
NAME = re.compile(r'"([A-Za-z0-9_]+)"')


def indent(line):
    return len(line) - len(line.lstrip(" "))


def arms(lines):
    """(names, first line index, lines) for each match arm on names."""
    i = 0
    while i < len(lines):
        m = ARM.match(lines[i])
        if not m:
            i += 1
            continue
        depth = len(m.group(1))
        names = NAME.findall(m.group(2))
        body = [lines[i]]
        j = i + 1
        while j < len(lines):
            line = lines[j]
            stripped = line.strip()
            if stripped and (indent(line) < depth or (indent(line) == depth and not stripped.startswith("}"))):
                break
            body.append(line)
            j += 1
        yield names, i, body
        i = j if j > i + 1 else i + 1


def check_text(path, text):
    problems = []
    lines = text.splitlines()
    for names, first, body in arms(lines):
        if not GUARDED.intersection(names):
            continue
        for offset, line in enumerate(body):
            code = line.split("//", 1)[0]
            if any(pattern.search(code) for pattern in PATTERNS):
                problems.append(f"{path}:{first + offset + 1}: {'/'.join(n for n in names if n in GUARDED)} uses a cut argument as an address: {line.strip()}")
    return problems


def is_test(path):
    base = os.path.basename(path)
    return base.endswith("_tests.rs") or base == "tests.rs" or "/tests/" in path or "/testing" in path


def check_tree(root):
    problems = []
    for top in ROOTS:
        for folder, _, files in os.walk(os.path.join(root, top)):
            for name in sorted(files):
                path = os.path.join(folder, name)
                if not name.endswith(".rs") or is_test(path):
                    continue
                with open(path, encoding="utf-8") as f:
                    problems += check_text(os.path.relpath(path, root), f.read())
    return problems


def self_test():
    bad = '''
        "ReadFile" => {
            let _ = memory.write_u32(args[3], 1);
        }
        "Other" => memory.write_u32(args[0], 1),
'''
    found = check_text("x.rs", bad)
    assert len(found) == 1 and "ReadFile" in found[0] and "x.rs:3" in found[0], found
    # The whole forms, a cut argument used as a value, and a comment pass.
    good = '''
        "ReadFile" | "Other" => {
            let n = args[2] as usize;
            let _ = memory.write_u32_at(w(3), 1);
            // memory.write_u32(args[3], 1) was the bug.
            unicode::write_wide_at(memory, w(1), &text, true);
        }
        "WriteFile" => ok(memory.write_u64_at(arg(0), 1).is_some() as u64),
'''
    assert check_text("x.rs", good) == [], check_text("x.rs", good)
    # The string helpers and an arm's later lines are seen; the arm ends
    # at the next one.
    helpers = '''
        "GetModuleFileNameW" => {
            if x {
                write_wide(memory, p(1), &units, true);
            }
        }
        "Unguarded" => {
            write_wide(memory, p(1), &units, true);
        }
        "RtlInitUnicodeString" if wide => done(unicode_string(memory, p(1)).len()),
'''
    found = check_text("x.rs", helpers)
    assert len(found) == 2 and "x.rs:4" in found[0] and "RtlInitUnicodeString" in found[1], found
    # A lock's address cut, and taken whole.
    locks = '''
        "AcquireSRWLockShared" => crate::win32::sync::srw_acquire(ctx, memory, args[0], false),
        "WakeConditionVariable" => crate::win32::sync::wake(ctx, p(0), false),
        "ReleaseSRWLockShared" => crate::win32::sync::srw_release(ctx, memory, arg(0), false),
'''
    found = check_text("x.rs", locks)
    assert len(found) == 2 and "x.rs:2" in found[0] and "x.rs:3" in found[1], found
    # A thread-pool timer's due time cut, and taken whole.
    pool = '''
        "SetThreadpoolTimer" => {
            let due_at = due_at(ctx, memory, p(1));
            let again = due_at(ctx, memory, arg(1));
        }
'''
    found = check_text("x.rs", pool)
    assert len(found) == 1 and "x.rs:3" in found[0], found
    # A whole argument cut where it is used, a CONTEXT's address cut.
    unwind = '''
        "RtlVirtualUnwind" => {
            let _ = memory.write_u64(arg(5) as u32, data);
            write_unwound(memory, arg(4) as u32, &regs);
            write_unwound(memory, arg(4), &regs);
            let handler = arg(0) as u32;
        }
'''
    found = check_text("x.rs", unwind)
    assert len(found) == 2 and "x.rs:3" in found[0] and "x.rs:4" in found[1], found
    # A thread's CONTEXT cut; a count beside a whole buffer is no address.
    contexts = '''
        "GetThreadContext" => {
            let _ = crate::win32::nt6::thread_context(ctx, memory, id, p(1));
            let _ = crate::win32::nt6::thread_ctx::set_own(ctx, memory, arg(1));
            let _ = write_context(memory, &full, p(1), x64, arm64, false);
            let written = write_cut(memory, a[2], p(3), &text, wide);
        }
'''
    found = check_text("x.rs", contexts)
    assert len(found) == 2 and "x.rs:3" in found[0] and "x.rs:5" in found[1], found
    print("high-pointer-guard self-test: ok")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", default=".")
    parser.add_argument("--self-test", action="store_true")
    options = parser.parse_args()
    if options.self_test:
        self_test()
        return 0
    problems = check_tree(options.root)
    for problem in problems:
        print(problem)
    if problems:
        print(f"{len(problems)} cut pointer(s) in functions that take them whole (#1919): use x64::whole_arg / arg(N) and the *_at helpers")
        return 1
    print(f"high-pointer-guard: {len(GUARDED)} functions take their pointers whole")
    return 0


if __name__ == "__main__":
    sys.exit(main())
