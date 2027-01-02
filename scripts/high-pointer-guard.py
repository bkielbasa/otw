#!/usr/bin/env python3
"""Guard the API functions that take a 64-bit program's pointers whole.

A 64-bit program's buffers may be above 4 GiB with a low half of 0 (the
64-bit MSYS2 runtime's heap is at 0x8_0000_0000, #1919). The 32-bit
handlers see each argument cut to 32 bits (`args[N]`, `p(N)`); used as a
guest address that writes the program's data at the wrong place. The
functions listed in GUARDED were made to take their pointers whole
(`x64::whole_arg`, `arg(N)` and the `GuestMemoryAt` / `*_at` helpers).
This script fails when one of their match arms uses a cut argument as an
address again: `memory.read_u32(args[2])`, `write_wide(memory, p(1), ..)`,
or hands one to a helper whose `u32` parameter there it uses as an
address, itself or through the helpers it calls (`send_input(ctx, memory,
args[0], args[1], args[2])`, #2084), or hands the whole `args` slice to
a handler that uses an element of it so (`"FormatMessageA" =>
format_message(ctx, memory, args, false)`, #2375; at run time
OTW_TRACE_HIGH=1 prints a `[high]` line for a call that wrote at a
pointer's low half, `win32/high_trace.rs`). A pointer is cut under other
names too (#2246), and each is read as one: a closure or a slice of any
name (`let q = |i: usize| args.slots[i] as u32`), a whole argument cut
where it is used, in a local later, or in the helper given it whole
(`wide_arg(memory, w[0])` reading `va as u32`); by a function given the
slice, also outside its arms on names (a call answered before the
`match`, an ordinal's arm). A module unloaded by its cut handle counts as
an address. A helper that first asks if the value fits 32 bits, or looks
it up among OTW's own objects, is clean, and so is a line that says
`// guard: values (why)`. It also fails on a handler table
called directly with a list of OTW's own outside `x64::as_call`, which
runs in the scope of the call it is made in (#2066).

Usage:
  scripts/high-pointer-guard.py [--root DIR]   check the tree
  scripts/high-pointer-guard.py --self-test    check the checker
  scripts/high-pointer-guard.py --all          list every function's cut
                                               pointers a 64-bit program
                                               reaches (what to fix next),
                                               and those that stay, with why
  scripts/high-pointer-guard.py --all --x86    those only a 32-bit program
                                               reaches, with why (#2028)
  scripts/high-pointer-guard.py --all --by-file   counted by file
"""

import argparse
import functools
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
    # Pipes and mailslots (#2103).
    "CreateFileA", "CreateFileW", "CreateNamedPipeA", "CreateNamedPipeW",
    "SetNamedPipeHandleState", "GetNamedPipeHandleStateA",
    "GetNamedPipeHandleStateW", "GetNamedPipeInfo", "PeekNamedPipe",
    "TransactNamedPipe", "CallNamedPipeA", "CallNamedPipeW",
    "WaitNamedPipeA", "WaitNamedPipeW",
    "CreateMailslotA", "CreateMailslotW", "GetMailslotInfo",
    # ntdll: counted strings, objects, memory, times, SIDs and ACLs.
    "RtlInitUnicodeString", "RtlInitAnsiString", "RtlDuplicateUnicodeString",
    "RtlAnsiStringToUnicodeString", "RtlUnicodeStringToAnsiString",
    "RtlCompareUnicodeString", "RtlEqualUnicodeString", "RtlCopyUnicodeString",
    "RtlAppendUnicodeToString", "RtlAppendUnicodeStringToString",
    "RtlPrefixUnicodeString", "RtlCreateUnicodeStringFromAsciiz",
    "RtlLengthSid", "RtlCopySid", "RtlEqualSid", "RtlConvertSidToUnicodeString",
    "RtlGetAce", "RtlFirstFreeAce", "RtlGetControlSecurityDescriptor",
    # Strings in a .NET program's GC heap above 4 GiB (#1995).
    "CompareStringEx", "LCMapStringEx", "MessageBoxW",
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
    "GetSystemInfo", "GetNativeSystemInfo", "GlobalMemoryStatusEx",
    "CreateProcessW", "CreateProcessA",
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
    "NtContinue", "ZwContinue",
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
    # KERNELBASE / ntdll: the system's delay-load binding (#2128).
    "ResolveDelayLoadedAPI", "LdrResolveDelayLoadedAPI", "DelayLoadFailureHook",
    "QueryOptionalDelayLoadedAPI",
    # KERNEL32: a file's information, links and locks (#2007).
    "SetFileInformationByHandle", "CreateHardLinkW", "CreateHardLinkA", "CreateSymbolicLinkW",
    "CreateSymbolicLinkA", "LockFileEx", "UnlockFileEx",
    # The clock, the DPI, the displays, the devices, names and locales (#2007).
    "RtlQueryPerformanceCounter", "GetUserDefaultLocaleName", "LCIDToLocaleName",
    "GetDpiForMonitor", "GetProcessDpiAwareness", "DwmGetCompositionTimingInfo",
    "EnumDisplayDevicesW", "SetupDiGetClassDevsW", "SetupDiEnumDeviceInfo",
    "SetupDiGetDeviceRegistryPropertyW", "GetComputerNameExW", "GetComputerNameExA",
    # SETUPAPI's device information sets and CFGMGR32's lists (#2071).
    "SetupDiGetClassDevsA", "SetupDiGetClassDevsExA", "SetupDiGetClassDevsExW",
    "SetupDiCreateDeviceInfoList", "SetupDiCreateDeviceInfoListExA", "SetupDiCreateDeviceInfoListExW",
    "SetupDiGetDeviceInfoListClass", "SetupDiEnumDeviceInterfaces", "SetupDiGetDeviceInterfaceDetailA",
    "SetupDiGetDeviceInterfaceDetailW", "SetupDiGetDeviceInstanceIdA", "SetupDiGetDeviceInstanceIdW",
    "SetupDiGetDeviceRegistryPropertyA", "SetupDiOpenDeviceInterfaceA", "SetupDiOpenDeviceInterfaceW",
    "SetupDiOpenDeviceInfoA", "SetupDiOpenDeviceInfoW", "SetupDiDeleteDeviceInfo",
    "CM_Get_Device_ID_List_SizeA", "CM_Get_Device_ID_List_SizeW", "CM_Get_Device_ID_ListA",
    "CM_Get_Device_ID_ListW", "CM_Get_Device_Interface_List_SizeA", "CM_Get_Device_Interface_List_SizeW",
    "CM_Get_Device_Interface_ListA", "CM_Get_Device_Interface_ListW", "CM_Locate_DevNodeA",
    "CM_Locate_DevNodeW", "CM_Get_Device_IDA", "CM_Get_Device_IDW", "CM_Get_Device_ID_Size",
    "CM_Get_DevNode_Status", "CM_Get_Parent", "CM_Get_Child", "CM_Get_Sibling",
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
    # nt6::file_url (#2435).
    "PathCreateFromUrlA", "UrlCreateFromPathA",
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
    # WS2_32: the plain socket calls' names, values, buffers and fd_sets (#2021).
    "bind", "connect", "accept", "send", "recv", "sendto", "recvfrom", "WSARecvEx",
    "getsockname", "getpeername", "getsockopt", "setsockopt", "select", "__WSAFDIsSet",
    # WS2_32 / IPHLPAPI: GetAddrInfoEx's and NotifyAddrChange's OVERLAPPEDs (#2024).
    "GetAddrInfoExW", "GetAddrInfoExA", "GetAddrInfoExOverlappedResult",
    "NotifyAddrChange", "CancelIPChangeNotify",
    # WS2_32: the name lookups' names, hints, ADDRINFO chains and buffers (#2055).
    "getaddrinfo", "GetAddrInfoW", "freeaddrinfo", "FreeAddrInfoW", "getnameinfo", "GetNameInfoW",
    # WS2_32: the HOSTENT, PROTOENT and SERVENT family's names, addresses and buffers (#2055).
    "gethostbyname", "gethostbyaddr", "gethostname", "getprotobyname", "getservbyname",
    "getservbyport", "inet_addr", "WSAAsyncGetHostByName", "WSAAsyncGetHostByAddr",
    # WS2_32: WSAPoll's WSAPOLLFD array and the event calls' arrays and outs (#2055).
    "WSAPoll", "WSAEventSelect", "WSAEnumNetworkEvents", "WSACreateEvent", "WSASetEvent",
    "WSAResetEvent", "WSACloseEvent", "WSAWaitForMultipleEvents",
    # WS2_32: address text, the byte-order calls' results and WSADATA (#2055).
    "inet_ntop", "InetNtopW", "inet_pton", "InetPtonW", "WSAStringToAddressW",
    "WSAStringToAddressA", "WSAAddressToStringW", "WSAAddressToStringA", "WSAHtonl",
    "WSAHtons", "WSANtohl", "WSANtohs", "WSAStartup",
    # ntdll / KERNEL32: the exception dispatch's record, context and dispatcher
    # context, RtlUnwindEx's record, the C language handler's (#2006). (Not
    # RaiseException: its name is a 32-bit program's too, kernel32.rs.)
    "OTW_DispatchException64", "RtlUnwindEx", "RtlUnwind", "__C_specific_handler",
    # ADVAPI32 / KERNELBASE / USERENV / ntdll: tokens, SIDs, ACLs,
    # trustees, descriptors and private objects (#2028).
    "SetThreadToken", "SetKernelObjectSecurity", "GetAce", "DeleteAce", "AddAce",
    "GetAclInformation", "IsValidAcl", "BuildTrusteeWithSidW", "BuildTrusteeWithSidA",
    "CheckTokenMembership", "AllocateAndInitializeSid", "EqualSid", "CreateWellKnownSid",
    "IsWellKnownSid", "ConvertSidToStringSidW", "ConvertSidToStringSidA",
    "ConvertStringSidToSidW", "ConvertStringSidToSidA", "GetSecurityDescriptorOwner",
    "GetSecurityDescriptorGroup", "GetSecurityDescriptorDacl", "GetSecurityDescriptorSacl",
    "GetSecurityDescriptorLength", "AccessCheck", "MapGenericMask",
    "BuildExplicitAccessWithNameW", "BuildExplicitAccessWithNameA", "BuildTrusteeWithNameW",
    "BuildTrusteeWithNameA", "SetNamedSecurityInfoW", "SetNamedSecurityInfoA", "SetSecurityInfo",
    "SetFileSecurityW", "SetFileSecurityA", "GetFileSecurityW", "GetFileSecurityA",
    "ConvertSecurityDescriptorToStringSecurityDescriptorW",
    "ConvertSecurityDescriptorToStringSecurityDescriptorA",
    "ConvertStringSecurityDescriptorToSecurityDescriptorA", "SetEntriesInAclW", "SetEntriesInAclA",
    "BuildSecurityDescriptorW", "BuildSecurityDescriptorA", "CreateRestrictedToken",
    "DuplicateToken", "DuplicateTokenEx", "GetUserProfileDirectoryW", "GetUserProfileDirectoryA",
    "CreatePrivateObjectSecurity", "GetPrivateObjectSecurity", "DestroyPrivateObjectSecurity",
    "DeriveAppContainerSidFromAppContainerName", "CreateAppContainerProfile",
    "DeleteAppContainerProfile", "GetAppContainerFolderPath", "GetAppContainerNamedObjectPath",
    "AppContainerRegisterSid", "AppContainerUnregisterSid", "AppContainerLookupMoniker",
    "DeriveCapabilitySidsFromName", "RtlDeriveCapabilitySidsFromName", "CreateAppContainerToken",
    "NtCreateLowBoxToken", "RegSetKeySecurity", "RegGetKeySecurity",
    # KERNEL32 / USER32 / GDI32 / SHLWAPI / SHELL32 / OLE32: the W
    # functions OTW does in UTF-16, their strings and outs (#2028).
    "lstrcmpW", "lstrcmpiW", "lstrcpyW", "lstrcpynW", "lstrcatW", "GetLogicalDriveStringsW",
    "CharUpperW", "CharLowerW", "CharNextW", "RegisterClassW", "RegisterClassExW",
    "SystemParametersInfoW", "GetMonitorInfoW", "GetMonitorInfoA", "CreateFontIndirectW",
    "GetObjectW", "EnumFontFamiliesExW", "PathFindFileNameW", "PathFindExtensionW", "PathIsUNCW",
    "PathStripToRootW", "PathFileExistsW", "PathRemoveFileSpecW", "PathAddBackslashW",
    "PathQuoteSpacesW", "PathUnquoteSpacesW", "PathAppendW", "PathCombineW",
    "SHGetSpecialFolderLocation", "SHGetPathFromIDListW", "SHGetSpecialFolderPathW",
    "SHGetFolderPathW", "ShellExecuteW", "CoCreateGuid",
    # The UCRT (64-bit): strings and conversions, stdio, time (#2028).
    "_initterm", "_initterm_e", "_initialize_onexit_table", "memchr", "strcpy", "wcscpy",
    "strncpy", "wcsncpy", "strcat", "wcscat", "strncat", "wcsncat", "strcpy_s", "wcscpy_s",
    "strncpy_s", "wcsncpy_s", "strcat_s", "wcscat_s", "strncat_s", "wcsncat_s", "memcpy_s",
    "wmemcpy_s", "wcstok_s", "strtok_s", "_wcslwr", "_wcsupr_s", "_wcserror_s", "strerror_s",
    "wcstombs", "_wcstombs_l", "mbsrtowcs", "mbtowc", "wctomb", "wctomb_s", "wcsxfrm", "strxfrm",
    "mbstowcs", "mbstowcs_s", "wcstombs_s", "strtod", "wcstod", "lldiv", "imaxdiv", "rand_s",
    "_dtest", "_ldtest", "_fdtest", "_controlfp_s", "getenv_s", "_wgetenv_s", "_time64",
    "_ftime64", "_gmtime64", "_localtime64", "_gmtime64_s", "_localtime64_s", "_mktime64",
    "_mkgmtime64", "asctime", "_ctime64", "strftime", "wcsftime", "_get_timezone",
    "_get_daylight", "_get_dstbias", "_get_errno", "_get_doserrno", "_read", "_write", "_wchmod",
    "fwrite", "fread", "fgetpos", "fsetpos", "_umask_s", "_get_fmode", "_cwait",
    "__std_exception_copy", "__std_exception_destroy",
    # USER32: classes, windows, properties, placements, messages, painting,
    # scroll bars, the cursor, the keyboard, the A strings (#2028).
    "RegisterClassA", "RegisterClassExA", "UnregisterClassA", "GetClassInfoA", "GetClassInfoExA",
    "GetClassNameA", "CreateWindowExA", "GetWindowThreadProcessId", "FindWindowA", "GetPropA",
    "RemovePropA", "SetPropA", "GetWindowPlacement", "SetWindowPlacement", "FlashWindowEx",
    "GetKeyboardState", "GetCursorInfo", "GetProcessDefaultLayout", "DrawTextA", "DrawTextExA",
    "TabbedTextOutA", "GetTabbedTextExtentA", "LoadStringA", "CreateCursor", "MessageBoxA",
    "RegisterWindowMessageA", "RegisterClipboardFormatA", "CharNextA", "CharPrevA", "CharUpperA",
    "CharLowerA", "CharLowerBuffA", "CharUpperBuffA", "OemToCharA", "CharToOemA", "wsprintfA",
    "wvsprintfA", "UnpackDDElParam", "GetMessageA", "PeekMessageA", "TranslateMessage",
    "DispatchMessageA", "BeginPaint", "EndPaint", "GetScrollRange", "GetScrollInfo", "SetScrollInfo",
    "CharPrevW",
    # USER32 and SHELL32: the icon files' names, arrays and outs (#2085).
    "ExtractIconW", "ExtractIconA", "ExtractIconExW", "ExtractIconExA", "PrivateExtractIconsW",
    "PrivateExtractIconsA", "SHDefExtractIconW", "SHDefExtractIconA", "ExtractAssociatedIconW",
    "ExtractAssociatedIconA", "ExtractAssociatedIconExW", "ExtractAssociatedIconExA", "SHGetImageList",
    # USER32: an icon's ICONINFO, read and written (#2106).
    "CreateIconIndirect", "GetIconInfo", "GetIconInfoExW", "GetIconInfoExA",
    # USER32: the hooks' MSGs and CallNextHookEx's values (#2062).
    "CallNextHookEx", "CallMsgFilterA", "CallMsgFilterW", "IsDialogMessageA",
    # USER32: DrawText's RECT, MSGBOXPARAMS, MessageBoxW's strings (#2063).
    "DrawTextW", "DrawTextExW", "MessageBoxIndirectA", "MessageBoxIndirectW", "MessageBoxW",
    # USER32: wsprintf's 64-bit argument slots and strings (#2063).
    "wsprintfW", "wvsprintfW",
    # USER32: messages converted between ANSI and Unicode with their text
    # and structures whole, the class names of RegisterClassW (#2076).
    "SendMessageW", "CallWindowProcW", "DefWindowProcW", "DefDlgProcW",
    "DefMDIChildProcW", "DefFrameProcW", "SendDlgItemMessageW",
    "RegisterClassW", "RegisterClassExW", "GetClassInfoW", "GetClassInfoExW",
    # COMCTL32: CreateStatusWindow's text (#2076).
    "CreateStatusWindowA", "CreateStatusWindowW",
    # GDI32: DCs by name, pens, brushes, fonts, bitmaps and DIBs, regions,
    # palettes, points, text and its metrics (#2028).
    "CreateDCA", "CreateICA", "CreatePenIndirect", "CreateBrushIndirect", "CreateFontIndirectA",
    "CreateFontA", "CreateBitmap", "CreateDIBitmap", "CreateDIBSection", "CreateRectRgnIndirect",
    "CreateEllipticRgnIndirect", "CreatePolygonRgn", "GetRgnBox", "GetRegionData", "RectInRegion",
    "GetPaletteEntries", "CreatePalette", "SetPaletteEntries", "GetObjectA", "GetMiterLimit",
    "ScaleWindowExtEx", "ScaleViewportExtEx", "GetDCOrgEx", "LPtoDP", "DPtoLP", "GetClipBox",
    "PtVisible", "RectVisible", "MoveToEx", "StretchDIBits", "SetDIBits", "GetDIBits",
    "GetDIBColorTable", "SetDIBColorTable", "GetTextExtentPointA", "GetTextExtentPoint32A",
    "GetTextMetricsA", "GetTextFaceA", "GetCharWidthA", "GetCharWidthW", "GetCharWidth32A",
    "EnumFontFamiliesA", "EnumFontFamiliesExA",
    # KERNEL32: the console's text, input records, cells, rectangles,
    # buffer infos, cursor, title and font (#2028).
    "GetConsoleProcessList", "GetConsoleMode", "WriteConsoleA", "WriteConsoleW", "ReadConsoleA",
    "ReadConsoleW", "WriteConsoleInputA", "WriteConsoleInputW", "ReadConsoleInputA",
    "ReadConsoleInputW", "GetNumberOfConsoleInputEvents", "GetNumberOfConsoleMouseButtons",
    "GetConsoleScreenBufferInfo", "GetConsoleScreenBufferInfoEx", "SetConsoleScreenBufferInfoEx",
    "GetConsoleCursorInfo", "SetConsoleCursorInfo", "SetConsoleWindowInfo",
    "FillConsoleOutputCharacterA", "FillConsoleOutputCharacterW", "FillConsoleOutputAttribute",
    "WriteConsoleOutputCharacterA", "WriteConsoleOutputCharacterW", "WriteConsoleOutputAttribute",
    "ReadConsoleOutputCharacterA", "ReadConsoleOutputCharacterW", "ReadConsoleOutputAttribute",
    "WriteConsoleOutputA", "WriteConsoleOutputW", "ReadConsoleOutputA", "ReadConsoleOutputW",
    "ScrollConsoleScreenBufferA", "ScrollConsoleScreenBufferW", "GetConsoleTitleA",
    "GetConsoleTitleW", "GetConsoleOriginalTitleA", "GetConsoleOriginalTitleW", "SetConsoleTitleA",
    "SetConsoleTitleW", "GetCurrentConsoleFont", "GetCurrentConsoleFontEx", "GetConsoleDisplayMode",
    "GetConsoleSelectionInfo", "GetConsoleHistoryInfo", "GetConsoleKeyboardLayoutNameA",
    "GetConsoleKeyboardLayoutNameW", "CreatePseudoConsole",
    # misc: the KERNEL32, ADVAPI32, USER32 and GDI32 calls first needed by
    # Internet Explorer's DLLs (#2028).
    "GlobalMemoryStatus", "GetFileSizeEx", "SHGetKnownFolderPath",
    "ActivateActCtx", "GetCurrentActCtx", "QueryActCtxW", "GetLogicalDriveStringsA",
    "OpenFile", "ExpandEnvironmentStringsA", "ExpandEnvironmentStringsW",
    "FileTimeToDosDateTime", "GetComputerNameA",
    "InitializeSecurityDescriptor", "SetSecurityDescriptorDacl", "GetSystemInfo",
    "GetNativeSystemInfo", "CharNextExA", "CharPrevExA", "LZCopy", "ValidateRgn", "ScrollDC",
    "ToAscii", "ToAsciiEx", "ToUnicode", "ToUnicodeEx", "CharToOemW", "OemToCharW",
    "RegisterClipboardFormatW", "LookupIconIdFromDirectoryEx", "CreateIconFromResource",
    "CreateIconFromResourceEx", "DdeInitializeA", "DdeInitializeW", "InvalidateRgn",
    "CreateBitmapIndirect", "GetTextCharsetInfo", "TranslateCharsetInfo", "EnumFontsW",
    "GetCharABCWidthsA", "GetCharABCWidthsW", "CreateFontW", "GetTextFaceW", "EnumFontFamiliesW",
    "SendMessageTimeoutA", "SendMessageTimeoutW",
    # KERNEL32's first functions: the lstr*A family, drives, volumes and
    # GetProcAddress's name (#2028).
    "lstrlenA", "lstrlenW", "lstrcpyA", "lstrcatA", "lstrcpynA", "lstrcmpA", "lstrcmpiA",
    "GetDriveTypeA", "GetVolumeInformationA", "GetProcAddress", "GetTimeFormatA",
    "GetDateFormatA",
    # KERNEL32: the semaphore's and exit codes' outs, the clock's and time
    # zone's structures (#2065).
    "ReleaseSemaphore", "GetExitCodeThread", "GetExitCodeProcess", "GetLocalTime",
    "GetSystemTime", "GetSystemTimeAsFileTime", "GetSystemTimePreciseAsFileTime",
    "SetSystemTime", "SetLocalTime", "GetTimeZoneInformation", "GetDynamicTimeZoneInformation",
    "SetTimeZoneInformation", "SetDynamicTimeZoneInformation", "GetTimeZoneInformationForYear",
    "EnumDynamicTimeZoneInformation", "SystemTimeToTzSpecificLocalTime",
    "SystemTimeToTzSpecificLocalTimeEx", "TzSpecificLocalTimeToSystemTime",
    "TzSpecificLocalTimeToSystemTimeEx", "FileTimeToLocalFileTime", "LocalFileTimeToFileTime",
    # GDI32: the metafile DC's points, counts, types, text, advances,
    # rectangles, DIBs and comments; the metafile calls' names, frames,
    # descriptions, buffers and callbacks' data (#2064).
    "Polyline", "Polygon", "PolyBezier", "PolylineTo", "PolyBezierTo", "PolyPolyline",
    "PolyPolygon", "PlgBlt", "MaskBlt", "GdiGradientFill", "SetDIBitsToDevice",
    "GdiComment", "SetWorldTransform",
    "ModifyWorldTransform", "CreateEnhMetaFileA", "CreateEnhMetaFileW", "GetEnhMetaFileA",
    "GetEnhMetaFileW", "SetEnhMetaFileBits", "CopyEnhMetaFileA", "CopyEnhMetaFileW",
    "GetEnhMetaFileBits", "GetEnhMetaFileHeader", "GetEnhMetaFileDescriptionA",
    "GetEnhMetaFileDescriptionW", "GetEnhMetaFilePaletteEntries", "PlayEnhMetaFile",
    "EnumEnhMetaFile", "PlayEnhMetaFileRecord",
    # GDI32: a path's figures, types, text and advances, GetPath's arrays,
    # the world transforms' XFORMs (#2064).
    "PolyDraw", "GetPath", "GetWorldTransform", "CombineTransform",
    # GDI32: the TrueType text calls' text, advances, RECTs, glyph
    # arrays, outs and GCP_RESULTS (its inner pointers at the x64
    # offsets); GetTextMetricsW's TEXTMETRICW (#2064).
    "TextOutA", "TextOutW", "ExtTextOutA", "ExtTextOutW", "GetTextMetricsW",
    "GetCharacterPlacementA", "GetCharacterPlacementW", "GetTextExtentExPointW",
    "GetTextExtentExPointA", "GetTextExtentPoint32W", "GetTextExtentPointW", "GetFontData",
    "GetGlyphOutlineA", "GetGlyphOutlineW", "GetGlyphOutline", "GetCharWidthI",
    "GetCharABCWidthsI", "GetCharABCWidthsFloatA", "GetCharABCWidthsFloatW",
    "GetCharWidthFloatA", "GetCharWidthFloatW", "GetOutlineTextMetricsA",
    "GetOutlineTextMetricsW", "GetKerningPairsA", "GetKerningPairsW", "GetKerningPairs",
    "GetGlyphIndicesA", "GetGlyphIndicesW", "GetTextExtentPointI", "GetTextExtentExPointI",
    "TabbedTextOutW", "GetTabbedTextExtentW",
    # ADVAPI32's CryptoAPI, BCRYPT's hashes, CRYPT32's base64 and public
    # keys: handles' outs, data, values and lengths (#2065).
    "CryptAcquireContextA", "CryptAcquireContextW", "CryptGetDefaultProviderA",
    "CryptGetDefaultProviderW", "CryptGenRandom", "CryptCreateHash", "CryptDuplicateHash",
    "CryptHashData", "CryptGetHashParam", "CryptVerifySignatureA", "CryptVerifySignatureW",
    "CryptImportKey", "CryptExportKey", "CryptGetKeyParam", "CryptBinaryToStringA",
    "CryptBinaryToStringW", "CryptImportPublicKeyInfo", "CryptImportPublicKeyInfoEx",
    "BCryptGetFipsAlgorithmMode", "BCryptOpenAlgorithmProvider", "BCryptGetProperty",
    "BCryptCreateHash", "BCryptHash", "BCryptDuplicateHash", "BCryptHashData", "BCryptFinishHash",
    # ADVAPI32's LSA policy calls (#2028).
    "LsaOpenPolicy", "LsaQueryInformationPolicy", "LsaAddAccountRights",
    "LsaRemoveAccountRights", "LsaEnumerateAccountRights",
    # modern.rs: KERNEL32's, NTDLL's, ADVAPI32's, USER32's, the DWM's and
    # SHLWAPI's later functions (#2080).
    "GetLocaleInfoW", "GetLocaleInfoEx", "GetLocaleInfoA", "GetDateFormatEx", "GetTimeFormatEx",
    "CompareStringOrdinal", "GetProductInfo", "GetVolumeInformationByHandleW", "ReportEventW",
    "ReportEventA", "ProcessIdToSessionId", "GetComputerNameW", "GetSystemWow64DirectoryW",
    "GetSystemWow64DirectoryA", "RtlGetVersion", "RtlVerifyVersionInfo",
    "Wow64DisableWow64FsRedirection", "IUnknown_QueryService", "UpdateLayeredWindow",
    "UpdateLayeredWindowIndirect", "GetLayeredWindowAttributes", "SHSetValueA", "SHSetValueW",
    "SHDeleteValueA", "SHDeleteValueW", "SystemParametersInfoForDpi", "CheckElevationEnabled",
    "ConvertStringSecurityDescriptorToSecurityDescriptorW", "PathIsRelativeW", "PathIsRootW",
    "PathIsRootA", "PathGetDriveNumberW", "PathStripPathW", "PathRemoveExtensionW",
    "PathCanonicalizeW", "PathMatchSpecW", "PathCompactPathExW", "ColorRGBToHLS",
    "DwmEnableBlurBehindWindow", "DwmGetColorizationColor", "DwmGetWindowAttribute",
    "DwmDefWindowProc", "DwmIsCompositionEnabled", "_TrackMouseEvent", "LoadIconMetric",
    "LoadIconWithScaleDown", "SHParseDisplayName", "SHOpenFolderAndSelectItems", "ImageNtHeader",
    # xp_user.rs: USER32's, GDI32's, SHELL32's, UI Automation's and
    # IsTextUnicode (#2080; not the ExtractIcon family, #2070).
    "GetMenuItemRect", "GetMenuBarInfo", "DialogBoxParamW", "CreateDialogParamW",
    "CreateAcceleratorTableW", "CreateAcceleratorTableA", "GetKeyNameTextW", "GetKeyNameTextA",
    "CharLowerBuffW", "CharUpperBuffW", "TrackMouseEvent", "GetComboBoxInfo", "DrawFrameControl",
    "GetSystemPaletteEntries", "SHGetMalloc", "SHGetDesktopFolder", "ShellExecuteExW",
    "ShellExecuteExA", "SHFileOperationW", "SHFileOperationA", "SHGetStockIconInfo",
    "UiaHostProviderFromHwnd", "UiaGetReservedMixedAttributeValue",
    "UiaGetReservedNotSupportedValue", "UiaReserved_QueryInterface", "IsTextUnicode",
    # SHLWAPI's string and path functions (smallapi, #2080).
    "StrDupA", "StrDupW", "StrCpyW", "StrCatW", "StrCpyNW", "StrNCatA", "StrNCatW", "StrCatBuffA",
    "StrCatBuffW", "StrCmpNA", "StrCmpNIA", "StrCmpCA", "StrCmpCW", "StrCmpICA", "StrCmpICW",
    "StrCmpNCA", "StrCmpNCW", "StrCmpNICA", "StrCmpNICW", "StrSpnA", "StrSpnW", "StrCSpnA",
    "StrCSpnW", "StrCSpnIA", "StrCSpnIW", "StrTrimA", "StrTrimW", "wvnsprintfA", "wvnsprintfW",
    "wnsprintfA", "wnsprintfW", "SHAnsiToUnicode", "SHUnicodeToAnsi", "SHAnsiToAnsi",
    "SHUnicodeToUnicode", "PathSkipRootA", "PathSkipRootW", "PathFindNextComponentA",
    "PathFindNextComponentW", "PathGetArgsA", "PathGetArgsW", "PathRemoveArgsA", "PathRemoveArgsW",
    "PathRemoveBlanksA", "PathRemoveBlanksW", "PathBuildRootA", "PathBuildRootW",
    "PathRenameExtensionA", "PathRenameExtensionW", "PathAddExtensionA", "PathAddExtensionW",
    "PathCommonPrefixA", "PathCommonPrefixW", "PathIsPrefixA", "PathIsPrefixW", "PathIsSameRootA",
    "PathIsSameRootW", "StrStrIA", "StrStrW", "StrStrIW", "SHCreateMemStream",
    # ADVAPI32's service calls (services/api.rs, #2080).
    "OpenSCManagerW", "OpenSCManagerA", "OpenServiceW", "OpenServiceA", "CreateServiceW",
    "CreateServiceA", "QueryServiceStatus", "QueryServiceStatusEx", "QueryServiceConfigW",
    "QueryServiceConfigA", "QueryServiceConfig2W", "QueryServiceConfig2A", "ChangeServiceConfigW",
    "ChangeServiceConfigA", "ChangeServiceConfig2W", "ChangeServiceConfig2A",
    "QueryServiceObjectSecurity", "SetServiceObjectSecurity", "GetServiceKeyNameW",
    "GetServiceKeyNameA", "GetServiceDisplayNameW", "GetServiceDisplayNameA", "StartServiceW",
    "StartServiceA", "ControlService", "ControlServiceExW", "ControlServiceExA",
    "RegisterServiceCtrlHandlerW", "RegisterServiceCtrlHandlerA", "RegisterServiceCtrlHandlerExW",
    "RegisterServiceCtrlHandlerExA", "SetServiceStatus",
    # ADVPACK (otw-win32-msi advpack.rs, #2080).
    "RegInstall", "LaunchINFSection", "LaunchINFSectionEx", "RunSetupCommand", "TranslateInfString",
    "GetVersionFromFile", "GetVersionFromFileEx", "DelNode", "ExtractFiles", "DelNodeRunDLL32",
    "ExecuteCab",
    # The EMF player's handle table (emfdc.rs, #2080).
    "PlayEnhMetaFileRecord",
    # Their pointers handed on whole to a helper (#2084).
    "GetScrollBarInfo", "SendInput", "DragQueryPoint", "Shell_NotifyIconW", "Shell_NotifyIconA",
    "Shell_NotifyIcon", "Shell_NotifyIconGetRect", "GetStartupInfoW", "GetStartupInfoA",
    # UxTheme: class lists, rectangles, options, texts, outs (#2085).
    "OpenThemeData", "OpenThemeDataEx", "SetWindowTheme",
    "DrawThemeBackground", "DrawThemeBackgroundEx", "DrawThemeParentBackground", "DrawThemeEdge",
    "DrawThemeIcon", "DrawThemeText", "DrawThemeTextEx", "GetThemeTextExtent", "GetThemeTextMetrics",
    "GetThemeBackgroundContentRect", "GetThemeBackgroundExtent", "GetThemeBackgroundRegion",
    "HitTestThemeBackground", "GetThemePartSize", "GetThemeMargins", "GetThemeColor", "GetThemeInt",
    "GetThemeMetric", "GetThemeEnumValue", "GetThemeBool", "GetThemePropertyOrigin", "GetThemeFont",
    "GetThemePosition", "GetThemeSysInt", "GetThemeSysString", "GetThemeTransitionDuration",
    "GetThemeSysFont", "GetCurrentThemeName", "GetThemeDocumentationProperty",
    "BeginBufferedPaint", "GetBufferedPaintTargetRect", "GetBufferedPaintBits", "BufferedPaintClear",
    "BufferedPaintSetAlpha", "CreateActCtxW", "CreateActCtxA",
    # WININET: strings, buffers, options, URL_COMPONENTS, INTERNET_BUFFERS.
    "InternetGetConnectedState", "InternetGetConnectedStateExW", "InternetGetConnectedStateExA",
    "InternetGetLastResponseInfoW", "InternetGetLastResponseInfoA", "InternetOpenW", "InternetOpenA",
    "InternetConnectW", "InternetConnectA", "HttpOpenRequestW", "HttpOpenRequestA",
    "HttpAddRequestHeadersW", "HttpAddRequestHeadersA", "HttpSendRequestW", "HttpSendRequestA",
    "HttpSendRequestExW", "HttpSendRequestExA", "InternetWriteFile", "InternetOpenUrlW", "InternetOpenUrlA",
    "InternetReadFile", "InternetReadFileExW", "InternetReadFileExA", "InternetQueryDataAvailable",
    "HttpQueryInfoW", "HttpQueryInfoA", "InternetCrackUrlW", "InternetCrackUrlA",
    "InternetSetOptionW", "InternetSetOptionA", "InternetQueryOptionW", "InternetQueryOptionA",
    # IP Helper: adapter lists, rows, identifiers, names.
    "GetAdaptersInfo", "GetNetworkParams", "GetIfTable2", "GetIfTable2Ex", "GetIfEntry2",
    "GetNumberOfInterfaces", "GetIpAddrTable", "ConvertInterfaceLuidToIndex", "ConvertInterfaceLuidToGuid",
    "ConvertInterfaceIndexToLuid", "ConvertInterfaceGuidToLuid", "ConvertInterfaceNameToLuidW",
    "ConvertInterfaceNameToLuidA", "ConvertInterfaceAliasToLuid", "ConvertInterfaceLuidToNameW",
    "ConvertInterfaceLuidToNameA", "ConvertInterfaceLuidToAlias", "if_nametoindex", "if_indextoname",
    "GetBestInterface", "GetBestInterfaceEx",
    # WS2_32's provider catalogue.
    "WSCGetProviderPath", "WSCGetProviderInfo", "WSCEnumProtocols", "WSAEnumProtocolsW", "WSAEnumProtocolsA",
    # MSI.DLL: records, the UI handler, products, sessions, views (#2028).
    "MsiInstallProductW", "MsiInstallProductA", "MsiConfigureProductExW", "MsiConfigureProductW",
    "MsiRecordGetStringW", "MsiRecordGetStringA", "MsiRecordSetStringW", "MsiRecordSetStringA",
    "MsiFormatRecordW", "MsiFormatRecordA", "MsiSetExternalUIRecord", "MsiEnableLogW", "MsiEnableLogA",
    "MsiQueryProductStateW", "MsiQueryProductStateA", "MsiGetProductInfoW", "MsiGetProductInfoA",
    "MsiGetProductInfoExW", "MsiEnumRelatedProductsW", "MsiEnumRelatedProductsA", "MsiEnumProductsW",
    "MsiEnumProductsA", "MsiEnumProductsExW", "MsiGetComponentPathW", "MsiLocateComponentW",
    "MsiQueryFeatureStateW", "MsiGetPropertyW", "MsiGetPropertyA", "MsiSetPropertyW", "MsiSetPropertyA",
    "MsiDatabaseOpenViewW", "MsiDatabaseOpenViewA", "MsiViewFetch", "MsiViewGetColumnInfo",
    "MsiGetFeatureStateW", "MsiGetFeatureStateA", "MsiGetComponentStateW", "MsiGetComponentStateA",
    "MsiSetFeatureStateW", "MsiSetFeatureStateA", "MsiSetComponentStateW", "MsiSetComponentStateA",
    "MsiGetTargetPathW", "MsiGetSourcePathW", "MsiEvaluateConditionW", "MsiGetProductCodeW",
    # CRYPT32's OID function sets and SIPs (#2028).
    "CryptInitOIDFunctionSet", "CryptInstallOIDFunctionAddress", "CryptGetOIDFunctionAddress",
    "CryptGetDefaultOIDDllList", "CryptGetDefaultOIDFunctionAddress", "CryptEnumOIDFunction",
    "CryptSIPLoad", "CryptSIPRetrieveSubjectGuid",
    # SHELL32's ordinal exports: ID lists, paths, folders, outs (shell.rs, #2028).
    "ILGetSize", "ILGetNext", "ILFindLastID", "ILRemoveLastID", "ILClone", "ILCloneFirst", "ILCombine",
    "ILIsEqual", "ILIsParent", "ILFindChild", "ILCreateFromPath", "SHSimpleIDListFromPath",
    "ILCreateFromPathA", "ILCreateFromPathW", "SHGetSpecialFolderPath", "SHGetSpecialFolderPathA",
    "SHGetFolderPathA", "SHCreateDirectory", "SHCreateDirectoryExW", "SHCreateDirectoryExA",
    "SHCLSIDFromString", "SHCoCreateInstance", "SHILCreateFromPath", "SHGetPathFromIDListA",
    "SHGetPathFromIDList", "SHGetRealIDL", "ILAppendID", "PathIsExe", "SHGetSetSettings",
    "CIDLData_CreateFromIDArray", "SHAppBarMessage", "Shell_GetImageLists",
    "SHMapPIDLToSystemImageListIndex", "SHCreateStdEnumFmtEtc", "SHCreateShellFolderViewEx",
    # Toast notifications and their XML DOM: the methods' outs (toast.rs, toast/dom.rs, #2028).
    "CreateToastNotifier", "CreateToastNotifierWithId", "GetTemplateContent", "get_History",
    "get_Setting", "GetScheduledToastNotifications", "CreateScheduledToastNotification",
    "CreateScheduledToastNotificationRecurring", "get_DeliveryTime", "get_SnoozeInterval",
    "get_MaximumSnoozeCount", "get_Id", "GetAt", "get_Size", "IndexOf", "GetMany",
    "CreateToastNotification", "get_Content", "get_ExpirationTime", "add_Dismissed",
    "add_Activated", "add_Failed", "get_Tag", "get_Group", "get_SuppressPopup", "get_Arguments",
    "get_Reason", "get_ErrorCode", "SaveToFileAsync", "get_Type", "get_IsNumericScalar",
    "GetString", "get_Current", "get_HasCurrent", "MoveNext", "get_Length", "get_NodeType",
    "get_NodeName", "get_TagName", "get_Name", "HasChildNodes", "GetXml", "get_InnerText",
    "GetAttribute", "get_Specified", "get_Value", "get_Data", "SubstringData",
    # UISettings: the colours, sizes and accessibility answers (winrt.rs, #2028). (Its
    # IUnknown and IInspectable arms are whole too, but those names stay out: in
    # devenum.rs and netlistmgr.rs `p(N)` is a whole argument the guard would read as cut.)
    "GetColorValue", "UIElementColor", "TextScaleFactor", "AddTextScaleFactorChanged",
    "AddColorValuesChanged", "AnimationsEnabled", "CaretBrowsingEnabled", "CaretBlinkRate",
    "DoubleClickTime", "MouseHoverTime", "CaretWidth", "MessageDuration", "HandPreference",
    # KERNEL32's ANSI file, find, path, time, atom and memory functions (kernel32.rs, #2028).
    "RtlMoveMemory", "RtlFillMemory", "RtlZeroMemory", "InterlockedIncrement",
    "InterlockedDecrement", "InterlockedExchange", "InterlockedCompareExchange",
    "InterlockedExchangeAdd", "IsBadReadPtr", "IsBadWritePtr", "IsBadStringPtrA",
    "IsBadStringPtrW", "OutputDebugStringA", "LocalLock", "GlobalLock", "LocalUnlock",
    "GlobalUnlock", "LocalReAlloc", "GlobalReAlloc", "HeapReAlloc", "HeapFree", "HeapSize",
    "GetModuleHandleA", "LoadLibraryA", "LoadLibraryExA", "GetModuleFileNameA", "FindResourceA",
    "GlobalAddAtomA", "AddAtomA", "GlobalFindAtomA", "FindAtomA", "GlobalGetAtomNameA",
    "GetAtomNameA", "_lopen", "_lcreat", "SetFilePointer", "_llseek",
    "GetFileSize", "SetFileTime", "GetFileTime", "GetFileAttributesA", "SetFileAttributesA",
    "DeleteFileA", "MoveFileA", "MoveFileExA", "MoveFileWithProgressA", "CopyFileA",
    "CreateDirectoryA", "RemoveDirectoryA", "FindFirstFileA", "FindNextFileA",
    "GetCurrentDirectoryA", "SetCurrentDirectoryA", "GetTempPathA", "GetTempFileNameA",
    "GetFullPathNameA", "SearchPathA", "GetDiskFreeSpaceA", "GetDiskFreeSpaceW",
    "CompareFileTime", "FileTimeToSystemTime", "SystemTimeToFileTime", "GetSystemTime",
    "GetLocalTime",
    # MSI.DLL's external UI handler: its context whole (#2100).
    "MsiSetExternalUIW", "MsiSetExternalUIA",
    # BCRYPT's symmetric keys (cng_keys.rs, its `args` slice helpers, #2028, #2099).
    "BCryptGetProperty", "BCryptSetProperty", "BCryptGenerateSymmetricKey", "BCryptImportKey",
    "BCryptExportKey", "BCryptDuplicateKey", "BCryptKeyDerivation",
    # BCRYPT's key agreement and encryption (cng_agree.rs, cng_crypt.rs, #2102).
    "BCryptGenerateKeyPair", "BCryptFinalizeKeyPair", "BCryptImportKeyPair",
    "BCryptSecretAgreement", "BCryptDestroySecret", "BCryptDeriveKey", "BCryptEncrypt",
    "BCryptDecrypt", "BCryptDestroyHash",
    # Direct3D 11's video device, context, enumerator and processor (d3d11/api/video.rs, #2028).
    "CreateVideoProcessorEnumerator", "CreateVideoProcessor", "CreateVideoProcessorInputView",
    "CreateVideoProcessorOutputView", "CheckVideoDecoderFormat", "GetVideoDecoderConfigCount",
    "CreateVideoDecoder", "CreateVideoDecoderOutputView", "CreateAuthenticatedChannel",
    "CreateCryptoSession", "GetVideoProcessorContentDesc", "GetContentDesc",
    "GetVideoProcessorCaps", "GetVideoProcessorRateConversionCaps", "GetRateConversionCaps",
    "CheckVideoProcessorFormat", "CheckVideoProcessorFormatConversion", "SetOutputTargetRect",
    "GetOutputTargetRect", "SetOutputBackgroundColor", "GetOutputBackgroundColor",
    "SetOutputColorSpace", "GetOutputColorSpace", "GetOutputColorSpace1", "GetOutputAlphaFillMode",
    "GetOutputConstriction", "GetOutputStereoMode", "GetOutputShaderUsage", "SetOutputHDRMetaData",
    "GetOutputHDRMetaData", "GetBehaviorHints", "GetStreamFrameFormat", "SetStreamColorSpace",
    "GetStreamColorSpace", "GetStreamColorSpace1", "SetStreamOutputRate", "GetStreamOutputRate",
    "SetStreamSourceRect", "SetStreamDestRect", "GetStreamSourceRect", "GetStreamDestRect",
    "GetStreamAlpha", "SetStreamPalette", "GetStreamPalette", "SetStreamPixelAspectRatio",
    "GetStreamPixelAspectRatio", "GetStreamLumaKey", "GetStreamStereoFormat",
    "GetStreamAutoProcessingMode", "GetStreamFilter", "GetStreamRotation", "GetStreamMirror",
    "SetStreamHDRMetaData", "GetStreamHDRMetaData", "VideoProcessorBlt",
    # Direct3D 11's device (d3d11/api/device.rs) and every object's QueryInterface (#2028).
    "CreateBuffer", "CreateTexture1D", "CreateTexture2D", "CreateTexture3D",
    "CreateShaderResourceView", "CreateRenderTargetView", "CreateDepthStencilView",
    "CreateUnorderedAccessView", "CreateInputLayout", "CreateVertexShader", "CreatePixelShader",
    "CreateGeometryShader", "CreateGeometryShaderWithStreamOutput", "CreateHullShader",
    "CreateDomainShader", "CreateComputeShader", "CreateClassLinkage", "CreateBlendState",
    "CreateDepthStencilState", "CreateRasterizerState", "CreateSamplerState", "CreateQuery",
    "CreatePredicate", "OpenSharedResource", "OpenSharedResource1", "GetImmediateContext1",
    "CreateDeferredContext1", "CreateBlendState1", "CreateRasterizerState1",
    "CreateDeviceContextState", "OpenSharedResourceByName", "CreateCounter",
    "CreateDeferredContext", "CheckFormatSupport", "CheckMultisampleQualityLevels",
    "CheckCounterInfo", "CheckFeatureSupport", "GetImmediateContext",
    # Direct3D 11's device context (d3d11/api/context.rs, #2109).
    "VSSetConstantBuffers", "PSSetConstantBuffers", "GSSetConstantBuffers", "HSSetConstantBuffers",
    "DSSetConstantBuffers", "CSSetConstantBuffers", "VSSetShaderResources", "PSSetShaderResources",
    "GSSetShaderResources", "HSSetShaderResources", "DSSetShaderResources", "CSSetShaderResources",
    "VSSetSamplers", "PSSetSamplers", "GSSetSamplers", "HSSetSamplers", "DSSetSamplers", "CSSetSamplers",
    "VSGetConstantBuffers", "PSGetConstantBuffers", "GSGetConstantBuffers", "HSGetConstantBuffers",
    "DSGetConstantBuffers", "CSGetConstantBuffers", "VSGetShaderResources", "PSGetShaderResources",
    "GSGetShaderResources", "HSGetShaderResources", "DSGetShaderResources", "CSGetShaderResources",
    "VSGetSamplers", "PSGetSamplers", "GSGetSamplers", "HSGetSamplers", "DSGetSamplers", "CSGetSamplers",
    "VSSetConstantBuffers1", "PSSetConstantBuffers1", "GSSetConstantBuffers1", "HSSetConstantBuffers1",
    "DSSetConstantBuffers1", "CSSetConstantBuffers1", "VSGetConstantBuffers1", "PSGetConstantBuffers1",
    "GSGetConstantBuffers1", "HSGetConstantBuffers1", "DSGetConstantBuffers1", "CSGetConstantBuffers1",
    "VSSetShader", "PSSetShader", "GSSetShader", "HSSetShader", "DSSetShader", "CSSetShader",
    "VSGetShader", "PSGetShader", "GSGetShader", "HSGetShader", "DSGetShader", "CSGetShader",
    "CSSetUnorderedAccessViews", "CSGetUnorderedAccessViews", "SOSetTargets", "SOGetTargets",
    "ClearUnorderedAccessViewUint", "ClearUnorderedAccessViewFloat", "Map", "IASetVertexBuffers",
    "IAGetVertexBuffers", "IAGetIndexBuffer", "IAGetPrimitiveTopology", "IAGetInputLayout", "GetData",
    "OMSetRenderTargets", "OMSetRenderTargetsAndUnorderedAccessViews", "OMGetRenderTargets",
    "OMGetRenderTargetsAndUnorderedAccessViews", "OMSetBlendState", "OMGetBlendState",
    "OMGetDepthStencilState", "RSSetViewports", "RSSetScissorRects", "RSGetViewports",
    "RSGetScissorRects", "RSGetState", "GetPredication", "CopySubresourceRegion",
    "CopySubresourceRegion1", "UpdateSubresource", "UpdateSubresource1", "ClearView",
    "SwapDeviceContextState", "ClearRenderTargetView", "FinishCommandList",
    # DXGI's factory, adapter, output, device and swap chain (d3d11/api/dxgi.rs, #2028).
    "EnumAdapters", "EnumAdapters1", "EnumAdapterByGpuPreference", "EnumAdapterByLuid",
    "EnumWarpAdapter", "GetWindowAssociation", "CreateSwapChain", "CreateSwapChainForHwnd",
    "CreateSoftwareAdapter", "CreateSwapChainForComposition", "CreateSwapChainForCoreWindow",
    "EnumOutputs", "GetDesc1", "GetDesc2", "GetDesc3", "CheckInterfaceSupport",
    "GetDisplayModeList", "GetDisplayModeList1", "FindClosestMatchingMode",
    "FindClosestMatchingMode1", "DuplicateOutput", "DuplicateOutput1", "CheckOverlaySupport",
    "CheckOverlayColorSpaceSupport", "CheckHardwareCompositionSupport", "GetAdapter",
    "GetGPUThreadPriority", "GetMaximumFrameLatency", "ReclaimResources", "GetBuffer",
    "GetFullscreenState", "GetHwnd", "GetContainingOutput", "GetRestrictToOutput",
    "GetLastPresentCount", "GetFullscreenDesc", "GetSourceSize", "CheckColorSpaceSupport",
    "CreateSwapChainForCompositionSurfaceHandle", "CreateDecodeSwapChainForCompositionSurfaceHandle",
    # Direct3D 11's device children, their DXGI side and keyed mutex
    # (d3d11/api/resource.rs), and the GetDevice, GetParent and GetDesc of
    # DXGI and the context (#2028).
    "GetDevice", "GetParent", "GetDesc", "GetSharedHandle", "GetUsage", "GetEvictionPriority",
    "CreateSharedHandle", "GetType", "GetResource", "GetClassInstance", "CreateClassInstance",
    "GetClassLinkage", "GetInstanceName", "GetTypeName",
    # DirectComposition (d3d11/api/composition.rs) and DXGI's debug export (#2028).
    "GetFrameStatistics", "CreateVisual", "CreateRectangleClip", "CreateEffectGroup",
    "CreateAnimation", "CreateTranslateTransform", "CreateScaleTransform", "CreateRotateTransform",
    "CreateSkewTransform", "CreateMatrixTransform", "CreateTranslateTransform3D",
    "CreateScaleTransform3D", "CreateRotateTransform3D", "CreateMatrixTransform3D",
    "CreateTransformGroup", "CreateTransform3DGroup", "CreateSurfaceFactory",
    "CreateSurfaceFromHandle", "CreateSurfaceFromHwnd", "CreateTargetForHwnd", "BeginDraw",
    "Scroll", "Trim", "SetTransform", "SetClip", "SetMatrix", "DCompositionCreateSurfaceHandle",
    "DXGIGetDebugInterface1",
    # The D3D compiler's exports (d3d11/api/compiler.rs, #2028).
    "D3DCompile", "D3DCompile2", "D3DPreprocess", "D3DDisassemble", "D3DReflect", "D3DCreateBlob",
    "D3DGetBlobPart", "D3DStripShader",
    # Windows Error Reporting (nt6/wer.rs, #2028).
    "WerGetFlags", "WerReportCreate", "WerReportSubmit", "WerRegisterFile",
    "WerUnregisterFile", "WerRegisterCustomMetadata", "WerUnregisterCustomMetadata",
    # VERSION: Chromium's names of kernel32.dll in its heap (#2046).
    "GetFileVersionInfoSizeA", "GetFileVersionInfoSizeW",
    "GetFileVersionInfoA", "GetFileVersionInfoW", "VerQueryValueA", "VerQueryValueW",
    # Round 16b (#2028): WINMM's waveOut, waveIn and PlaySound (audio/winmm.rs).
    "waveOutGetDevCapsA", "waveOutGetDevCapsW", "waveOutGetErrorTextA", "waveOutGetErrorTextW",
    "waveOutOpen", "waveOutPrepareHeader", "waveOutUnprepareHeader", "waveOutWrite",
    "waveOutGetPosition", "waveOutGetVolume", "waveOutGetID",
    "waveInGetDevCapsA", "waveInGetDevCapsW", "waveInGetErrorTextA", "waveInGetErrorTextW",
    "waveInOpen", "waveInPrepareHeader", "waveInUnprepareHeader", "waveInAddBuffer",
    "waveInGetPosition", "waveInGetID",
    "PlaySoundA", "PlaySoundW", "sndPlaySoundA", "sndPlaySoundW",
    # WinHTTP's requests, authentication, WebSockets and proxy results
    # (nt6/winhttp_requests.rs and its auth.rs, websocket.rs, resolver.rs).
    "WinHttpOpen", "WinHttpConnect", "WinHttpOpenRequest", "WinHttpAddRequestHeaders",
    "WinHttpSendRequest", "WinHttpWriteData", "WinHttpQueryDataAvailable", "WinHttpReadData",
    "WinHttpQueryHeaders", "WinHttpSetOption", "WinHttpQueryOption", "WinHttpCrackUrl",
    "WinHttpCreateUrl", "WinHttpQueryAuthSchemes", "WinHttpSetCredentials",
    "WinHttpWebSocketSend", "WinHttpWebSocketReceive", "WinHttpWebSocketClose",
    "WinHttpWebSocketShutdown", "WinHttpWebSocketQueryCloseStatus",
    "WinHttpCreateProxyResolver", "WinHttpGetProxyResult", "WinHttpFreeProxyResult",
    "WinHttpGetProxyForUrlEx",
    # WinHTTP's proxy configuration (nt6/winhttp.rs).
    "WinHttpGetIEProxyConfigForCurrentUser", "WinHttpGetDefaultProxyConfiguration",
    "WinHttpSetDefaultProxyConfiguration", "WinHttpDetectAutoProxyConfigUrl",
    "WinHttpGetProxyForUrl",
    # NTDLL's IP address text (nt6/ipaddr.rs).
    "RtlIpv4AddressToStringA", "RtlIpv4AddressToStringW", "RtlIpv6AddressToStringA",
    "RtlIpv6AddressToStringW", "RtlIpv4AddressToStringExA", "RtlIpv4AddressToStringExW",
    "RtlIpv6AddressToStringExA", "RtlIpv6AddressToStringExW", "RtlIpv4StringToAddressA",
    "RtlIpv4StringToAddressW", "RtlIpv6StringToAddressA", "RtlIpv6StringToAddressW",
    "RtlIpv4StringToAddressExA", "RtlIpv4StringToAddressExW", "RtlIpv6StringToAddressExA",
    "RtlIpv6StringToAddressExW",
    # IP Helper's adapters and notifications, DNSAPI's queries (nt6/net.rs).
    "NotifyIpInterfaceChange", "NotifyUnicastIpAddressChange", "NotifyRouteChange2",
    "GetNetworkConnectivityHint", "NotifyNetworkConnectivityHintChange",
    "GetAdaptersAddresses", "DnsQuery_A", "DnsQuery_W", "DnsQuery_UTF8",
    # The Credential Manager (nt6/credman.rs).
    "CredWriteA", "CredWriteW", "CredReadA", "CredReadW", "CredEnumerateA", "CredEnumerateW",
    "CredDeleteA", "CredDeleteW", "CredGetSessionTypes",
    # A socket's WSAPROTOCOL_INFO (winsock/share.rs).
    "WSASocketA", "WSASocketW", "WSADuplicateSocketA", "WSADuplicateSocketW",
    # WinINet's status callback (nt6/inet.rs).
    "InternetSetStatusCallback", "InternetSetStatusCallbackA", "InternetSetStatusCallbackW",
    # Round 16 (#2028). KERNEL32's small functions (smallapi/kernel32.rs): the
    # A file forms, atoms, NUMA and firmware outs, number formats.
    "AddAtomW", "FindAtomW", "GetAtomNameW", "GlobalGetAtomNameW", "CopyFileExA",
    "CreateDirectoryExA", "CreateDirectoryExW", "CreateSemaphoreExA", "GetCompressedFileSizeA",
    "GetFileAttributesExA", "GetFinalPathNameByHandleA", "GetFirmwareType", "IsProcessCritical",
    "GetNumaAvailableMemoryNode", "GetNumaAvailableMemoryNodeEx", "GetNumaNodeProcessorMaskEx",
    "GetNumaProximityNode", "GetNumaProximityNodeEx", "GetNumberFormatEx",
    "GetPhysicallyInstalledSystemMemory", "EncodeSystemPointer", "DecodeSystemPointer",
    # XP-era KERNEL32 (xp.rs): counters, code pages, pointers, disk space, formats.
    "QueryPerformanceCounter", "QueryPerformanceFrequency", "GetCPInfo", "DosDateTimeToFileTime",
    "EncodePointer", "DecodePointer", "FreeEnvironmentStringsA", "GetDiskFreeSpaceExA",
    "GetDiskFreeSpaceExW", "GetNumberFormatA", "GetNumberFormatW", "GetProcessAffinityMask",
    "SetDllDirectoryA", "SetDllDirectoryW",
    # USER32's A window texts, resource loads and MDI accelerators (user/dispatch.rs).
    "SetWindowTextA", "GetWindowTextA", "LoadBitmapA", "LoadCursorA", "LoadCursorFromFileA",
    "LoadIconA", "LoadImageA", "TranslateMDISysAccel",
    # Menus and accelerators (menu.rs).
    "AppendMenuA", "AppendMenuW", "InsertMenuA", "InsertMenuW", "ModifyMenuA", "ModifyMenuW",
    "GetMenuStringA", "GetMenuStringW", "LoadMenuA", "LoadMenuW", "LoadMenuIndirectA",
    "LoadMenuIndirectW", "TrackPopupMenuEx", "LoadAcceleratorsA", "CopyAcceleratorTableA",
    "TranslateAcceleratorA", "InsertMenuItemA", "InsertMenuItemW", "SetMenuItemInfoA",
    "SetMenuItemInfoW", "GetMenuItemInfoA", "GetMenuItemInfoW",
    # Window stations and desktops (sandbox/desktop.rs).
    "CreateDesktopA", "CreateDesktopW", "CreateDesktopExA", "CreateDesktopExW", "OpenDesktopA",
    "OpenDesktopW", "CreateWindowStationA", "CreateWindowStationW", "OpenWindowStationA",
    "OpenWindowStationW", "GetUserObjectInformationA", "GetUserObjectInformationW",
    "GetUserObjectSecurity", "GetKernelObjectSecurity",
    # Windows metafiles (wmf.rs).
    "CreateMetaFileA", "CreateMetaFileW", "GetMetaFileA", "GetMetaFileW", "SetMetaFileBitsEx",
    "GetMetaFileBitsEx", "CopyMetaFileA", "CopyMetaFileW", "PlayMetaFileRecord", "EnumMetaFile",
    "SetWinMetaFileBits", "GetWinMetaFileBits",
    # The W functions done in UTF-16 (unicode/native.rs) and SHELL32's frees (shell.rs).
    "FindWindowExA", "FindWindowExW", "FreeEnvironmentStringsW", "SHGetNameFromIDList", "ILFree",
    # Dialogs (controls.rs).
    "DialogBoxParamA", "CreateDialogParamA", "DialogBoxIndirectParamA",
    "CreateDialogIndirectParamA", "SetDlgItemTextA", "GetDlgItemTextA", "GetDlgItemInt",
    "MapDialogRect",
    # Round 16c (#2028): process attributes, printers and their DEVMODE
    # (#2126), GDI bits, MUI, packages, RPC, SHLWAPI/SHELL32/USER32 small
    # calls, the clipboard, keyboard layouts, VERSION, GEO and jobs.
    "InitializeProcThreadAttributeList", "UpdateProcThreadAttribute", "VirtualAllocEx",
    "GetDefaultPrinterW", "OpenPrinterW", "DocumentPropertiesW", "EnumPrintersW",
    "CreateDCA", "CreateICA", "CreateDIBPatternBrushPt", "ExtCreateRegion", "GetBitmapBits",
    "SetBitmapBits", "QueryDosDeviceW", "EnumDisplayMonitors", "GetCurrentPackageId",
    "GetCurrentPackageFamilyName", "GetCurrentPackagePath", "GetCurrentPackageInfo",
    "PrefetchVirtualMemory", "SetProcessInformation", "GetProcessInformation",
    "GetProcessPreferredUILanguages", "SetProcessPreferredUILanguages",
    "GetThreadPreferredUILanguages", "SetThreadPreferredUILanguages",
    "GetUserPreferredUILanguages", "GetSystemPreferredUILanguages", "UuidCreate",
    "UuidCreateSequential", "UuidToStringA", "IUnknown_QueryInterface_Proxy", "NdrOleFree",
    "SHEnumKeyExA", "SHEnumKeyExW", "SHEnumValueA", "SHEnumValueW", "SHQueryInfoKeyA",
    "SHQueryInfoKeyW", "CharToOemBuffA", "CharToOemBuffW", "OemToCharBuffA", "OemToCharBuffW",
    "GetClipCursor", "LookupIconIdFromDirectory", "GetWindowModuleFileNameW",
    "SHGetFolderLocation", "DoEnvironmentSubstA", "DoEnvironmentSubstW", "IsLFNDriveW",
    "GetDllDirectoryA", "GetDllDirectoryW", "GetProcessPriorityBoost", "GetThreadPriorityBoost",
    "GetUpdatedClipboardFormats", "GetPriorityClipboardFormat", "GetClipboardFormatNameA",
    "GetClipboardFormatNameW", "DragQueryFileA", "DragQueryFileW", "GetKeyboardLayoutList",
    "LoadKeyboardLayoutA", "LoadKeyboardLayoutW", "GetKeyboardLayoutNameA",
    "GetKeyboardLayoutNameW", "VerLanguageNameA", "VerLanguageNameW", "VerFindFileA",
    "VerInstallFileA", "GetUserDefaultGeoName", "GetGeoInfoA", "GetGeoInfoW",
    "SetInformationJobObject", "QueryInformationJobObject", "GetWindowsDirectoryA",
    "GetSystemDirectoryA", "EnumResourceNamesW",
    # #2047: what a 64-bit .NET program (WinForms, ILSpy's WPF) passes
    # from its GC heap above 4 GiB, by OTW_TRACE_HIGH runs of both.
    "FindMimeFromData", "SendMessageA",
    # What VS Code's Electron, Chromium and Node ask of the machine (#2132):
    # perfinfo.rs, discard.rs, powernotify.rs, ws2/lookup.rs, certctl.rs.
    "K32GetPerformanceInfo", "GetPerformanceInfo", "CallNtPowerInformation",
    "DiscardVirtualMemory", "OfferVirtualMemory", "ReclaimVirtualMemory",
    "RegisterSuspendResumeNotification", "UnregisterSuspendResumeNotification",
    "RegisterPointerDeviceNotifications",
    "WSALookupServiceBeginW", "WSALookupServiceBeginA", "WSALookupServiceNextW", "WSALookupServiceNextA",
    "WSALookupServiceEnd", "CertControlStore",
    # UxTheme's last ones (#2085): the DPI class list, the parent's
    # rectangle, the typed properties' and the animation's outs.
    "OpenThemeDataForDpi", "DrawThemeParentBackgroundEx", "GetThemeRect", "GetThemeIntList",
    "GetThemeString", "GetThemeFilename", "GetThemeStream", "GetThemeBitmap", "BeginBufferedAnimation",
    # #2143: the common dialogs' OPENFILENAME (its strings, buffers, hook
    # and lParam), CHOOSECOLOR and GetFileTitleA.
    "GetOpenFileNameA", "GetOpenFileNameW", "GetSaveFileNameA", "GetSaveFileNameW",
    "ChooseColorA", "ChooseColorW", "GetFileTitleA",
    # A device's registry keys, SETUPAPI's and CFGMGR32's (devinfo.rs,
    # cfgmgr.rs, #2118).
    "SetupDiOpenDevRegKey", "CM_Open_DevNode_Key",
    # The crypto crate's pointer round (#2157): CRYPT32's stores, contexts,
    # properties, usages, chains, messages, OID information, strings,
    # registrations and DPAPI; WINTRUST's trust, helpers, catalog admins
    # and registrations; BCRYPT's context functions; SChannel's SSPI.
    "CertOpenStore", "CertOpenSystemStoreW", "CertOpenSystemStoreA", "I_CertProtectFunction",
    "CertAddEncodedCertificateToStore", "CertAddCertificateContextToStore",
    "CertAddCertificateLinkToStore", "CertFindCertificateInStore", "CertSaveStore",
    "CryptHashPublicKeyInfo", "CertGetCertificateContextProperty",
    "CertSetCertificateContextProperty", "CertSerializeCertificateStoreElement",
    "CryptAcquireCertificatePrivateKey", "CertGetEnhancedKeyUsage", "CertSetEnhancedKeyUsage",
    "CertAddEnhancedKeyUsageIdentifier", "CertRemoveEnhancedKeyUsageIdentifier",
    "CertGetValidUsages", "CertGetCertificateChain", "CertVerifyCertificateChainPolicy",
    "CertCreateCertificateChainEngine", "CertFindChainInStore",
    "CertGetSubjectCertificateFromStore", "CryptMsgUpdate", "CryptMsgGetParam",
    "CryptQueryObject", "CertGetNameStringW", "CertGetNameStringA", "CertNameToStrW",
    "CertNameToStrA", "CryptFindOIDInfo", "CertOIDToAlgId", "CertAlgIdToOID",
    "CryptEnumOIDInfo", "CryptStringToBinaryW", "CryptStringToBinaryA",
    "CryptRegisterOIDFunction", "CryptUnregisterOIDFunction",
    "CryptRegisterDefaultOIDFunction", "CryptUnregisterDefaultOIDFunction",
    "CryptSIPAddProvider", "CryptSIPRemoveProvider", "CryptProtectData",
    "CryptUnprotectData", "CryptProtectMemory", "CryptUnprotectMemory",
    "WinVerifyTrust", "WinVerifyTrustEx", "WTHelperGetProvSignerFromChain",
    "WTHelperGetProvCertFromChain", "CryptCATAdminAcquireContext",
    "CryptCATAdminAcquireContext2", "CryptCATAdminCalcHashFromFileHandle",
    "CryptCATAdminCalcHashFromFileHandle2", "WintrustAddActionID", "WintrustRemoveActionID",
    "WintrustAddDefaultForUsage", "WintrustGetRegPolicyFlags",
    "BCryptEnumContextFunctions", "BCryptFreeBuffer",
    "EnumerateSecurityPackagesW", "EnumerateSecurityPackagesA", "QuerySecurityPackageInfoW",
    "QuerySecurityPackageInfoA", "AcquireCredentialsHandleW", "AcquireCredentialsHandleA",
    "InitializeSecurityContextW", "InitializeSecurityContextA", "QueryContextAttributesW",
    "QueryContextAttributesA", "EncryptMessage", "DecryptMessage", "ApplyControlToken",
    "DeleteSecurityContext", "FreeCredentialsHandle", "FreeContextBuffer",
    # #2161: dialog templates in the program's memory (and their names),
    # menu templates and names, accelerator names, property sheets.
    "CreateDialogIndirectParamA", "CreateDialogIndirectParamW", "DialogBoxIndirectParamA",
    "DialogBoxIndirectParamW", "CreateDialogParamA", "DialogBoxParamA", "LoadMenuIndirectA",
    "LoadMenuIndirectW", "LoadMenuA", "LoadMenuW", "LoadAcceleratorsA", "LoadAcceleratorsW",
    "PropertySheetA", "PropertySheetW", "PropertySheet", "CreatePropertySheetPageA",
    "CreatePropertySheetPageW", "CreatePropertySheetPage",
    # #2159: the display configuration and EnumDisplayDevices' monitors
    # (nt6/dispconfig.rs, #2160).
    "GetDisplayConfigBufferSizes", "QueryDisplayConfig", "DisplayConfigGetDeviceInfo",
    "DisplayConfigSetDeviceInfo", "SetDisplayConfig", "EnumDisplayDevicesA",
    # #2152: copilot-runtime's addon's (nt6/kernelbase.rs, nt6/absent.rs,
    # ipc/ntpipe.rs; the crypto crate's cryptapi.rs, cng_keys.rs,
    # nt6/certtime.rs).
    "SetSecurityDescriptorControl", "NtAllocateVirtualMemoryEx", "NtCreateNamedPipeFile",
    "OpenTraceW", "ProcessTrace", "TdhGetEventInformation",
    "PssCaptureSnapshot", "PssWalkMarkerCreate", "PssWalkSnapshot",
    "CryptSetHashParam", "CryptSignHashW", "BCryptVerifySignature", "CertVerifyTimeValidity",
    # #2168: menu item texts, MENUITEMINFO and MENUINFO, GetMenuString's
    # buffer, TPMPARAMS, the ACCEL array out and TranslateAccelerator's
    # MSG.
    "AppendMenuA", "AppendMenuW", "InsertMenuA", "InsertMenuW", "ModifyMenuA", "ModifyMenuW",
    "InsertMenuItemA", "InsertMenuItemW", "SetMenuItemInfoA", "SetMenuItemInfoW",
    "GetMenuItemInfoA", "GetMenuItemInfoW", "GetMenuStringA", "GetMenuStringW", "TrackPopupMenuEx",
    "GetMenuInfo", "SetMenuInfo", "CopyAcceleratorTableA", "CopyAcceleratorTableW",
    "TranslateAcceleratorA", "TranslateAcceleratorW",
    # #2169: dialog items' texts and buffers, GetDlgItemInt's
    # lpTranslated, MapDialogRect's RECT, IsDialogMessageW's MSG,
    # SendDlgItemMessage's relayed lParam.
    "SetDlgItemTextA", "SetDlgItemTextW", "GetDlgItemTextA", "GetDlgItemTextW", "GetDlgItemInt",
    "MapDialogRect", "IsDialogMessageW", "SendDlgItemMessageA",
    # #2171: icon, image, cursor and bitmap names and file paths,
    # LoadStringW's buffer.
    "LoadIconA", "LoadIconW", "LoadImageA", "LoadImageW", "LoadCursorA", "LoadCursorW",
    "LoadBitmapA", "LoadBitmapW", "LoadCursorFromFileA", "LoadCursorFromFileW", "LoadStringW",
    # #2170: the task dialog's TASKDIALOGCONFIG, strings and outs.
    "TaskDialog", "TaskDialogIndirect",
    # Round 17 (#2028): IP Helper's tables, rows and routes (ipif.rs,
    # route.rs), DHCP (dhcpcsvc.rs), MPR's WNet calls (smb/wnet.rs,
    # wnet_enum.rs), FreeAddrInfoEx; COMCTL32's image list outs, subclass
    # data, CreateToolbarEx and the task dialog (commctrl.rs,
    # taskdialog.rs). The controls' messages read lParam through
    # `x64::relayed_params` (High tests in their *_high_tests.rs).
    "GetIpInterfaceTable", "GetUnicastIpAddressTable", "GetIpInterfaceEntry",
    "InitializeIpInterfaceEntry", "GetIpForwardTable2", "GetIpNetTable2", "GetIpNetEntry2",
    "ResolveIpNetEntry2", "GetBestRoute2", "DhcpCApiInitialize", "DhcpRequestParams",
    "WNetAddConnection2", "WNetAddConnection3", "WNetAddConnection", "WNetCancelConnection2",
    "WNetCancelConnection", "WNetGetConnection", "WNetGetLastError", "WNetOpenEnum",
    "WNetEnumResource", "WNetCloseEnum", "WNetGetUser", "FreeAddrInfoExW", "FreeAddrInfoEx",
    "GetWindowSubclass", "ImageList_GetIconSize", "ImageList_GetImageInfo",
    "ImageList_DrawIndirect", "CreateToolbarEx", "TaskDialog", "TaskDialogIndirect",
    # #2173: ntdll's system information, its buffer and the length's out
    # (procs/api.rs; the attribute lists and GetDiskFreeSpaceEx are above).
    "NtQuerySystemInformation", "ZwQuerySystemInformation", "RtlGetNativeSystemInformation",
    # #2162: what GTK's GDK and GLib (GIMP 3) ask for: the keyboard layout calls (kbdapi.rs).
    "GetKeyboardLayoutList", "GetKeyboardLayoutNameA", "GetKeyboardLayoutNameW", "LoadKeyboardLayoutA",
    "LoadKeyboardLayoutW",
    # The folder of the layout DLLs (kernel32_base.rs).
    "GetSystemDirectoryA", "GetWindowsDirectoryA",
    # The volume list (nt6/volume.rs).
    "GetVolumeNameForVolumeMountPointW", "GetVolumeNameForVolumeMountPointA", "FindFirstVolumeW",
    "FindFirstVolumeA", "FindNextVolumeW", "FindNextVolumeA", "GetVolumePathNamesForVolumeNameW",
    "GetVolumePathNamesForVolumeNameA",
    # RegConnectRegistry and the hive files (registry/connect.rs).
    "RegConnectRegistryW", "RegConnectRegistryA", "RegSaveKeyW", "RegSaveKeyA", "RegSaveKeyExW",
    "RegSaveKeyExA", "RegLoadKeyW", "RegLoadKeyA",
    # #2180: GrayString's lpData and DrawState's text (user/painting.rs).
    "GrayStringA", "GrayStringW", "DrawStateA", "DrawStateW",
    # Round 18 (#2028): the profile files (profile.rs), SHELL32's path
    # helpers (shellpath.rs) and ShellExecuteA, MSVCRT's and UCRT's
    # arguments, locale, onexit tables and heap calls (msvcrt64.rs,
    # ucrt/), ADVAPI32's SIDs and RegDeleteKeyValue, USERENV, OLE32's
    # GUID text and task memory, ntdll's heap and keyed events, the window
    # arrangement, the mitigation policies, the WinRT parameterized IIDs,
    # NETAPI32's and LSA's buffers, the storage's HGLOBAL, FDI's ERF and
    # cabinet info, RPCRT4's proxy list (High tests in their high_tests.rs).
    "GetPrivateProfileString", "GetPrivateProfileInt", "GetPrivateProfileSection",
    "GetPrivateProfileSectionNames", "WritePrivateProfileString", "WritePrivateProfileSection",
    "GetPrivateProfileStruct", "WritePrivateProfileStruct", "GetProfileString", "GetProfileInt",
    "GetProfileSection", "WriteProfileString", "WriteProfileSection",
    "GetProfilesDirectoryA", "GetProfilesDirectoryW", "GetAllUsersProfileDirectoryA",
    "GetAllUsersProfileDirectoryW", "GetDefaultUserProfileDirectoryA",
    "GetDefaultUserProfileDirectoryW",
    "StrToOleStrN", "OleStrToStrN", "StrToOleStrAW", "PathQualifyAW", "PathFileExistsAW",
    "PathAppendAW", "PathCombineAW", "PathFindExtensionAW", "ShellExecuteA",
    "__getmainargs", "__wgetmainargs", "setlocale", "_create_locale", "_assert", "_flsbuf",
    "_filbuf", "_register_onexit_function", "_execute_onexit_table", "realloc", "_recalloc",
    "_aligned_realloc", "_aligned_free", "_msize", "_time32", "_beginthreadex",
    "RegDeleteKeyValueA", "RegDeleteKeyValueW", "InitializeSid", "EqualPrefixSid",
    "GetProfileType", "CreateEnvironmentBlock", "DestroyEnvironmentBlock", "StringFromGUID2",
    "CoTaskMemFree", "CoTaskMemRealloc", "RtlFreeHeap", "RtlReAllocateHeap", "NtCreateKeyedEvent",
    "NtOpenKeyedEvent", "TileWindows", "CascadeWindows", "SetProcessMitigationPolicy",
    "GetProcessMitigationPolicy", "RoGetParameterizedTypeInstanceIID",
    "RoFreeParameterizedTypeExtra", "UrlIsA", "UrlIsW", "SetThreadErrorMode", "SetInputScopes",
    "D3DKMTQueryStatistics", "CoIncrementMTAUsage", "WTSFreeMemory", "AddDllDirectory",
    "GlobalHandle", "LocalHandle", "NetApiBufferFree", "NetApiBufferSize", "NetApiBufferReallocate",
    "LsaFreeMemory", "GetHGlobalFromStream", "GetHGlobalFromILockBytes", "FDICreate", "FDIIsCabinet",
    "FDIDestroy", "NdrDllRegisterProxy", "NdrDllUnregisterProxy",
    # Round 19 (#2028): what frees, closes or destroys a block, handle or
    # object of OTW's takes it whole, and one above 4 GiB is none of OTW's
    # (its low half's is left alone): IP Helper's tables, DNSAPI's
    # records, the HINTERNETs of WinHTTP and WININET (winhttp_requests/,
    # winhttp.rs, inet.rs), WinHTTP's proxy result, a socket's copy's out
    # (winsock/file_handle.rs), the Credential Manager's buffers, CryptoAPI's
    # and BCRYPT's handles (cryptapi.rs), D3D11CreateDevice's adapter, GDI+'s
    # objects and GdipAlloc's blocks, Uniscribe's caches and analyses,
    # WM_NEXTMENU's and WM_NCCREATE's structures (user/mdi_keys.rs,
    # user/defwndproc.rs) (High tests in their high_tests.rs).
    "FreeMibTable", "DnsFree", "DnsRecordListFree", "WinHttpFreeProxyResult", "WinHttpCloseHandle",
    "WinHttpReceiveResponse", "WinHttpSetStatusCallback", "WinHttpSetTimeouts", "WinHttpResetAutoProxy",
    "WinHttpWebSocketCompleteUpgrade", "InternetCloseHandle", "InternetErrorDlg", "HttpEndRequestA",
    "HttpEndRequestW", "CredFree", "CryptReleaseContext", "CryptDestroyKey", "CryptDestroyHash",
    "BCryptDestroyHash", "BCryptCloseAlgorithmProvider", "BCryptDestroyKey", "BCryptDestroySecret",
    "D3D11CreateDevice", "D3D11CreateDeviceAndSwapChain", "GdipFree", "GdipDeleteBrush", "GdipDeleteMatrix",
    "GdipDisposeImage", "GdipDisposeImageAttributes", "ScriptFreeCache", "ScriptStringFree", "DefFrameProcA",
    # What VS Code's processes imported and OTW lacked (#2197).
    "VirtualLock", "VirtualUnlock", "K32QueryWorkingSetEx", "QueryWorkingSetEx", "GetProcessIoCounters",
    "PowerCreateRequest", "PowerRegisterSuspendResumeNotification", "HeapWalk", "LdrLockLoaderLock",
    "GetCurrencyFormatEx", "GetCurrencyFormatW", "GetCurrencyFormatA", "GetPackagePathByFullName",
    "GetPackagesByPackageFamily", "CreateRemoteThreadEx", "WSASetServiceW", "WSASetServiceA",
    "CertCompareCertificateName", "CertGetIntendedKeyUsage", "CryptVerifyCertificateSignatureEx",
    "midiInOpen", "midiOutOpen", "midiInGetDevCapsW", "midiOutGetDevCapsW", "midiInPrepareHeader",
    "midiInUnprepareHeader", "midiInAddBuffer", "midiOutLongMsg",
    # What a run of the conformance tests found missing (#2229).
    "StrChrA", "StrChrIA", "StrRChrA", "StrRChrIA", "StrRChrIW", "StrStrA", "StrRStrIA", "StrRStrIW",
    "StrChrNW", "StrChrNIW", "StrPBrkA", "StrPBrkW", "RtlImageNtHeader", "RtlImageDirectoryEntryToData",
    "InternalGetWindowText", "GetWindowInfo", "GetBrushOrgEx", "_hwrite", "_makepath", "_wmakepath",
    "_memicmp",
    # Round 20 (#2028): the built-in controls' procedures, followed into
    # `builtin_proc` (the scroll bar's SBM_GETRANGE, the progress bar's
    # PBM_GETRANGE, the combo box's CB_GETDROPPEDCONTROLRECT, the rich
    # edit's EM_STREAMIN, DefMDIChildProc's WINDOWPOS, controls/
    # range_high_tests.rs), the common controls' (the list view's drag
    # images, the RECT it hands its header and its header's notifications,
    # the property sheet's titles and PSM_ISDIALOGMESSAGE, the STYLESTRUCTs,
    # the task dialog's and SysLink's structures), DestroyPropertySheetPage
    # and the HIMAGELISTs (comctl32/tests/lparam_high.rs).
    "DefWindowProcA", "DefMDIChildProcA", "DefDlgProcA", "OTW_ButtonProc", "OTW_EditProc",
    "OTW_StaticProc", "OTW_ListBoxProc", "OTW_ComboBoxProc", "OTW_ScrollBarProc", "OTW_MDIClientProc",
    "OTW_MenuProc", "OTW_ColorPanelProc", "OTW_RichEditProc", "OTW_ConsoleProc", "OTW_OleClipboardProc",
    "OTW_TaskDialogProc", "OTW_PropSheetProc", "OTW_ListViewProc", "OTW_LabelEditProc", "OTW_DateTimeProc",
    "OTW_UpDownProc", "OTW_TrackbarProc", "OTW_SysLinkProc", "DestroyPropertySheetPage", "ImageList_Destroy",
    "ImageList_GetImageCount", "ImageList_SetImageCount", "ImageList_Remove", "ImageList_GetIconSize",
    "ImageList_SetIconSize", "ImageList_GetBkColor", "ImageList_SetBkColor", "ImageList_Add",
    "ImageList_AddMasked", "ImageList_Replace", "ImageList_ReplaceIcon", "ImageList_GetIcon",
    "ImageList_Duplicate", "ImageList_Copy", "ImageList_Merge", "ImageList_SetOverlayImage",
    "ImageList_GetImageInfo", "ImageList_Draw", "ImageList_DrawEx",
    # Round 21 (#2028): the C runtime's outs, buffers, va_lists and
    # structures (#2247: ucrt/, console/conio.rs; a FILE, a locale or a
    # search above 4 GiB is none of the runtime's), GDI+'s second and
    # later objects (#2225: an image, a brush, a pen, a path, a matrix, a
    # region, a font or a format above 4 GiB is none of OTW's), and
    # OpenGL's, WGL's and GLU's arrays, pixels, strings, lists and outs
    # (#2226: a context or a quadric above 4 GiB is none of OTW's) (High
    # tests in ucrt/high_round21_tests.rs, nt/vectored_high_tests.rs,
    # gdiplus/high_round21_tests.rs and opengl/tests_high.rs).
    "_cputs", "_cputws", "_i64toa", "_ui64toa", "_ltoa_s", "_i64tow_s", "_ltow_s", "_itow_s", "_itoa_s",
    "_ultow_s", "_ui64tow_s", "frexp", "modf", "modff", "_wsetlocale", "_wcreate_locale",
    "_get_current_locale", "_free_locale", "_wsopen_dispatch", "_sopen_dispatch", "_chdir", "_wchdir",
    "_wgetcwd", "_wgetdcwd", "_fullpath", "_wfullpath", "_splitpath_s", "_wsplitpath_s", "_makepath_s",
    "_mktemp_s", "_wmktemp_s", "fclose", "fgets", "_get_stream_buffer_pointers", "__stdio_common_vsscanf",
    "__stdio_common_vswscanf", "__stdio_common_vfscanf", "__stdio_common_vfwscanf", "fgetws", "_mktemp",
    "_wmktemp", "_pclose",
    "GdipSetLineTransform", "GdipSetTextureTransform", "GdipSetPathGradientTransform", "GdipGetLineTransform",
    "GdipGetTextureTransform", "GdipGetPathGradientTransform", "GdipMultiplyLineTransform",
    "GdipMultiplyTextureTransform", "GdipMultiplyPathGradientTransform", "GdipCreateTexture",
    "GdipCreateTexture2", "GdipCreateTexture2I", "GdipCreateTextureIA", "GdipCreateTextureIAI",
    "GdipCreatePathGradient", "GdipCreatePathGradientI", "GdipCreatePathGradientFromPath", "GdipDrawPath",
    "GdipFillPath", "GdipFillRegion", "GdipDrawString", "GdipMeasureCharacterRanges", "GdipGetFontHeight",
    "GdipGetFontHeightGivenDPI", "GdipSetWorldTransform", "GdipGetWorldTransform",
    "GdipMultiplyWorldTransform", "GdipSetClipRegion", "GdipSetClipPath", "GdipSetClipGraphics", "GdipGetClip",
    "GdipCreateBitmapFromGraphics", "GdipCreateHBITMAPFromBitmap", "GdipCreateHICONFromBitmap",
    "GdipCloneImage", "GdipCloneBitmapArea", "GdipCloneBitmapAreaI", "GdipImageForceValidation",
    "GdipGetImageDimension", "GdipGetImageBounds", "GdipBitmapSetResolution", "GdipGetImagePalette",
    "GdipSetImagePalette", "GdipGetPropertyIdList", "GdipGetPropertySize", "GdipGetPropertyItemSize",
    "GdipGetPropertyItem", "GdipGetAllPropertyItems", "GdipRemovePropertyItem", "GdipSetPropertyItem",
    "GdipImageGetFrameDimensionsList", "GdipImageGetFrameCount", "GdipImageSelectActiveFrame",
    "GdipImageRotateFlip", "GdipGetImageThumbnail", "GdipBitmapGetPixel", "GdipBitmapSetPixel",
    "GdipBitmapLockBits", "GdipBitmapUnlockBits", "GdipSaveImageToFile", "GdipSaveImageToStream",
    "GdipSaveAdd", "GdipSaveAddImage", "GdipGetMetafileHeaderFromMetafile",
    "GdipSetMetafileDownLevelRasterizationLimit", "GdipGetMetafileDownLevelRasterizationLimit",
    "GdipGetImageGraphicsContext", "GdipCloneImageAttributes", "GdipDrawImageRectRect",
    "GdipDrawImageRectRectI", "GdipDrawImagePointsRect", "GdipDrawImagePointsRectI", "GdipMultiplyMatrix",
    "GdipIsMatrixEqual", "GdipAddPathPath", "GdipAddPathString", "GdipAddPathStringI", "GdipFlattenPath",
    "GdipWidenPath", "GdipTransformPath", "GdipGetPathWorldBounds", "GdipGetPathWorldBoundsI",
    "GdipIsOutlineVisiblePathPoint", "GdipIsOutlineVisiblePathPointI", "GdipSetPenBrushFill",
    "GdipSetPenTransform", "GdipGetPenTransform", "GdipMultiplyPenTransform", "GdipSetPenCustomStartCap",
    "GdipSetPenCustomEndCap", "GdipCreateCustomLineCap", "GdipCreateRegionPath", "GdipCombineRegionPath",
    "GdipCombineRegionRegion", "GdipTransformRegion", "GdipGetRegionHRgn", "GdipIsEqualRegion",
    "GdipGetRegionScansCount", "GdipGetRegionScans", "GdipGetRegionScansI",
    "glGetIntegerv", "glGetFloatv", "glGetDoublev", "glGetBooleanv", "glGenTextures", "glDeleteTextures",
    "glCallLists", "glVertexPointer", "glColorPointer", "glTexCoordPointer", "glEdgeFlagPointer",
    "glGetPointerv", "glGetMapdv", "glGetMapfv", "glGetMapiv", "glGetPolygonStipple", "glGetClipPlane",
    "glNormalPointer", "glInterleavedArrays", "glRenderMode", "glGetTexLevelParameteriv",
    "glGetTexLevelParameterfv", "glGetPixelMapfv", "glGetPixelMapuiv", "glGetPixelMapusv", "glSelectBuffer",
    "glFeedbackBuffer", "glLoadMatrixf", "glLoadMatrixd", "glMultMatrixf", "glMultMatrixd",
    "glTexParameteriv", "glTexParameterfv", "glTexEnviv", "glTexEnvfv", "glTexImage2D", "glTexImage1D",
    "glTexSubImage2D", "glTexSubImage1D", "glFogfv", "glFogiv", "glTexGeniv", "glTexGenfv", "glTexGendv",
    "glPolygonStipple", "glMap1d", "glMap1f", "glMap2d", "glMap2f", "glPixelMapfv", "glPixelMapuiv",
    "glPixelMapusv", "glLightfv", "glLightiv", "glMaterialfv", "glMaterialiv", "glLightModelfv",
    "glLightModeliv", "glDrawElements", "glDrawRangeElements", "glDrawPixels", "glBitmap", "glEdgeFlagv",
    "glClipPlane", "glReadPixels", "glGetTexImage",
    "ChoosePixelFormat", "wglChoosePixelFormat", "DescribePixelFormat", "wglDescribePixelFormat",
    "wglCreateContextAttribsARB", "wglChoosePixelFormatARB", "wglGetPixelFormatAttribivARB",
    "wglGetPixelFormatAttribfvARB", "wglDeleteContext", "wglMakeCurrent", "wglShareLists",
    "wglGetProcAddress", "gluPickMatrix", "gluBuild2DMipmaps", "gluBuild1DMipmaps", "gluDeleteQuadric",
    "gluQuadricNormals", "gluQuadricTexture", "gluQuadricDrawStyle", "gluQuadricOrientation", "gluSphere",
    "gluCylinder", "gluDisk", "gluPartialDisk", "gluProject", "gluUnProject",
    "glGenBuffers", "glDeleteBuffers", "glBufferData", "glBufferSubData", "glGetBufferSubData",
    "glGetBufferParameteriv", "glGenVertexArrays", "glDeleteVertexArrays", "glVertexAttribPointer",
    "glVertexAttribIPointer", "glGetVertexAttribiv", "glGetVertexAttribfv", "glGetVertexAttribPointerv",
    "glShaderSource", "glBindAttribLocation", "glBindFragDataLocation", "glGetShaderiv", "glGetProgramiv",
    "glGetObjectParameterivARB", "glGetObjectParameterfvARB", "glGetShaderInfoLog", "glGetProgramInfoLog",
    "glGetInfoLogARB", "glGetShaderSource", "glGetAttachedShaders", "glGetAttribLocation",
    "glGetUniformLocation", "glGetFragDataLocation", "glGetUniformBlockIndex", "glGetActiveUniform",
    "glGetActiveAttrib", "glGetActiveUniformBlockiv", "glGetActiveUniformBlockName", "glGetUniformfv",
    "glGetUniformiv", "glGetUniformuiv", "glDrawElementsInstanced", "glDrawElementsBaseVertex",
    "glDrawElementsInstancedBaseVertex", "glDrawRangeElementsBaseVertex", "glMultiDrawArrays",
    "glMultiDrawElements", "glGenFramebuffers", "glGenRenderbuffers", "glDeleteFramebuffers",
    "glDeleteRenderbuffers", "glGetRenderbufferParameteriv", "glGetFramebufferAttachmentParameteriv",
    "glDrawBuffers", "glFogCoordfv", "glFogCoorddv", "glTexParameterIiv", "glTexParameterIuiv",
    "glGetTexParameterIiv", "glGetTexParameterIuiv", "glClearBufferfv", "glClearBufferiv",
    "glClearBufferuiv", "glClearBufferfi", "glGetIntegeri_v", "glGetBooleani_v", "glGetInteger64v",
    "glGetSynciv", "glGenQueries", "glGenSamplers", "glDeleteQueries", "glDeleteSamplers",
    "glSamplerParameteriv", "glSamplerParameterfv", "glGetSamplerParameteriv", "glGetSamplerParameterfv",
    "glGetQueryiv", "glGetQueryObjectiv", "glGetQueryObjectuiv", "glGetQueryObjecti64v",
    "glGetQueryObjectui64v", "glTexImage3D", "glTexSubImage3D", "glCompressedTexImage2D",
    "glCompressedTexImage3D", "glCompressedTexImage1D", "glCompressedTexSubImage2D",
    "glCompressedTexSubImage1D", "glCompressedTexSubImage3D", "glGetCompressedTexImage",
    "glGetCompressedTexImageARB", "glGetMultisamplefv", "glGetBufferPointerv",
    "glLoadTransposeMatrixf", "glLoadTransposeMatrixd", "glMultTransposeMatrixf",
    "glMultTransposeMatrixd", "glSecondaryColorPointer", "glFogCoordPointer",
    # What a run of the conformance tests found missing in KERNEL32 (#2260).
    "_hread", "EnumDateFormatsExEx", "QueryIdleProcessorCycleTime", "QueryIdleProcessorCycleTimeEx",
    "ReplaceFileA", "SetLocaleInfoA", "SetLocaleInfoW", "FindActCtxSectionGuid", "DeleteVolumeMountPointA",
    "GetThreadSelectorEntry",
    # NTDLL: the poll of \Device\Afd and its cancelling (#2289).
    "NtDeviceIoControlFile", "NtCancelIoFileEx",
    # The C runtime functions the conformance tests of msvcrt and ucrtbase
    # found missing (#2256, #2257).
    "_mbslen", "_mbsnextc", "_mbsninc", "_mbsbtype", "_ismbslead", "_ismbstrail", "_mbsrev", "_mbsspn",
    "_mbsspnp", "_mbccpy", "_mbclen", "_memicmp_l", "_strnicmp_l", "_strncoll", "_strnicoll", "_wcsncoll",
    "_wcsnicoll", "wcstok", "_ecvt", "_fcvt", "_atodbl", "__control87_2", "_strdate", "_strtime",
    "_wstrdate", "_wstrtime", "_gmtime32", "_localtime32", "_mkgmtime32", "_mktime32", "_ctime32",
    "_tempnam", "tmpnam", "_searchenv", "_splitpath", "_wsplitpath", "_creat", "_getw", "_beginthread",
    # What user32's and gdi32's conformance tests found missing (#2261).
    "CreatePolyPolygonRgn", "LineDDA", "GetBoundsRect", "SetBoundsRect", "FixBrushOrgEx", "ResetDCA",
    "ExtEscape", "GdiGetCharDimensions", "GetFontUnicodeRanges", "CreateFontIndirectExA",
    "CreateFontIndirectExW", "GetLogColorSpaceA", "GetLogColorSpaceW", "CreateColorSpaceA",
    "CreateColorSpaceW", "EnumICMProfilesA", "EnumICMProfilesW", "SetICMProfileA", "SetICMProfileW",
    "GetDeviceGammaRamp", "SetDeviceGammaRamp", "D3DKMTOpenAdapterFromGdiDisplayName",
    "D3DKMTCloseAdapter", "SetSysColors", "PackDDElParam", "FreeDDElParam", "DdeCmpStringHandles",
    "BroadcastSystemMessageA", "BroadcastSystemMessageW", "BroadcastSystemMessageExA",
    "BroadcastSystemMessageExW", "EnumWindowStationsA", "EnumWindowStationsW", "EnumDesktopsA",
    "EnumDesktopsW", "MonitorFromRect",
    # AUTHZ's access checks (#2210).
    "AuthzInitializeResourceManager", "AuthzInitializeContextFromToken", "AuthzInitializeContextFromSid",
    "AuthzAccessCheck", "AuthzFreeContext", "AuthzFreeResourceManager",
    # NtQueryEvent, NtQueryDirectoryObject and NtAccessCheck (#2210).
    "NtQueryEvent", "NtQueryDirectoryObject", "NtAccessCheck",
    # The console driver's device: a console host's requests (#2307;
    # NtDeviceIoControlFile is above).
    "DeviceIoControl",
    # The functions programs look up by name and the handle functions on a
    # window station's handle (#2261's second round, #2338).
    "GetCurrentInputMessageSource", "GetMouseMovePointsEx", "LoadKeyboardLayoutEx",
    "GetProcessDpiAwarenessInternal", "GetDpiForMonitorInternal",
    "LogicalToPhysicalPointForPerMonitorDPI", "PhysicalToLogicalPointForPerMonitorDPI",
    "SetupDiGetDevicePropertyW",
    # The message libuv formats into a heap block's field (#2302).
    "FormatMessageA", "FormatMessageW",
    # Locale names and identifiers (#2298).
    "LocaleNameToLCID", "RtlLcidToLocaleName", "RtlLocaleNameToLcid",
    # NtOpenDirectoryObject (#2334).
    "NtOpenDirectoryObject",
    # Handlers given the call's whole argument list, which took an element
    # of it as an address (#2375): the path names (Node's realpath),
    # SystemParametersInfo's pvParam, SHGetFileInfo's path and SHFILEINFO,
    # ExtCreatePen's LOGBRUSH and entries, the dialog directory lists'
    # buffers, FDICopy's names. And the functions a VS Code start is given
    # pointers above 4 GiB in that were read and found whole.
    "GetLongPathNameW", "GetLongPathNameA", "GetShortPathNameW", "GetShortPathNameA",
    "SystemParametersInfoA",
    "SHGetFileInfoW", "SHGetFileInfoA", "SHGetFileInfo", "ExtCreatePen",
    "DlgDirListA", "DlgDirListW", "DlgDirListComboBoxA", "DlgDirListComboBoxW",
    "DlgDirSelectExA", "DlgDirSelectExW", "DlgDirSelectComboBoxExA", "DlgDirSelectComboBoxExW",
    "FDICopy",
    "VirtualAlloc2", "GetFileAttributesW", "CreateDirectoryW", "CreateDirectoryA",
    "FindFirstFileExW", "LoadLibraryExW", "MoveFileW", "MoveFileExW", "SetCurrentDirectoryW", "DeleteFileW",
    "RtlCaptureStackBackTrace", "ProcessPrng", "CoCreateInstance", "RegisterDragDrop", "EventSetInformation",
    "SetWindowTextW", "CreateWindowExW", "SetWindowPos", "IsValidSid", "RegNotifyChangeKeyValue",
    "DeleteProcThreadAttributeList", "DeleteCriticalSection",
    # The C runtimes' C++ run-time functions (#2327).
    "__RTtypeid", "__RTCastToVoid", "__RTDynamicCast", "__unDName", "__unDNameEx", "__std_type_info_name",
    "__std_type_info_compare", "__std_type_info_hash", "__std_type_info_destroy_list",
    # The counted multibyte copies and the bounded fills (#2328).
    "_mbsncpy_s", "_mbsnbcpy_s", "_mbsnlen", "_mbscmp_l", "_mbsnextc_l", "_mbccpy_s", "_strnset_s", "_strset_s",
    "_wcsnset_s", "_wcsset_s", "_atof_l", "__STRINGTOLD",
    # (#2329.)
    "_mbscspn", "_mbspbrk", "strtok",
    # KERNELBASE's views in any process: the base, offset and size (#2349).
    "MapViewOfFile3", "MapViewOfFile3FromApp", "MapViewOfFileNuma2", "MapViewOfFile2",
    # A view's base, offset, size and extended parameters (#2406).
    "NtMapViewOfSectionEx", "ZwMapViewOfSectionEx",
    # The address of the view to unmap (#2421).
    "NtUnmapViewOfSectionEx", "ZwUnmapViewOfSectionEx",
    # SHLWAPI's URL functions, A and to a block (#2455).
    "UrlCanonicalizeA", "UrlEscapeA", "UrlUnescapeA", "UrlCombineA", "UrlGetPartA",
    "PathCreateFromUrlAlloc",
    # WS2_32's rarer calls (#2265).
    "WSAAccept", "WSAConnectByNameA", "WSAAsyncGetServByName", "WSAAsyncGetServByPort", "WSAProviderConfigChange",
    "WSASendDisconnect", "WSARecvDisconnect", "WSAEnumNameSpaceProvidersA", "WSAEnumNameSpaceProvidersW",
    # A program's package: the length and the buffer (#2738).
    "GetCurrentPackageFullName", "GetCurrentApplicationUserModelId", "GetCurrentPackagePath2", "GetCurrentPackageInfo2",
    "GetCurrentPackageInfo3", "GetPackageFullNameFromToken", "GetPackageFamilyNameFromToken",
    "GetApplicationUserModelIdFromToken",
}

# Where they are answered (the 32-bit subsystem's Win32 layer, USER32's
# controls, menus and UxTheme, the common dialogs, and the network leaf's
# WinSock, WININET and IP Helper).
ROOTS = ["crates/otw-win32-core/src/win32", "crates/otw-win32-console/src/win32",
         "crates/otw-win32-controls/src/win32", "crates/otw-win32-crt/src/win32",
         "crates/otw-win32-dialogs/src/win32",
         "crates/otw-win32-net/src/win32/winsock",
         "crates/otw-win32-net/src/win32/winsock.rs", "crates/otw-win32-net/src/win32/ws2.rs",
         "crates/otw-win32-net/src/win32/nt6/inet.rs", "crates/otw-win32-net/src/win32/nt6/iphlp.rs"]

# What a 64-bit program's call never reaches (#2028), which `--all` counts
# apart. Whole files only a 32-bit program's calls get to:
WIN32 = "crates/otw-win32-core/src/win32/"
CRT_WIN32 = "crates/otw-win32-crt/src/win32/"
X86_FILES = {
    CRT_WIN32 + "msvcrt.rs": "32-bit MSVCRT (a 64-bit program's is msvcrt64.rs, x64::dispatch)",
    CRT_WIN32 + "msvcrt20/mod.rs": "MSVCRT20, which 64-bit Windows does not have",
    CRT_WIN32 + "msvcrt20/clib.rs": "MSVCRT20's C library (msvcrt20/mod.rs)",
    CRT_WIN32 + "ucrt/x86.rs": "the UCRT through the 32-bit stack (a 64-bit program's is ucrt::call)",
    WIN32 + "seh32.rs": "a 32-bit process's exception calls (a 64-bit one's are seh64's)",
    CRT_WIN32 + "cxx.rs": "a 32-bit process's C++ exceptions and __except (a 64-bit one's are seh64's)",
    CRT_WIN32 + "ucrt/intrinsics.rs": "the x86 code generator's helpers, through the 32-bit stack",
    WIN32 + "x86.rs": "the 64-bit modules' code for 32-bit callers",
}
# Arms past the 64-bit call's return in a function both reach.
X86_ARMS = {
    (WIN32 + "context.rs", "SetHandleInformation"): "call_subsystem after x64::call",
    (WIN32 + "context.rs", "GetHandleInformation"): "call_subsystem after x64::call",
    (WIN32 + "context.rs", "PeekNamedPipe"): "call_subsystem after x64::call",
}
# Cuts a 64-bit program reaches that stay, with why (#2246): --all names
# each with its reason, and one that is no cut any more has to go from
# here.
KEPT_CUT = {
    ("crates/otw-win32-crypto/src/win32/crypt32_private.rs", "I_CryptInstallOssGlobal"):
        "CRYPT32's OSS functions keep the control table as 32 bits and work only through the program's own MSOSS DLL",
}
# The modules x64::dispatch asks, with the call's whole arguments, before
# the 32-bit tables (`dispatch_forwarded`): a name their `arg_count`
# knows is answered there, so the 32-bit tables' arm for it is a 32-bit
# program's only. `arg_count`s they ask in turn are followed.
FIRST64 = [WIN32 + "nt.rs", WIN32 + "nt6/mod.rs", WIN32 + "seh64.rs"]
# What x64::dispatch asks before those, which they do not shadow: the
# sandbox, the C runtimes, the leaves (every other otw-win32 crate), the
# console, the processes and the pipes.
EARLIER64 = [WIN32 + p for p in ("sandbox", "mscoree", "dlls/", "procs/", "ipc")]
# And x64.rs's own 64-bit forms (`x64_function`'s arms with no guard).
X64_OWN = (WIN32 + "x64.rs", "x64_function")

# (`a[N] as u32`: a whole argument list `a` cut where it is used, as
# D3D11's QueryInterface cut its IID and out, #2028.)
CUT = r"(?:\bp\(\d+\)|\bargs\[\w+(?:\s*[-+]\s*\w+)?\]|\barg\(\d+\)\s+as\s+u32|\ba\[\d+\]\s+as\s+u32)"
# A cut argument as the address of a memory access or of a string helper;
# `{cut}` is a cut argument, or a local bound to one in the arm (#2020).
TEMPLATES = [
    (r"memory\.(?:read|write|fill)_(?:u8|u16|u32|u64|ptr|bytes)\(\s*{cut}\s*[,)+]"),
    (r"memory\.(?:compare_exchange_u32|update_u32|read_bytes_unlocked|unmap)\(\s*{cut}\s*[,)+]"),
    # A module unloaded by its handle: the one at a cut one's low half is
    # another (#2246; a look-up that finds the wrong one only answers).
    (r"\b(?:unload::free|modrefs::release)\(\s*ctx\s*,\s*memory\s*,\s*{cut}\s*[,)]"),
    # A table kept for later as 32 bits (CRYPT32's OSS globals, KEPT_CUT).
    (r"\bstate\(ctx\)\.\w+\.install\(\s*{cut}\s*\)"),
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

# A method's arm, also on (the object's kind, the name): `(_, "GetDesc")`,
# `(Kind::Adapter | Kind::Output, "GetParent")` (DXGI's, #2109).
ARM = re.compile(r'^(\s*)((?:"[A-Za-z0-9_]+"\s*\|\s*)*"[A-Za-z0-9_]+"'
                 r'|\((?:_|[A-Z][\w:]*(?:\(\w+\))?(?:\s*\|\s*[A-Z][\w:]*(?:\(\w+\))?)*)\s*,\s*(?:"[A-Za-z0-9_]+"\s*\|\s*)*"[A-Za-z0-9_]+"\s*\))'
                 r'\s*(?:if\b.*)?=>')
NAME = re.compile(r'"([A-Za-z0-9_]+)"')
# The first line of an arm's names that go on, and a line going on.
NAMES_ONLY = re.compile(r'^\s*"[A-Za-z0-9_]+"(?:\s*\|\s*"[A-Za-z0-9_]+")*\s*\|?\s*$')
NAMES_MORE = re.compile(r'^\s*\|?\s*"[A-Za-z0-9_]+"(?:\s*\|\s*"[A-Za-z0-9_]+")*\s*(?:\|\s*$|=>.*$|$)')


def indent(line):
    return len(line) - len(line.lstrip(" "))


def arms(lines):
    """(names, first line index, lines) for each match arm on names."""
    i = 0
    while i < len(lines):
        if '"' not in lines[i]:
            i += 1
            continue
        m = ARM.match(lines[i])
        # Names on more lines than one (`"A" | "B"\n | "C" => ..`, Round
        # 20): read as the line of their `=>`.
        last = i
        if not m and NAMES_ONLY.match(lines[i]):
            joined = lines[i]
            while last + 1 < len(lines) and NAMES_MORE.match(lines[last + 1]):
                last += 1
                joined += " " + lines[last].strip()
                if "=>" in lines[last]:
                    m = ARM.match(joined)
                    break
            if not m:
                last = i
        if not m:
            i += 1
            continue
        depth = len(m.group(1))
        names = NAME.findall(m.group(2))
        body = lines[i:last + 1]
        j = last + 1
        while j < len(lines):
            line = lines[j]
            stripped = line.strip()
            if stripped and (indent(line) < depth or (indent(line) == depth and not stripped.startswith("}"))):
                break
            body.append(line)
            j += 1
        yield names, i, body
        i = j if j > i + 1 else i + 1


# A cut argument, or one plus an offset (`p(1) + 4`, #2028).
CUT_WHOLE = re.compile(r"\s*" + CUT + r"(?:\s*\+\s*[\w.]+(?:\(\))?(?:\s*\*\s*[\w.]+)?)*\s*")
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
    for m in BRACKET.finditer(text, at):
        if m.group(0) in "([{":
            depth += 1
        else:
            depth -= 1
            if depth == 0:
                return m.start()
    return None


BRACKET = re.compile(r"[()\[\]{}]")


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


def top_end(text, stops):
    """The index of the first of `stops` in `text` outside brackets (or
    the text's length)."""
    depth = 0
    for i, c in enumerate(text):
        if c in "([{":
            depth += 1
        elif c in ")]}":
            if depth == 0:
                return i
            depth -= 1
        elif c in stops and depth == 0:
            return i
    return len(text)


def block_tail(inner):
    """A block's value: what follows its last statement."""
    at, depth = -1, 0
    for i, c in enumerate(inner):
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
        elif c == ";" and depth == 0:
            at = i
    return inner[at + 1:].strip()


def branch_values(value):
    """The values an expression can give (#2028): itself, or each branch's
    of an `if` / `match` (a block's tail, an arm's value), nested ones
    followed."""
    value = value.strip()
    if value.startswith("{") and closing(value, 0) == len(value) - 1:
        return branch_values(block_tail(value[1:-1]))
    if not re.match(r"(?:if|match)\b", value):
        return [value]
    is_match = value.startswith("match")
    out, i = [], 0
    while i < len(value):
        if value[i] in "([":
            end = closing(value, i)
            i = (end if end is not None else len(value)) + 1
            continue
        if value[i] != "{":
            i += 1
            continue
        end = closing(value, i)
        if end is None:
            break
        inner = value[i + 1:end]
        if not is_match:
            out += branch_values(block_tail(inner))
        else:
            j = 0
            while True:
                arrow = inner.find("=>", j)
                if arrow < 0:
                    break
                rest = inner[arrow + 2:]
                body = rest.lstrip()
                skip = len(rest) - len(body)
                if body.startswith("{"):
                    stop = closing(body, 0)
                    stop = len(body) - 1 if stop is None else stop
                    out += branch_values(body[:stop + 1])
                    j = arrow + 2 + skip + stop + 1
                else:
                    stop = top_end(body, ",")
                    out += branch_values(body[:stop])
                    j = arrow + 2 + skip + stop + 1
        i = end + 1
    return out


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
        if m.group(1) == "let" and re.match(r"(?:if|match)\b", rest_s):
            # A local bound from an `if` / `match`: each branch's value,
            # a cut argument or a tuple holding some (#2028).
            cuts = set()
            for value in branch_values(rest_s[:top_end(rest_s, ";")]):
                cuts |= {None} if is_cut(value) else literal_cuts(value) if value[:1] == "(" else set()
            bound = pattern_names(m.group(2))
            names |= {name for i, name in bound.items() if (i in cuts if i is not None else None in cuts)}
            continue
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


# A helper's `fn` and a call of one (not a method's: `x.f(`).
FN = re.compile(r"\bfn\s+([a-z_]\w*)\s*(?:<[^>{;]*>)?\s*\(")
CALL = re.compile(r"(?<![\w.])((?:[a-z_]\w*::)*)([a-z_]\w*)\s*\(")
# In a helper's body, its parameter widened for an `_at` function is an
# address too (`write_struct_at(memory, &L, u64::from(at), ..)`), also
# after the context (`give_at(ctx, memory, u64::from(out), va)`, #2109).
WIDENED = [r"\b\w+_at\(\s*(?:ctx\s*,\s*)?memory\s*,[^;]*?\bu64::from\(\s*{cut}\s*\)",
           r"\b\w+_at\(\s*(?:ctx\s*,\s*)?memory\s*,[^;]*?\b{cut}\s+as\s+u64\b",
           r"\bmemory\.\w+_at\(\s*(?:u64::from\(\s*{cut}\s*\)|{cut}\s+as\s+u64\b)"]
# What a helper's body is read with: the templates but the dispatch's
# (whose `restore(ctx, ..)` is another function's name in a helper).
HELPER_TEMPLATES = [t for t in TEMPLATES if "dispatch_and_finish" not in t] + WIDENED


def strip_comments(text):
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


# ── The sources as the rules read them (#2246) ───────────────────────────
#
# A pointer is cut under many names: `args[N]`, a closure of any name over
# the narrow slice (`let arg = |i: usize| args.get(i).copied()..`), a whole
# argument cut where it is used (`w(1) as u32`), or kept in a local and cut
# later. `normal` writes each of them `args[N]`, line for line, and a whole
# one `whole(N)`, so that the rules know one form.

LEXEME = re.compile(r'//[^\n]*|/\*.*?\*/|\bb?r(#*)".*?"\1|"(?:[^"\\]|\\.)*"|\'(?:[^\'\\\n]|\\[^\n]{1,8}?)\'', re.S)


PLAIN = str.maketrans(dict.fromkeys("()[]{}/;,", "_"))


def clean(text):
    """`text` without comments, and with no bracket, comma, semicolon or
    slash left in a string or a character; every line stays."""
    def lexeme(m):
        t = m.group(0)
        if t[0] == "/":
            return "\n" * t.count("\n")
        if t[0] == "'":
            return "' '" if len(t) == 3 else t
        return t.translate(PLAIN)
    text = LEXEME.sub(lexeme, text)
    # Its tests' own helpers are no program's.
    tests = TEST_MODULE.search(text)
    return text if tests is None else text[:tests.start()] + "\n" * text.count("\n", tests.start())


BRACE = re.compile(r"[{}]")


def blocks(text):
    """{an opening brace's index: its closing one's}."""
    pairs, open_at = {}, []
    for m in BRACE.finditer(text):
        at = m.start()
        if text[at] == "{":
            open_at.append(at)
        elif open_at:
            pairs[open_at.pop()] = at
    return pairs


@functools.cache
def compiled(pattern):
    """`re.compile`, which forgets all it has compiled at 512."""
    return re.compile(pattern)


@functools.cache
def functions(text):
    """[(name, its parameters, where its body starts, where it ends)] of
    each function in `text`, one inside another too."""
    return list(find_functions(text))


def find_functions(text):
    pairs = blocks(text)
    for m in FN.finditer(text):
        end = closing(text, m.end() - 1)
        if end is None:
            continue
        brace = text.find("{", end)
        if brace in pairs and ";" not in text[end:brace]:
            yield m.group(1), text[m.end():end], brace + 1, pairs[brace]


def block_end(text, at, limit):
    """Where the block `at` is in ends."""
    depth = 0
    for m in BRACKET.finditer(text, at, limit):
        if m.group(0) in "([{":
            depth += 1
        elif depth == 0:
            return m.start()
        else:
            depth -= 1
    return limit


NARROW_SLICE = re.compile(r"\b([a-z_]\w*)\s*:\s*&\s*(?:'\w+\s+)?\[\s*u32\s*\]")
WHOLE_SLICE = re.compile(r"\b([a-z_]\w*)\s*:\s*&\s*(?:'\w+\s+)?\[\s*u64\s*\]")
MEMORY_NAME = re.compile(r"\b([a-z]\w*)\s*:\s*&\s*(?:'\w+\s+)?(?:mut\s+)?dyn\s+(?:\w+::)*GuestMemory\w*")
CLOSURE = re.compile(r"\blet\s+([a-z_]\w*)\s*=\s*\|\s*([a-z_]\w*)\s*(?::\s*usize\s*)?\|\s*")
INDEX = r"\s*(\w+(?:\s*[-+]\s*\w+)?)\s*"
WHOLE_ARG = r"\b(?:[a-z_]\w*::)*whole_arg\(\s*ctx\s*,\s*&?\w+\s*," + INDEX + r"\)"
CUT_HERE = r"(\s+as\s+u32\b(?!\s+as\b))?"
WHOLE_USE = re.compile(WHOLE_ARG + CUT_HERE)
WHOLE_LIST = re.compile(r"\blet\s+([a-z_]\w*)\s*(?::[^=;]*)?=\s*(?:[a-z_]\w*::)*whole_args\(")
WHOLE_LOCAL = re.compile(r"\blet\s+([a-z_]\w*)\s*=\s*(?:" + WHOLE_ARG + r"|([a-z_]\w*)[(\[]" + INDEX + r"[)\]])\s*;")


MEMORY_TYPE = re.compile(r":\s*&\s*(?:'\w+\s+)?(?:mut\s+)?dyn\s+(?:\w+::)*GuestMemory")


def closure_kind(value, index, slices):
    """What a closure over the call's arguments gives: `cut`, `whole`, or
    None for anything else. `slices` is {name: whether its elements are
    whole} of the slices and closures known there."""
    value = re.sub(r"\s+", "", value)
    cut = value.endswith("asu32")
    if cut:
        value = value[:-len("asu32")]
    for name, whole in slices.items():
        if value in (f"{name}[{index}]", f"{name}({index})", f"{name}.get({index}).copied().unwrap_or(0)",
                     f"{name}.get({index}).copied().unwrap_or_default()"):
            return "whole" if whole and not cut else "cut"
    if re.search(r"\bwhole(?:_arg|_at)?\(", value) or ".slots" in value or ".wide(" in value:
        return "cut" if cut else "whole"
    return None


_normal = {}


def normal(text):
    """`text` cleaned, a cut argument written `args[N]` and a whole one
    `whole(N)` by whatever name the function has them, and its guest
    memory named `memory`."""
    if text in _normal:
        return _normal[text]
    out = clean(text)
    edits = []

    def write(pattern, start, end, whole):
        """Each use `pattern` finds (an index, or None for the first; ` as
        u32` after it, or None)."""
        for m in compiled(pattern + CUT_HERE).finditer(out, start, end):
            index = next((g for g in m.groups()[:-1] if g), "0")
            edits.append((m.start(), m.end(), f"whole({index})" if whole and not m.groups()[-1] else f"args[{index}]"))

    def element(name):
        """An element of the slice `name`, one with a default too."""
        return (r"(?<![\w.])" + name + r"(?:\s*\[" + INDEX + r"\]|\s*\.\s*(?:get\(" + INDEX + r"\)|first\(\))\s*\.\s*copied\(\)"
                r"\s*\.\s*unwrap_or(?:_default)?\(\s*0?\s*\))")

    # A file with none of these has nothing to rename.
    renames = any(word in out for word in ("u32]", "u64]", "whole_arg", ".slots")) or any(
        out[max(0, m.start() - 6):m.start()] != "memory" for m in MEMORY_TYPE.finditer(out))
    closures, lists, kept = (list(p.finditer(out)) if renames else [] for p in (CLOSURE, WHOLE_LIST, WHOLE_LOCAL))

    def within(found, start, end):
        return [m for m in found if start <= m.start() < end]

    for _, params, start, end in functions(out) if renames else ():
        slices = {m.group(1): False for m in NARROW_SLICE.finditer(params)}
        slices.update({m.group(1): True for m in WHOLE_SLICE.finditer(params)})
        for name, whole in list(slices.items()):
            if list(slices.values()).count(whole) == 1:
                write(element(name), start, end, whole)
        for m in within(closures, start, end):
            stop = m.end() + top_end(out[m.end():min(m.end() + 400, end)], ";")
            kind = closure_kind(out[m.end():stop], m.group(2), slices)
            if kind is not None:
                slices[m.group(1)] = kind == "whole"
                write(r"(?<![\w.:|])" + m.group(1) + r"\(" + INDEX + r"\)", stop, block_end(out, stop, end), kind == "whole")
        for m in within(lists, start, end):
            slices[m.group(1)] = True
            after = closing(out, m.end() - 1) or end
            write(element(m.group(1)), after, block_end(out, after + 1, end), True)
        for m in within(kept, start, end):
            # A whole argument kept in a local and cut later.
            if m.group(3) and not slices.get(m.group(3)):
                continue
            limit = block_end(out, m.end(), end)
            again = compiled(r"\blet\s+(?:mut\s+)?" + m.group(1) + r"\b").search(out, m.end(), limit)
            cuts = list(compiled(r"(?<![\w.])" + m.group(1) + r"\s+as\s+u32\b").finditer(out, m.end(), again.start() if again else limit))
            if not cuts or looks_first(out[m.end():limit], m.group(1)):
                continue
            for c in cuts:
                edits.append((c.start(), c.end(), f"args[{m.group(2) or m.group(4)}]"))
        for m in MEMORY_NAME.finditer(params):
            if m.group(1) != "memory":
                for c in compiled(r"(?<![\w.])" + m.group(1) + r"\b").finditer(out, start, end):
                    edits.append((c.start(), c.end(), "memory"))
    for m in WHOLE_USE.finditer(out):
        edits.append((m.start(), m.end(), f"args[{m.group(1)}]" if m.group(2) else f"whole({m.group(1)})"))
    parts, at = [], 0
    for start, end, new in sorted(edits):
        if start >= at:
            parts += [out[at:start], new, "\n" * out.count("\n", start, end)]
            at = end
    parts.append(out[at:])
    _normal[text] = "".join(parts)
    return _normal[text]


# What a template's `{cut}` finds: a cut argument or any name, which the
# rules compare with the cut ones they know.
ADDRESS = "(" + CUT + r"|\b[a-z_]\w*(?:\s+as\s+u32)?)"
# A template skipping arguments finds a statement's first alone: what
# follows the skip is looked for in the rest of the statement.
SKIP = re.compile(r"\[\^;\]\*\?|\.\*,")


def finders(templates):
    """[(words of which a call the template finds has one, what finds such
    a call, what finds the addresses in the rest of its statement, or None
    when the first has it)]."""
    out = []
    for template in templates:
        words = set(re.findall(r"[A-Za-z_]{3,}", re.sub(r"\\[a-zA-Z]|{cut}", " ", template)))
        words = sorted(words - {"memory", "ctx", "name", "from"})
        template = template.replace(r"memory\.", r"memory\s*\.\s*")
        skip = SKIP.search(template)
        if skip is None:
            out.append((words, re.compile(template.replace("{cut}", ADDRESS)), None))
        else:
            out.append((words, re.compile(template[:skip.start()] + r"(?=([^;]*))"),
                        re.compile(template[skip.end():].replace("{cut}", ADDRESS))))
    return out


def addresses_in(code, found):
    """(where the call starts, where the address ends, the address: a name,
    a cut argument, or None for what a template cuts itself) of each one
    in `code` the finders `found` see."""
    for words, call, rest in found:
        if not any(word in code for word in words):
            continue
        for m in call.finditer(code):
            if rest is None:
                yield m.start(), m.end(1), m.group(1)
            else:
                for t in rest.finditer(code, m.start(1), m.end(1)):
                    yield m.start(), t.end(), t.group(1)


FINDERS = finders(TEMPLATES + WIDENED)
HELPER_FINDERS = finders(HELPER_TEMPLATES)
GUEST = re.compile(r"\s*(?:&\s*(?:mut\s+)?\*?)?(?:[a-z_]\w*\.)*(?:memory|m|mem)\s*")


def guest_calls(code, known):
    """(where it starts, where it ends, the callee, its arguments, where
    guest memory is among them) of each call in `code` of a free function
    `known` that is given guest memory."""
    for m in CALL.finditer(code):
        if m.group(2) not in known:
            continue
        end = closing(code, m.end() - 1)
        if end is None or code.find("m", m.end(), end) < 0:
            continue
        args = split_top(code[m.end():end])
        memories = [i for i, arg in enumerate(args) if GUEST.fullmatch(arg)]
        if memories:
            yield m.start(), end, Callee(m.group(2), m.group(1)), args, memories


class Callee(str):
    """A called function's name, with the path it is called by
    (`crate::win32::dirwatch::`, `super::`, none)."""

    def __new__(cls, name, path=""):
        self = super().__new__(cls, name)
        self.path = path
        return self


USE = re.compile(r"\buse\s+([^;]+);")


def used_names(tree, module=""):
    """(a name a `use` brings, the module it is from) for its tree
    (`super::{keys, native::{open_key as open}}`)."""
    for part in split_top(tree):
        part = part.strip()
        brace = part.find("{")
        if brace >= 0:
            path = part[:brace].rstrip(": ").split("::")
            yield from used_names(part[brace + 1:part.rfind("}")], path[-1].strip() or module)
            continue
        path, _, new = part.partition(" as ")
        path = [p.strip() for p in path.split("::")]
        yield new.strip() or path[-1], path[-2] if len(path) > 1 else module


# A file's own free functions (a method is indented).
FREE_FN = re.compile(r"^(?:pub(?:\([\w: ]+\))?\s+)?fn\s+([a-z_]\w*)", re.M)


class Source:
    """A file: its code (`normal`), its functions, from which module its
    other names are, and the lines marked VALUES."""

    def __init__(self, path, text):
        self.path, self.code = path, normal(text)
        self.defined = set(FREE_FN.findall(self.code))
        self.marked = {i for i, line in enumerate(text.splitlines()) if VALUES in line} if VALUES in text else set()
        self._used = None

    def body(self, start, end):
        """A function's code, what is marked in it left out: a line's
        words that are no address made none."""
        code = self.code[start:end]
        if not self.marked:
            return code
        first, lines = self.code.count("\n", 0, start), code.split("\n")
        for i in self.marked.intersection(range(first, first + len(lines))):
            lines[i - first] = re.sub(r"\w", "_", lines[i - first])
        return "\n".join(lines)

    def module_of(self, name):
        if self._used is None:
            self._used = dict(pair for m in USE.finditer(self.code) for pair in used_names(m.group(1)))
        return self._used.get(name)


def module_name(path):
    """`a/b/c.rs` is the module `c`, `a/b/mod.rs` the module `b`."""
    parts = path.replace(os.sep, "/").split("/")
    base = parts[-1][:-3] if parts[-1].endswith(".rs") else parts[-1]
    return parts[-2] if base in ("mod", "lib") and len(parts) > 1 else base


def parent_module(path):
    """The module `path`'s is a child of."""
    parts = path.replace(os.sep, "/").split("/")
    if parts[-1] in ("mod.rs", "lib.rs"):
        parts = parts[:-1]
    return parts[-2] if len(parts) > 1 else ""


def is_slice(text, name="args"):
    """`text` is the slice `name` handed on (`args`, `&args[..]`, a part of
    it: `&args[..4]`)."""
    return re.fullmatch(r"\s*&?\s*" + re.escape(name) + r"\s*(?:\[[^\[\]]*\.\.[^\[\]]*\])?\s*", text) is not None


def outside_arms(body):
    """`body` with the lines of its arms on names left empty."""
    lines = body.splitlines()
    for _, first, arm_lines in list(arms(lines)):
        lines[first:first + len(arm_lines)] = [""] * len(arm_lines)
    return "\n".join(lines)


NAME_PLUS = re.compile(r"\s*([a-z_]\w*)(?:\s*\+\s*[\w.]+(?:\(\))?(?:\s*\*\s*[\w.]+)?)*\s*")
NAME_CUT = re.compile(r"\s*([a-z_]\w*)\s+as\s+u32(?:\s*\+\s*[\w.]+(?:\(\))?(?:\s*\*\s*[\w.]+)?)*\s*")
RENAMED = re.compile(r"\blet\s+(?:mut\s+)?([a-z_]\w*)\s*(?::\s*u(?:32|64)\s*)?=(?!=)([^;{(]*);")
CUT_PARAMETER = re.compile(r"\s*(?:mut\s+)?([a-z_]\w*)\s*:\s*u32\s*")
WHOLE_PARAMETER = re.compile(r"\s*(?:mut\s+)?([a-z_]\w*)\s*:\s*u64\s*")
SLICE_PARAMETER = re.compile(r"\s*(?:mut\s+)?([a-z_]\w*)\s*:\s*&\s*\[\s*u32\s*\]\s*")
NAME_PARAMETER = re.compile(r"\s*(?:mut\s+)?[a-z_]\w*\s*:\s*&\s*(?:'\w+\s+)?str\s*")
# In `helper_index`, a parameter's position is from these on: a `&[u32]`
# with an element used as an address (Round 20, #2028), a `u64` cut on its
# way to one (#2246).
SLICE_AT = 1000
WHOLE_AT = 2000


def looks_first(body, name):
    """Whether `body` asks if `name` is above 4 GiB, if it is an object of
    OTW's (found by all of it, `objects.contains(&name)`, `ours(..)`), or
    if the process is a 32-bit one, before it cuts it."""
    return compiled(r"\b(?:try_from|fits|narrow)\(\s*" + name + r"\b|\b" + name + r"\s*(?:[<>]=?|>>)|[<>]=?\s*" + name + r"\b"
                     r"|\b(?:contains|contains_key|get|remove)\(\s*&\s*" + name + r"\s*\)|\bours\([^()]*\b" + name + r"\s*\)"
                     r"|ptr_size\(\)\s*[=!]=|\bx64\b(?!\s*::)|\bis_x64\b").search(body) is not None


class Helper:
    """A free function that takes guest memory: its key in `helper_index`,
    its parameters by position, what its body uses as an address and what
    it hands on."""

    def __init__(self, source, name, memory, params, body, known):
        self.source = source
        self.key = (name, len(params), memory)
        self.named = any(NAME_PARAMETER.fullmatch(p) for p in params)
        # {a parameter, or a local that is it or an offset from it: its
        # position}; `lowered` are the locals a whole one was cut into.
        self.cut, self.whole, self.slices, self.lowered = {}, {}, {}, {}
        for i, param in enumerate(params):
            for kind, names in ((CUT_PARAMETER, self.cut), (WHOLE_PARAMETER, self.whole), (SLICE_PARAMETER, self.slices)):
                m = kind.fullmatch(param)
                if m:
                    names[m.group(1)] = i
        self.whole = {name: i for name, i in self.whole.items() if not looks_first(body, name)}
        for m in RENAMED.finditer(body):
            same, cut = NAME_PLUS.fullmatch(m.group(2)), NAME_CUT.fullmatch(m.group(2))
            for names in (self.cut, self.whole, self.lowered) if same else ():
                if same.group(1) in names:
                    names.setdefault(m.group(1), names[same.group(1)])
            if cut and cut.group(1) in self.whole:
                self.lowered.setdefault(m.group(1), self.whole[cut.group(1)])
        self.calls = list(guest_calls(body, known))
        self.top_calls, self.bound = [], set()
        found = {" ".join(a.split()) for _, _, a in addresses_in(body, HELPER_FINDERS) if a}
        self.positions = {at for at in map(self.position, found) if at is not None}
        if self.slices:
            # What it binds outside its arms on names (`let (hwnd, msg,
            # wparam, lparam) = (args[0], ..);` in `builtin_proc`) its arms
            # hand on; an element used inside such an arm is that arm's,
            # which is checked itself.
            top = outside_arms(body)
            self.bound = bound_names(top)
            self.top_calls = list(guest_calls(top, known))
            if found & self.bound or any(a and is_cut(a) for _, _, a in addresses_in(top, HELPER_FINDERS)):
                self.positions |= self.slice_positions()

    def slice_positions(self):
        return {SLICE_AT + i for i in self.slices.values()}

    def position(self, text):
        """The parameter `text` hands on cut (or is an offset from)."""
        m = NAME_PLUS.fullmatch(text)
        if m:
            name = m.group(1)
            return self.cut[name] if name in self.cut else WHOLE_AT + self.lowered[name] if name in self.lowered else None
        m = NAME_CUT.fullmatch(text)
        return WHOLE_AT + self.whole[m.group(1)] if m and m.group(1) in self.whole else None

    def handed(self, index):
        """The parameters the helpers it calls use as addresses (#2084)."""
        out = set()
        for _, _, callee, args, memories in self.calls:
            for at, kind in index.takes(callee, args, memories, self.source):
                m = NAME_PLUS.fullmatch(args[at])
                name = m and m.group(1)
                if kind == WHOLE_AT:
                    out |= {WHOLE_AT + self.whole[name]} if name in self.whole else set()
                elif kind == 0:
                    out |= {self.position(args[at])} - {None}
                    out |= self.slice_positions() if name in self.bound else set()
        for _, _, callee, args, memories in self.top_calls:
            for at, kind in index.takes(callee, args, memories, self.source):
                # An element of the slice, or the slice handed on. Not by a
                # helper that takes a name with it (a table, a forwarder:
                # `kernel(ctx, memory, name, args)`): what it hands on is
                # whichever function's it was called for, and that
                # function's own arm is checked itself.
                if kind == 0 and is_cut(args[at]):
                    out |= self.slice_positions()
                elif kind == SLICE_AT and not self.named:
                    out |= {SLICE_AT + i for name, i in self.slices.items() if is_slice(args[at], name)}
        return out


class Helpers(dict):
    """{(a helper's name, how many parameters it takes, which is guest
    memory): the positions of those it uses as an address}, and which
    files' helpers use which. A table's function is named as fifty others
    are (`dispatch`, `call`): an arm handing `args` to `sync::dispatch`
    does not cut what `jobs::dispatch` cuts (#2375)."""

    def __init__(self):
        super().__init__()
        self.homes, self.definers, self._reached = {}, {}, {}
        # The names with a position, once all are known.
        self.names = set()

    def add(self, helper, positions):
        """Note the positions `helper` uses; whether any is new."""
        new = {p for p in positions if helper.source.path not in self.homes.get((helper.key, p), ())}
        for p in new:
            self.setdefault(helper.key, set()).add(p)
            self.homes.setdefault((helper.key, p), set()).add(helper.source.path)
        return bool(new)

    def reached(self, key, callee, source):
        """The files whose helper of `key` a call in `source` can be of:
        by the module its path or a `use` names, else the file's own. None
        when any can."""
        where = (key, callee.path, source and source.path)
        if where not in self._reached:
            self._reached[where] = self._find(key, callee, source)
        return self._reached[where]

    def _find(self, key, callee, source):
        paths = self.definers[key]
        if source is None or source.path is None or None in paths:
            return None
        segments = [s for s in callee.path.split("::") if s]
        named = [s for s in segments if s not in ("crate", "self", "super")]
        if named:
            module = named[-1]
        elif "super" in segments:
            module = parent_module(source.path) if segments.count("super") == 1 else None
        elif str(callee) in source.defined:
            return {source.path} & paths
        else:
            module = source.module_of(str(callee))
            module = parent_module(source.path) if module == "super" else module
        if module in (None, "crate", "self", "super"):
            return self._any(paths, source)
        homes = {p for p in paths if module_name(p) == module}
        # (Every file is under `win32`: what is not in it itself is none.)
        return homes if homes or module == "win32" else {p for p in paths if module in p.split("/")} or self._any(paths, source)

    def _any(self, paths, source):
        """The callee's file is not known (a glob, a name handed on by
        another module): one of the caller's crate if it has any."""
        crate = source.path.split("/src/")[0] + "/src/"
        return {p for p in paths if p.startswith(crate)} or None

    def takes(self, callee, args, memories, source=None):
        """(the position of an argument, its kind: 0, SLICE_AT or WHOLE_AT)
        of those the helper `callee` uses as an address, for a call that
        gives it guest memory at `memories`."""
        if callee == "new" and len(args) == 3 and OWN_MESSAGE_VIEW.fullmatch(args[1]):
            return
        for memory in memories:
            key = (str(callee), len(args), memory)
            for p in self.get(key, ()):
                paths = self.reached(key, callee, source)
                if paths is not None and not paths & self.homes[(key, p)]:
                    continue
                kind = p // 1000 * 1000
                if kind != SLICE_AT or re.fullmatch(r"\s*&?\s*[a-z_]\w*\s*(?:\[[^\[\]]*\.\.[^\[\]]*\])?\s*", args[p - kind]):
                    yield p - kind, kind


def helper_index(texts):
    """The `Helpers` of `texts` (sources, or (path, source)): those that
    use a parameter as an address themselves, or hand it to one that does
    (#2084): `send_input(ctx, memory, count, at, size)` reading
    `memory.read_bytes(at + i * size, ..)` has position 3."""
    given_memory, index = [], Helpers()
    for item in texts:
        path, text = (None, item) if isinstance(item, str) else item
        if "memory" not in text and "GuestMemory" not in text:
            continue
        source = Source(path, text)
        for name, given, start, end in functions(source.code):
            params = split_top(given)
            memory = [i for i, p in enumerate(params) if re.match(r"\s*(?:mut\s+)?memory\s*:", p) or MEMORY_NAME.search(p)]
            if memory and not re.match(r"\s*&?(?:'\w+\s+)?(?:mut\s+)?self\b", params[0]):
                given_memory.append((source, name, memory[0], params, source.body(start, end)))
    known = {name for _, name, _, _, _ in given_memory}
    helpers = [Helper(*found, known) for found in given_memory]
    for helper in helpers:
        index.definers.setdefault(helper.key, set()).add(helper.source.path)
        index.add(helper, helper.positions)
    while any([index.add(helper, helper.handed(index)) for helper in helpers]):
        pass
    index.names = {name for name, _, _ in index}
    return index


# The message structures OTW itself makes and sends a window procedure
# (Round 19, #2028): CreateWindowEx's CREATESTRUCT (WM_NCCREATE,
# WM_CREATE), the menu loop's MDINEXTMENU (WM_NEXTMENU) and the
# notifications OTW's own controls send their parents (WM_NOTIFY's NMHDR,
# NMUPDOWN, NMSELCHANGE, a tooltip's NMTTDISPINFO). Blocks of OTW's, below
# 4 GiB: a procedure's u32 lParam read through `View::new` of one of
# these layouts is no cut of a program's pointer. Any other layout, or a
# program's structure read through the u32 lParam, still is.
OWN_MESSAGE_LAYOUTS = ("CREATESTRUCT", "MDINEXTMENU", "NMHDR", "NMUPDOWN", "NMSELCHANGE", "DISPINFO_W")
OWN_MESSAGE_VIEW = re.compile(r"\s*&\s*(?:\w+::)*(?:%s)\s*" % "|".join(OWN_MESSAGE_LAYOUTS))


WHOLE_VALUE = re.compile(r"\s*(?:whole|arg|w)\(\s*\w+\s*\)\s*")
WHOLE_BOUND = re.compile(r"\blet\s+([a-z_]\w*)\s*=\s*(?:whole|arg|w)\(\s*\w+\s*\)\s*;")


def cuts_in(code, lines, helpers, source, slices=True):
    """{a line's index: what is cut there} in `code` (`normal`'s, of the
    source's `lines`): a call's cut argument used as an address, or handed
    to a helper that uses it as one (#2084), the narrow `args` handed on as
    the slice to one that uses its elements so (Round 20, #2375; not with
    `slices` off), and a whole argument handed to one that cuts it (#2246)."""
    bound, found = bound_names(code), {}

    def note(start, end, what):
        at, last = code.count("\n", 0, start), code.count("\n", 0, end)
        if at not in found and not any(VALUES in line for line in lines[at:last + 1]):
            found[at] = what

    for start, end, address in addresses_in(code, FINDERS):
        if address is None or address in bound or is_cut(address):
            note(start, end, "uses a cut argument as an address")
    start = 0
    for line in code.splitlines():
        if passed_on(line):
            note(start, start, "hands a cut argument on")
        start += len(line) + 1
    if helpers:
        whole = {m.group(1) for m in WHOLE_BOUND.finditer(code)} - bound
        for start, end, callee, args, memories in guest_calls(code, helpers.names):
            for at, kind in helpers.takes(callee, args, memories, source):
                m = NAME_PLUS.fullmatch(args[at])
                name = m and m.group(1)
                if kind == WHOLE_AT:
                    if name in whole or WHOLE_VALUE.fullmatch(args[at]):
                        note(start, end, f"hands a whole argument to {callee}, which cuts it for an address")
                elif name in bound or is_cut(args[at]) or kind == SLICE_AT and slices and is_slice(args[at]):
                    note(start, end, f"hands a cut argument to {callee}, which uses it as an address")
    return found


def found_in(path, text, survey, helpers=None, guarded_names=None):
    """(the arm's names, a cut pointer found in it) in `text`. A function
    given the narrow arguments is read outside its arms on names too (a
    call answered before the `match`, an ordinal's arm: OLEAUT32's), by
    its own name, guarded or not (#2246); what it hands the slice to is
    read so itself."""
    guarded_names = GUARDED if guarded_names is None else guarded_names
    lines = text.splitlines()
    source = Source(path, text)
    codes = source.code.splitlines()
    for names, first, body in arms(lines):
        if not survey and not guarded_names.intersection(names):
            continue
        guarded = "/".join(n for n in names if survey or n in guarded_names)
        found = cuts_in("\n".join(codes[first:first + len(body)]), body, helpers, source)
        for at in sorted(found):
            yield names, f"{path}:{first + at + 1}: {guarded} {found[at]}: {body[at].strip()}"
    for name, params, start, end in functions(source.code):
        given = split_top(params)
        if not any(SLICE_PARAMETER.fullmatch(p) for p in given) or not any(MEMORY_NAME.search(p) for p in given):
            continue
        first = source.code.count("\n", 0, start)
        found = cuts_in(outside_arms(source.code[start:end]), lines[first:], helpers, source, slices=False)
        for at in sorted(found):
            yield [name], f"{path}:{first + at + 1}: {name} (outside its arms) {found[at]}: {lines[first + at].strip()}"


def check_text(path, text, survey=False, helpers=None, guarded=None):
    """The cut pointers of the guarded functions' arms in `text` (every
    arm's with `survey`); `helpers` is [`helper_index`]'s, `guarded` the
    names checked (GUARDED's by default)."""
    return [problem for _, problem in found_in(path, text, survey, helpers, guarded)]


def x86_only(path, names, shadowed, first64):
    """Why an arm in `path` on `names` is only a 32-bit program's (#2028),
    or None when a 64-bit program's call reaches it."""
    path = path.replace(os.sep, "/")
    if path in X86_FILES:
        return X86_FILES[path]
    reasons = {X86_ARMS[(path, name)] for name in names if (path, name) in X86_ARMS}
    if len(reasons) == 1 and all((path, name) in X86_ARMS for name in names):
        return reasons.pop()
    later = path.startswith(WIN32) and not any(path.startswith(p) for p in EARLIER64)
    if later and path not in first64 and all(name in shadowed for name in names):
        return "a 64-bit program's call is answered first by " + ", ".join(sorted({shadowed[name] for name in names}))
    return None


class Kept(str):
    """Why a cut a 64-bit program reaches stays (KEPT_CUT)."""


def kept_cut(path, names):
    """KEPT_CUT's reason for an arm in `path` on `names`, or None."""
    reasons = {KEPT_CUT.get((path.replace(os.sep, "/"), name)) for name in names}
    return Kept(reasons.pop()) if len(reasons) == 1 and None not in reasons else None


def gone_from_kept(files, helpers):
    """KEPT_CUT's entries in `files` that are no cut any more."""
    problems = []
    for path, text in files:
        for name in sorted(name for kept, name in KEPT_CUT if kept == path):
            if not check_text(path, text, False, helpers, {name}):
                problems.append(f"{path}: {name} cuts no pointer any more: take it out of KEPT_CUT")
    return problems


def survey_text(path, text, shadowed=None, first64=(), helpers=None):
    """Every arm's cut pointers in `text`: (problem, why only a 32-bit
    program reaches it, why it stays (`Kept`), or None)."""
    shadowed = shadowed or {}
    return [(problem, kept_cut(path, names) or x86_only(path, names, shadowed, first64))
            for names, problem in found_in(path, text, True, helpers)]


def function_bodies(lines, name):
    """The lines of each `fn name` in `lines`, its signature first."""
    start = re.compile(r"^(\s*)(?:pub(?:\([\w:]+\))?\s+)?fn\s+" + re.escape(name) + r"\b")
    bodies = []
    for i, line in enumerate(lines):
        m = start.match(line)
        if not m:
            continue
        depth = len(m.group(1))
        body = [line]
        for later in lines[i + 1:]:
            body.append(later)
            if later.strip() == "}" and indent(later) == depth:
                break
        bodies.append(body)
    return bodies


def module_dir(path):
    """The folder of `path`'s child modules."""
    base = os.path.basename(path)
    folder = os.path.dirname(path)
    return folder if base in ("mod.rs", "lib.rs") else os.path.join(folder, base[:-3])


def module_file(root, path, module):
    """The file of `module` (`crate::win32::a::b`, `super::a`, `a::b`) as
    named in `path`, or None."""
    parts = module.split("::")
    if parts[0] == "crate":
        folder = path.split("/src/")[0] + "/src"
        parts = parts[1:]
    else:
        folder = module_dir(path)
        while parts and parts[0] in ("self", "super"):
            if parts.pop(0) == "super":
                folder = os.path.dirname(folder)
    if not parts:
        return None
    base = os.path.join(folder, *parts)
    for candidate in (base + ".rs", os.path.join(base, "mod.rs")):
        if os.path.isfile(os.path.join(root, candidate)):
            return candidate.replace(os.sep, "/")
    return None


ASKS = re.compile(r"\b((?:crate|super|self|[a-z_]\w*)(?:::[a-z_]\w*)*)::arg_count\(\s*name\s*\)")
LITERAL = re.compile(r'"([A-Za-z_][A-Za-z0-9_]*)"')


def arg_count_names(root, start):
    """The names `start`'s `arg_count` knows, through the `arg_count`s it
    asks in turn, and the files they are in."""
    names, seen, todo = set(), set(), [start]
    while todo:
        path = todo.pop()
        if path in seen:
            continue
        seen.add(path)
        try:
            with open(os.path.join(root, path), encoding="utf-8") as f:
                lines = f.read().splitlines()
        except OSError:
            continue
        for body in function_bodies(lines, "arg_count"):
            # The names a `match name` takes, or `name == "X"` compares
            # (not another match's: a method's name after its object's).
            within = None
            for line in body[1:]:
                code = line.split("//", 1)[0]
                for m in ASKS.finditer(code):
                    found = module_file(root, path, m.group(1))
                    if found:
                        todo.append(found)
                names |= set(re.findall(r'\bname\s*==\s*"([A-Za-z_]\w*)"', code))
                if within is None:
                    if re.search(r"\bmatch\s+name\s*\{\s*$", code):
                        within = indent(line)
                    continue
                if indent(line) <= within and code.strip().startswith("}"):
                    within = None
                    continue
                pattern = code.split("=>", 1)[0] if "=>" in code else code
                names |= set(LITERAL.findall(pattern))
    return names, seen


def own_x64_names(root):
    """The names x64.rs answers in a 64-bit form of its own."""
    path, function = X64_OWN
    try:
        with open(os.path.join(root, path), encoding="utf-8") as f:
            lines = f.read().splitlines()
    except OSError:
        return set()
    names = set()
    for body in function_bodies(lines, function):
        for line in body:
            m = ARM.match(line)
            if m and " if " not in line.split("=>", 1)[0]:
                names |= set(NAME.findall(m.group(2)))
    return names


def first64_names(root):
    """{name: the module answering it first for a 64-bit program} and the
    files of those modules."""
    shadowed, files = {}, set()
    for start in FIRST64:
        names, seen = arg_count_names(root, start)
        files |= seen
        label = start[len(WIN32):] if start.startswith(WIN32) else start
        for name in names:
            shadowed.setdefault(name, label)
    for name in own_x64_names(root):
        shadowed.setdefault(name, "x64.rs's x64_function")
    files.add(X64_OWN[0])
    return shadowed, files


def is_test(path):
    base = os.path.basename(path)
    return (base.endswith("_tests.rs") or base == "tests.rs" or "/tests/" in path or "/testing" in path
            or base.startswith(("test_help", "test_supp")))


def roots(root):
    """The Win32 layer's sources: the subsystem's and each otw-win32 crate's."""
    crates = os.path.join(root, "crates")
    found = list(ROOTS)
    if os.path.isdir(crates):
        found += sorted(f"crates/{name}/src" for name in os.listdir(crates)
                        if name.startswith("otw-win32-") and name != "otw-win32-core")
    return found


def sources(root):
    """(path from `root`, text) of each of the Win32 layer's sources."""
    for top in roots(root):
        for folder, _, files in os.walk(os.path.join(root, top)):
            for name in sorted(files):
                path = os.path.join(folder, name)
                if not name.endswith(".rs") or is_test(path):
                    continue
                with open(path, encoding="utf-8") as f:
                    yield os.path.relpath(path, root).replace(os.sep, "/"), f.read()


# x64.rs's table of the calls with a 64-bit value by value, which the
# subsystem takes as two 32-bit halves (#2094).
SPLIT_TABLE = (WIN32 + "x64.rs", "split_args")
SPLIT_ARM = re.compile(r'((?:\|?\s*"[A-Za-z0-9_]+"\s*)+)=>\s*&\[([^\]]*)\]')


def split_names(root):
    """The names in x64.rs's `split_args` with a value split in two: each
    is guarded (#2094). Their narrow arguments are one more per split value
    than the program's, and `whole_arg` lays the whole ones out alike; an
    arm of theirs reading `args[N]` as an address cuts it (VerifyVersionInfo,
    SetFilePointerEx, BCryptDeriveKeyPBKDF2 did)."""
    path, function = SPLIT_TABLE
    try:
        with open(os.path.join(root, path), encoding="utf-8") as f:
            lines = strip_comments(f.read()).splitlines()
    except OSError:
        return set()
    names = set()
    for body in function_bodies(lines, function):
        for m in SPLIT_ARM.finditer("\n".join(body)):
            if m.group(2).strip():
                names |= set(NAME.findall(m.group(1)))
    return names


def check_tree(root, survey=False):
    """The guarded functions' cut pointers (GUARDED's and those of
    `split_args`). A file only a 32-bit program reaches (X86_FILES: its
    own C runtimes) is not checked: there a u32 is the whole pointer, and
    a guarded name (strcpy, fread) may be one of its arms too (#2028)."""
    files = list(sources(root))
    helpers = helper_index(files)
    guarded = GUARDED | split_names(root)
    problems = gone_from_kept(files, helpers)
    for path, text in files:
        if survey or path not in X86_FILES:
            problems += check_text(path, text, survey, helpers, guarded)
    return problems


def survey_tree(root):
    """Every arm's cut pointers: (problem, None or why only a 32-bit
    program reaches it or it stays)."""
    for path in list(X86_FILES) + [path for path, _ in [*X86_ARMS, *KEPT_CUT]] + FIRST64 + [X64_OWN[0]]:
        if not os.path.isfile(os.path.join(root, path)):
            raise SystemExit(f"high-pointer-guard: {path} is gone: update X86_FILES / X86_ARMS / KEPT_CUT / FIRST64")
    shadowed, first64 = first64_names(root)
    files = list(sources(root))
    helpers = helper_index(files)
    found = []
    for path, text in files:
        found += survey_text(path, text, shadowed, first64, helpers)
    return found


# The runners' functions that take a 64-bit program's stack pointer whole
# (#2059): the 64-bit MSYS2 runtime moves its first thread to a stack at
# 0x6_0000_0000 and up, where RSP's low half is another address (or none).
# Each is (file, function); a line of one marked `guard: 32-bit` is a
# 32-bit program's only (the Win95 VxD gates).
STACK_GUARDED = [
    ("crates/otw-kernel/src/cpu.rs", "api_stack_pointer"),
    ("crates/otw-kernel/src/cpu.rs", "stack_arg_address"),
    ("crates/otw-kernel/src/cpu.rs", "read_stack_word"),
    ("crates/otw-kernel/src/cpu/hooks.rs", "install_hooks"),
    ("crates/otw-kernel/src/cpu/guest_calls.rs", "leave_left_levels"),
    ("crates/otw-kernel/src/cpu/guest_calls.rs", "resume_belongs_here"),
    ("crates/otw-kernel/src/cpu/guest_calls.rs", "resume_sp"),
    ("crates/otw-kernel/src/cpu/guest_calls.rs", "left_callback64"),
    ("crates/otw-kernel/src/cpu/guest_calls.rs", "call_frame64"),
    ("crates/otw-kernel/src/cpu/guest_calls.rs", "call_guest_full"),
    ("crates/otw-kernel/src/cpu/guest_memory.rs", "callback_levels"),
    ("crates/otw-kernel/src/cpu/fault.rs", "fault_frame64"),
    ("crates/otw-kernel/src/cpu_arm64/guest_calls.rs", "arm64_call_frame"),
    ("crates/otw-kernel/src/cpu_arm64/guest_calls.rs", "call_guest_vector"),
    ("crates/otw-kernel/src/cpu_arm64/guest_memory.rs", "callback_levels"),
    ("crates/otw-kernel/src/cpu_arm64/emulate.rs", "leave_left_levels"),
    ("crates/otw-kernel/src/cpu_arm64/emulate.rs", "resume_belongs_here"),
    ("crates/otw-kernel/src/cpu_arm64/emulate.rs", "resume_sp"),
    ("crates/otw-kernel/src/cpu_arm64/fault.rs", "fault_frame_arm64"),
    ("crates/otw-kernel/src/cpu_arm64/fault.rs", "deliver_fault"),
    ("baremetal/src/runner/guest_memory.rs", "callback_levels"),
]
# A stack pointer cut: its register read as a u32, a register set's SP
# cast (but as a resume's `esp:`, which is its low half by design), a
# parameter or a callback level of 32 bits, a dword read at it.
STACK_CUTS = [
    re.compile(r"reg_read\(\s*(?:Reg::)?(?:ESP|RSP|SP)\s*\)[^;]*\bas\s+u32\b"),
    re.compile(r"(?<!esp: )(?<![\w.])(?:[a-z_]\w*\.)*(?:arm64_sp|gpr\[4\]|saved\[7\]|rsp)\s+as\s+u32\b"),
    re.compile(r"\b(?:sp|rsp|esp)\s*:\s*u32\b(?!::)"),
    re.compile(r"\blevels\.push\([^;]*\bas\s+u32\b"),
    re.compile(r"\bcallback_levels\(&self\)\s*->\s*Vec<u32>"),
    re.compile(r"\bread_guest_u32\(\s*uc\s*,\s*(?:sp|esp|rsp)\b"),
]
STACK_EXEMPT = "guard: 32-bit"


def check_stack_text(path, text, names):
    """The cut stack pointers in the functions `names` of one file."""
    lines = text.splitlines()
    problems = []
    for name in names:
        bodies = function_bodies(lines, name)
        if not bodies:
            problems.append(f"{path}: fn {name} is gone: update STACK_GUARDED")
        for body in bodies:
            first = lines.index(body[0]) + 1
            for offset, line in enumerate(body):
                code = line.split("//", 1)[0]
                if STACK_EXEMPT in line or not any(cut.search(code) for cut in STACK_CUTS):
                    continue
                problems.append(f"{path}:{first + offset}: {name}: the stack pointer cut to 32 bits: {line.strip()}")
    return problems


def check_stack_tree(root):
    by_file = {}
    for path, name in STACK_GUARDED:
        by_file.setdefault(path, []).append(name)
    problems = []
    for path, names in by_file.items():
        full = os.path.join(root, path)
        if not os.path.isfile(full):
            problems.append(f"{path} is gone: update STACK_GUARDED")
            continue
        with open(full, encoding="utf-8") as f:
            problems += check_stack_text(path, f.read(), names)
    return problems


# A handler OTW calls itself has a scope of its own (`x64::own_call`,
# #2066): `dispatch_with_memory` and `dispatch_forwarded` give it one. A
# handler table called directly with a list of OTW's own
# (`kernel32::dispatch(ctx, memory, "GetFullPathNameA", &[..])`) runs in
# the scope of the call it is made in, and `whole_arg` then takes the
# program's argument for any value of its own with the same low half (its
# own 0 for the program's pointer at 0x8_0000_0000). Such a call is made
# inside `x64::as_call` (or `with_whole`, `as_call_in`) with its own whole
# arguments, or through `dispatch_with_memory`. What the source cannot
# show: a handler called by its Rust function's name, or a table called
# with a list built elsewhere (a variable); those are not flagged.
DIRECT_CALL = re.compile(r'(?<![\w.])(?:[a-z_]\w*::)*dispatch\w*\(\s*&?(?:self\.)?ctx\s*,\s*[^,()]+,\s*"[A-Za-z0-9_]+"\s*,\s*&\[')
SCOPED = re.compile(r"\b(?:as_call|as_call_in|with_whole)\(")
DIRECT_EXEMPT = "guard: own call"
TEST_MODULE = re.compile(r"^#\[cfg\((?:[^\]]*\W)?test\b[^\]]*\)\]\s*\n\s*(?:#\[[^\]]*\]\s*\n\s*)*mod\s+\w+\s*\{", re.M)


def check_direct_text(path, text):
    """The handler tables a file calls directly with a list of its own
    outside a scope of the call's own (#2066)."""
    found = TEST_MODULE.search(text)
    lines = (text[:found.start()] if found else text).splitlines()
    problems = []
    for number, line in enumerate(lines, 1):
        if "dispatch" not in line:
            continue
        code = line.split("//", 1)[0]
        if not DIRECT_CALL.search(code) or DIRECT_EXEMPT in line:
            continue
        # The statement it is in: this line and the two before it.
        context = "\n".join(l.split("//", 1)[0] for l in lines[max(0, number - 3):number])
        if SCOPED.search(context):
            continue
        problems.append(f"{path}:{number}: a handler called directly with OTW's own arguments, in the scope of the "
                        f"call it is made in: make it inside x64::as_call with its own whole arguments "
                        f"(#2066): {line.strip()}")
    return problems


def check_direct_tree(root):
    problems = []
    for path, text in sources(root):
        problems += check_direct_text(path, text)
    return problems


def self_test_direct():
    """Handlers called directly (#2066)."""
    bad = '''
fn get_full_path_name_w(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let value = crate::win32::kernel32::dispatch(ctx, memory, "GetFullPathNameA", &[path, room, block, 0]);
    let other = dispatch(&ctx, memory, "IsBadReadPtr", &[0, 4]).map_or(0, |o| o.value);
}
'''
    found = check_direct_text("x.rs", bad)
    assert [p.split(":")[1] for p in found] == ["3", "4"], found
    good = '''
fn get_full_path_name_w(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    let value = crate::win32::x64::as_call(ctx, &whole, || {
        crate::win32::kernel32::dispatch(ctx, memory, "GetFullPathNameA", &[path, room, block, 0])
    });
    let alias = security::api::dispatch(ctx, memory, "IsUserAnAdmin", args);
    let own = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &name, &[0, 4], 0);
    let values = kernel32::dispatch(ctx, memory, "CloseHandle", &[handle]); // guard: own call (a handle)
    // kernel32::dispatch(ctx, memory, "GetFullPathNameA", &[path]) was the bug.
}
#[cfg(test)]
mod tests {
    fn t() {
        dispatch(&ctx, &mut m, "IsBadReadPtr", &[0, 4]);
    }
}
'''
    assert check_direct_text("x.rs", good) == [], check_direct_text("x.rs", good)


def self_test_stack():
    """The runners' stack pointers (#2059)."""
    bad = '''
fn hook(uc: &mut Unicorn<'_, ()>) {
    let esp = uc.reg_read(Reg::RSP).unwrap_or(0) as u32;
    let ret = read_guest_u32(uc, esp);
    state.levels.push(saved[7] as u32);
    let sp = full.arm64_sp as u32;
}
fn left(uc: &Unicorn<'_, ()>, rsp: u32) -> bool {
    true
}
'''
    found = check_stack_text("x.rs", bad, ["hook", "left"])
    assert [p.split(":")[1] for p in found] == ["3", "4", "5", "6", "8"], found
    good = '''
fn hook(uc: &mut Unicorn<'_, ()>) {
    let sp = api_stack_pointer(uc.reg_read(Reg::RSP).unwrap_or(0), x64);
    let resume = memory::Resume { eip: 0, esp: full.gpr[4] as u32, ebp: 0, regs: None, eflags: None };
    let restored_esp = (sp as u32).wrapping_add(4);
    let esp = uc.reg_read(Reg::ESP).unwrap_or(0) as u32; // guard: 32-bit
    // let esp = uc.reg_read(Reg::RSP).unwrap() as u32 was the bug.
}
'''
    assert check_stack_text("x.rs", good, ["hook"]) == [], check_stack_text("x.rs", good, ["hook"])
    assert check_stack_text("x.rs", good, ["gone"]) == ["x.rs: fn gone is gone: update STACK_GUARDED"]


def self_test():
    self_test_stack()
    self_test_direct()
    self_test_low_half()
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
    # A whole list `a` cut where it is used; a value of it cut is none.
    listed = '''
        "ReadFile" => {
            let _ = memory.write_u32(a[1] as u32, flags);
            let kind = a[1] as u32;
            let _ = memory.write_u32_at(a[1], flags);
        }
'''
    found = check_text("x.rs", listed)
    assert len(found) == 1 and "x.rs:3" in found[0], found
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
    # A local from an `if` / `match`, a tuple of them destructured, a cut
    # argument plus an offset (#2028); branches giving whole ones or
    # values pass.
    branches = '''
        "PathCombineW" => {
            let (target, first, second) = if name == "PathAppendW" { (args[0], args[0], args[1]) } else { (args[0], args[1], args[2]) };
            let out = if args[1] == 0 { 0 } else { p(1) };
            let at = match kind {
                1 => p(2),
                2 => { let x = 1; args[3] }
                _ => if wide { p(4) } else { 0 },
            };
            let size = if args[1] == 0 { 0 } else { memory.read_u32_at(w(1)).unwrap_or(0) };
            let (index, count) = if wide { (0, args[5]) } else { (1, 2) };
            let next = p(6) + 4;
            let whole = if wide { w(1) } else { w(2) };
            write_wide(memory, target, &path, true);
            let _ = read_wstr(memory, second);
            let _ = memory.write_u32(out, 1);
            let _ = memory.write_u32(at, 1);
            let _ = memory.write_u32(size, 1);
            let _ = memory.write_u32(index, count);
            let _ = memory.write_u32(next, 1);
            let _ = memory.write_u32(whole, 1);
            let bytes = memory
                .read_bytes(args[7], 4)
                .unwrap_or_default();
            let fine = memory
                .read_bytes_at(w(7), 4);
        }
'''
    found = check_text("x.rs", branches)
    assert [f.split(":")[1] for f in found] == ["14", "15", "16", "17", "20", "22"], found
    self_test_helpers()
    self_test_names()
    self_test_inside()
    self_test_kept()
    self_test_reach()
    print("high-pointer-guard self-test: ok")


def self_test_helpers():
    """A cut argument handed to a helper that takes it as a `u32` and uses
    it as an address (#2084), itself or through a helper it calls; one
    taking it whole, a method, a value parameter and a helper given no
    guest memory pass."""
    helpers = helper_index(['''
pub fn send_input(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: u32, at: u32, size: u32) -> u32 {
    let bytes = memory.read_bytes(at + i * size, size as usize);
}
fn get_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, info: u32) -> u32 {
    put(ctx, memory, info + 4, hwnd)
}
fn put(ctx: &ApiContext, mut memory: &mut dyn GuestMemory, out: u32, value: u32) {
    let _ = memory.write_u32(out, value);
}
fn widened(memory: &mut dyn GuestMemory, at: u32) {
    crate::win32::x64::write_struct_at(memory, &L, u64::from(at), &[]);
}
fn whole(memory: &mut dyn GuestMemory, at: u64) {
    let _ = memory.write_u32_at(at, 1);
}
fn give(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u32, va: u32) {
    give_at(ctx, memory, u64::from(out), va);
}
fn object(ctx: &ApiContext, at: u32) -> u32 {
    0
}
fn object(memory: &mut dyn GuestMemory, at: u32) -> u32 {
    memory.read_u32(at).unwrap_or(0) // memory.read_u32(other)
}
'''])
    assert helpers == {("send_input", 5, 1): {3}, ("get_info", 4, 1): {3}, ("put", 4, 1): {2},
                       ("widened", 2, 0): {1}, ("give", 4, 1): {2}, ("object", 2, 0): {1}}, helpers
    arms = '''
        "SendInput" => ok(crate::win32::inputhook::send_input(ctx, memory, args[0], args[1], args[2])),
        "GetScrollBarInfo" => {
            let out = p(1);
            ok(get_info(ctx, memory, args[0], out))
        }
        "Widened" => widened(&mut *memory, arg(0) as u32),
        "Whole" => whole(memory, w(0)),
        "Object" => object(ctx, args[0]),
        "Values" => ok(send_input(ctx, memory, args[0], w(1), args[2])),
        "Method" => ok(memory.object(memory, args[0])),
        "Give" => give(ctx, memory, p(1), 5),
        (Kind::Adapter | Kind::Output, "Tuple") => put(ctx, memory, args[1], 0),
        (_, "Whole") => put(ctx, memory, 0, 0),
'''
    found = check_text("x.rs", arms, True, helpers)
    assert [f.split(":")[1] for f in found] == ["2", "5", "7", "12", "13"], found
    assert "hands a cut argument to send_input, which uses it as an address" in found[0], found
    # A window procedure's u32 lParam viewed as a message structure OTW
    # itself makes (CreateWindowEx's CREATESTRUCT, its controls' NMHDR,
    # by any path) is OTW's block (Round 19, #2028); one viewed as another
    # layout, read raw, or handed to a helper that reads it, still a cut.
    helpers = helper_index(['''
pub fn new(memory: &dyn GuestMemory, layout: &Layout, va: u32) -> Self {
    let _ = memory.read_u32(va);
}
fn own_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let create = View::new(memory, &CREATESTRUCT, lparam).get(memory, 9);
    let from = View::new(memory, &crate::win32::x64::NMHDR, lparam).get32(memory, 0);
}
fn program_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let rect = View::new(memory, &RECT, lparam).get32(memory, 0);
}
fn raw_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let _ = View::new(memory, &NMHDR, lparam);
    let _ = memory.write_u32(lparam + 4, 0);
}
'''])
    assert ("own_proc", 6, 1) not in helpers, helpers
    assert helpers[("program_proc", 6, 1)] == {5} and helpers[("raw_proc", 6, 1)] == {5}, helpers
    found = check_text("x.rs", '''
        "OTW_OwnProc" => own_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_ProgramProc" => program_proc(ctx, memory, args[0], args[1], args[2], args[3]),
        "OTW_RawProc" => raw_proc(ctx, memory, args[0], args[1], args[2], args[3]),
''', True, helpers)
    assert [f.split(":")[1] for f in found] == ["3", "4"], found
    # Round 20: a window procedure given the narrow `args` as its slice
    # (`builtin_proc`) is followed, through the message it binds outside
    # its arms, to a control's procedure using lParam cut; one whose
    # lParam is whole is clean. A dispatch handing `args` on inside an
    # arm is that arm's (checked itself), not followed. An arm's names on
    # more lines than one are read as one arm.
    helpers = helper_index(['''
pub(super) fn builtin_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
    match name {
        "OTW_CutProc" => cut_proc(ctx, memory, hwnd, msg, wparam, lparam),
        _ => whole_proc(ctx, memory, hwnd, msg, wparam, lparam),
    }
}
fn cut_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let _ = memory.write_u32(lparam, 1);
}
fn whole_proc(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, msg: u32, wparam: u32, lparam: u32) -> u32 {
    let at = crate::win32::x64::relayed_params(ctx, msg, wparam, lparam).1;
    let _ = memory.write_u32_at(at, 1);
}
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    match name {
        "Foo" => {
            let out = args[1];
            let _ = memory.write_u32(out, 0);
        }
        _ => 0,
    }
}
pub fn clean(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let (hwnd, msg, wparam, lparam) = (args[0], args[1], args[2], args[3]);
    whole_proc(ctx, memory, hwnd, msg, wparam, lparam)
}
'''])
    assert helpers.get(("builtin_proc", 4, 1)) == {SLICE_AT + 3}, helpers
    assert ("dispatch", 4, 1) not in helpers and ("clean", 4, 1) not in helpers, helpers
    assert ("whole_proc", 6, 1) not in helpers, helpers
    found = check_text("x.rs", '''
        "DefWindowProcA" | "OTW_EditProc"
        | "OTW_CutProc" => {
            ok(builtin_proc(ctx, memory, name, args))
        }
        "Sleep" => crate::win32::sync::dispatch(ctx, memory, "Sleep", args),
        "OTW_Clean" => clean(ctx, memory, name, args),
''', True, helpers)
    assert [f.split(":")[1] for f in found] == ["4"], found
    assert "DefWindowProcA/OTW_EditProc/OTW_CutProc hands a cut argument to builtin_proc" in found[0], found
    # #2375: a handler given the narrow `args` whole (`"FormatMessageA" =>
    # format_message(ctx, memory, args, false)`) is followed: an element
    # of the slice it uses as an address itself, through a local, through
    # a closure or by a helper, and the slice it hands on to another that
    # does. One that takes its pointers whole is clean, and so is a
    # forwarder (it takes a name with the slice). A table named as
    # another module's (`dispatch`) is told apart by the call's path, by
    # the file's own function of the name, or by `super::`.
    misc = "crates/otw-win32-core/src/win32/misc.rs"
    helpers = helper_index([(misc, '''
pub fn format_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let flags = args[0];
    let _ = memory.write_u32(args[4], block);
}
fn through_local(ctx: &ApiContext, memory: &mut dyn GuestMemory, list: &[u32]) -> u32 {
    let out = list[2];
    let _ = memory.write_u32(out, 1);
}
fn through_closure(memory: &mut dyn GuestMemory, args: &[u32]) {
    let p = |i: usize| args[i];
    write_wide(memory, p(1), &text, true);
}
fn through_helper(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    put(ctx, memory, args[3], 1)
}
fn put(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u32, value: u32) {
    let _ = memory.write_u32(out, value);
}
fn handed_on(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    format_message(ctx, memory, args, wide)
}
fn whole_message(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let buffer = crate::win32::x64::whole_arg(ctx, args, 4);
    let size = args[5];
    let _ = memory.write_ptr_at(buffer, u64::from(size));
}
fn forwarder(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    crate::win32::jobs::dispatch(ctx, memory, name, args)
}
'''), ("crates/otw-win32-core/src/win32/jobs.rs", '''
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    if name == "CallIt" {
        let _ = memory.read_u32(args[0]);
    }
}
'''), ("crates/otw-win32-core/src/win32/sync/mod.rs", '''
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    0
}
''')])
    for name, arity, memory, slice in (("format_message", 4, 1, 2), ("through_local", 3, 1, 2), ("through_closure", 2, 0, 1),
                                       ("through_helper", 3, 1, 2), ("handed_on", 4, 1, 2), ("dispatch", 4, 1, 3)):
        assert SLICE_AT + slice in helpers.get((name, arity, memory), set()), (name, helpers)
    assert ("whole_message", 4, 1) not in helpers and ("forwarder", 4, 1) not in helpers, helpers
    assert helpers.homes[(("dispatch", 4, 1), SLICE_AT + 3)] == {"crates/otw-win32-core/src/win32/jobs.rs"}, helpers.homes
    assert helpers.homes[(("format_message", 4, 1), SLICE_AT + 2)] == {misc}, helpers.homes
    arms = '''
        "FormatMessageA" => format_message(ctx, memory, args, false),
        "FormatMessageW" => ok(handed_on(ctx, memory, args, true)),
        "ThroughLocal" => through_local(ctx, memory, args),
        "ThroughClosure" => through_closure(memory, &args[..]),
        "ThroughHelper" => through_helper(ctx, memory, args),
        "Whole" => whole_message(ctx, memory, args, false),
        "Sleep" => crate::win32::sync::dispatch(ctx, memory, "Sleep", args),
        "CallIt" => crate::win32::jobs::dispatch(ctx, memory, name, args),
        "Forwarded" => forwarder(ctx, memory, "Other", args),
        "Imported" => dispatch(ctx, memory, name, args),
'''
    found = check_text(misc, arms, True, helpers)
    assert [f.split(":")[1] for f in found] == ["2", "3", "4", "5", "6", "9", "11"], found
    assert "FormatMessageA hands a cut argument to format_message, which uses it as an address" in found[0], found
    # The same call where the file has its own function of the name, and
    # from a child module of each.
    own = '''
fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    match name {
        "Own" => dispatch(ctx, memory, "Other", args),
        "Parent" => super::dispatch(ctx, memory, name, args),
        _ => 0,
    }
}
'''
    for path, lines in (("crates/otw-win32-core/src/win32/sync/mod.rs", []), ("crates/otw-win32-core/src/win32/jobs.rs", ["4"]),
                        ("crates/otw-win32-core/src/win32/sync/waits.rs", []), ("crates/otw-win32-core/src/win32/jobs/limits.rs", ["5"])):
        found = check_text(path, own, True, helpers)
        assert [f.split(":")[1] for f in found] == lines, (path, found)
    assert (module_name("a/b/c.rs"), module_name("a/b/mod.rs"), parent_module("a/b/c.rs"), parent_module("a/b/mod.rs")) == ("c", "b", "b", "a")


def self_test_names():
    """A pointer cut under other names than `args[N]` (#2246)."""
    def lines(text, path=WIN32 + "x.rs"):
        helpers = helper_index([(path, text)])
        return [int(problem.split(":")[1]) for problem in check_text(path, text, True, helpers)]

    # The narrow slice through a closure of any name, one over that, and
    # by another slice's name.
    assert lines('''
fn dispatch(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, list: &[u32]) -> u32 {
    let at = |i: usize| list.get(i).copied().unwrap_or(0);
    let whole = |i: usize| x64::whole_arg(ctx, list, i);
    match name {
        "Closure" => m.write_u32(at(1), 0),
        "Element" => m.write_u32(list[1], 0),
        "Whole" => m.write_u32_at(whole(1), 0),
        "Value" => value(at(1)),
        _ => 0,
    }
}
''') == [6, 7]
    # The whole arguments cut where they are used: a list's element, a
    # closure over a table of slots, `whole_arg`, a local cut later. Not
    # one asked about first, nor another local of the name.
    assert lines('''
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u32 {
    let w = crate::win32::x64::whole_args(ctx, args);
    let q = |i: usize| args.slots.get(i).copied().unwrap_or(0) as u32;
    match name {
        "Slot" => memory.write_u32(q(0), 0),
        "List" => memory.write_u32(w[2] as u32, 0),
        "Slice" => memory.write_u32(a[1] as u32 + 4, 0),
        "Arg" => memory.write_u32(crate::win32::x64::whole_arg(ctx, args, 3) as u32, 0),
        "Local" => {
            let out = w[1];
            memory.write_u32(out as u32, 0)
        }
        "Asked" => {
            let out = w[1];
            if out > u64::from(u32::MAX) {
                return 0;
            }
            memory.write_u32(out as u32, 0)
        }
        "Again" => {
            let out = w[1];
            let out = own(out);
            memory.write_u32(out as u32, 0)
        }
        "Fine" => memory.write_u32_at(w[1], w[2] as u32),
        _ => 0,
    }
}
''') == [6, 7, 8, 9, 12]
    # A call over more lines than one, an arm on an object's kind with a
    # part of its own, a module unloaded by a cut handle, and a line that
    # says it holds values.
    assert lines('''
        (Part::Trigger(i), "get_Id") => memory.write_u32(args[1], 0),
        "Lines" => {
            read_wstr(
                memory,
                args[1],
            )
        }
        "FreeIt" => {
            unload::free(ctx, memory, args[0], true);
        }
        "Checked" => {
            unload::free(ctx, memory, args[0], true); // guard: values (below 4 GiB, checked)
        }
        "Commented" => {
            // memory.write_u32(args[1], 0)
            let text = "memory.write_u32(args[1], 0)";
        }
''') == [2, 4, 10]


def self_test_inside():
    """A pointer cut inside a helper, and outside a function's arms (#2246)."""
    path = WIN32 + "x.rs"
    text = '''
fn wide_arg(memory: &mut dyn GuestMemory, va: u64) -> String {
    read_text(memory, va as u32, true)
}
fn lowered(memory: &mut dyn GuestMemory, va: u64) -> u32 {
    let low = va as u32;
    memory.read_u32(low + 4).unwrap_or(0)
}
fn renamed(memory: &mut dyn GuestMemory, va: u32) -> u32 {
    let at = va + 8;
    memory.read_u32(at).unwrap_or(0)
}
fn through(memory: &mut dyn GuestMemory, va: u64) -> String {
    wide_arg(memory, va)
}
fn asked(memory: &mut dyn GuestMemory, va: u64) -> u32 {
    if va > 0xFFFF_FFFF { 0 } else { memory.read_u32(va as u32).unwrap_or(0) }
}
fn ours(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64) -> u32 {
    if !ctx.blocks.contains(&va) { 0 } else { memory.read_u32(va as u32).unwrap_or(0) }
}
fn own_block(memory: &mut dyn GuestMemory, va: u32) -> u32 {
    memory.read_u32(va).unwrap_or(0) // guard: values (OTW's own block)
}
fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    let w = crate::win32::x64::whole_args(ctx, args);
    if name == "Before" {
        return memory.read_u32(args[0]);
    }
    match name {
        "Wide" => wide_arg(memory, w[0]),
        "Lowered" => lowered(memory, w[0]),
        "Renamed" => renamed(memory, args[0]),
        "Through" => through(memory, w[0]),
        "Asked" => asked(memory, w[0]),
        "Ours" => ours(ctx, memory, w[0]),
        "Own" => own_block(memory, args[0]),
        _ => 0,
    }
}
fn by_ordinal(ctx: &ApiContext, memory: &mut dyn GuestMemory, ordinal: u16, args: &[u32]) -> u32 {
    match ordinal {
        2 | 4 => memory.read_u32(args[0]),
        7 => memory.read_u32(args[0]), // guard: values (a 32-bit program's stack)
        _ => 0,
    }
}
#[cfg(test)]
mod tests {
    fn dispatch(memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
        memory.read_u32(args[0])
    }
}
'''
    helpers = helper_index([(path, text)])
    assert helpers[("wide_arg", 2, 0)] == {WHOLE_AT + 1} == helpers[("lowered", 2, 0)] == helpers[("through", 2, 0)], helpers
    assert helpers[("renamed", 2, 0)] == {1}, helpers
    assert not {"asked", "ours", "own_block"} & {name for name, _, _ in helpers}, helpers
    found = check_text(path, text, True, helpers)
    assert [int(p.split(":")[1]) for p in found] == [31, 32, 33, 34, 28, 43], found
    assert "Wide hands a whole argument to wide_arg, which cuts it for an address" in found[0], found
    assert "Renamed hands a cut argument to renamed, which uses it as an address" in found[2], found
    assert "dispatch (outside its arms) uses a cut argument as an address" in found[4], found
    # Outside the arms a function is read guarded or not.
    assert [int(p.split(":")[1]) for p in check_text(path, text, False, helpers, set())] == [28, 43]
    # A part of the slice handed on, and which module's helper a `use`
    # and a `super::` name.
    com, table = "crates/otw-win32-core/src/win32/list/com.rs", "crates/otw-win32-core/src/win32/list.rs"
    other = "crates/otw-win32-core/src/win32/other.rs"
    first = "fn first(memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {\n    %s\n}\n"
    files = [(table, first % "memory.read_u32(args[0])"), (other, first % "memory.read_u32_at(whole(0))")]
    calls = '''
use crate::win32::%s::first;
        "Part" => first(memory, &args[..3]),
        "Super" => super::first(memory, args),
        "Other" => crate::win32::other::first(memory, args),
'''
    for used, wanted in (("list", [3, 4]), ("other", [4])):
        assert [int(p.split(":")[1]) for p in check_text(com, calls % used, True, helper_index(files))] == wanted, used


def self_test_kept():
    """A cut that stays is named with its reason, and one that is none any
    more has to go (#2246)."""
    (path, name), reason = next(iter(KEPT_CUT.items()))
    arm = f'\n        "{name}" => done(state(ctx).oss.install(args[0])),\n        "Other" => done(state(ctx).oss.install(args[0])),\n'
    found = survey_text(path, arm)
    assert [(type(why), why) for _, why in found] == [(Kept, reason), (type(None), None)], found
    assert gone_from_kept([(path, arm)], None) == []
    assert len(gone_from_kept([(path, arm.replace("args[0]", "whole(0)"))], None)) == 1


def self_test_reach():
    """--all tells the arms only a 32-bit program reaches apart (#2028)."""
    import tempfile
    arm = '''
        "Foo" => {
            let _ = memory.write_u32(args[1], 1);
        }
        "Foo" | "Bar" => memory.write_u32(p(0), 1),
'''
    # A file only the 32-bit path reaches: each arm is a 32-bit one's.
    found = survey_text(CRT_WIN32 + "msvcrt20/mod.rs", arm)
    assert len(found) == 2 and all(why and "MSVCRT20" in why for _, why in found), found
    # An arm the 64-bit path answers first is a 32-bit one's; one with a
    # name it does not, or one in a module asked before (the console) or
    # in the answering module itself, is a 64-bit program's too.
    shadowed = {"Foo": "nt.rs"}
    found = survey_text(WIN32 + "misc.rs", arm, shadowed, {WIN32 + "nt.rs"})
    assert [why is not None for _, why in found] == [True, False], found
    assert "answered first by nt.rs" in found[0][1], found
    for path in (WIN32 + "procs/api.rs", "crates/otw-win32-console/src/win32/console/mod.rs", WIN32 + "nt.rs", "crates/otw-win32-net/src/win32/ws2.rs"):
        found = survey_text(path, arm, shadowed, {WIN32 + "nt.rs"})
        assert [why for _, why in found] == [None, None], (path, found)
    # One named arm past the 64-bit call's return.
    found = survey_text(WIN32 + "context.rs", '''
        "GetHandleInformation" => memory.write_u32(args[1], 0),
        "Other" => memory.write_u32(args[1], 0),
''')
    assert [why is not None for _, why in found] == [True, False], found
    # The names an `arg_count` knows: its `match name`'s, a `name ==`
    # compared, and those of the `arg_count`s it asks (by a relative and
    # a `crate::` path); not a method's name matched after its object's.
    with tempfile.TemporaryDirectory() as root:
        src = os.path.join(root, "crates", "otw-win32-core", "src", "win32")
        os.makedirs(os.path.join(src, "nt"))
        files = {
            "nt.rs": '''
pub fn arg_count(name: &str) -> Option<usize> {
    if let Some(count) = rtl::arg_count(name).or_else(|| crate::win32::other::arg_count(name)) {
        return Some(count);
    }
    if name == "Compared" {
        return Some(1);
    }
    Some(match name {
        "NtOne" | "NtTwo"
        | "NtThree" => 1, // "NotThis"
        _ => return None,
    })
}
fn call() {
    match name {
        "NotAnArgCount" => 1,
    }
}
''',
            "nt/rtl.rs": '''
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlOne" => 1,
        _ => return None,
    })
}
''',
            "other.rs": '''
pub(crate) fn arg_count(name: &str) -> Option<usize> {
    Some(match name.split_once('_')?.1 {
        "QueryInterface" => 3,
        _ => 1,
    })
}
''',
            "x64.rs": '''
fn x64_function(ctx: &ApiContext, name: &str) -> Option<u64> {
    Some(match name {
        "OwnOne" => 1,
        "Guarded" if args[1] as i32 >= 0 => 2,
        _ => return None,
    })
}
''',
        }
        for name, text in files.items():
            with open(os.path.join(src, name), "w", encoding="utf-8") as f:
                f.write(text)
        names, seen = arg_count_names(root, WIN32 + "nt.rs")
        assert names == {"Compared", "NtOne", "NtTwo", "NtThree", "RtlOne"}, names
        assert seen == {WIN32 + "nt.rs", WIN32 + "nt/rtl.rs", WIN32 + "other.rs"}, seen
        assert own_x64_names(root) == {"OwnOne"}, own_x64_names(root)
        # The check leaves a guarded name's arm alone in a file only a
        # 32-bit program reaches, not in another.
        cut = '"strcpy" => { let _ = memory.write_u32(args[0], 1); }\n'
        crt_src = os.path.join(root, "crates", "otw-win32-crt", "src", "win32")
        os.makedirs(os.path.join(crt_src, "msvcrt20"), exist_ok=True)
        with open(os.path.join(crt_src, "msvcrt20/mod.rs"), "w", encoding="utf-8") as f:
            f.write(cut)
        with open(os.path.join(src, "misc.rs"), "w", encoding="utf-8") as f:
            f.write(cut)
        assert [p.split(":")[0] for p in check_tree(root)] == [WIN32 + "misc.rs"], check_tree(root)
        # A function x64.rs's `split_args` splits a value of is guarded:
        # its arm reading `args[N]` as an address fails (#2094); one whose
        # list is empty, or a name in a comment, is not.
        with open(os.path.join(src, "x64.rs"), "a", encoding="utf-8") as f:
            f.write('''
fn split_args(name: &str) -> &'static [usize] {
    match name {
        "SplitOne" => &[1],
        // "NotInTable" => &[2],
        "SplitTwo"
        | "SplitThree" => &[0, 2],
        "NoSplit" => &[],
        _ => &[],
    }
}
''')
        assert split_names(root) == {"SplitOne", "SplitTwo", "SplitThree"}, split_names(root)
        with open(os.path.join(src, "split.rs"), "w", encoding="utf-8") as f:
            f.write('''
        "SplitThree" => {
            let _ = memory.write_u32(args[4], 1);
        }
        "SplitOne" => memory.write_bytes_at(crate::win32::x64::whole_arg(ctx, args, 3), &[0; 8]),
        "NoSplit" | "NotInTable" => memory.write_u32(args[3], 1),
''')
        found = [p for p in check_tree(root) if p.startswith(WIN32 + "split.rs")]
        assert [p.split(":")[1] for p in found] == ["3"] and "SplitThree" in found[0], found


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", default=".")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--all", action="store_true",
                        help="list the cut pointers of every function's arm a 64-bit program reaches, guarded or not (a survey; never fails)")
    parser.add_argument("--x86", action="store_true",
                        help="with --all, list those only a 32-bit program reaches instead, with why")
    parser.add_argument("--by-file", action="store_true", help="with --all, count them by file")
    options = parser.parse_args()
    if options.self_test:
        self_test()
        return 0
    if options.all:
        found = survey_tree(options.root)
        reached = [problem for problem, why in found if why is None]
        kept = [f"{problem}  [stays: {why}]" for problem, why in found if isinstance(why, Kept)]
        x86 = [(problem, why) for problem, why in found if why is not None and not isinstance(why, Kept)]
        listed = [f"{problem}  [32-bit only: {why}]" for problem, why in x86] if options.x86 else reached + kept
        if options.by_file:
            counts = {}
            for problem in listed:
                path = problem.split(":", 1)[0]
                counts[path] = counts.get(path, 0) + 1
            for path, count in sorted(counts.items(), key=lambda item: (-item[1], item[0])):
                print(f"{count:5} {path}")
        else:
            for problem in listed:
                print(problem)
        print(f"high-pointer-guard --all: {len(reached)} cut pointer(s) in arms a 64-bit program reaches; "
              f"{len(kept)} that stay (KEPT_CUT says why); {len(x86)} more only a 32-bit program reaches (--x86 lists them)")
        return 0
    problems = check_tree(options.root) + check_stack_tree(options.root) + check_direct_tree(options.root) + check_low_half_tree(options.root)
    for problem in problems:
        print(problem)
    if problems:
        print(f"{len(problems)} problem(s): cut pointers in functions that take them whole (#1919: use x64::whole_arg / arg(N) "
              f"and the *_at helpers) or handlers called directly outside a scope of their own (#2066: x64::as_call)")
        return 1
    print(f"high-pointer-guard: {len(GUARDED | split_names(options.root))} functions take their pointers whole")
    return 0


# ── A whole value found by its low half (#2365, #2379) ───────────────────
#
# `x64::whole(ctx, low)` gave the first argument of the 64-bit program's
# call that does not fit 32 bits and has the low half `low`. Which
# argument that is the value cannot tell: a 32-bit argument (a DWORD, an
# int, a UINT) whose upper half is whatever was in its register or stack
# slot has the low half of a pointer-sized one that is 0 or small, and
# CreateThread's flags were taken for the thread's parameter (#2307). It
# is gone: a handler given the call's argument list takes its argument by
# its place (`x64::whole_arg`, `arg(N)`), and a call OTW makes itself
# offers its whole arguments laid out as the narrow ones
# (`x64::with_whole`, `as_call`).
#
# So is `carried`, the same search kept private to x64.rs for a message's
# lParam that no call relayed (#2379): `x64::message_lparam` and
# `message_params` take an lParam only from the message, wParam and lParam
# side by side in the call's arguments, and a function that sends a
# message for the program carries those three whole itself
# (`x64::with_whole(ctx, &[msg, wparam, lparam], ..)`). Nothing searches
# the call's arguments by a low half, and nothing may again: neither
# under those names nor as the test that made the search (an argument
# that does not fit 32 bits and whose low half is the value asked for).
LOW_HALF_GONE = re.compile(r"\bx64::(?:whole|whole_placed)\(")
# (x64.rs and the modules under x64/: other files have functions of that
# name that carry other things.)
LOW_HALF_HOME = WIN32 + "x64"
LOW_HALF_CARRIED = re.compile(r"\bcarried\(")
LOW_HALF_TEST = re.compile(r"!fits\([^)]*\)\s*&&[^;]*\bas u32\s*==|\bas u32\s*==[^;]*&&\s*!fits\(")


def check_low_half_text(path, text):
    """The searches of a call's arguments by a low half in a file."""
    problems = []
    if not any(word in text for word in ("x64::whole", "carried(", "fits(")):
        return problems
    for number, line in enumerate((line.split("//", 1)[0] for line in text.splitlines()), 1):
        if LOW_HALF_GONE.search(line):
            problems.append(f"{path}:{number}: x64::whole found an argument by its low half and is gone: take the "
                            f"argument by its place, x64::whole_arg(ctx, args, N) (#2365): {line.strip()}")
        if path.startswith(LOW_HALF_HOME) and LOW_HALF_CARRIED.search(line):
            problems.append(f"{path}:{number}: `carried` found a message's lParam among the call's arguments by its "
                            f"low half and is gone: send the message with its parameters whole, x64::with_whole(ctx, "
                            f"&[msg, wparam, lparam], ..), and read x64::message_lparam (#2379): {line.strip()}")
        if LOW_HALF_TEST.search(line):
            problems.append(f"{path}:{number}: an argument that does not fit 32 bits taken for a value because it has "
                            f"its low half: a 32-bit argument with a stale upper half has it too; take the argument "
                            f"by its place (#2365, #2379): {line.strip()}")
    return problems


def check_low_half_tree(root):
    problems = []
    for path, text in sources(root):
        problems += check_low_half_text(path, text)
    return problems


def self_test_low_half():
    """Searches by a low half (#2365, #2379)."""
    call = "    let text = crate::win32::x64::message_lparam(ctx, msg, wparam, lparam);\n"
    assert check_low_half_text(WIN32 + "user/dialog.rs", call * 9) == [], "by its place: as often as needed"
    found = check_low_half_text(WIN32 + "user/dispatch.rs", "\n    let id = crate::win32::x64::whole(ctx, args[1]);\n")
    assert [p.split(":")[1] for p in found] == ["2"], found
    assert check_low_half_text(WIN32 + "user/dispatch.rs", "    let id = crate::win32::x64::whole_arg(ctx, args, 1);\n") == []
    home = WIN32 + "x64.rs"
    for line in ("fn carried(data: &WideData, narrow: u32) -> u64 {\n", "    relayed.map_or_else(|| carried(data, lparam), |w| w[2])\n",
                 "    let text = super::carried(data, low);\n"):
        assert len(check_low_half_text(home, "\n" + line)) == 1, line
        assert len(check_low_half_text(WIN32 + "x64/scope.rs", line)) == 1, line
    assert check_low_half_text(WIN32 + "ipc/handed.rs", "pub(super) fn carried(p: &Pipe, side: usize) -> usize {\n") == []
    assert check_low_half_text(home, "    // carried(data, lparam) is gone\n    let carried = 1;\n") == []
    search = "    data.args.iter().copied().find(|&value| !fits(value) && value as u32 == narrow)\n"
    assert [p.split(":")[1] for p in check_low_half_text(home, "\n\n" + search)] == ["3"]
    assert len(check_low_half_text(home, "    args.iter().find(|&&a| a as u32 == low && !fits(a))\n")) == 1
    # By its place: the relayed message, an argument's own index.
    assert check_low_half_text(home, "    if !fits(wparam) || !fits(lparam) {\n        Some(&value) if value as u32 == low => value,\n") == []


# NtQueryMutant and NtQuerySemaphore (#2370).
GUARDED |= {"NtQueryMutant", "NtQuerySemaphore"}

# ChooseFontA/W: the CHOOSEFONT, its LOGFONT and lpszStyle (#2466).
GUARDED |= {"ChooseFontA", "ChooseFontW"}

# SHLWAPI's URL functions and streams on files, SHELL32's folders (#2264).
GUARDED |= {
    "ParseURLA", "ParseURLW", "UrlCompareA", "UrlCompareW", "UrlFixupW", "UrlGetLocationA", "UrlGetLocationW",
    "UrlIsOpaqueA", "UrlIsOpaqueW", "UrlIsNoHistoryA", "UrlIsNoHistoryW", "UrlApplySchemeA", "UrlApplySchemeW",
    "UrlHashA", "UrlHashW", "HashData",
    "PathMakePrettyA", "PathMakePrettyW", "PathUndecorateA", "PathUndecorateW", "PathSearchAndQualifyA",
    "PathSearchAndQualifyW", "StrFromTimeIntervalA", "StrFromTimeIntervalW", "SHQueryValueExA", "SHQueryValueExW",
    "SHPathPrepareForWriteA", "SHPathPrepareForWriteW", "SHGetFolderPathAndSubDirA", "SHGetFolderPathAndSubDirW",
    "SHGetKnownFolderIDList", "SHBindToObject", "ReadCabinetState",
    "SHBrowseForFolder", "SHBrowseForFolderA", "SHBrowseForFolderW",
    "SHCreateStreamOnFileA", "SHCreateStreamOnFileW", "SHCreateStreamOnFileEx",
}

# SearchPathW: its texts, buffer and *lpFilePart (#2538).
GUARDED |= {"SearchPathW"}

# COMCTL32's memory, Str_*, DPA, DSA and MRU functions, the dragged image,
# DllGetVersion (#2263, #2241).
GUARDED |= {
    "ReAlloc", "GetSize", "Str_GetPtrA", "Str_GetPtrW", "Str_SetPtrA", "Str_SetPtrW",
    "DPA_Destroy", "DPA_Grow", "DPA_Clone", "DPA_GetPtr", "DPA_GetPtrIndex", "DPA_InsertPtr", "DPA_SetPtr",
    "DPA_DeletePtr", "DPA_DeleteAllPtrs", "DPA_Sort", "DPA_Search", "DPA_Merge", "DPA_EnumCallback",
    "DPA_DestroyCallback", "DPA_GetSize", "DPA_LoadStream", "DPA_SaveStream",
    "DSA_Destroy", "DSA_GetItem", "DSA_GetItemPtr", "DSA_InsertItem", "DSA_SetItem", "DSA_DeleteItem",
    "DSA_DeleteAllItems", "DSA_EnumCallback", "DSA_DestroyCallback", "DSA_Clone", "DSA_Sort", "DSA_GetSize",
    "CreateMRUListA", "CreateMRUListW", "CreateMRUListLazyA", "CreateMRUListLazyW", "FreeMRUList",
    "AddMRUStringA", "AddMRUStringW", "AddMRUData", "FindMRUStringA", "FindMRUStringW", "FindMRUData",
    "DelMRUString", "EnumMRUListA", "EnumMRUListW",
    "ImageList_GetFlags", "ImageList_BeginDrag", "ImageList_GetDragImage", "ImageList_SetDragCursorImage",
    "ImageList_SetColorTable", "DllGetVersion", "RegisterClassNameW",
}

# KERNEL32's functions written for its conformance tests (#2260).
GUARDED |= {
    "BeginUpdateResourceA", "BeginUpdateResourceW", "UpdateResourceA", "UpdateResourceW",
    "FoldStringA", "FoldStringW",
    "InitializeSynchronizationBarrier", "EnterSynchronizationBarrier", "DeleteSynchronizationBarrier",
    "BuildCommDCBA", "BuildCommDCBW", "BuildCommDCBAndTimeoutsA", "BuildCommDCBAndTimeoutsW",
    "QueueUserAPC2", "GetWriteWatch", "ResetWriteWatch",
    "CreateFileMappingFromApp", "OpenFileMappingFromApp", "MapViewOfFileFromApp", "VirtualAllocFromApp",
    "VirtualProtectFromApp", "CreateFileMapping2",
    "DefineDosDeviceA", "DefineDosDeviceW", "SetVolumeMountPointA", "SetVolumeMountPointW", "DeleteVolumeMountPointW",
    "HeapSummary", "GetFileMUIInfo",
}

# MSCMS's profile questions (#2310).
GUARDED |= {"WcsGetUsePerUserProfiles", "WcsGetDefaultColorProfile", "WcsGetDefaultColorProfileSize", "GetStandardColorSpaceProfileA",
            "GetStandardColorSpaceProfileW", "GetColorDirectoryA", "GetColorDirectoryW"}

# WININET's URL canonicalizing and combining (#2642).
GUARDED |= {"InternetCanonicalizeUrlW", "InternetCanonicalizeUrlA", "InternetCombineUrlW", "InternetCombineUrlA"}

# CRYPT32's PKCS #12 files: the blob, its bytes and the password (#2634).
GUARDED |= {"PFXIsPFXBlob", "PFXVerifyPassword", "PFXImportCertStore"}

# What NanaZip 7 imports (#2588).
GUARDED |= {
    "SetWindowThemeAttribute",
    "RoGetAgileReference", "CoAllowSetForegroundWindow", "AgileRef_QueryInterface", "AgileRef_Resolve",
}

# The errors threads keep for the Windows Runtime (#2683).
GUARDED |= {
    "GetRestrictedErrorInfo", "SetRestrictedErrorInfo", "RoOriginateError", "RoOriginateErrorW",
    "RoOriginateLanguageException", "RoTransformError", "RoTransformErrorW", "RoGetMatchingRestrictedErrorInfo",
    "RoResolveRestrictedErrorInfoReference", "RoGetErrorReportingFlags",
}

# CRYPT32's LRU cache, and the last places --all listed (#2028).
GUARDED |= {
    "I_CryptCreateLruCache", "I_CryptFreeLruCache", "I_CryptFlushLruCache", "I_CryptCreateLruEntry", "I_CryptInsertLruEntry",
    "I_CryptRemoveLruEntry", "I_CryptGetLruEntryData", "I_CryptFindLruEntry", "I_CryptFindLruEntryData",
    "FreeLibrary",
}

# What was cut inside a helper, or under another name than `args[N]`
# (#2246). (OLEAUT32's BSTR functions are arms on ordinals: checked as
# what is outside an `ole::dispatch` arm on names, listed here or not.)
GUARDED |= {
    "FreeLibraryAndExitThread", "FindFirstChangeNotificationA", "OutputDebugStringA", "OutputDebugStringW",
    "SendMessageTimeoutA", "SendMessageTimeoutW", "WSAConnect",
    "LoadTypeLib", "LoadTypeLibEx", "RegisterTypeLib", "RegisterTypeLibForUser", "IsName", "FindName",
    "RegisterRawInputDevices", "GetRegisteredRawInputDevices", "GetRawInputDeviceList", "GetRawInputDeviceInfoA",
    "GetRawInputDeviceInfoW", "GetRawInputData", "GetRawInputBuffer",
    "GetPointerType", "GetPointerInfo", "GetPointerPenInfo", "GetPointerTouchInfo", "GetPointerDevices", "GetPointerDeviceRects",
    "GetPointerFrameInfo", "GetPointerInfoHistory", "GetPointerFrameTouchInfo", "GetPointerFramePenInfo",
    "GetPointerTouchInfoHistory", "GetPointerPenInfoHistory", "GetPointerFrameInfoHistory",
    "GetPointerFrameTouchInfoHistory", "GetPointerFramePenInfoHistory",
    "GetGestureInfo", "SetGestureConfig", "GetGestureConfig",
    # A Windows metafile DC's calls; text on a mirrored DC.
    "Polyline", "Polygon", "PolyPolygon", "TextOutA", "TextOutW", "ExtTextOutA", "ExtTextOutW", "Escape", "ExtEscape",
    "FillRect", "StretchDIBits", "SetDIBitsToDevice",
    "OTW_IL_ReplaceIcon", "OTW_IL_Replace", "OTW_IL_Draw", "OTW_IL_GetImageInfo",
    # The Task Scheduler's own method names (the shared ones, get_Name and
    # the like, are left to --all).
    "RegisterTask", "RegisterTaskDefinition", "GetRunningTasks", "GetRunTimes", "get_HighestVersion", "get_XmlText", "put_XmlText",
}

# The thread pool's I/O objects (#2705); what Rufus asks for (#2694).
GUARDED |= {
    "CreateThreadpoolIo", "StartThreadpoolIo", "CancelThreadpoolIo", "WaitForThreadpoolIoCallbacks", "CloseThreadpoolIo",
    "SetVolumeLabelA", "SetVolumeLabelW", "RegGetValueA", "NtQueryEaFile", "NtSetEaFile",
}

# GDI32's adapter by its LUID and what it says of itself (#2696).
GUARDED |= {"D3DKMTOpenAdapterFromLuid", "D3DKMTQueryAdapterInfo"}

# Network names (#2646), the shell item array of one item and the
# printer's queries (#2712).
GUARDED |= {
    "GetPrinterA", "GetPrinterW", "DeviceCapabilitiesA", "DeviceCapabilitiesW",
    "WNetGetUniversalName", "WNetGetUniversalNameA", "WNetGetUniversalNameW",
    "WNetGetResourceInformation", "WNetGetResourceInformationA", "WNetGetResourceInformationW",
    "SHCreateShellItemArrayFromShellItem",
}

# DXGI's desktop duplication: its frames, rectangles and pointer (#2754).
GUARDED |= {
    "DuplicateOutput", "DuplicateOutput1", "AcquireNextFrame", "GetFrameDirtyRects", "GetFrameMoveRects",
    "GetFramePointerShape", "MapDesktopSurface",
}

# SHLWAPI's comparison WinMerge calls (#2764).
GUARDED |= {"StrIsIntlEqualA", "StrIsIntlEqualW"}

# The Print, Page Setup, Find and Replace dialogs, a print job (#2643).
GUARDED |= {
    "PrintDlgA", "PrintDlgW", "PrintDlgExA", "PrintDlgExW", "PageSetupDlgA", "PageSetupDlgW",
    "FindTextA", "FindTextW", "ReplaceTextA", "ReplaceTextW", "GetJobA", "GetJobW",
}

# PROPSYS' conversions of a PROPVARIANT (#2773); a DataWriter's own
# methods and those of a random access stream (#2772).
GUARDED |= {
    "PropVariantToString", "PropVariantToStringAlloc", "PropVariantToGUID", "PropVariantToUInt32",
    "CreateDataWriter", "WriteBytes", "WriteBuffer", "WriteBufferRange", "WriteGuid", "WriteString", "MeasureString",
    "StoreAsync", "FlushAsync", "DetachBuffer", "DetachStream", "get_UnstoredBufferLength", "get_UnicodeEncoding", "get_ByteOrder",
    "GetInputStreamAt", "GetOutputStreamAt", "CloneStream", "get_Position", "ReadAsync", "WriteAsync",
    "CreateFromStream", "OpenReadAsync", "get_ContentType", "get_Capacity",
}

# A program's own thread pools and cleanup groups, the Ex calls of the
# pool's timers and waits, COM's call context (#2834).
GUARDED |= {
    "CreateThreadpool", "CloseThreadpool", "SetThreadpoolThreadMaximum", "SetThreadpoolThreadMinimum",
    "SetThreadpoolStackInformation", "QueryThreadpoolStackInformation", "CreateThreadpoolCleanupGroup",
    "CloseThreadpoolCleanupGroup", "CloseThreadpoolCleanupGroupMembers", "SetThreadpoolTimerEx", "SetThreadpoolWaitEx",
    "CoGetCallContext",
}

# The Restart Manager (#1866); the lists of shares, users and groups (#2646).
GUARDED |= {
    "RmStartSession", "RmJoinSession", "RmRegisterResources", "RmGetList", "RmShutdown", "RmRestart",
    "NetShareEnum", "NetUserEnum", "NetGroupEnum", "NetGroupGetInfo",
}

# SHLWAPI's paths made to fit, WinMerge's and HeidiSQL's (#2540).
GUARDED |= {"PathCompactPathA", "PathCompactPathW", "PathCompactPathExA"}

# UI Automation's identifiers (#2839), the anycast addresses and the
# netmasks (#2840).
GUARDED |= {"UiaLookupId", "GetAnycastIpAddressTable", "ConvertLengthToIpv4Mask", "ConvertIpv4MaskToLength"}

# BCRYPT's ECDSA signing (cng_dsa.rs, #2867).
GUARDED |= {"BCryptSignHash"}

# A path's extension, last backslash and prefix, Notepad3's (#2896).
GUARDED |= {
    "PathCchFindExtension", "PathCchRemoveExtension", "PathCchAddExtension",
    "PathCchRenameExtension", "PathCchAddBackslashEx", "PathCchRemoveBackslashEx",
    "PathCchStripPrefix",
}

# SHLWAPI's relative paths, unexpanded environment strings and indirect
# strings (#2540).
GUARDED |= {
    "PathRelativePathToA", "PathRelativePathToW", "PathUnExpandEnvStringsA", "PathUnExpandEnvStringsW",
    "SHLoadIndirectString",
}

# What Notepad3 calls before its window is there (#2911).
GUARDED |= {"SetWindowCompositionAttribute", "StrFormatByteSizeEx"}

# RPCRT4's small UUID functions, OpenMPT's (#2927).
GUARDED |= {"UuidIsNil", "UuidEqual", "UuidCompare", "UuidCreateNil", "UuidFromStringA", "UuidFromStringW"}
# A file's streams, gVim's (#2926).
GUARDED |= {"BackupRead", "BackupSeek", "BackupWrite"}
# DirectInput without a controller, PPSSPP's (#2928).
GUARDED |= {"DirectInput8Create"}
# HID.DLL without a device, PPSSPP's (#2946).
GUARDED |= {"HidD_GetHidGuid", "HidD_GetAttributes", "HidD_GetPreparsedData", "HidD_FreePreparsedData", "HidD_SetOutputReport", "HidP_GetCaps"}
# What the everyday programs of #3020 lacked.
GUARDED |= {"InitPropVariantFromCLSID"}
# The double form of glGetVertexAttrib*, which GLEW looks for (#3004).
GUARDED |= {"glGetVertexAttribdv"}
# The UCRT's other _atodbl forms (#2956).
GUARDED |= {"_atoflt", "_atoflt_l", "_atodbl_l", "_atoldbl", "_atoldbl_l"}
# SysPager and container WM_NOTIFY forwarding (#2569).
GUARDED |= {"OTW_PagerProc", "OTW_TabProc", "OTW_RebarProc", "OTW_ToolbarProc", "OTW_StatusProc"}


if __name__ == "__main__":
    sys.exit(main())
