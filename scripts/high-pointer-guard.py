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
  scripts/high-pointer-guard.py --all          list every function's cut
                                               pointers (what to fix next)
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
    # KERNEL32: named objects, their names and SECURITY_ATTRIBUTES (#2019).
    "CreateEventW", "CreateEventA", "CreateEventExW", "CreateEventExA", "OpenEventW", "OpenEventA",
    "CreateMutexW", "CreateMutexA", "CreateMutexExW", "CreateMutexExA", "OpenMutexW", "OpenMutexA",
    "CreateSemaphoreW", "CreateSemaphoreA", "CreateSemaphoreExW", "OpenSemaphoreW", "OpenSemaphoreA",
    "CreateFileMappingW", "CreateFileMappingA", "OpenFileMappingW", "OpenFileMappingA",
    "CreateJobObjectW", "CreateJobObjectA", "OpenJobObjectW", "OpenJobObjectA",
    "GetNamedPipeClientProcessId", "GetNamedPipeServerProcessId",
    "GetNamedPipeClientSessionId", "GetNamedPipeServerSessionId",
    # KERNEL32: copies (#2019).
    "CopyFile2", "CopyFileExW", "ReplaceFileW",
    # USER32: RECTs and POINTs in and out (#2019).
    "SetRect", "SetRectEmpty", "CopyRect", "EqualRect", "IsRectEmpty", "InflateRect", "OffsetRect",
    "PtInRect", "IntersectRect", "UnionRect", "SubtractRect", "FillRect", "FrameRect", "InvertRect",
    "DrawFocusRect", "DrawEdge", "GetClientRect", "GetWindowRect", "GetWindowRgnBox", "InvalidateRect",
    "ValidateRect", "RedrawWindow", "GetUpdateRect", "ScrollWindow", "ScrollWindowEx",
    "AdjustWindowRect", "AdjustWindowRectEx", "AdjustWindowRectExForDpi", "ClientToScreen",
    "ScreenToClient", "MapWindowPoints", "GetCursorPos", "GetCaretPos",
    # KERNEL32 / OLE32: the waits' handles arrays (#2019).
    "WaitForMultipleObjects", "WaitForMultipleObjectsEx", "MsgWaitForMultipleObjects",
    "MsgWaitForMultipleObjectsEx", "CoWaitForMultipleHandles",
    # WS2_32 / MSWSOCK: the sockets' OVERLAPPEDs, buffers, counts and flags (#1979).
    "WSASend", "WSARecv", "WSASendTo", "WSARecvFrom", "WSASendMsg", "WSARecvMsg",
    "WSAIoctl", "WSAGetOverlappedResult", "AcceptEx", "GetAcceptExSockaddrs", "ConnectEx",
    "DisconnectEx", "TransmitFile", "TransmitPackets", "ioctlsocket",
    # ntdll / KERNEL32: the exception dispatch's record, context and dispatcher
    # context, RtlUnwindEx's record, the C language handler's (#2006). (Not
    # RaiseException: its name is a 32-bit program's too, kernel32.rs.)
    "OTW_DispatchException64", "RtlUnwindEx", "RtlUnwind", "__C_specific_handler",
}

# Where they are answered (the 32-bit subsystem's Win32 layer, and the
# network leaf's WinSock).
ROOTS = ["crates/otw-win32-core/src/win32", "crates/otw-win32-net/src/win32/winsock",
         "crates/otw-win32-net/src/win32/winsock.rs", "crates/otw-win32-net/src/win32/ws2.rs"]

CUT = r"(?:p\(\d+\)|args\[\d+\]|arg\(\d+\)\s+as\s+u32)"
# A cut argument as the address of a memory access or of a string helper;
# `{cut}` is a cut argument, or a local bound to one in the arm (#2020).
TEMPLATES = [
    (r"memory\.(?:read|write|fill)_(?:u8|u16|u32|u64|ptr|bytes)\(\s*{cut}\s*[,)+]"),
    (r"\b(?:read_wstr|read_wide_n|write_wide|store_wide|read_cstr|read_long_cstr|write_cstr"
               r"|unicode_string|read_counted|write_counted|write_struct|read_sid|sid_bytes|units|text|put)\(\s*memory\s*,\s*{cut}\s*[,)+]"),
    # The lock calls, which take a lock's address (#1982).
    (r"\b(?:srw_acquire|srw_release|srw_try|enter_section|leave_section|wake|wait_on_address)"
               r"\(\s*(?:ctx\s*,\s*)?(?:memory\s*,\s*)?{cut}\s*[,)+]"),
    # A thread-pool due time, a one-time initialisation (#1963).
    (r"\b(?:due_at|once::begin|once::complete)\(\s*ctx\s*,\s*memory\s*,\s*{cut}\s*[,)+]"),
    # A CONTEXT and the context pointers (#1963).
    (r"\b(?:ctx_read|ctx_write|write_captured|write_unwound|rd_bytes|rd32|rd64)\(\s*memory\s*,\s*{cut}\s*[,)+]"),
    (r"\.write_pointers\(\s*memory\s*,\s*{cut}\s*[,)+]"),
    # An SList header (#1963).
    (r"\b(?:slist|set_slist)\(\s*memory\s*,\s*{cut}\s*[,)+]"),
    # A thread's CONTEXT, a text cut to fit, a GROUP_AFFINITY (#2007).
    (r"\b(?:check_flags|given_context|write_cut|write_group_affinity|section_basic_information|timer_name|inherits)"
               r"\(\s*memory\s*,\s*{cut}\s*[,)+]"),
    (r"\bwrite_context\(\s*memory\s*,\s*&\w+\s*,\s*{cut}\s*[,)+]"),
    (r"\b(?:thread_context|set_thread_context)\(\s*ctx\s*,\s*memory\s*,\s*\w+\s*,\s*{cut}\s*[,)+]"),
    (r"\bset_own\(\s*ctx\s*,\s*memory\s*,\s*{cut}\s*[,)+]"),
    # A mapped file's name (#2007).
    (r"\binformation\(\s*memory\s*,\s*name\s*,\s*{cut}\s*[,)+]"),
    # A bitmap's header, an HSTRING, a result string's buffer, a device
    # name, a DEVMODE (#2007).
    (r"\b(?:RtlBitmap::read|hstring_text|deliver|text_at|write_text|read_text)\(\s*memory\s*,\s*{cut}\s*[,)+]"),
    (r"\bchange_display\(\s*ctx\s*,\s*memory\s*,\s*&\w+\s*,\s*{cut}\s*[,)+]"),
    # A named object's name and SECURITY_ATTRIBUTES (#2019).
    (r"\b(?:name_arg|name_in|read_name)\(\s*(?:ctx\s*,\s*)?memory\s*,\s*{cut}\s*[,)+]"),
    (r"\bsecure_created\(\s*ctx\s*,\s*memory\s*,\s*\w+\s*,\s*{cut}\s*\)"),
    (r"\bsecure_new_object\(\s*ctx\s*,\s*memory\s*,.*,\s*{cut}\s*\)"),
    # A RECT or a POINT in and out (#2019).
    (r"\b(?:read_rect|write_rect|read_point|write_point|write_points|read_points)\(\s*memory\s*,\s*{cut}\s*[,)+]"),
    (r"\badjust_window_rect_(?:with\(\s*&\w+\s*,|for_dpi\()\s*memory\s*,\s*{cut}\s*[,)+]"),
    # The dispatch, the unwind and the C language handler, any argument
    # cut (#2006).
    (r"\b(?:dispatch_and_finish|c_specific_handler|unwind|restore|forget_left)\(\s*ctx\s*,[^;]*?"
               r"(?:{cut}|reg_sp\([^)]*\)\s+as\s+u32)\s*[,)]"),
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


_compiled = {}


def patterns(bound):
    """TEMPLATES with `{cut}` a cut argument or one of the names `bound`."""
    key = tuple(sorted(bound))
    if key not in _compiled:
        cut = CUT if not key else r"(?:" + CUT + "|" + "|".join(r"\b" + re.escape(n) + r"\b" for n in key) + r")"
        _compiled[key] = [re.compile(t.replace("{cut}", cut)) for t in TEMPLATES]
    return _compiled[key]


CUT_WHOLE = re.compile(r"\s*" + CUT + r"\s*")
# A line that hands on values, not addresses, says so.
VALUES = "guard: values"


def split_top(text):
    """`text` split at its commas outside brackets."""
    parts, depth, start = [], 0, 0
    for i, c in enumerate(text):
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
        elif c == "," and depth == 0:
            parts.append(text[start:i])
            start = i + 1
    parts.append(text[start:])
    return [p for p in parts if p.strip()]


def closing(text, at):
    """The index of the bracket closing the one at `at`, or None."""
    depth = 0
    for i in range(at, len(text)):
        if text[i] in "([{":
            depth += 1
        elif text[i] in ")]}":
            depth -= 1
            if depth == 0:
                return i
    return None


def is_cut(text):
    return CUT_WHOLE.fullmatch(text) is not None


def literal_cuts(text):
    """For a tuple `(..)` or array `[..]` literal, the positions holding a
    cut argument: in a tuple its elements; in an array of tuples the
    tuples' elements; in an array of plain elements, [None] if any is cut."""
    text = text.strip()
    if text.startswith("&"):
        text = text[1:].strip()
    if not text or text[0] not in "([" or closing(text, 0) != len(text) - 1:
        return set()
    items = split_top(text[1:-1])
    if text[0] == "(":
        return {i for i, item in enumerate(items) if is_cut(item)}
    cuts = set()
    for item in items:
        item = item.strip()
        if item.startswith("(") and closing(item, 0) == len(item) - 1:
            cuts |= {i for i, e in enumerate(split_top(item[1:-1])) if is_cut(e)}
        elif is_cut(item):
            cuts.add(None)
    return cuts


def pattern_names(pattern):
    """The names a `let`/`for` pattern binds, by position in a tuple
    (None for a plain name)."""
    pattern = pattern.strip()
    if pattern.startswith("(") and pattern.endswith(")"):
        out = {}
        for i, part in enumerate(split_top(pattern[1:-1])):
            m = re.fullmatch(r"\s*&?(?:mut\s+)?([a-z_]\w*)\s*", part)
            if m and m.group(1) != "_":
                out[i] = m.group(1)
        return out
    m = re.fullmatch(r"&?(?:mut\s+)?([a-z_]\w*)(?:\s*:\s*[\w\[\]; ]+)?", pattern)
    return {None: m.group(1)} if m and m.group(1) != "_" else {}


BINDING = re.compile(r"\b(let|for)\s+(\(.*?\)|&?(?:mut\s+)?[a-z_]\w*(?:\s*:\s*[\w\[\]; ]+?)?)\s*(=|in)\s*")


def bound_names(code):
    """The locals an arm's code binds to cut arguments (#2020): `let x =
    p(3);`, `let (a, b) = (p(1), p(2));`, and the names a `for` takes from
    a literal holding them (`for (at, v) in [(p(1), x), (p(2), y)]`), or
    from a local bound to such a literal."""
    names, literals = set(), {}
    for m in BINDING.finditer(code):
        rest = code[m.end():]
        rest_s = rest.lstrip()
        start = len(rest) - len(rest_s)
        if rest_s[:1] in "([&":
            at = start + (1 if rest_s[0] == "&" else 0)
            end = closing(rest, at)
            value = rest[start:end + 1] if end is not None else ""
            cuts = literal_cuts(value)
        else:
            value = re.match(r"[\w.()\[\]]*", rest_s).group(0)
            plain = re.match(r"\s*([a-z_]\w*)(?:\.(?:iter|into_iter)\(\))?\s*$", value)
            if plain and plain.group(1) in literals:
                cuts = literals[plain.group(1)]
            else:
                value = re.match(r"[^;{]*", rest_s).group(0)
                cuts = {None} if is_cut(value) else set()
                if m.group(1) == "for":
                    cuts = set()
        if not cuts:
            continue
        bound = pattern_names(m.group(2))
        if m.group(1) == "let" and rest_s[:1] == "[" or (m.group(1) == "let" and rest_s[:2] == "&["):
            # An array kept for a later `for`.
            if None in bound:
                literals[bound[None]] = cuts
            continue
        if m.group(1) == "let" and rest_s[:1] == "(":
            names |= {name for i, name in bound.items() if i in cuts}
            continue
        names |= {name for i, name in bound.items() if i in cuts or (i is None and None in cuts)}
    return names


PASSED = re.compile(r"[(,]\s*&?(?:mut\s+)?\[")
CALLEE = re.compile(r'"([A-Za-z0-9_]+)"')


def passed_on(code):
    """An array literal holding a cut argument, passed on (#2020): to a
    function that takes its pointers whole (`forward(ctx, memory,
    "CopyFileW", &[args[0], args[1], ..])`), or to the program's own
    callback (`memory.call_guest(args[1], &[args[0], ..])`). Inside
    `x64::with_whole` / `as_call` the callee sees them whole."""
    if "with_whole(" in code or "as_call(" in code:
        return False
    for m in PASSED.finditer(code):
        at = m.end() - 1
        end = closing(code, at)
        if end is None or None not in literal_cuts(code[at:end + 1]):
            continue
        before = code[:at]
        callees = CALLEE.findall(before)
        if re.search(r"\bcall_guest\w*\(", before) or (callees and callees[-1] in GUARDED):
            return True
    return False


def check_text(path, text, survey=False):
    """The cut pointers of the guarded functions' arms in `text` (every
    arm's with `survey`)."""
    problems = []
    lines = text.splitlines()
    for names, first, body in arms(lines):
        if not survey and not GUARDED.intersection(names):
            continue
        codes = [line.split("//", 1)[0] for line in body]
        bound = bound_names("\n".join(codes))
        found = patterns(bound)
        guarded = "/".join(n for n in names if survey or n in GUARDED)
        for offset, (line, code) in enumerate(zip(body, codes)):
            if VALUES in line:
                continue
            if any(pattern.search(code) for pattern in found):
                problems.append(f"{path}:{first + offset + 1}: {guarded} uses a cut argument as an address: {line.strip()}")
            elif passed_on(code):
                problems.append(f"{path}:{first + offset + 1}: {guarded} hands a cut argument on: {line.strip()}")
    return problems


def is_test(path):
    base = os.path.basename(path)
    return base.endswith("_tests.rs") or base == "tests.rs" or "/tests/" in path or "/testing" in path


def roots(root):
    """The Win32 layer's sources: the subsystem's and each otw-win32 crate's."""
    crates = os.path.join(root, "crates")
    found = list(ROOTS)
    if os.path.isdir(crates):
        found += sorted(f"crates/{name}/src" for name in os.listdir(crates)
                        if name.startswith("otw-win32-") and name != "otw-win32-core")
    return found


def check_tree(root, survey=False):
    problems = []
    for top in roots(root):
        for folder, _, files in os.walk(os.path.join(root, top)):
            for name in sorted(files):
                path = os.path.join(folder, name)
                if not name.endswith(".rs") or is_test(path):
                    continue
                with open(path, encoding="utf-8") as f:
                    problems += check_text(os.path.relpath(path, root), f.read(), survey)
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
    # A cut argument bound to a local first, then used as an address
    # (#2020); a local bound whole, or to a count, passes.
    bound = '''
        "ReadFile" => {
            let out = p(3);
            let mut done: u32 = args[4];
            let (name, attributes) = (p(0), w(1));
            let whole = arg(2);
            let count = p(2);
            let _ = memory.write_ptr(out, 1);
            let _ = memory.write_u32(done + 4, 1);
            let _ = read_wstr(memory, name);
            let _ = memory.read_u32(attributes);
            let _ = memory.write_u32_at(whole, count);
            let _ = memory.read_bytes(outer, 4);
        }
'''
    found = check_text("x.rs", bound)
    assert [f.split(":")[1] for f in found] == ["8", "9", "10"], found
    # A cut argument inside a tuple or array literal: taken by a `for`,
    # kept in a local for a later `for`, or passed on (#2020).
    literals = '''
        "GetProcessTimes" => {
            for (at, value) in [(p(1), created), (w(2), exited), (p(3), kernel)] {
                let _ = memory.write_u64(at, value);
            }
            let outs = [(p(1), 1u64), (p(2), 2)];
            for (to, v) in outs {
                let _ = memory.write_u32(to, v as u32);
            }
            for &at in &[p(4), p(5)] {
                memory.write_u32(at, 0);
            }
            forward(ctx, memory, "ReadFile", &[args[0], args[1], 0]);
            forward(ctx, memory, "ReadFile", &[w(0), w(1), 0]);
            let size = [args[2], args[3]];
            ok(win32(ctx, memory, "CloseHandle", &[args[0]]));
            x64::with_whole(ctx, &whole, || win32(ctx, memory, "ReadFile", &[p(0), p(1)]));
            let r = memory.call_guest(args[1], &[args[0], args[2]]);
            ok(win32(ctx, memory, "WriteFile", &[args[0]])); // guard: values (a handle)
        }
'''
    found = check_text("x.rs", literals)
    assert [f.split(":")[1] for f in found] == ["4", "8", "11", "13", "18"], found
    assert "hands a cut argument on" in found[3] and "hands" in found[4], found
    # The dispatch's record and context cut, and handed whole (#2006).
    dispatch = '''
        "OTW_DispatchException64" => Some(dispatch_and_finish(ctx, memory, arg(0) as u32, arg(1) as u32, count)),
        "__C_specific_handler" => ok(c_specific_handler(ctx, memory, arg(0), arg(1), arg(2) as u32, arg(3))),
        "RtlUnwindEx" => {
            unwind(ctx, memory, arg(0), arg(1), arg(2), arg(3));
            forget_left(ctx, memory.current_thread(), reg_sp(arm64, &regs) as u32);
        }
'''
    found = check_text("x.rs", dispatch)
    assert len(found) == 3 and "x.rs:2" in found[0] and "x.rs:3" in found[1] and "x.rs:6" in found[2], found
    print("high-pointer-guard self-test: ok")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", default=".")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--all", action="store_true",
                        help="list the cut pointers of every function's arm, guarded or not (a survey; never fails)")
    options = parser.parse_args()
    if options.self_test:
        self_test()
        return 0
    if options.all:
        found = check_tree(options.root, survey=True)
        for problem in found:
            print(problem)
        print(f"high-pointer-guard --all: {len(found)} cut pointer(s) in all functions' arms")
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
