//! The functions the MSYS2 (Cygwin) runtime loads by name at first use
//! (`winsup/cygwin/autoload.cc`, git-for-windows/msys2-runtime as MinGit
//! 2.56 ships it, #2079): each GetProcAddress finds, 32-bit and 64-bit,
//! except the ones listed as missing. A name not found stops the runtime
//! with "couldn't dynamically determine load address" (MinGit's 64-bit
//! `sh.exe` at LsaLookupSids, #2079).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::ApiContext;

/// `LoadDLLfunc` / `LoadDLLfuncEx*` entries, by DLL, in the source's order.
const AUTOLOADED: &[(&str, &[&str])] = &[
    ("advapi32.dll", &[
        "CheckTokenMembership", "CreateProcessAsUserW", "DeregisterEventSource", "DecryptFileW", "EncryptFileW",
        "LogonUserW", "LookupAccountNameW", "LookupAccountSidW", "LsaClose", "LsaEnumerateAccountRights",
        "LsaFreeMemory", "LsaLookupSids", "LsaOpenPolicy", "LsaQueryInformationPolicy", "LsaRetrievePrivateData",
        "LsaStorePrivateData", "RegOpenUserClassesRoot", "RegOpenCurrentUser", "RegCloseKey", "RegCreateKeyExW",
        "RegEnumKeyExW", "RegEnumValueW", "RegGetKeySecurity", "RegOpenKeyExW", "RegQueryInfoKeyW", "RegQueryValueExW",
        "RegisterEventSourceW", "ReportEventW", "SystemFunction036",
    ]),
    ("authz.dll", &[
        "AuthzAccessCheck", "AuthzFreeContext", "AuthzInitializeContextFromSid", "AuthzInitializeContextFromToken",
        "AuthzInitializeResourceManager",
    ]),
    ("dnsapi.dll", &["DnsQuery_A", "DnsFree"]),
    ("iphlpapi.dll", &[
        "GetAdaptersAddresses", "GetIfEntry", "GetIpAddrTable", "GetIpForwardTable", "GetNetworkParams", "GetTcpTable",
        "GetTcp6Table", "GetUdpTable",
    ]),
    ("kernel32.dll", &["DiscardVirtualMemory", "ClosePseudoConsole", "CreatePseudoConsole", "IsWow64Process2", "ResizePseudoConsole"]),
    ("KernelBase.dll", &[
        "QueryInterruptTime", "QueryInterruptTimePrecise", "QueryUnbiasedInterruptTimePrecise", "SetThreadDescription",
        "VirtualAlloc2",
    ]),
    ("ntdll.dll", &["NtMapViewOfSectionEx", "RtlSetProcessPlaceholderCompatibilityMode"]),
    ("wldap32.dll", &[
        "ldap_bind_s", "ldap_count_entries", "ldap_count_valuesW", "ldap_first_entry", "ldap_get_next_page_s",
        "ldap_get_valuesW", "ldap_get_values_lenW", "ldap_initW", "ldap_msgfree", "ldap_next_entry",
        "ldap_search_abandon_page", "ldap_search_init_pageW", "ldap_search_sW", "ldap_set_option", "ldap_sslinitW",
        "ldap_unbind", "ldap_value_freeW", "ldap_value_free_len", "LdapGetLastError", "LdapMapErrorToWin32",
    ]),
    ("mpr.dll", &[
        "WNetCloseEnum", "WNetEnumResourceW", "WNetGetNetworkInformationW", "WNetGetProviderNameW",
        "WNetGetResourceInformationW", "WNetOpenEnumW",
    ]),
    ("netapi32.dll", &[
        "DsEnumerateDomainTrustsW", "DsGetDcNameW", "NetApiBufferFree", "NetGroupEnum", "NetLocalGroupEnum",
        "NetLocalGroupGetInfo", "NetUseGetInfo", "NetUserEnum", "NetUserGetGroups", "NetUserGetInfo",
        "NetUserGetLocalGroups",
    ]),
    ("ole32.dll", &["CoInitialize", "CoUninitialize", "CoTaskMemFree"]),
    ("psapi.dll", &["EnumProcessModules"]),
    ("secur32.dll", &[
        "LsaConnectUntrusted", "LsaDeregisterLogonProcess", "LsaFreeReturnBuffer", "LsaLogonUser",
        "LsaLookupAuthenticationPackage", "LsaRegisterLogonProcess", "TranslateNameW",
    ]),
    ("shell32.dll", &["SHCreateItemFromParsingName", "SHGetDesktopFolder", "SHGetKnownFolderItem"]),
    ("gdi32.dll", &["CreateFontW", "DeleteObject", "EnumFontFamiliesExW", "GetGlyphIndicesW", "SelectObject"]),
    ("user32.dll", &[
        "CloseClipboard", "CloseDesktop", "CloseWindowStation", "CreateDesktopW", "CreateWindowExW",
        "CreateWindowStationW", "DefWindowProcW", "DestroyWindow", "DispatchMessageW", "EmptyClipboard",
        "EnumChildWindows", "EnumWindows", "GetClassNameA", "GetClipboardData", "GetDC", "GetForegroundWindow",
        "GetKeyboardLayout", "GetMessageW", "GetPriorityClipboardFormat", "GetProcessWindowStation", "GetThreadDesktop",
        "GetUserObjectInformationW", "GetWindowThreadProcessId", "MessageBeep", "MessageBoxW",
        "MsgWaitForMultipleObjectsEx", "OpenClipboard", "PeekMessageW", "PostMessageW", "PostQuitMessage",
        "RegisterClassW", "RegisterClipboardFormatW", "SendNotifyMessageW", "SetClipboardData", "SetParent",
        "SetProcessWindowStation", "SetThreadDesktop", "UnregisterClassW",
    ]),
    ("userenv.dll", &["CreateEnvironmentBlock", "CreateProfile", "DestroyEnvironmentBlock", "LoadUserProfileW"]),
    ("winmm.dll", &[
        "waveInAddBuffer", "waveInClose", "waveInGetNumDevs", "waveInOpen", "waveInPrepareHeader", "waveInReset",
        "waveInStart", "waveInUnprepareHeader", "waveOutClose", "waveOutGetNumDevs", "waveOutGetVolume", "waveOutOpen",
        "waveOutPrepareHeader", "waveOutReset", "waveOutSetVolume", "waveOutUnprepareHeader", "waveOutWrite",
        "waveOutMessage", "waveOutGetDevCapsA",
    ]),
    ("ws2_32.dll", &[
        "accept", "bind", "closesocket", "connect", "FreeAddrInfoW", "GetAddrInfoW", "GetNameInfoW", "gethostbyaddr",
        "gethostbyname", "gethostname", "getpeername", "getprotobyname", "getprotobynumber", "getservbyname",
        "getservbyport", "getsockname", "getsockopt", "ioctlsocket", "listen", "setsockopt", "shutdown", "socket",
        "WSAAsyncSelect", "WSADuplicateSocketW", "WSAEnumNetworkEvents", "WSAEventSelect", "WSAGetLastError",
        "WSAIoctl", "WSAPoll", "WSARecv", "WSARecvFrom", "WSASendMsg", "WSASendTo", "WSASetLastError", "WSASocketW",
        "WSAWaitForMultipleEvents",
    ]),
    ("pdh.dll", &["PdhAddEnglishCounterW", "PdhCollectQueryData", "PdhGetFormattedCounterValue", "PdhOpenQueryW"]),
];

/// The autoloaded names OTW does not have yet, 32-bit and 64-bit alike:
/// none on the runtime's path to a shell's first command (#2079; listed
/// on the issue). One that comes is taken off here.
const MISSING: &[&str] = &[
    "advapi32.dll!EncryptFileW", "advapi32.dll!LogonUserW", "advapi32.dll!LsaRetrievePrivateData",
    "advapi32.dll!LsaStorePrivateData", "advapi32.dll!RegOpenUserClassesRoot",
    "authz.dll!AuthzAccessCheck", "authz.dll!AuthzFreeContext", "authz.dll!AuthzInitializeContextFromSid",
    "authz.dll!AuthzInitializeContextFromToken", "authz.dll!AuthzInitializeResourceManager",
    "iphlpapi.dll!GetIfEntry", "iphlpapi.dll!GetIpForwardTable", "iphlpapi.dll!GetTcpTable", "iphlpapi.dll!GetTcp6Table",
    "iphlpapi.dll!GetUdpTable",
    "kernel32.dll!DiscardVirtualMemory",
    "ntdll.dll!NtMapViewOfSectionEx", "ntdll.dll!RtlSetProcessPlaceholderCompatibilityMode",
    "wldap32.dll!ldap_bind_s", "wldap32.dll!ldap_count_entries", "wldap32.dll!ldap_count_valuesW",
    "wldap32.dll!ldap_first_entry", "wldap32.dll!ldap_get_next_page_s", "wldap32.dll!ldap_get_valuesW",
    "wldap32.dll!ldap_get_values_lenW", "wldap32.dll!ldap_initW", "wldap32.dll!ldap_msgfree", "wldap32.dll!ldap_next_entry",
    "wldap32.dll!ldap_search_abandon_page", "wldap32.dll!ldap_search_init_pageW", "wldap32.dll!ldap_search_sW",
    "wldap32.dll!ldap_set_option", "wldap32.dll!ldap_sslinitW", "wldap32.dll!ldap_unbind", "wldap32.dll!ldap_value_freeW",
    "wldap32.dll!ldap_value_free_len", "wldap32.dll!LdapGetLastError", "wldap32.dll!LdapMapErrorToWin32",
    "mpr.dll!WNetGetNetworkInformationW", "mpr.dll!WNetGetProviderNameW", "mpr.dll!WNetGetResourceInformationW",
    "netapi32.dll!NetGroupEnum", "netapi32.dll!NetLocalGroupEnum", "netapi32.dll!NetUseGetInfo", "netapi32.dll!NetUserEnum",
    "secur32.dll!LsaConnectUntrusted", "secur32.dll!LsaDeregisterLogonProcess", "secur32.dll!LsaFreeReturnBuffer",
    "secur32.dll!LsaLogonUser", "secur32.dll!LsaLookupAuthenticationPackage", "secur32.dll!LsaRegisterLogonProcess",
    "secur32.dll!TranslateNameW",
    "shell32.dll!SHGetKnownFolderItem",
    "userenv.dll!CreateProfile", "userenv.dll!LoadUserProfileW",
    "pdh.dll!PdhAddEnglishCounterW", "pdh.dll!PdhCollectQueryData", "pdh.dll!PdhGetFormattedCounterValue", "pdh.dll!PdhOpenQueryW",
];

#[test]
fn every_function_the_msys2_runtime_autoloads_is_found() {
    let x64 = ApiContext::default();
    x64.shared.borrow_mut().x64 = true;
    let (mut missing32, mut missing64) = (Vec::new(), Vec::new());
    let mut count = 0;
    for &(dll, names) in AUTOLOADED {
        for &name in names {
            let import = ImportName::ByName(name.into());
            let exported = crate::win32::kernel32::exports(dll, name);
            if !exported || crate::win32::arg_count(dll, &import).is_none() {
                missing32.push(format!("{dll}!{name}"));
            }
            if !exported || crate::win32::x64::arg_count(&x64, dll, &import).is_none() {
                missing64.push(format!("{dll}!{name}"));
            }
            count += 1;
        }
    }
    assert_eq!(count, 213);
    assert_eq!(missing32, MISSING, "32-bit:\n{}", missing32.join("\n"));
    assert_eq!(missing64, MISSING, "64-bit:\n{}", missing64.join("\n"));
    // The ones the runtime's start needs (#1894, #1988, #2079).
    for name in ["advapi32.dll!LsaLookupSids", "advapi32.dll!LsaOpenPolicy", "advapi32.dll!LsaQueryInformationPolicy", "netapi32.dll!NetUserGetInfo", "netapi32.dll!DsGetDcNameW"] {
        assert!(!MISSING.contains(&name), "{name}");
    }
}
