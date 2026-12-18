//! MSCOREE.dll, the .NET Framework's shim: the one DLL of the .NET
//! Framework that is part of Windows. A .NET program's entry point is
//! `_CorExeMain` here (Windows' loader calls it for a program with a CLR
//! header, `kernel::clrimage`).
//!
//! Since .NET 4, Windows' MSCOREE is a thin front: it finds the latest
//! framework installed and hands every call on to that framework's own
//! shim, `mscoreei.dll` (in `C:\WINDOWS\Microsoft.NET\Framework64\v4.0.30319`
//! for a 64-bit process, `Framework` for a 32-bit one), which reads the
//! program's `.config`, picks and loads the runtime (`clr.dll`) and
//! implements the hosting interfaces (`CLRCreateInstance`, `ICLRMetaHost`).
//! OTW's MSCOREE does the same. Before starting a program it checks, as
//! the shim would, that a runtime the program can run on is installed
//! (the versions its `.config` lists, else the one it was built for).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{crt, module, security::FileOp, ApiContext, ApiOutcome, GuestMemory},
};

/// Whether `dll` is MSCOREE.
pub fn is_mscoree(dll: &str) -> bool {
    let name = dll.rsplit(['\\', '/']).next().unwrap_or(dll);
    name.eq_ignore_ascii_case("mscoree.dll") || name.eq_ignore_ascii_case("mscoree")
}

/// The Windows folder's .NET Framework folders.
const FRAMEWORK64: &str = "C:\\WINDOWS\\Microsoft.NET\\Framework64\\";
const FRAMEWORK32: &str = "C:\\WINDOWS\\Microsoft.NET\\Framework\\";

/// A runtime of the .NET Framework: its folder's name (`v4.0.30319`) and
/// the DLL that is the runtime in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runtime {
    pub version: String,
    pub dll: &'static str,
}

impl Runtime {
    /// The runtime a version a program names (`v4.0`, `v4.0.30319`,
    /// `v2.0.50727`) is, if it names one Microsoft released.
    pub fn of(version: &str) -> Option<Runtime> {
        let version = version.trim();
        let digits = version.strip_prefix(['v', 'V'])?;
        let mut parts = digits.split('.');
        let major = parts.next()?.parse::<u32>().ok()?;
        let minor = parts.next().map(str::parse::<u32>).transpose().ok()?.unwrap_or(0);
        Some(match (major, minor) {
            // 4.0 to 4.8.1 all run on the 4.0.30319 runtime.
            (4, _) => Runtime { version: "v4.0.30319".into(), dll: "clr.dll" },
            // .NET 2.0, 3.0 and 3.5 run on the 2.0 runtime.
            (2, 0) => Runtime { version: "v2.0.50727".into(), dll: "mscorwks.dll" },
            (1, 1) => Runtime { version: "v1.1.4322".into(), dll: "mscorwks.dll" },
            (1, 0) => Runtime { version: "v1.0.3705".into(), dll: "mscorwks.dll" },
            _ => return None,
        })
    }

    /// Its folder for a process of this width.
    pub fn folder(&self, x64: bool) -> String {
        format!("{}{}", if x64 { FRAMEWORK64 } else { FRAMEWORK32 }, self.version)
    }

    /// The runtime DLL's path for a process of this width.
    pub fn path(&self, x64: bool) -> String {
        format!("{}\\{}", self.folder(x64), self.dll)
    }
}

/// The versions a program's `.config` file lists in its `<startup>`
/// section, in order: each `<supportedRuntime version="...">`, else the
/// `<requiredRuntime version="...">` of a .NET 1.0 program.
pub fn config_versions(config: &str) -> Vec<String> {
    let lower = config.to_ascii_lowercase();
    let Some(start) = lower.find("<startup") else { return Vec::new() };
    let end = lower[start..].find("</startup>").map_or(lower.len(), |end| start + end);
    let section = &config[start..end];
    let lower = &lower[start..end];
    let attribute = |tag: &str| -> Vec<String> {
        let mut found = Vec::new();
        let mut at = 0;
        while let Some(offset) = lower[at..].find(tag) {
            let element = at + offset;
            let close = lower[element..].find('>').map_or(lower.len(), |close| element + close);
            if let Some(value) = attribute_value(&section[element..close], "version") {
                found.push(value);
            }
            at = close;
        }
        found
    };
    let supported = attribute("<supportedruntime");
    if supported.is_empty() {
        attribute("<requiredruntime")
    } else {
        supported
    }
}

/// An XML attribute's value in an element's text (`name="value"` or
/// `name='value'`).
fn attribute_value(element: &str, name: &str) -> Option<String> {
    let lower = element.to_ascii_lowercase();
    let mut at = 0;
    while let Some(offset) = lower[at..].find(name) {
        let start = at + offset;
        at = start + name.len();
        // A whole attribute name: after a space, followed by `=`.
        if !lower[..start].ends_with(|c: char| c.is_ascii_whitespace()) {
            continue;
        }
        let rest = lower[at..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else { continue };
        let rest = rest.trim_start();
        let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let value_start = element.len() - rest.len() + 1;
        let value_end = element[value_start..].find(quote)? + value_start;
        return Some(element[value_start..value_end].to_owned());
    }
    None
}

/// The runtime version a .NET assembly's metadata was built against (its
/// metadata root's version string, `v4.0.30319`), read from the file.
pub fn metadata_version(file: &[u8]) -> Option<String> {
    let image = crate::kernel::pe::PeImage::parse(file.to_vec()).ok()?;
    let pe = u32::from_le_bytes(file.get(0x3C..0x40)?.try_into().ok()?) as usize;
    let optional = pe + 24;
    let directories = optional + if image.is64 { 112 } else { 96 };
    let clr_rva = u32::from_le_bytes(file.get(directories + 14 * 8..directories + 14 * 8 + 4)?.try_into().ok()?);
    let header = image.rva_to_offset(clr_rva)?;
    let metadata_rva = u32::from_le_bytes(file.get(header + 8..header + 12)?.try_into().ok()?);
    let root = image.rva_to_offset(metadata_rva)?;
    if file.get(root..root + 4)? != b"BSJB" {
        return None;
    }
    let length = u32::from_le_bytes(file.get(root + 12..root + 16)?.try_into().ok()?) as usize;
    let text = file.get(root + 16..root + 16 + length.min(255))?;
    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    Some(String::from_utf8_lossy(&text[..end]).into_owned())
}

/// The runtime to run a program on, as the shim picks it: the first
/// version its configuration lists that is installed; with no list, the
/// version it was built against when that is installed. `installed`
/// answers for a runtime whether it is on the machine. Err: the versions
/// it would run on (none of them installed).
pub fn pick_runtime(config: Option<&str>, built_for: Option<&str>, installed: &mut dyn FnMut(&Runtime) -> bool) -> Result<Runtime, Vec<String>> {
    let listed = config.map(config_versions).unwrap_or_default();
    let wanted: Vec<String> = if listed.is_empty() { built_for.map(|v| vec![v.to_owned()]).unwrap_or_default() } else { listed };
    for version in &wanted {
        if let Some(runtime) = Runtime::of(version) {
            if installed(&runtime) {
                return Ok(runtime);
            }
        }
    }
    // No version known at all (no configuration, unreadable metadata):
    // the latest runtime, as the shim does.
    if wanted.is_empty() {
        let latest = Runtime::of("v4.0").expect("a version");
        if installed(&latest) {
            return Ok(latest);
        }
        return Err(vec![latest.version]);
    }
    Err(wanted)
}

/// A guest file's bytes.
fn read_guest(ctx: &ApiContext, path: &[u8]) -> Option<Vec<u8>> {
    let host = crt::resolve(ctx, path, FileOp::Read).ok()?;
    std::fs::read(host).ok()
}

/// OTW_TRACE_CLR: the shim's choices.
fn trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("OTW_TRACE_CLR").is_some())
}

/// The runtime this process's program runs on.
fn program_runtime(ctx: &ApiContext, x64: bool) -> Result<Runtime, Vec<String>> {
    let program = ctx.shared.borrow().program_path.clone();
    let mut config_path = program.clone();
    config_path.extend_from_slice(b".config");
    let config = read_guest(ctx, &config_path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let built_for = read_guest(ctx, &program).and_then(|file| metadata_version(&file));
    let picked = pick_runtime(config.as_deref(), built_for.as_deref(), &mut |runtime| {
        crt::resolve(ctx, runtime.path(x64).as_bytes(), FileOp::Read).is_ok_and(|host| host.is_file())
    });
    if trace() {
        eprintln!("[clr] {}: built for {built_for:?}, configuration {}, runtime {picked:?}", String::from_utf8_lossy(&program), if config.is_some() { "read" } else { "none" });
    }
    picked
}

/// A registry value the .NET Framework's installer writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Sz(&'static str),
    Dword(u32),
}

/// The .NET Framework 4.8 installer's registry keys that the runtime and
/// programs read (HKEY_LOCAL_MACHINE, the 64-bit view, or with `x64`
/// false the 32-bit one, `WOW6432Node`; from its MSI's Registry table):
/// where the framework is, the versions installed (`NDP\v4\Full`, what
/// installers check for .NET 4.x), and the target frameworks it serves
/// (`SKUs`: the shim refuses a program whose `.config` names a `sku` not
/// listed there). Keys alone have no values. The two views differ in the
/// framework's folder: a 32-bit process's shim reads `InstallRoot` and
/// loads the runtime from there (#444).
/// (path under HKLM\SOFTWARE, or under its WOW6432Node, value name, value)
pub fn installed_keys(x64: bool) -> Vec<(String, &'static str, Option<Value>)> {
    const NETFX: &str = "Microsoft\\.NETFramework";
    const NDP: &str = "Microsoft\\NET Framework Setup\\NDP";
    const RELEASE: u32 = 528_049;
    const VERSION: &str = "4.8.03761";
    let (root, install_path) = if x64 {
        (FRAMEWORK64, "C:\\WINDOWS\\Microsoft.NET\\Framework64\\v4.0.30319\\")
    } else {
        (FRAMEWORK32, "C:\\WINDOWS\\Microsoft.NET\\Framework\\v4.0.30319\\")
    };
    let mut keys: Vec<(String, &'static str, Option<Value>)> = vec![
        (NETFX.into(), "InstallRoot", Some(Value::Sz(root))),
        (format!("{NDP}\\v4.0"), "", Some(Value::Sz("deprecated"))),
        (format!("{NDP}\\v4.0\\Client"), "Version", Some(Value::Sz("4.0.0.0"))),
        (format!("{NDP}\\v4.0\\Client"), "Install", Some(Value::Dword(1))),
    ];
    for profile in ["Full", "Client"] {
        for key in [format!("{NDP}\\v4\\{profile}"), format!("{NDP}\\v4\\{profile}\\1033")] {
            keys.push((key.clone(), "Version", Some(Value::Sz(VERSION))));
            keys.push((key.clone(), "TargetVersion", Some(Value::Sz("4.0.0"))));
            keys.push((key.clone(), "Install", Some(Value::Dword(1))));
            keys.push((key.clone(), "Servicing", Some(Value::Dword(0))));
            keys.push((key.clone(), "Release", Some(Value::Dword(RELEASE))));
            if !key.ends_with("1033") {
                keys.push((key.clone(), "MSI", Some(Value::Dword(1))));
                keys.push((key, "InstallPath", Some(Value::Sz(install_path))));
            }
        }
    }
    let skus = [
        "Client", "Default", ".NETFramework,Version=v4.0", ".NETFramework,Version=v4.0,Profile=Client",
        ".NETFramework,Version=v4.0.1", ".NETFramework,Version=v4.0.1,Profile=Client", ".NETFramework,Version=v4.0.2",
        ".NETFramework,Version=v4.0.2,Profile=Client", ".NETFramework,Version=v4.0.3", ".NETFramework,Version=v4.0.3,Profile=Client",
        ".NETFramework,Version=v4.5", ".NETFramework,Version=v4.5.1", ".NETFramework,Version=v4.5.2", ".NETFramework,Version=v4.5.3",
        ".NETFramework,Version=v4.6", ".NETFramework,Version=v4.6.1", ".NETFramework,Version=v4.6.2", ".NETFramework,Version=v4.7",
        ".NETFramework,Version=v4.7.1", ".NETFramework,Version=v4.7.2", ".NETFramework,Version=v4.8",
    ];
    for sku in skus {
        keys.push((format!("{NETFX}\\v4.0.30319\\SKUs\\{sku}"), "", None));
    }
    keys
}

/// Whether the .NET Framework 4 is on drive C: (its 64-bit runtime, or
/// with `x64` false its 32-bit one).
pub fn framework_on_drive(x64: bool) -> bool {
    let path = Runtime::of("v4.0").expect("a version").path(x64);
    crt::host_path(path.as_bytes()).is_some_and(|host| host.is_file())
}

/// The functions Windows' MSCOREE exports by name (that of the .NET
/// Framework 4.0, 4.0.31106). Its few functions by ordinal alone are
/// private to Microsoft's shim: GetProcAddress finds none of them here
/// (the runtime asks for ordinal 142 and goes on without it).
pub const EXPORTS: &[&str] = &[
    "CLRCreateInstance", "CallFunctionShim", "CloseCtrs", "ClrCreateManagedInstance", "CoEEShutDownCOM", "CoInitializeCor",
    "CoInitializeEE", "CoUninitializeCor", "CoUninitializeEE", "CollectCtrs", "CorBindToCurrentRuntime", "CorBindToRuntime",
    "CorBindToRuntimeByCfg", "CorBindToRuntimeByPath", "CorBindToRuntimeByPathEx", "CorBindToRuntimeEx", "CorBindToRuntimeHost",
    "CorDllMainWorker", "CorExitProcess", "CorGetSvc", "CorIsLatestSvc", "CorMarkThreadInThreadPool", "CorTickleSvc",
    "CreateConfigStream", "CreateDebuggingInterfaceFromVersion", "CreateInterface", "DllCanUnloadNow", "DllGetClassObject",
    "DllRegisterServer", "DllUnregisterServer", "EEDllGetClassObjectFromClass", "EEDllRegisterServer", "EEDllUnregisterServer",
    "GetAssemblyMDImport", "GetCLRMetaHost", "GetCORRequiredVersion", "GetCORRootDirectory", "GetCORSystemDirectory",
    "GetCORVersion", "GetCompileInfo", "GetFileVersion", "GetHashFromAssemblyFile", "GetHashFromAssemblyFileW", "GetHashFromBlob",
    "GetHashFromFile", "GetHashFromFileW", "GetHashFromHandle", "GetHostConfigurationFile", "GetMetaDataInternalInterface",
    "GetMetaDataInternalInterfaceFromPublic", "GetMetaDataPublicInterfaceFromInternal", "GetPermissionRequests",
    "GetPrivateContextsPerfCounters", "GetProcessExecutableHeap", "GetRealProcAddress", "GetRequestedRuntimeInfo",
    "GetRequestedRuntimeVersion", "GetRequestedRuntimeVersionForCLSID", "GetStartupFlags", "GetTargetForVTableEntry",
    "GetTokenForVTableEntry", "GetVersionFromProcess", "GetXMLElement", "GetXMLElementAttribute", "GetXMLObject", "IEE",
    "InitErrors", "InitSSAutoEnterThread", "LoadLibraryShim", "LoadLibraryWithPolicyShim", "LoadStringRC", "LoadStringRCEx",
    "LockClrVersion", "LogHelp_LogAssert", "LogHelp_NoGuiOnAssert", "LogHelp_TerminateOnAssert", "MetaDataGetDispenser",
    "ND_CopyObjDst", "ND_CopyObjSrc", "ND_RI2", "ND_RI4", "ND_RI8", "ND_RU1", "ND_WI2", "ND_WI4", "ND_WI8", "ND_WU1", "OpenCtrs",
    "PostError", "ReOpenMetaDataWithMemory", "ReOpenMetaDataWithMemoryEx", "RunDll32ShimW", "RuntimeOSHandle", "RuntimeOpenImage",
    "RuntimeReleaseHandle", "SetTargetForVTableEntry", "StrongNameCompareAssemblies", "StrongNameErrorInfo", "StrongNameFreeBuffer",
    "StrongNameGetBlob", "StrongNameGetBlobFromImage", "StrongNameGetPublicKey", "StrongNameHashSize", "StrongNameKeyDelete",
    "StrongNameKeyGen", "StrongNameKeyGenEx", "StrongNameKeyInstall", "StrongNameSignatureGeneration",
    "StrongNameSignatureGenerationEx", "StrongNameSignatureSize", "StrongNameSignatureVerification",
    "StrongNameSignatureVerificationEx", "StrongNameSignatureVerificationFromImage", "StrongNameTokenFromAssembly",
    "StrongNameTokenFromAssemblyEx", "StrongNameTokenFromPublicKey", "TranslateSecurityAttributes", "UpdateError", "_CorDllMain",
    "_CorExeMain", "_CorExeMain2", "_CorImageUnloading", "_CorValidateImage",
];

/// MSCOREE's first ordinals, 17 to 27, are `mscoreei.dll`'s: the same
/// functions at the same numbers (InitErrors 17, PostError 18, ...,
/// ReOpenMetaDataWithMemory 23, CollectCtrs 25, CorDllMainWorker 26), and
/// 24 is one both export by ordinal alone, which clr.dll asks MSCOREE for
/// while it starts (without it the runtime fails with E_FAIL). Past 27
/// their numbering differs.
pub const SHARED_ORDINALS: core::ops::RangeInclusive<u16> = 17..=27;

/// Whether GetProcAddress finds `name` (`#n` for an ordinal) in MSCOREE.
pub fn exports(name: &str) -> bool {
    match name.strip_prefix('#').map(str::parse::<u16>) {
        Some(Ok(ordinal)) => SHARED_ORDINALS.contains(&ordinal),
        Some(Err(_)) => false,
        None => EXPORTS.contains(&name),
    }
}

/// The address of `name` in the .NET Framework's own shim (`shim`), for
/// an MSCOREE function OTW has not got of its own: Windows' MSCOREE hands
/// its functions on to it since .NET 4 (the runtime
/// looks up `CreateConfigStream`, `GetCORSystemDirectory` and others in
/// MSCOREE with GetProcAddress). None when the function is OTW's, or one
/// MSCOREE does not export by that name.
pub fn forwarded(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str) -> Option<u32> {
    let import = match name.strip_prefix('#') {
        Some(ordinal) => ImportName::Ordinal(ordinal.parse().ok()?),
        None => ImportName::ByName(name.to_owned()),
    };
    if !exports(name) || arg_count(&import).is_some() {
        return None;
    }
    let x64 = memory.ptr_size() == 8;
    let base = shim(ctx, memory, x64).ok()?;
    let address = module::proc_address(ctx, memory, base, &import, 0);
    if trace() {
        eprintln!("[clr] MSCOREE!{name}: mscoreei.dll's, at {address:x?}");
    }
    address
}

/// The argument count of an MSCOREE function OTW has of its own: the
/// same for a 64-bit caller and a 32-bit one (`stdcall`, which removes
/// its stack slots; `_CorExeMain` takes none).
pub fn arg_count(name: &ImportName) -> Option<usize> {
    Some(match name.as_str()? {
        "_CorExeMain" => 0,
        _ => return None,
    })
}

/// A call of an MSCOREE function, from a 64-bit program or a 32-bit one
/// (built for x86, or "Any CPU, prefer 32-bit": `kernel::clrimage`
/// leaves those 32-bit, and their entry stub jumps here).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &ImportName, _args: &[u64]) -> Option<ApiOutcome> {
    let x64 = memory.ptr_size() == 8;
    match name.as_str()? {
        "_CorExeMain" => Some(cor_exe_main(ctx, memory, x64)),
        _ => None,
    }
}

/// The .NET Framework's own shim, `mscoreei.dll` of the latest framework
/// installed (4.x, which also starts the 2.0 runtime): the DLL Windows'
/// MSCOREE hands its work on to. Its handle, or why it did not load.
fn shim(ctx: &ApiContext, memory: &mut dyn GuestMemory, x64: bool) -> Result<u32, String> {
    let latest = Runtime::of("v4.0").expect("a version");
    let path = format!("{}\\mscoreei.dll", latest.folder(x64));
    module::load_library(ctx, memory, &path, 0).map_err(|error| format!("{path} did not load: error {error}"))
}

/// `_CorExeMain`: run the program on the runtime it asks for. The shim
/// (`mscoreei.dll`) reads its configuration, loads the runtime, gives it
/// its runtime information (clr.dll's `SetRuntimeInfo`) and runs the
/// program; the runtime ends the process when `Main` returns. A program
/// none of whose runtimes is installed does not start.
fn cor_exe_main(ctx: &ApiContext, memory: &mut dyn GuestMemory, x64: bool) -> ApiOutcome {
    let exit = |code: u32| ApiOutcome { value: code, wide: None, arg_count: 0, exit_code: Some(code) };
    // CLR_E_SHIM_RUNTIMELOAD
    const RUNTIME_LOAD: u32 = 0x8013_1700;
    if let Err(versions) = program_runtime(ctx, x64) {
        eprintln!(".NET Framework Initialization Error: To run this application, you first must install one of the following versions of the .NET Framework: {}", versions.join(", "));
        return exit(RUNTIME_LOAD);
    }
    let base = match shim(ctx, memory, x64) {
        Ok(base) => base,
        Err(error) => {
            eprintln!("[clr] {error}");
            return exit(RUNTIME_LOAD);
        }
    };
    let Some(entry) = module::proc_address(ctx, memory, base, &ImportName::ByName("_CorExeMain".into()), 0) else {
        eprintln!("[clr] mscoreei.dll has no _CorExeMain");
        return exit(RUNTIME_LOAD);
    };
    if trace() {
        eprintln!("[clr] mscoreei.dll at {base:#x}: _CorExeMain at {entry:#x}");
    }
    let code = memory.call_guest_at(entry as u64, &[]).unwrap_or(0) as u32;
    exit(code)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    #[test]
    fn mscoree_is_the_systems_and_its_entry_point_otws() {
        // Part of Windows (the .NET Framework's installer leaves it to
        // the system): never a genuine copy from disk, and a program
        // importing it starts.
        assert!(crate::win32::module::subsystem_only("MSCOREE.DLL"));
        assert!(crate::win32::dlls::builtin_dll("mscoree.dll"));
        assert!(crate::win32::kernel32::system_module_handle("mscoree").is_some());
        let entry = ImportName::ByName("_CorExeMain".into());
        assert!(crate::win32::has_implementation("mscoree.dll", &entry));
        let ctx = ApiContext::default();
        assert_eq!(crate::win32::x64::arg_count(&ctx, "mscoree.dll", &entry), Some(0));
        // A 32-bit program's entry stub jumps to it too (#444): stdcall,
        // no arguments.
        assert_eq!(crate::win32::arg_count("mscoree.dll", &entry), Some(0));
        assert_eq!(crate::win32::arg_count("MSCOREE.DLL", &ImportName::ByName("CreateConfigStream".into())), None);
        // The rest is the runtime's shim's (`forwarded`).
        assert_eq!(arg_count(&ImportName::ByName("CreateConfigStream".into())), None);
        assert!(crate::win32::kernel32::exports("MSCOREE.DLL", "CreateConfigStream"));
        // clr.dll asks for ordinal 142, which Windows 7's MSCOREE has not
        // got: mscoreei.dll's ordinal 142 is another function
        // (_CorExeMain2), and called in its place it crashed the runtime.
        assert!(!crate::win32::kernel32::exports("MSCOREE.DLL", "#142"));
        // Its ordinal 24 is mscoreei.dll's 24 (the runtime needs it).
        assert!(crate::win32::kernel32::exports("MSCOREE.DLL", "#24"));
        assert!(!crate::win32::kernel32::exports("MSCOREE.DLL", "#28"));
        assert!(!crate::win32::kernel32::exports("MSCOREE.DLL", "RegisterShimImplCallback"), "mscoreei's own, not MSCOREE's");
    }

    #[test]
    fn versions_name_the_runtime_they_run_on() {
        let v4 = Runtime { version: "v4.0.30319".into(), dll: "clr.dll" };
        assert_eq!(Runtime::of("v4.0"), Some(v4.clone()));
        assert_eq!(Runtime::of("v4.0.30319"), Some(v4.clone()));
        assert_eq!(Runtime::of(" v4.8 "), Some(v4.clone()));
        assert_eq!(Runtime::of("v2.0.50727").map(|r| r.dll), Some("mscorwks.dll"));
        assert_eq!(Runtime::of("v1.1.4322").map(|r| r.version), Some("v1.1.4322".into()));
        assert_eq!(Runtime::of("v3.5"), None, "3.5 is a framework on the 2.0 runtime, never a runtime version");
        assert_eq!(Runtime::of("4.0"), None);
        assert_eq!(v4.path(true), "C:\\WINDOWS\\Microsoft.NET\\Framework64\\v4.0.30319\\clr.dll");
        assert_eq!(v4.path(false), "C:\\WINDOWS\\Microsoft.NET\\Framework\\v4.0.30319\\clr.dll");
    }

    #[test]
    fn a_config_lists_its_supported_runtimes_in_order() {
        // What the .NET SDK writes beside a program built for net48.
        let sdk = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<configuration>\n  <startup>\n    <supportedRuntime version=\"v4.0\" sku=\".NETFramework,Version=v4.8\" />\n  </startup>\n</configuration>\n";
        assert_eq!(config_versions(sdk), vec!["v4.0".to_owned()]);
        let both = "<configuration><startup useLegacyV2RuntimeActivationPolicy='true'>\
            <supportedRuntime version='v2.0.50727'/><SupportedRuntime  Version = \"v4.0\"/></startup></configuration>";
        assert_eq!(config_versions(both), vec!["v2.0.50727".to_owned(), "v4.0".to_owned()]);
        // .NET 1.0's element, used only without supportedRuntime.
        let old = "<configuration><startup><requiredRuntime version=\"v1.0.3705\" safemode=\"true\"/></startup></configuration>";
        assert_eq!(config_versions(old), vec!["v1.0.3705".to_owned()]);
        // Outside <startup> it means nothing; `sku` is not `version`.
        assert!(config_versions("<configuration><runtime><supportedRuntime version=\"v4.0\"/></runtime></configuration>").is_empty());
        assert!(config_versions("<configuration><startup><supportedRuntime sku=\"x\"/></startup></configuration>").is_empty());
    }

    #[test]
    fn the_version_a_program_was_built_for_is_its_metadata_roots() {
        let program = crate::kernel::clrimage::testing::csc(1, false, false);
        assert_eq!(metadata_version(&program).as_deref(), Some("v4.0.30319"));
        // And of the image it runs as.
        let x64 = crate::kernel::clrimage::as_x64_program(&program).unwrap();
        assert_eq!(metadata_version(&x64).as_deref(), Some("v4.0.30319"));
        assert_eq!(metadata_version(&crate::kernel::pe::testing::pe(true, false, &[], &[])), None);
    }

    #[test]
    fn the_runtime_is_the_first_listed_that_is_installed() {
        let v4_only = &mut |runtime: &Runtime| runtime.dll == "clr.dll";
        let config = "<configuration><startup><supportedRuntime version=\"v2.0.50727\"/><supportedRuntime version=\"v4.0\"/></startup></configuration>";
        assert_eq!(pick_runtime(Some(config), Some("v2.0.50727"), v4_only).map(|r| r.version), Ok("v4.0.30319".into()));
        // No configuration: the version it was built for.
        assert_eq!(pick_runtime(None, Some("v4.0.30319"), v4_only).map(|r| r.version), Ok("v4.0.30319".into()));
        // A .NET 2.0 program with no configuration does not roll forward
        // to 4.0: Windows asks for .NET 3.5 instead.
        assert_eq!(pick_runtime(None, Some("v2.0.50727"), v4_only), Err(vec!["v2.0.50727".to_owned()]));
        let v2_config = "<configuration><startup><supportedRuntime version=\"v2.0.50727\"/></startup></configuration>";
        assert_eq!(pick_runtime(Some(v2_config), Some("v4.0.30319"), v4_only), Err(vec!["v2.0.50727".to_owned()]));
        // Nothing known: the latest.
        assert_eq!(pick_runtime(None, None, v4_only).map(|r| r.version), Ok("v4.0.30319".into()));
        assert_eq!(pick_runtime(None, None, &mut |_| false), Err(vec!["v4.0.30319".to_owned()]));
    }

    /// A process's memory that maps a DLL where it asks to be and notes
    /// the calls into the program, each returning `result`.
    struct Process {
        memory: crate::win32::nt6::testing::Sparse,
        calls: Vec<(u64, Vec<u64>)>,
        result: u64,
    }

    impl GuestMemory for Process {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.memory.ptr_size()
        }
        fn map_region(&mut self, preferred: u32, _size: u32) -> Option<u32> {
            Some(preferred)
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            self.calls.push((func, args.to_vec()));
            Some(self.result)
        }
    }

    /// What the real-program tests of the .NET Framework 4.8 ran through
    /// (#57, #444): a program's `_CorExeMain` is the `_CorExeMain` of the
    /// framework's own shim, `mscoreei.dll` of the process's width
    /// (`Framework64` for a 64-bit process, `Framework` for a 32-bit one,
    /// built for x86 or "Any CPU, prefer 32-bit"), and what that returns
    /// (`Main`'s return value, 42 in those programs) is the process's exit
    /// code; a native host's `GetProcAddress(mscoree, "CLRCreateInstance")`
    /// gets the shim's function of its width, while `_CorExeMain` stays
    /// OTW's. Without a runtime the program can run on, nothing of it runs.
    #[test]
    fn cor_exe_main_and_the_hosting_api_are_the_frameworks_shims_of_the_process_width() {
        use crate::kernel::pe::testing::pe;
        let root = crt::TestDir::drive("mscoree-shim").kept();
        std::fs::create_dir_all(root.join("APPS")).unwrap();
        std::fs::write(root.join("APPS/hello.exe"), b"MZ").unwrap();
        let entry = ImportName::ByName("_CorExeMain".into());
        let process = |x64: bool| {
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = x64;
            ctx.shared.borrow_mut().program_path = b"C:\\APPS\\hello.exe".to_vec();
            (ctx, Process { memory: crate::win32::nt6::testing::Sparse::new(if x64 { 8 } else { 4 }), calls: Vec::new(), result: 42 })
        };
        // No framework on the drive: CLR_E_SHIM_RUNTIMELOAD, nothing called.
        for x64 in [true, false] {
            let (ctx, mut memory) = process(x64);
            let outcome = call(&ctx, &mut memory, &entry, &[]).expect("_CorExeMain is OTW's");
            assert_eq!((outcome.exit_code, outcome.arg_count), (Some(0x8013_1700), 0), "x64 {x64}");
            assert!(memory.calls.is_empty());
            assert_eq!(forwarded(&ctx, &mut memory, "CLRCreateInstance"), None, "no shim to hand it to");
        }
        // Both frameworks installed: each has its runtime and its shim.
        for (x64, folder) in [(true, "Framework64"), (false, "Framework")] {
            let dir = root.join("WINDOWS/Microsoft.NET").join(folder).join("v4.0.30319");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("clr.dll"), b"MZ").unwrap();
            std::fs::write(dir.join("mscoreei.dll"), pe(x64, true, &[], &["CLRCreateInstance", "_CorExeMain"])).unwrap();
        }
        for (x64, folder) in [(true, "Framework64"), (false, "Framework")] {
            let (ctx, mut memory) = process(x64);
            let outcome = call(&ctx, &mut memory, &entry, &[]).unwrap();
            assert_eq!(outcome.exit_code, Some(42), "what the shim's _CorExeMain returned ends the process (x64 {x64})");
            let shim = {
                let modules = ctx.modules.borrow();
                let module = modules.iter().find(|m| m.name.eq_ignore_ascii_case("mscoreei.dll")).expect("the shim is loaded");
                let path = String::from_utf8_lossy(&module.path).to_ascii_lowercase();
                assert_eq!(path, format!("c:\\windows\\microsoft.net\\{folder}\\v4.0.30319\\mscoreei.dll").to_ascii_lowercase());
                module.image_base
            };
            let export = |memory: &mut Process, name: &str| module::proc_address(&ctx, memory, shim, &ImportName::ByName(name.into()), 0).unwrap();
            let main = export(&mut memory, "_CorExeMain");
            assert_eq!(memory.calls, [(u64::from(main), vec![])], "the shim's _CorExeMain, with no arguments");
            // The hosting API a native host looks up in MSCOREE.
            let create = export(&mut memory, "CLRCreateInstance");
            assert!(crate::win32::kernel32::exports("MSCOREE.DLL", "CLRCreateInstance"));
            assert_eq!(forwarded(&ctx, &mut memory, "CLRCreateInstance"), Some(create));
            assert_eq!(forwarded(&ctx, &mut memory, "_CorExeMain"), None, "OTW's own");
            assert_eq!(forwarded(&ctx, &mut memory, "RegisterShimImplCallback"), None, "not MSCOREE's");
            // A function the fake shim has not got is not found.
            assert_eq!(forwarded(&ctx, &mut memory, "GetCLRMetaHost"), None);
        }
        // A program whose .config asks for a runtime that is not there.
        std::fs::write(root.join("APPS/hello.exe.config"), "<configuration><startup><supportedRuntime version=\"v2.0.50727\"/></startup></configuration>").unwrap();
        let (ctx, mut memory) = process(true);
        assert_eq!(call(&ctx, &mut memory, &entry, &[]).unwrap().exit_code, Some(0x8013_1700));
        assert!(memory.calls.is_empty());
        crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
