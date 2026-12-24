//! Functions OTW lacks, called anyway (#88).
//!
//! A program that imports a function no built-in DLL has would not start
//! on Windows. OTW binds such imports to thunks and finds out only when
//! one is called. Then, by default, the program ends, naming the function
//! (`unimplemented import dll!Function`). With `OTW_STUB_MISSING` set (the
//! bare-metal kernel sets it for every program), a 64-bit program goes on
//! instead and the call returns a value chosen here.
//!
//! **The decision.** The bare-metal kernel keeps stubbing: a desktop user
//! is better served by a program that limps past a function it rarely
//! needs (Firefox copes with OpenThread failing) than by one that
//! vanishes. What changed is that it is no longer silent:
//! - each process keeps a record of the functions it got stubs for and how
//!   often ([`record`]); every process's record is in one table tests read
//!   ([`recorded`]), and a process says what it was stubbed in the log as
//!   it ends ([`ended`]); with `OTW_STUB_REPORT=<file>` the lines go to
//!   that file too, for scripts and the test that fails on new ones
//!   (`tests/common/stubs.rs`, in the pre-release tests: `make test-release`);
//! - the value returned fails where the function's kind is known
//!   ([`fallback`]): a function that returns an NTSTATUS gets
//!   STATUS_NOT_IMPLEMENTED, an HRESULT E_NOTIMPL, a Win32 error code
//!   (LSTATUS, ULONG) ERROR_CALL_NOT_IMPLEMENTED, and all the others 0 with
//!   the last error ERROR_CALL_NOT_IMPLEMENTED (FALSE, a NULL handle or
//!   pointer: Windows' way of failing for most of its API). A bare 0 was a
//!   success for the first three kinds: `RegCreateKeyTransactedW`
//!   "succeeded" without giving a key (#85).
//!
//! Only 64-bit code is stubbed: its caller takes the arguments off the
//! stack. A 32-bit `stdcall` function takes its own off, and how many
//! there are is not known for a function OTW lacks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, OnceLock},
};

use crate::win32::{native, ApiContext, GuestMemory, GuestMemoryAt};

pub const ERROR_CALL_NOT_IMPLEMENTED: u32 = 120;
pub const E_NOTIMPL: u32 = 0x8000_4001;
pub const STATUS_NOT_IMPLEMENTED: u32 = 0xC000_0002;
/// CONFIGRET's CR_CALL_NOT_IMPLEMENTED (cfgmgr32's CM_* functions).
pub const CR_CALL_NOT_IMPLEMENTED: u32 = 0x34;

/// What a stubbed function returns, by what kind of function it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    /// FALSE, NULL or 0, with the last error ERROR_CALL_NOT_IMPLEMENTED:
    /// a function whose kind is not known, or that fails that way.
    Zero,
    /// An HRESULT: E_NOTIMPL.
    HResult,
    /// An NTSTATUS: STATUS_NOT_IMPLEMENTED.
    NtStatus,
    /// A Win32 error code it returns (LSTATUS, ULONG, NET_API_STATUS):
    /// ERROR_CALL_NOT_IMPLEMENTED.
    Win32Error,
    /// A CONFIGRET: CR_CALL_NOT_IMPLEMENTED.
    ConfigRet,
}

impl Fallback {
    /// The value returned, and the last error set (if any).
    pub fn value(self) -> (u64, Option<u32>) {
        match self {
            Fallback::Zero => (0, Some(ERROR_CALL_NOT_IMPLEMENTED)),
            Fallback::HResult => (u64::from(E_NOTIMPL), None),
            Fallback::NtStatus => (u64::from(STATUS_NOT_IMPLEMENTED), None),
            Fallback::Win32Error => (u64::from(ERROR_CALL_NOT_IMPLEMENTED), None),
            Fallback::ConfigRet => (u64::from(CR_CALL_NOT_IMPLEMENTED), None),
        }
    }
}

/// Functions whose kind their name's family does not tell (see
/// [`fallback`]), by name without the A/W suffix.
const KNOWN: &[(&str, Fallback)] = &[
    // HRESULTs.
    ("DeriveAppContainerSidFromAppContainerName", Fallback::HResult),
    ("DeriveRestrictedAppContainerSidFromAppContainerSidAndRestrictedName", Fallback::HResult),
    ("CreateAppContainerProfile", Fallback::HResult),
    ("DeleteAppContainerProfile", Fallback::HResult),
    ("GetAppContainerFolderPath", Fallback::HResult),
    ("GetAppContainerRegistryLocation", Fallback::HResult),
    ("SHGetKnownFolderPath", Fallback::HResult),
    ("SHGetKnownFolderIDList", Fallback::HResult),
    ("SHGetKnownFolderItem", Fallback::HResult),
    ("SHGetPropertyStoreForWindow", Fallback::HResult),
    ("SHCreateItemFromParsingName", Fallback::HResult),
    ("SHCreateItemFromIDList", Fallback::HResult),
    ("SHGetStockIconInfo", Fallback::HResult),
    ("SHQueryUserNotificationState", Fallback::HResult),
    ("SHGetFolderPath", Fallback::HResult),
    ("SHGetFolderPathAndSubDir", Fallback::HResult),
    ("SetCurrentProcessExplicitAppUserModelID", Fallback::HResult),
    ("GetCurrentProcessExplicitAppUserModelID", Fallback::HResult),
    ("SetThreadDescription", Fallback::HResult),
    // OLEAUT32's type libraries and dispatch helpers: a bare 0 was S_OK
    // with no type library given, which VLC's axvlc.dll then released
    // (#591).
    ("LoadTypeLib", Fallback::HResult),
    ("LoadTypeLibEx", Fallback::HResult),
    ("LoadRegTypeLib", Fallback::HResult),
    ("RegisterTypeLib", Fallback::HResult),
    ("RegisterTypeLibForUser", Fallback::HResult),
    ("UnRegisterTypeLibForUser", Fallback::HResult),
    ("QueryPathOfRegTypeLib", Fallback::HResult),
    ("CreateTypeLib2", Fallback::HResult),
    ("CreateStdDispatch", Fallback::HResult),
    ("CreateDispTypeInfo", Fallback::HResult),
    ("GetThreadDescription", Fallback::HResult),
    ("RoInitialize", Fallback::HResult),
    ("RoGetActivationFactory", Fallback::HResult),
    ("RoActivateInstance", Fallback::HResult),
    ("WindowsCreateString", Fallback::HResult),
    ("WindowsCreateStringReference", Fallback::HResult),
    ("WindowsDeleteString", Fallback::HResult),
    ("GetDpiForMonitor", Fallback::HResult),
    ("SetProcessDpiAwareness", Fallback::HResult),
    ("GetProcessDpiAwareness", Fallback::HResult),
    ("CreateDXGIFactory", Fallback::HResult),
    ("CreateDXGIFactory1", Fallback::HResult),
    ("CreateDXGIFactory2", Fallback::HResult),
    ("D3D11CreateDevice", Fallback::HResult),
    ("D3D12CreateDevice", Fallback::HResult),
    ("D3DCompile", Fallback::HResult),
    ("MFStartup", Fallback::HResult),
    ("MFShutdown", Fallback::HResult),
    ("MFCreateMediaType", Fallback::HResult),
    ("MFCreateSample", Fallback::HResult),
    ("MFCreateMemoryBuffer", Fallback::HResult),
    ("MFTEnumEx", Fallback::HResult),
    ("WinVerifyTrust", Fallback::HResult),
    ("UrlMkSetSessionOption", Fallback::HResult),
    ("CoInitializeEx", Fallback::HResult),
    ("CoInitialize", Fallback::HResult),
    ("CoCreateInstance", Fallback::HResult),
    ("CoCreateInstanceEx", Fallback::HResult),
    ("CoGetClassObject", Fallback::HResult),
    ("CoInitializeSecurity", Fallback::HResult),
    ("CoSetProxyBlanket", Fallback::HResult),
    ("CoRegisterClassObject", Fallback::HResult),
    ("CoRevokeClassObject", Fallback::HResult),
    ("CoGetApartmentType", Fallback::HResult),
    ("CoGetObjectContext", Fallback::HResult),
    ("CoCreateGuid", Fallback::HResult),
    ("OleInitialize", Fallback::HResult),
    ("RegisterDragDrop", Fallback::HResult),
    ("RevokeDragDrop", Fallback::HResult),
    ("PropVariantClear", Fallback::HResult),
    ("PSGetPropertyKeyFromName", Fallback::HResult),
    ("VarBstrCmp", Fallback::HResult),
    // NTSTATUSes outside the Nt*/Zw*/Ldr* families.
    ("RtlGetVersion", Fallback::NtStatus),
    ("RtlQueryRegistryValues", Fallback::NtStatus),
    // Win32 error codes outside the Reg*/Event*/Net*/Wlan* families.
    ("GetAdaptersAddresses", Fallback::Win32Error),
    ("GetAdaptersInfo", Fallback::Win32Error),
    ("GetIfTable", Fallback::Win32Error),
    ("GetIfTable2", Fallback::Win32Error),
    ("GetBestInterfaceEx", Fallback::Win32Error),
    ("NotifyIpInterfaceChange", Fallback::Win32Error),
    ("CancelMibChangeNotify2", Fallback::Win32Error),
    ("RmStartSession", Fallback::Win32Error),
    ("RmRegisterResources", Fallback::Win32Error),
    ("RmGetList", Fallback::Win32Error),
    ("RmEndSession", Fallback::Win32Error),
    ("GetNamedSecurityInfo", Fallback::Win32Error),
    ("SetNamedSecurityInfo", Fallback::Win32Error),
    ("GetSecurityInfo", Fallback::Win32Error),
    ("SetSecurityInfo", Fallback::Win32Error),
    ("SetEntriesInAcl", Fallback::Win32Error),
    ("GetEffectiveRightsFromAcl", Fallback::Win32Error),
    ("RegisterApplicationRestart", Fallback::HResult),
    ("UnregisterApplicationRestart", Fallback::HResult),
    ("RegisterApplicationRecoveryCallback", Fallback::HResult),
    // BOOL or VOID functions whose family says otherwise.
    ("DwmDefWindowProc", Fallback::Zero),
    ("CoTaskMemAlloc", Fallback::Zero),
    ("CoTaskMemRealloc", Fallback::Zero),
    ("CoTaskMemFree", Fallback::Zero),
    ("CoGetCurrentProcess", Fallback::Zero),
    ("CoUninitialize", Fallback::Zero),
    ("CoFreeUnusedLibraries", Fallback::Zero),
    ("CoFreeUnusedLibrariesEx", Fallback::Zero),
    ("CoAddRefServerProcess", Fallback::Zero),
    ("CoReleaseServerProcess", Fallback::Zero),
    ("RegisterEventSource", Fallback::Zero),
    ("RegisterServiceCtrlHandler", Fallback::Zero),
    ("RegisterServiceCtrlHandlerEx", Fallback::Zero),
    ("RegisterWaitForSingleObject", Fallback::Zero),
    ("NetApiBufferAllocate", Fallback::Win32Error),
    ("EventWriteTransfer", Fallback::Win32Error),
];

/// The name without its A/W suffix (when the rest ends in lower case or
/// a digit, as `RegOpenKeyExW` does; `CoCreateGuid` keeps its D).
fn base_name(name: &str) -> &str {
    let bytes = name.as_bytes();
    if bytes.len() > 2 && matches!(bytes[bytes.len() - 1], b'A' | b'W') {
        let before = bytes[bytes.len() - 2];
        if before.is_ascii_lowercase() || before.is_ascii_digit() {
            return &name[..name.len() - 1];
        }
    }
    name
}

/// Whether `name` is `prefix` followed by a capital (`NtClose`, not
/// `Ntohs`).
fn family(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).and_then(|rest| rest.bytes().next()).is_some_and(|b| b.is_ascii_uppercase())
}

/// Whether IP Helper's `name` returns a Win32 error code (DWORD, ULONG,
/// NETIOAPI's NETIO_STATUS), as nearly all of it does: a bare 0 was
/// NO_ERROR with its out pointer untouched, which Firefox then read
/// (GetIpInterfaceTable, #1569). Not the ICMP functions (a handle, a
/// count of replies, a BOOL), `if_*` (an index, a name), the BOOL
/// CancelIPChangeNotify and GetRTTAndHopCount, nor the VOID FreeMibTable
/// and Initialize*Entry (nor one by ordinal: not known).
fn iphlpapi_returns_error(name: &str) -> bool {
    !(name.starts_with("Icmp")
        || name.starts_with("if_")
        || name.starts_with("Initialize")
        || name.starts_with('#')
        || matches!(name, "FreeMibTable" | "CancelIPChangeNotify" | "GetRTTAndHopCount"))
}

/// What a stub of `dll!name` returns: the function's own kind when it is
/// known ([`KNOWN`]), else its family's, else [`Fallback::Zero`].
/// Families: NTDLL's `Nt*`, `Zw*` and `Ldr*` and BCrypt's `BCrypt*`
/// return an NTSTATUS; the registry's `Reg*`, ETW's `Event*`/`Etw*`
/// (registration and writing), `Net*` and `Wlan*` a Win32 error code;
/// `Dll*` entry points (DllGetClassObject...), Windows Error Reporting's
/// `Wer*` and DWM's `Dwm*` an HRESULT; cfgmgr32's `CM_*` a CONFIGRET;
/// IPHLPAPI's (most: [`iphlpapi_returns_error`]) a Win32 error code.
pub fn fallback(dll: &str, name: &str) -> Fallback {
    let base = base_name(name);
    if let Some(&(_, kind)) = KNOWN.iter().find(|(known, _)| *known == base || *known == name) {
        return kind;
    }
    let dll = dll.to_ascii_lowercase();
    let ntdll = dll.starts_with("ntdll");
    if (ntdll && (family(name, "Nt") || family(name, "Zw") || family(name, "Ldr"))) || family(name, "BCrypt") {
        return Fallback::NtStatus;
    }
    if family(name, "Reg") && !name.starts_with("Register") {
        return Fallback::Win32Error;
    }
    if family(name, "Event") || family(name, "Etw") || family(name, "Wlan") || (family(name, "Net") && dll.starts_with("netapi32")) {
        return Fallback::Win32Error;
    }
    if family(name, "Dll") || family(name, "Wer") || family(name, "Dwm") {
        return Fallback::HResult;
    }
    if name.starts_with("CM_") {
        return Fallback::ConfigRet;
    }
    if dll.starts_with("iphlpapi") && iphlpapi_returns_error(name) {
        return Fallback::Win32Error;
    }
    // Direct2D's factory, which import libraries bind by ordinal 1: an
    // HRESULT, else S_OK with no factory (LibreOffice's text, #482).
    if dll.starts_with("d2d1") && (name == "#1" || name == "D2D1CreateFactory") {
        return Fallback::HResult;
    }
    Fallback::Zero
}

/// Every process's stubbed functions: (pid, program) to function to calls.
type Table = BTreeMap<(u32, String), BTreeMap<String, u64>>;

fn table() -> MutexGuard<'static, Table> {
    static TABLE: OnceLock<Mutex<Table>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(Table::new())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The program a process runs (its file name), for the record.
fn program(ctx: &ApiContext) -> String {
    let path = String::from_utf8_lossy(&crate::win32::kernel32::module_path(ctx, 0)).into_owned();
    path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string()
}

/// Note that this process called `function` (`dll!name`), which OTW
/// lacks. Whether it is the first call to it.
pub fn record(ctx: &ApiContext, function: &str) -> bool {
    let pid = ctx.shared.borrow().pid;
    let first = {
        let mut shared = ctx.shared.borrow_mut();
        let calls = shared.stubbed.entry(function.to_string()).or_insert(0);
        *calls += 1;
        *calls == 1
    };
    let program = program(ctx);
    *table().entry((pid, program)).or_default().entry(function.to_string()).or_insert(0) += 1;
    first
}

/// A function OTW lacks was called by a 64-bit program with
/// `OTW_STUB_MISSING` on: recorded, logged the first time, its last error
/// set when its kind fails that way. What it returns.
pub fn stub(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str) -> u64 {
    let function = format!("{dll}!{name}");
    let kind = fallback(dll, name);
    let (value, error) = kind.value();
    if record(ctx, &function) {
        eprintln!("[stub] {function} returns {value:#x} ({kind:?})");
        report(&program(ctx), &function);
    }
    if never_returns(name) {
        // Every call: what follows the call in the program is likely its
        // compiler's int3 (#2030), and the crash there names no function.
        let back = match memory.full_registers() {
            Some(regs) if memory.is_arm64() => regs.arm64_x[30],
            Some(regs) => memory.read_u64_at(regs.gpr[4]).unwrap_or(0),
            None => 0,
        };
        eprintln!("{}", ran_past(&function, back));
    }
    if let Some(error) = error {
        ctx.shared.borrow_mut().last_error = error;
        let teb = memory.current_tib();
        let _ = memory.write_u32(teb + native::TEB_LAST_ERROR, error);
    }
    value
}

/// Functions Windows declares as never returning (DECLSPEC_NORETURN,
/// `__declspec(noreturn)`): a compiler puts nothing usable after a call
/// to one, often an int3.
const NO_RETURN: &[&str] = &[
    "ExitProcess",
    "ExitThread",
    "FreeLibraryAndExitThread",
    "FatalExit",
    "RaiseFailFastException",
    "RtlExitUserProcess",
    "RtlExitUserThread",
    "RtlRaiseStatus",
    "_CxxThrowException",
    "abort",
    "exit",
    "_exit",
    "_Exit",
    "quick_exit",
    "longjmp",
    "terminate",
    "?terminate@@YAXXZ",
    "__std_terminate",
    "_invalid_parameter_noinfo_noreturn",
    "_amsg_exit",
];

/// Whether `name` never returns on Windows.
pub fn never_returns(name: &str) -> bool {
    NO_RETURN.contains(&name)
}

/// The log line of a stub of a function that never returns, which
/// returned to `back` all the same.
pub fn ran_past(function: &str, back: u64) -> String {
    format!(
        "[stub] {function} never returns on Windows, but OTW lacks it: the program runs on past its call, at {back:#x} \
         (a compiler leaves an int3 or other code there; a crash at {back:#x} is this stub's)"
    )
}

/// Every process's stubbed functions so far: (pid, program, function,
/// calls), for tests.
pub fn recorded() -> Vec<(u32, String, String, u64)> {
    table()
        .iter()
        .flat_map(|((pid, program), functions)| functions.iter().map(move |(f, &n)| (*pid, program.clone(), f.clone(), n)))
        .collect()
}

/// The lines a process's stubs are told in as it ends.
pub fn summary(program: &str, stubbed: &BTreeMap<String, u64>) -> Vec<String> {
    if stubbed.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![format!("[stub] {program} ended; functions OTW lacks that it called (stubbed): {}", stubbed.len())];
    lines.extend(stubbed.iter().map(|(function, calls)| format!("[stub]   {function} x{calls}")));
    lines
}

/// With `OTW_STUB_REPORT=<file>`: a line `program dll!Function` for each
/// function a process is stubbed, the first time (as it happens, so that
/// a run that is stopped, or that ends with every program, still tells).
fn report(program: &str, function: &str) {
    let Some(path) = std::env::var_os("OTW_STUB_REPORT") else { return };
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(format!("{program} {function}\n").as_bytes());
    }
}

/// The process ends: what it was stubbed goes to the log.
pub fn ended(ctx: &ApiContext) {
    let stubbed = std::mem::take(&mut ctx.shared.borrow_mut().stubbed);
    if stubbed.is_empty() {
        return;
    }
    for line in summary(&program(ctx), &stubbed) {
        eprintln!("{line}");
    }
}

/// The functions of `allowed` (a reviewed list: a `dll!Function` per
/// line, `#` comments; the DLL's case does not matter).
pub fn allowlist(allowed: &str) -> Vec<String> {
    allowed
        .lines()
        .map(|line| uncommented(line).trim())
        .filter(|line| !line.is_empty())
        .map(normal)
        .collect()
}

/// A line of the list without its comment: one starts with a `#` at the
/// start of the line or after a space; `dll!#1` is a function imported
/// by ordinal (LibreOffice's Direct2D factory, #482).
fn uncommented(line: &str) -> &str {
    let bytes = line.as_bytes();
    match (0..bytes.len()).find(|&i| bytes[i] == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace())) {
        Some(at) => &line[..at],
        None => line,
    }
}

/// `dll!Function` with the DLL in lower case.
fn normal(function: &str) -> String {
    match function.split_once('!') {
        Some((dll, name)) => format!("{}!{name}", dll.to_ascii_lowercase()),
        None => function.to_string(),
    }
}

/// Of `functions` (`dll!Function`, as stubs record them), the ones
/// `allowed` (see [`allowlist`]) does not name: a program needed a
/// function OTW lacks that nobody has looked at yet.
pub fn unexpected<'a>(functions: impl IntoIterator<Item = &'a str>, allowed: &str) -> Vec<String> {
    let allowed = allowlist(allowed);
    let mut new: Vec<String> = functions.into_iter().map(normal).filter(|f| !allowed.contains(f)).collect();
    new.sort();
    new.dedup();
    new
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn functions_of_known_kinds_fail_their_own_way() {
        assert_eq!(fallback("advapi32.dll", "RegCreateKeyTransactedW"), Fallback::Win32Error, "an LSTATUS (#85)");
        assert_eq!(fallback("ktmw32.dll", "CreateTransaction"), Fallback::Zero, "a handle: NULL");
        assert_eq!(fallback("kernel32.dll", "OpenThread"), Fallback::Zero);
        assert_eq!(fallback("USERENV.dll", "DeriveAppContainerSidFromAppContainerName"), Fallback::HResult);
        // A type library function lacked fails, not S_OK with no library (#591).
        assert_eq!(fallback("OLEAUT32.dll", "RegisterTypeLibForUser"), Fallback::HResult);
        assert_eq!(fallback("OLEAUT32.dll", "QueryPathOfRegTypeLib"), Fallback::HResult);
        assert_eq!(fallback("ntdll.dll", "NtQueryWnfStateData"), Fallback::NtStatus);
        assert_eq!(fallback("ntdll.dll", "LdrRegisterDllNotification"), Fallback::NtStatus);
        assert_eq!(fallback("bcrypt.dll", "BCryptGenRandom"), Fallback::NtStatus);
        assert_eq!(fallback("ws2_32.dll", "ntohs"), Fallback::Zero, "not an Nt* function");
        assert_eq!(fallback("advapi32.dll", "EventRegister"), Fallback::Win32Error);
        assert_eq!(fallback("advapi32.dll", "RegisterEventSourceW"), Fallback::Zero, "Register* is not the registry");
        assert_eq!(fallback("xul.dll", "DllGetClassObject"), Fallback::HResult);
        assert_eq!(fallback("wer.dll", "WerRegisterRuntimeExceptionModule"), Fallback::HResult);
        assert_eq!(fallback("dwmapi.dll", "DwmGetWindowAttribute"), Fallback::HResult);
        assert_eq!(fallback("dwmapi.dll", "DwmDefWindowProc"), Fallback::Zero, "a BOOL");
        assert_eq!(fallback("ole32.dll", "CoTaskMemAlloc"), Fallback::Zero, "a pointer: NULL");
        assert_eq!(fallback("ole32.dll", "CoCreateGuid"), Fallback::HResult, "its D is no suffix");
        assert_eq!(fallback("shell32.dll", "SHGetKnownFolderPath"), Fallback::HResult);
        assert_eq!(fallback("cfgmgr32.dll", "CM_Get_Device_ID_ListW"), Fallback::ConfigRet);
        assert_eq!(fallback("netapi32.dll", "NetUserGetInfo"), Fallback::Win32Error);
        assert_eq!(fallback("kernel32.dll", "NetUserGetInfo"), Fallback::Zero, "Net* outside netapi32: unknown");
        assert_eq!(fallback("d2d1.dll", "#1"), Fallback::HResult, "D2D1CreateFactory, by ordinal (#482)");
        assert_eq!(fallback("d2d1.dll", "D2D1CreateFactory"), Fallback::HResult);
        assert_eq!(fallback("d2d1.dll", "#2"), Fallback::Zero, "D2D1MakeRotateMatrix: void");
        // IP Helper's tables and routes fail, not NO_ERROR with nothing
        // given (#1569); its handles, BOOLs and VOIDs stay Zero.
        for name in ["GetIpInterfaceTable", "GetIpForwardTable2", "GetBestRoute2", "GetIpNetTable2", "GetExtendedTcpTable", "NotifyRouteChange2"] {
            assert_eq!(fallback("IPHLPAPI.DLL", name), Fallback::Win32Error, "{name}");
        }
        for name in ["IcmpCreateFile", "IcmpSendEcho2", "if_indextoname", "FreeMibTable", "InitializeUnicastIpAddressEntry", "CancelIPChangeNotify"] {
            assert_eq!(fallback("IPHLPAPI.DLL", name), Fallback::Zero, "{name}");
        }
    }

    #[test]
    fn each_kind_returns_its_failure() {
        assert_eq!(Fallback::Zero.value(), (0, Some(ERROR_CALL_NOT_IMPLEMENTED)));
        assert_eq!(Fallback::HResult.value(), (0x8000_4001, None));
        assert_eq!(Fallback::NtStatus.value(), (0xC000_0002, None));
        assert_eq!(Fallback::Win32Error.value(), (120, None));
        assert_eq!(Fallback::ConfigRet.value(), (0x34, None));
    }

    #[test]
    fn a_stub_of_a_function_that_never_returns_says_where_the_program_runs_on() {
        // #2030: 7zG.exe's _CxxThrowException, stubbed, returned into the
        // int3 after its call; the crash named no function.
        assert!(never_returns("_CxxThrowException"));
        assert!(never_returns("ExitProcess"));
        assert!(!never_returns("RaiseException"), "it returns when a handler continues");
        assert!(!never_returns("OpenThread"));
        let line = ran_past("msvcrt.dll!_CxxThrowException", 0x46_FCE7);
        assert!(line.contains("msvcrt.dll!_CxxThrowException never returns"), "{line}");
        assert!(line.contains("0x46fce7"), "{line}");
    }

    #[test]
    fn suffixes_come_off_only_after_lower_case() {
        assert_eq!(base_name("RegOpenKeyExW"), "RegOpenKeyEx");
        assert_eq!(base_name("SHGetFolderPathA"), "SHGetFolderPath");
        assert_eq!(base_name("CoCreateGuid"), "CoCreateGuid");
        assert_eq!(base_name("GetIfTable2"), "GetIfTable2");
    }

    #[derive(Default)]
    struct Teb(BTreeMap<u32, u8>);
    impl GuestMemory for Teb {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
    }

    #[test]
    fn a_stub_is_recorded_per_process_and_sets_the_last_error_when_it_fails_that_way() {
        let ctx = ApiContext::default();
        let pid = crate::win32::tid::next_id();
        ctx.shared.borrow_mut().pid = pid;
        let mut memory = Teb::default();
        let teb = memory.current_tib();
        assert_eq!(stub(&ctx, &mut memory, "ktmw32.dll", "CreateTransaction"), 0);
        assert_eq!(memory.read_u32(teb + native::TEB_LAST_ERROR), Some(ERROR_CALL_NOT_IMPLEMENTED));
        memory.write_u32(teb + native::TEB_LAST_ERROR, 0).unwrap();
        assert_eq!(stub(&ctx, &mut memory, "advapi32.dll", "RegCreateKeyTransactedW"), 120);
        assert_eq!(memory.read_u32(teb + native::TEB_LAST_ERROR), Some(0), "an error code returned, not set");
        stub(&ctx, &mut memory, "ktmw32.dll", "CreateTransaction");
        let mine: Vec<(String, u64)> = recorded().into_iter().filter(|r| r.0 == pid).map(|r| (r.2, r.3)).collect();
        assert_eq!(mine, vec![("advapi32.dll!RegCreateKeyTransactedW".to_string(), 1), ("ktmw32.dll!CreateTransaction".to_string(), 2)]);
        // The process's own record, which it tells as it ends.
        let own = ctx.shared.borrow().stubbed.clone();
        assert_eq!(own.get("ktmw32.dll!CreateTransaction"), Some(&2));
        ended(&ctx);
        assert!(ctx.shared.borrow().stubbed.is_empty());
    }

    #[test]
    fn only_functions_the_allowlist_does_not_name_are_unexpected() {
        let allowed = "# reviewed\nKERNEL32.dll!OpenThread  # Firefox skips the thread\n\nktmw32.dll!CreateTransaction\n";
        assert_eq!(allowlist(allowed), vec!["kernel32.dll!OpenThread", "ktmw32.dll!CreateTransaction"]);
        let seen = ["kernel32.dll!OpenThread", "KTMW32.DLL!CreateTransaction", "user32.dll!NewOne", "user32.dll!NewOne"];
        assert_eq!(unexpected(seen, allowed), vec!["user32.dll!NewOne"]);
        assert!(unexpected(["kernel32.dll!OpenThread"], allowed).is_empty());
    }

    #[test]
    fn a_function_imported_by_ordinal_is_no_comment() {
        // #482: LibreOffice imports Direct2D's factory as d2d1.dll!#1.
        let allowed = "d2d1.dll!#1  # D2D1CreateFactory\n#d2d1.dll!#2\n";
        assert_eq!(allowlist(allowed), vec!["d2d1.dll!#1"]);
        assert!(unexpected(["D2D1.dll!#1"], allowed).is_empty());
        assert_eq!(unexpected(["d2d1.dll!#2"], allowed), vec!["d2d1.dll!#2"]);
    }

    #[test]
    fn the_summary_names_each_function_once_with_its_calls() {
        let mut stubbed = BTreeMap::new();
        assert!(summary("firefox.exe", &stubbed).is_empty(), "nothing to say");
        stubbed.insert("kernel32.dll!OpenThread".to_string(), 3);
        stubbed.insert("ktmw32.dll!CreateTransaction".to_string(), 1);
        let lines = summary("firefox.exe", &stubbed);
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("firefox.exe") && lines[0].contains(": 2"));
        assert!(lines[1].ends_with("kernel32.dll!OpenThread x3"));
    }
}
