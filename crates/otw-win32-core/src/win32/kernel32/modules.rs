//! The system DLLs' handles and names, import thunks, API sets, and a module's path and subsystem version.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::comctl32::{COMCTL32_HANDLE32, COMCTL32_HANDLE64};

/// Synthetic module handles for system DLLs implemented in Rust.
fn system_module(name: &str) -> Option<u32> {
    let base = name.to_ascii_lowercase();
    let base = base.trim_end_matches(".dll").trim_end_matches(".drv");
    Some(match base {
        "shlwapi" => 0xBFB8_0000,
        "oleacc" => 0xBFB0_0000,
        "winspool" => 0xBFA8_0000,
        // An image too, whose imports programs walk (#2911).
        "comctl32" => COMCTL32_HANDLE32,
        "kernel32" => crate::kernel::memory::KERNEL32_HANDLE32,
        "user32" => crate::kernel::memory::USER32_HANDLE32,
        // The image of the system call stubs USER32's message waits are
        // in (`nt::win32u`, #1602).
        "win32u" => crate::kernel::memory::WIN32U_HANDLE32,
        "gdi32" => 0xBFF3_0000,
        "advapi32" => 0xBFEF_0000,
        "shell32" => 0xBFE0_0000,
        "comdlg32" => 0xBFE8_0000,
        "ole32" => 0xBFD0_0000,
        "oleaut32" => 0xBFC8_0000,
        "msvcrt20" => 0xBFC0_0000,
        "rpcrt4" => 0xBF98_0000,
        "advpack" => 0xBF90_0000,
        "version" => 0xBF88_0000,
        "mpr" => 0xBF84_0000,
        "riched32" => 0xBF80_0000,
        "lz32" => 0xBF7C_0000,
        "wsock32" | "winsock" => 0xBF78_0000,
        "imm32" => 0xBF74_0000,
        "uxtheme" => 0xBF70_0000,
        "dwmapi" => 0xBF6C_0000,
        "bcrypt" => 0xBF68_0000,
        "crypt32" => 0xBF64_0000,
        "wintrust" => 0xBF60_0000,
        "sensapi" => 0xBF5C_0000,
        "msimg32" => 0xBF58_0000,
        "dbghelp" => 0xBF54_0000,
        "combase" => 0xBF48_0000,
        "ntdll" => crate::kernel::memory::NTDLL_HANDLE,
        "winmm" => 0xBF44_0000,
        "ws2_32" => 0xBF40_0000,
        "iphlpapi" => 0xBF3C_0000,
        "secur32" => 0xBF38_0000,
        "setupapi" => 0xBF34_0000,
        "msi" => 0xBF30_0000,
        "uiautomationcore" => 0xBF2C_0000,
        "hid" => 0xBF28_0000,
        "urlmon" => 0xBF24_0000,
        "ncrypt" => 0xBF20_0000,
        "avrt" => 0xBF1C_0000,
        "dsound" => 0xBE50_0000,
        "wtsapi32" => 0xBF18_0000,
        "netapi32" => 0xBF14_0000,
        "dnsapi" => 0xBF10_0000,
        // DHCP's client API (`nt6::dhcpcsvc`, #637).
        "dhcpcsvc" => 0xBE44_0000,
        "userenv" => 0xBF0C_0000,
        "dxgi" => 0xBF08_0000,
        "d3d11" => 0xBF04_0000,
        "d3d9" => 0xBF00_0000,
        "dcomp" => 0xBEFC_0000,
        "propsys" => 0xBEF8_0000,
        "shcore" => 0xBEF4_0000,
        "winhttp" => 0xBEF0_0000,
        "wininet" => 0xBEEC_0000,
        "psapi" => 0xBEE8_0000,
        "powrprof" => 0xBEE4_0000,
        "mfplat" => 0xBEE0_0000,
        "bcryptprimitives" => 0xBEDC_0000,
        "cryptbase" => 0xBED8_0000,
        "ktmw32" => 0xBED4_0000,
        "msctf" => 0xBED0_0000,
        "d2d1" => 0xBECC_0000,
        "dwrite" => 0xBEC8_0000,
        "credui" => 0xBEC4_0000,
        "wevtapi" => 0xBEC0_0000,
        "wer" => 0xBEBC_0000,
        "xinput1_4" => 0xBEB8_0000,
        "mf" => 0xBEB4_0000,
        "mfreadwrite" => 0xBEB0_0000,
        "d3dcompiler_47" => 0xBEAC_0000,
        "dbgcore" => 0xBEA8_0000,
        "sspicli" => 0xBEA4_0000,
        "wldp" => 0xBEA0_0000,
        "profapi" => 0xBE9C_0000,
        "gdiplus" => 0xBE98_0000,
        // The Windows Imaging Component (WPF's codecs: `wic.rs`).
        "windowscodecs" => 0xBE34_0000,
        "windows.storage" => 0xBE94_0000,
        "cfgmgr32" => 0xBE90_0000,
        "devobj" => 0xBE8C_0000,
        "mswsock" => 0xBE88_0000,
        "nsi" => 0xBE84_0000,
        "apphelp" => 0xBE80_0000,
        "cabinet" => 0xBE7C_0000,
        "riched20" => 0xBE78_0000,
        "msftedit" => 0xBE74_0000,
        // The C runtime by its own name (the .NET runtime's P/Invokes).
        "ucrtbase" => 0xBE70_0000,
        "opengl32" => 0xBE40_0000,
        "glu32" => 0xBE3C_0000,
        // Uniscribe (`usp10` in the DirectWrite family's crate, #718).
        "usp10" => 0xBE30_0000,
        // ICU, part of Windows since 10 1703 (`icu` in the DirectWrite
        // family's crate): icuuc.dll (#1875); not the combined icu.dll,
        // which .NET would take for the whole of ICU.
        "icuuc" => 0xBE2C_0000,
        // ICU's calendars (`icu::calendar`, the MariaDB server, #2877).
        "icuin" => 0xBE18_0000,
        // The debugger engine (DebugCreate, `dbghelp::debug`, #1875).
        "dbgeng" => 0xBE24_0000,
        // The IDN and normalization functions KERNEL32 has too (#2622).
        "normaliz" => 0xBE28_0000,
        // The .NET Framework's shim (`mscoree.rs`), part of Windows.
        "mscoree" => 0xBE60_0000,
        // The XML reader (`xmllite` in the COM crate, #2901).
        "xmllite" => 0xBE1C_0000,
        // Its functions are the subsystem's (`msvcrt.rs`); programs that
        // load it themselves (UPX-packed ones) get them too.
        "msvcrt" => 0xBE6C_0000,
        // The API sets' DLL (`api-ms-win-core-*`): KERNEL32's functions,
        // and a few it does not export (`KERNELBASE_ONLY`).
        "kernelbase" => KERNELBASE_HANDLE,
        // AUTHZ's access checks (`security::api::authz`, #2210).
        "authz" => 0xBE64_0000,
        // The Restart Manager (`rstrtmgr`, #1866).
        "rstrtmgr" => 0xBE68_0000,
        // The keyboard layout DLLs (`kbddll`, #2164).
        _ => return crate::win32::kbddll::module_handle(base),
    })
}

/// DLL name behind a synthetic system module handle of this process
/// (`process_module_handle`).
pub fn process_module_name(ctx: &ApiContext, handle: u32) -> Option<&'static str> {
    let large = ctx.shared.borrow().large_address_aware;
    system_module_name(crate::kernel::memory::system_handle32_of(handle, large))
}

/// DLL name behind a synthetic system module handle.
pub fn system_module_name(handle: u32) -> Option<&'static str> {
    Some(match handle {
        0xBFF7_0000 | crate::kernel::memory::KERNEL32_HANDLE64 => "KERNEL32.dll",
        KERNELBASE_HANDLE | crate::kernel::memory::KERNELBASE_HANDLE64 => "KERNELBASE.dll",
        crate::kernel::memory::USER32_HANDLE32 | crate::kernel::memory::USER32_HANDLE64 => "USER32.dll",
        crate::kernel::memory::WIN32U_HANDLE32 | crate::kernel::memory::WIN32U_HANDLE64 => "win32u.dll",
        0xBFF3_0000 => "GDI32.dll",
        0xBFEF_0000 => "ADVAPI32.dll",
        0xBFE0_0000 => "SHELL32.dll",
        0xBFE8_0000 => "COMDLG32.dll",
        0xBFD0_0000 => "OLE32.dll",
        0xBFC8_0000 => "OLEAUT32.dll",
        0xBFC0_0000 => "MSVCRT20.dll",
        0xBFB8_0000 => "SHLWAPI.dll",
        0xBFB0_0000 => "OLEACC.dll",
        0xBFA8_0000 => "WINSPOOL.DRV",
        COMCTL32_HANDLE32 | COMCTL32_HANDLE64 => "COMCTL32.dll",
        0xBF98_0000 => "RPCRT4.dll",
        0xBF90_0000 => "ADVPACK.dll",
        0xBF88_0000 => "VERSION.dll",
        0xBF84_0000 => "MPR.dll",
        0xBF80_0000 => "RICHED32.dll",
        0xBF7C_0000 => "LZ32.dll",
        0xBF78_0000 => "WSOCK32.dll",
        0xBF74_0000 => "IMM32.dll",
        0xBF70_0000 => "UxTheme.dll",
        0xBF6C_0000 => "dwmapi.dll",
        0xBF68_0000 => "bcrypt.dll",
        0xBF64_0000 => "CRYPT32.dll",
        0xBF60_0000 => "WINTRUST.dll",
        0xBF5C_0000 => "SensApi.dll",
        0xBF58_0000 => "MSIMG32.dll",
        0xBF54_0000 => "dbghelp.dll",
        0xBF48_0000 => "combase.dll",
        crate::kernel::memory::NTDLL_HANDLE => "ntdll.dll",
        0xBF44_0000 => "WINMM.dll",
        0xBF40_0000 => "WS2_32.dll",
        0xBF3C_0000 => "IPHLPAPI.DLL",
        0xBF38_0000 => "Secur32.dll",
        0xBF34_0000 => "SETUPAPI.dll",
        0xBF30_0000 => "msi.dll",
        0xBF2C_0000 => "UIAutomationCore.dll",
        0xBF28_0000 => "HID.DLL",
        0xBF24_0000 => "urlmon.dll",
        0xBF20_0000 => "ncrypt.dll",
        0xBF1C_0000 => "AVRT.dll",
        0xBE50_0000 => "DSOUND.dll",
        0xBF18_0000 => "WTSAPI32.dll",
        0xBF14_0000 => "NETAPI32.dll",
        0xBF10_0000 => "DNSAPI.dll",
        0xBE44_0000 => "dhcpcsvc.DLL",
        0xBF0C_0000 => "USERENV.dll",
        0xBF08_0000 => "dxgi.dll",
        0xBF04_0000 => "d3d11.dll",
        0xBF00_0000 => "d3d9.dll",
        0xBEFC_0000 => "dcomp.dll",
        0xBEF8_0000 => "PROPSYS.dll",
        0xBEF4_0000 => "SHCORE.dll",
        0xBEF0_0000 => "WINHTTP.dll",
        0xBEEC_0000 => "WININET.dll",
        0xBEE8_0000 => "PSAPI.DLL",
        0xBEE4_0000 => "POWRPROF.dll",
        0xBEE0_0000 => "MFPlat.DLL",
        0xBEDC_0000 => "bcryptprimitives.dll",
        0xBED8_0000 => "CRYPTBASE.dll",
        0xBED4_0000 => "ktmw32.dll",
        0xBED0_0000 => "MSCTF.dll",
        0xBECC_0000 => "d2d1.dll",
        0xBEC8_0000 => "DWrite.dll",
        0xBEC4_0000 => "credui.dll",
        0xBEC0_0000 => "wevtapi.dll",
        0xBEBC_0000 => "wer.dll",
        0xBEB8_0000 => "XINPUT1_4.dll",
        0xBEB4_0000 => "MF.dll",
        0xBEB0_0000 => "MFReadWrite.dll",
        0xBEAC_0000 => "D3DCOMPILER_47.dll",
        0xBEA8_0000 => "dbgcore.dll",
        0xBEA4_0000 => "SSPICLI.DLL",
        0xBEA0_0000 => "wldp.dll",
        0xBE9C_0000 => "profapi.dll",
        0xBE98_0000 => "gdiplus.dll",
        0xBE34_0000 => "WindowsCodecs.dll",
        0xBE94_0000 => "windows.storage.dll",
        0xBE90_0000 => "CFGMGR32.dll",
        0xBE8C_0000 => "DEVOBJ.dll",
        0xBE88_0000 => "mswsock.dll",
        0xBE84_0000 => "NSI.dll",
        0xBE80_0000 => "apphelp.dll",
        0xBE7C_0000 => "Cabinet.dll",
        0xBE78_0000 => "RICHED20.dll",
        0xBE74_0000 => "MSFTEDIT.dll",
        0xBE70_0000 => "ucrtbase.dll",
        0xBE40_0000 => "OPENGL32.dll",
        0xBE3C_0000 => "GLU32.dll",
        0xBE30_0000 => "USP10.dll",
        0xBE2C_0000 => "icuuc.dll",
        0xBE24_0000 => "dbgeng.dll",
        0xBE28_0000 => "Normaliz.dll",
        0xBE60_0000 => "MSCOREE.DLL",
        0xBE6C_0000 => "MSVCRT.dll",
        0xBE64_0000 => "AUTHZ.dll",
        0xBE68_0000 => "RstrtMgr.DLL",
        0xBE1C_0000 => "xmllite.dll",
        0xBE18_0000 => "icuin.dll",
        _ => return crate::win32::kbddll::module_name(handle),
    })
}

/// Number of dynamic thunk slots reserved by the VM.
pub const DYNAMIC_SLOTS: usize = 16384;

/// Give a Rust-implemented function a guest-callable address for
/// GetProcAddress, using a reserved dynamic thunk slot.
pub fn dynamic_thunk(ctx: &ApiContext, dll: &str, name: &str) -> Option<u32> {
    // (A function Windows exports from `dll` too: its owner's thunk, #2486.)
    let dll = crate::win32::also_exported::owner(dll, name).unwrap_or(dll);
    let import = match name.strip_prefix('#').and_then(|n| n.parse::<u16>().ok()) {
        Some(ordinal) => crate::kernel::pe::ImportName::Ordinal(ordinal),
        None => crate::kernel::pe::ImportName::ByName(name.to_owned()),
    };
    let x64 = ctx.shared.borrow().x64;
    if x64 {
        crate::win32::x64::arg_count(ctx, dll, &import)?;
    } else {
        crate::win32::arg_count(dll, &import)?;
    }
    // (NTDLL's Zw names have their Nt functions' addresses, #2255.)
    let name = crate::win32::zwnames::nt_import(&import).and_then(|nt| nt.as_str()).unwrap_or(name);
    import_thunk(ctx, dll, name)
}

/// A dynamic thunk for `dll!name` (`#n` for an ordinal), implemented or
/// not: calling an unimplemented one stops the program with its name.
pub fn import_thunk(ctx: &ApiContext, dll: &str, name: &str) -> Option<u32> {
    let base = ctx.builtin.get("__dynamic_base").copied()?;
    let key = (dll.to_ascii_lowercase(), name.to_owned());
    let mut shared = ctx.shared.borrow_mut();
    // (The program's own import of it is the function too, #2530.)
    if let Some(thunk) = shared.sysaddr.thunk(dll, name) {
        return Some(thunk);
    }
    if let Some(index) = shared.dynamic_index.get(&key) {
        return Some(base + *index as u32 * crate::kernel::iat::THUNK_STRIDE);
    }
    if shared.dynamic_imports.len() >= DYNAMIC_SLOTS {
        return None;
    }
    let index = shared.dynamic_imports.len();
    shared.dynamic_imports.push((dll.to_owned(), name.to_owned()));
    shared.dynamic_resolved.push(super::super::dynamic_target(dll, name));
    shared.dynamic_index.insert(key, index);
    Some(base + index as u32 * crate::kernel::iat::THUNK_STRIDE)
}

/// The synthetic handle of a DLL the subsystem implements.
pub fn system_module_handle(name: &str) -> Option<u32> {
    system_module(name)
}

/// The handle of a DLL the subsystem implements, in this process: in a
/// 64-bit one KERNEL32 is its image of headers and exports
/// (`memory::KERNEL32_HANDLE64`), not Windows 95's handle, which lies in
/// its memory pool (Firefox reads KERNEL32's headers at its handle); in a
/// large-address-aware 32-bit one they are below 2 GiB
/// (`memory::system_handle32`, #250).
pub fn process_module_handle(ctx: &ApiContext, name: &str) -> Option<u32> {
    let handle = system_module(name)?;
    if !ctx.shared.borrow().x64 {
        let large = ctx.shared.borrow().large_address_aware;
        return Some(crate::kernel::memory::system_handle32(handle, large));
    }
    Some(match handle {
        0xBFF7_0000 => crate::kernel::memory::KERNEL32_HANDLE64,
        KERNELBASE_HANDLE => crate::kernel::memory::KERNELBASE_HANDLE64,
        // Their images of headers (and stubs, #1602) above KERNELBASE's.
        crate::kernel::memory::USER32_HANDLE32 => crate::kernel::memory::USER32_HANDLE64,
        crate::kernel::memory::WIN32U_HANDLE32 => crate::kernel::memory::WIN32U_HANDLE64,
        COMCTL32_HANDLE32 => COMCTL32_HANDLE64,
        _ => handle,
    })
}

/// KERNELBASE's handle in a 32-bit process.
pub const KERNELBASE_HANDLE: u32 = crate::kernel::memory::KERNELBASE_HANDLE32;

/// Functions OTW serves with KERNEL32's that Windows' KERNEL32.dll does
/// not export: only KERNELBASE.dll and its API set
/// (`api-ms-win-core-synch-l1-2-0.dll`) have them. Programs rely on
/// GetProcAddress(kernel32, ...) failing for them: VLC 3's libvlccore
/// looks WaitOnAddress up in KERNEL32, and only when it is not there
/// sets up the condition variables it then uses (#126).
const KERNELBASE_ONLY: &[&str] =
    &["WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll", "MapViewOfFileNuma2", "MapViewOfFile2", "UnmapViewOfFile2",
        // (`va1995.c`: KERNELBASE's; #2349.)
        "MapViewOfFile3", "MapViewOfFile3FromApp",
        // (`dl2128.c`, #2128.)
        "QueryOptionalDelayLoadedAPI",
        // (`fib2152.c va2 exports: fromapp 1 kernel32-fromapp 0`, #2152.)
        "VirtualAlloc2FromApp",
        // (`kern2260.c cmp there 1 1 in kernel32 0`, #2260.)
        "CompareObjectHandles",
        "OpenFileMappingFromApp", "VirtualAllocFromApp", "VirtualProtectFromApp", "CreateFileMapping2"];

/// Whether GetProcAddress finds `name` in the subsystem's DLL `dll`
/// (as `system_module_name` names it): not KERNELBASE's own functions in
/// KERNEL32, nor KERNEL32's in USER32.
pub fn exports(dll: &str, name: &str) -> bool {
    // OTW counts a function's arguments by its name alone, so USER32 seemed
    // to have KERNEL32's (#1605). A program that asks one DLL after the
    // other for a function got a thunk that did nothing: AutoHotkey asks
    // USER32 first, and its setup took no path, as USER32's
    // GetFullPathNameW answered 0 (#3004).
    if dll.eq_ignore_ascii_case("USER32.dll") {
        use crate::win32::system_exports::has;
        let in_either = |dll: &str| has(dll, name, false) || has(dll, name, true);
        return !in_either("kernel32.dll") || in_either("user32.dll");
    }
    if crate::win32::mscoree::is_mscoree(dll) {
        return crate::win32::mscoree::exports(name);
    }
    // The extension functions WSAIoctl hands out that mswsock.dll does not
    // export by name (`bind1246.c ex1531`, #1531).
    if dll.eq_ignore_ascii_case("mswsock.dll") && matches!(name, "ConnectEx" | "DisconnectEx" | "WSARecvMsg") {
        return false;
    }
    !(dll.eq_ignore_ascii_case("KERNEL32.dll") && KERNELBASE_ONLY.contains(&name))
}

/// The DLL an API set name (`api-ms-win-core-synch-l1-2-0.dll`) or
/// `KERNELBASE.dll` is, for its module handle: KERNELBASE where the
/// functions are KERNEL32's (`win32::api_set_host` names the DLL whose
/// functions serve the calls).
pub fn api_set_module(name: &str) -> Option<&'static str> {
    crate::win32::api_set_host(name).map(|host| if host == "KERNEL32.dll" { "KERNELBASE.dll" } else { host })
}

/// What GetModuleFileName writes into a buffer of `size` characters, what
/// it returns, and whether the path was cut short: as Windows XP and
/// later, a path that does not fit is cut to `size - 1` characters (and
/// its zero) and `size` is returned — callers grow the buffer until the
/// result is less than its size.
pub fn module_file_name(path: &[u8], size: u32) -> (Vec<u8>, u32, bool) {
    if size == 0 {
        return (Vec::new(), 0, true);
    }
    let fits = (path.len() as u32) < size;
    let kept = if fits { path.len() } else { size as usize - 1 };
    let mut bytes = path[..kept].to_vec();
    bytes.push(0);
    (bytes, if fits { kept as u32 } else { size }, !fits)
}

/// Whether two absolute paths name the same folder (case and a final
/// backslash aside).
pub fn same_folder(a: &[u8], b: &[u8]) -> bool {
    let trim = |p: &[u8]| -> Vec<u8> {
        let mut p: Vec<u8> = p.iter().map(|c| if *c == b'/' { b'\\' } else { c.to_ascii_lowercase() }).collect();
        while p.len() > 3 && p.last() == Some(&b'\\') {
            p.pop();
        }
        p
    };
    !a.is_empty() && trim(a) == trim(b)
}

pub(crate) fn module_path(ctx: &ApiContext, module: u32) -> Vec<u8> {
    let program = ctx.shared.borrow().program_path.clone();
    if !program.is_empty() && (module == 0 || module == ctx.image_base) {
        return program;
    }
    if let Some(path) = crate::win32::module::module_path(ctx, module) {
        return path;
    }
    // A DLL OTW provides, by its handle: in the system directory (#2545).
    if let Some(name) = process_module_name(ctx, module).filter(|_| !ctx.modules.borrow().iter().any(|m| m.image_base == module)) {
        return format!("{}\\{name}", crate::win32::system_directory(ctx)).into_bytes();
    }
    let name = if module == 0 || module == ctx.image_base {
        ctx.modules
            .borrow().first()
            .map(|m| m.name.clone())
            .unwrap_or_else(|| "APP.EXE".into())
    } else {
        ctx.modules
            .borrow().iter()
            .find(|m| m.image_base == module)
            .map(|m| m.name.clone())
            .unwrap_or_default()
    };
    let name = std::path::Path::new(&name)
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_uppercase())
        .unwrap_or_default();
    format!("C:\\WINDOWS\\{name}").into_bytes()
}

/// The subsystem version in the header of the image at `base` (major in
/// the high word, minor in the low one), as GetProcessVersion gives it.
pub(super) fn subsystem_version(memory: &mut dyn GuestMemory, base: u32) -> Option<u32> {
    let pe = base.checked_add(memory.read_u32(base.checked_add(0x3C)?)?)?;
    if memory.read_u32(pe)? != 0x4550 {
        return None;
    }
    // MajorSubsystemVersion and MinorSubsystemVersion, 48 and 50 bytes
    // into the optional header (after the 4-byte signature and the
    // 20-byte file header).
    let versions = memory.read_u32(pe + 24 + 48)?;
    Some((versions & 0xFFFF) << 16 | versions >> 16)
}
