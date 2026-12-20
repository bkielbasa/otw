//! KERNEL32 memory, file, resource, atom and time services.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    win32::crt,
    win32::security::FileOp,
    win32::user::{self, ResName},
    win32::{read_cstr, write_cstr, ApiContext, ApiOutcome, GuestMemory},
};

const INVALID: u32 = u32::MAX;

/// Synthetic module handles for system DLLs implemented in Rust.
fn system_module(name: &str) -> Option<u32> {
    let base = name.to_ascii_lowercase();
    let base = base.trim_end_matches(".dll").trim_end_matches(".drv");
    Some(match base {
        "shlwapi" => 0xBFB8_0000,
        "oleacc" => 0xBFB0_0000,
        "winspool" => 0xBFA8_0000,
        "comctl32" => 0xBFA0_0000,
        "kernel32" => crate::kernel::memory::KERNEL32_HANDLE32,
        "user32" => 0xBFF6_0000,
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
        // The .NET Framework's shim (`mscoree.rs`), part of Windows.
        "mscoree" => 0xBE60_0000,
        // Its functions are the subsystem's (`msvcrt.rs`); programs that
        // load it themselves (UPX-packed ones) get them too.
        "msvcrt" => 0xBE6C_0000,
        // The API sets' DLL (`api-ms-win-core-*`): KERNEL32's functions,
        // and a few it does not export (`KERNELBASE_ONLY`).
        "kernelbase" => KERNELBASE_HANDLE,
        _ => return None,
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
        0xBFF6_0000 => "USER32.dll",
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
        0xBFA0_0000 => "COMCTL32.dll",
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
        0xBE60_0000 => "MSCOREE.DLL",
        0xBE6C_0000 => "MSVCRT.dll",
        _ => return None,
    })
}

/// Number of dynamic thunk slots reserved by the VM.
pub const DYNAMIC_SLOTS: usize = 16384;

/// Give a Rust-implemented function a guest-callable address for
/// GetProcAddress, using a reserved dynamic thunk slot.
pub fn dynamic_thunk(ctx: &ApiContext, dll: &str, name: &str) -> Option<u32> {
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
    import_thunk(ctx, dll, name)
}

/// A dynamic thunk for `dll!name` (`#n` for an ordinal), implemented or
/// not: calling an unimplemented one stops the program with its name.
pub fn import_thunk(ctx: &ApiContext, dll: &str, name: &str) -> Option<u32> {
    let base = ctx.builtin.get("__dynamic_base").copied()?;
    let key = (dll.to_ascii_lowercase(), name.to_owned());
    let mut shared = ctx.shared.borrow_mut();
    if let Some(index) = shared.dynamic_index.get(&key) {
        return Some(base + *index as u32 * crate::kernel::iat::THUNK_STRIDE);
    }
    if shared.dynamic_imports.len() >= DYNAMIC_SLOTS {
        return None;
    }
    let index = shared.dynamic_imports.len();
    shared.dynamic_imports.push((dll.to_owned(), name.to_owned()));
    shared.dynamic_resolved.push(super::dynamic_target(dll, name));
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
    &["WaitOnAddress", "WakeByAddressSingle", "WakeByAddressAll", "MapViewOfFileNuma2", "MapViewOfFile2", "UnmapViewOfFile2"];

/// Whether GetProcAddress finds `name` in the subsystem's DLL `dll`
/// (as `system_module_name` names it): not KERNELBASE's own functions in
/// KERNEL32.
pub fn exports(dll: &str, name: &str) -> bool {
    if crate::win32::mscoree::is_mscoree(dll) {
        return crate::win32::mscoree::exports(name);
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

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

/// 100-ns intervals since 1601 for a UNIX time.
fn filetime_from_unix(secs: u64, nanos: u32) -> u64 {
    (secs + 11_644_473_600) * 10_000_000 + nanos as u64 / 100
}

fn write_filetime(memory: &mut dyn GuestMemory, va: u32, value: u64) {
    if va != 0 {
        let _ = memory.write_u32(va, value as u32);
        let _ = memory.write_u32(va + 4, (value >> 32) as u32);
    }
}

fn read_filetime(memory: &mut dyn GuestMemory, va: u32) -> u64 {
    let lo = memory.read_u32(va).unwrap_or(0) as u64;
    let hi = memory.read_u32(va + 4).unwrap_or(0) as u64;
    lo | (hi << 32)
}

/// A host file's creation, last access and last write times as FILETIMEs.
/// Every call that reports a file's times goes through here, so they
/// agree to the 100 ns: the .NET Framework's loader takes an assembly's
/// write time from GetFileAttributesEx and again from
/// GetFileInformationByHandle, and refuses the file as changed when they
/// differ.
pub fn metadata_times(metadata: &std::fs::Metadata) -> (u64, u64, u64) {
    let convert = |time: std::io::Result<std::time::SystemTime>| time.map_or(filetime_from_unix(820_454_400, 0), filetime_of);
    (
        convert(metadata.created()),
        convert(metadata.accessed()),
        convert(metadata.modified()),
    )
}

/// A time as a FILETIME, to the 100 ns: one before 1970 too (#784; a
/// host's own times go back past it, the bare-metal platform's to 1601),
/// one before 1601 as 1601.
pub fn filetime_of(time: std::time::SystemTime) -> u64 {
    const EPOCH: u64 = 116_444_736_000_000_000; // 1970 in FILETIME units
    let units = |span: std::time::Duration| u64::try_from(span.as_nanos() / 100).unwrap_or(u64::MAX);
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => EPOCH.saturating_add(units(after)),
        // (Its 100 ns: a time 50 ns before one is in that one's 100 ns.)
        Err(before) => EPOCH.saturating_sub(units(before.duration()) + u64::from(before.duration().subsec_nanos() % 100 != 0)),
    }
}

/// A FILETIME as a time; None for one the system cannot hold.
pub fn time_of_filetime(filetime: u64) -> Option<std::time::SystemTime> {
    const EPOCH: u64 = 116_444_736_000_000_000;
    let span = |units: u64| std::time::Duration::new(units / 10_000_000, (units % 10_000_000) as u32 * 100);
    match filetime.checked_sub(EPOCH) {
        Some(after) => std::time::UNIX_EPOCH.checked_add(span(after)),
        None => std::time::UNIX_EPOCH.checked_sub(span(EPOCH - filetime)),
    }
}

/// A host file given times as FILETIMEs (None leaves one as it is), so
/// `metadata_times` reads them back (`set_file_times`). False if the file
/// could not be opened or its times set.
pub fn set_host_times(host: &std::path::Path, created: Option<u64>, accessed: Option<u64>, written: Option<u64>) -> bool {
    std::fs::OpenOptions::new().write(true).open(host).is_ok_and(|file| set_file_times(&file, created, accessed, written).is_ok())
}

/// An open file given times as FILETIMEs (None leaves one as it is), so
/// `metadata_times` reads them back: the access and write times on every
/// host, the creation time where the host lets it be set (macOS; Linux
/// keeps a birth time no call sets, and it is left). On bare metal the
/// drive keeps them as its file system can (NTFS: to the 100 ns; FAT32:
/// the write time to 2 seconds, the creation time to 10 ms, the access
/// date; #778); times before 1970 as well as after (#784): NTFS and a
/// host drive keep them, FAT refuses a time before 1980 as Windows' FAT
/// driver does. Err the Win32 error if the times could not be set:
/// ERROR_INVALID_PARAMETER for a time the drive (or the system) cannot
/// hold, else ERROR_ACCESS_DENIED.
pub fn set_file_times(file: &std::fs::File, created: Option<u64>, accessed: Option<u64>, written: Option<u64>) -> Result<(), u32> {
    const INVALID: u32 = 87; // ERROR_INVALID_PARAMETER
    let time = |filetime: u64| time_of_filetime(filetime).ok_or(INVALID);
    if created.or(accessed).or(written).is_none() {
        return Ok(());
    }
    let mut times = std::fs::FileTimes::new();
    if let Some(at) = accessed {
        times = times.set_accessed(time(at)?);
    }
    if let Some(at) = written {
        times = times.set_modified(time(at)?);
    }
    #[cfg(all(feature = "std", target_os = "macos"))]
    if let Some(at) = created {
        use ::std::os::macos::fs::FileTimesExt;
        times = times.set_created(time(at)?);
    }
    #[cfg(not(feature = "std"))]
    if let Some(at) = created {
        times = times.set_created(time(at)?);
    }
    #[cfg(all(feature = "std", not(target_os = "macos")))]
    if created.is_some() && accessed.or(written).is_none() {
        // (Nothing this host can set: done, as Wine does.)
        return Ok(());
    }
    file.set_times(times).map_err(|e| if e.kind() == std::io::ErrorKind::InvalidInput { INVALID } else { 5 }) // ERROR_ACCESS_DENIED
}

/// FILE_BASIC_INFORMATION (FILE_BASIC_INFO) at `info` applied to the
/// file open as `handle` (`set_handle_times`): its creation, access and
/// write times; its change time and attributes are not kept.
pub fn set_basic_information(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, info: u32) -> Result<(), u32> {
    let created = read_filetime(memory, info);
    let accessed = read_filetime(memory, info + 8);
    let written = read_filetime(memory, info + 16);
    set_handle_times(ctx, handle, created, accessed, written)?;
    // FileAttributes (0: leave them), as SetFileAttributes sets them
    // (#773), on the file the handle was opened by.
    let attributes = memory.read_u32(info + 32).unwrap_or(0);
    if attributes != 0 {
        let path = ctx.shared.borrow().file_paths.get(&handle).cloned();
        if let Some(host) = path.and_then(|guest| crt::host_path(&guest)) {
            crate::win32::fileattr::set(&host, attributes)?;
        }
    }
    Ok(())
}

/// What FILE_BASIC_INFORMATION (SetFileTime, NtSetInformationFile,
/// SetFileInformationByHandle) asks of one time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeToSet {
    /// 0: leave it.
    Leave,
    /// This time.
    Set(u64),
    /// -1: leave it, and the handle's own operations stop changing it
    /// until it is closed (Windows 7 / Server 2008 R2 on, #752).
    Keep,
    /// -2: leave it, and the handle's operations change it again.
    Resume,
}

/// The time FILE_BASIC_INFORMATION gives to set ([`TimeToSet`]); Err
/// for a negative one other than -1 and -2 (STATUS_INVALID_PARAMETER).
pub fn time_to_set(value: u64) -> Result<TimeToSet, ()> {
    match value as i64 {
        0 => Ok(TimeToSet::Leave),
        -1 => Ok(TimeToSet::Keep),
        -2 => Ok(TimeToSet::Resume),
        v if v < 0 => Err(()),
        _ => Ok(TimeToSet::Set(value)),
    }
}

/// The access and write times (FILETIMEs) an open file keeps for itself
/// after it was given -1 for them (`SharedState::kept_times`): its own
/// writes leave them as they were then (or as later set).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeptTimes {
    pub accessed: Option<u64>,
    pub written: Option<u64>,
}

impl KeptTimes {
    /// After a SetFileTime of `accessed` and `written` on a handle whose
    /// file's times are now `current` (access, write): -1 keeps one as
    /// it is, -2 lets it go, a time set while it is kept is kept.
    pub fn after(self, current: (u64, u64), accessed: TimeToSet, written: TimeToSet) -> Self {
        let next = |kept: Option<u64>, now: u64, asked: TimeToSet| match asked {
            TimeToSet::Keep => Some(kept.unwrap_or(now)),
            TimeToSet::Resume => None,
            TimeToSet::Set(time) => kept.map(|_| time),
            TimeToSet::Leave => kept,
        };
        Self { accessed: next(self.accessed, current.0, accessed), written: next(self.written, current.1, written) }
    }

    pub fn any(&self) -> bool {
        self.accessed.or(self.written).is_some()
    }

    /// The file's times (created, accessed, written) as this handle
    /// reports them: the kept ones over what the file says (on bare metal
    /// a file written and not yet written back says "now").
    pub fn over(&self, (created, accessed, written): (u64, u64, u64)) -> (u64, u64, u64) {
        (created, self.accessed.unwrap_or(accessed), self.written.unwrap_or(written))
    }
}

/// The times (created, accessed, written) of the file open as `handle`
/// (`metadata` its metadata) as the handle reports them: with those it
/// keeps after a -1 (#752).
pub fn handle_times(ctx: &ApiContext, handle: u32, metadata: &std::fs::Metadata) -> (u64, u64, u64) {
    let times = metadata_times(metadata);
    match ctx.shared.borrow().kept_times.get(&handle) {
        Some(kept) => kept.over(times),
        None => times,
    }
}

/// After the file open as `handle` was written through it (WriteFile,
/// SetEndOfFile): the times it keeps put back (#752). On a host drive
/// the host moved them at once; on bare metal the drive stamps the file
/// when it is written back, at the latest when the handle closes
/// ([`release_kept_times`]), and the handle reports the kept ones until
/// then ([`handle_times`]).
pub fn after_handle_write(ctx: &ApiContext, handle: u32) {
    #[cfg(feature = "std")]
    {
        let shared = ctx.shared.borrow();
        if let (Some(kept), Some(file)) = (shared.kept_times.get(&handle), shared.files.get(&handle)) {
            let _ = set_file_times(file, None, kept.accessed, kept.written);
        }
    }
    #[cfg(not(feature = "std"))]
    let _ = (ctx, handle);
}

/// The handle `handle` to `file` closes: the times it kept put back
/// once more, after what it wrote goes to the drive (#752).
pub fn release_kept_times(ctx: &ApiContext, handle: u32, file: &std::fs::File) {
    let kept = ctx.shared.borrow_mut().kept_times.remove(&handle);
    if let Some(kept) = kept {
        let _ = set_file_times(file, None, kept.accessed, kept.written);
    }
}

/// Set the times of the file open as `handle` (FILETIMEs as
/// FILE_BASIC_INFORMATION gives them, `time_to_set`): Ok, or the Win32
/// error (ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER,
/// ERROR_ACCESS_DENIED).
pub fn set_handle_times(ctx: &ApiContext, handle: u32, created: u64, accessed: u64, written: u64) -> Result<(), u32> {
    let (Ok(created), Ok(accessed), Ok(written)) = (time_to_set(created), time_to_set(accessed), time_to_set(written)) else {
        return Err(87); // ERROR_INVALID_PARAMETER
    };
    let value = |asked: TimeToSet| match asked {
        TimeToSet::Set(time) => Some(time),
        _ => None,
    };
    // A handle to a file OTW only shows on the drive (a font of its set)
    // was opened without the right to change it (CreateFile gives one
    // that asks for it the drive's own copy): Windows' answer for a
    // handle without FILE_WRITE_ATTRIBUTES, and the host's file, which a
    // host would let be touched through a handle opened to read, keeps
    // its times (#892).
    let path = ctx.shared.borrow().file_paths.get(&handle).cloned();
    if path.is_some_and(|guest| crt::shows_only(&crt::absolute(ctx, &guest))) {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    let mut shared = ctx.shared.borrow_mut();
    let shared = &mut *shared;
    let Some(file) = shared.files.get(&handle) else {
        return Err(6); // ERROR_INVALID_HANDLE
    };
    // The same for a handle that is on the host's file although its path
    // no longer shows it: opened to read before another handle's write
    // made the path the drive's own copy, or before the file was renamed.
    // The handle is asked, so its copies answer alike (#933).
    if crt::open_on_shown(file) {
        return Err(5); // ERROR_ACCESS_DENIED
    }
    set_file_times(file, value(created), value(accessed), value(written))?;
    let kept = shared.kept_times.get(&handle).copied().unwrap_or_default();
    if kept.any() || [accessed, written].contains(&TimeToSet::Keep) {
        let current = file.metadata().map(|m| kept.over(metadata_times(&m))).unwrap_or_default();
        let kept = kept.after((current.1, current.2), accessed, written);
        if kept.any() {
            shared.kept_times.insert(handle, kept);
        } else {
            shared.kept_times.remove(&handle);
        }
    }
    Ok(())
}

pub(crate) fn wildcard_match(pattern: &[u8], name: &[u8]) -> bool {
    // "*.*" matches names without a dot too, as on FAT.
    if pattern == b"*.*" || pattern == b"*" {
        return true;
    }
    // A character at a time (a UTF-8 path's are several bytes: '?' is one
    // of them), in any case, of any letter (#706).
    fn folded(text: &[u8]) -> Vec<char> {
        String::from_utf8_lossy(text)
            .chars()
            .map(|c| {
                let mut lower = c.to_lowercase();
                match (lower.next(), lower.next()) {
                    (Some(one), None) => one,
                    _ => c,
                }
            })
            .collect()
    }
    let (pattern, name) = (folded(pattern), folded(name));
    fn go(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => go(&p[1..], n) || (!n.is_empty() && go(p, &n[1..])),
            (Some('?'), Some(_)) => go(&p[1..], &n[1..]),
            (Some(a), Some(b)) if a == b => go(&p[1..], &n[1..]),
            _ => false,
        }
    }
    go(&pattern, &name)
}

/// The entries Windows lists for "." and ".." in a search of the folder
/// `dir` (a path of drive C:): both, except in a drive's root.
pub(crate) fn dot_entries(dir: &[u8]) -> Vec<&'static [u8]> {
    let trimmed = dir.strip_suffix(b"\\").or_else(|| dir.strip_suffix(b"/")).unwrap_or(dir);
    let root = trimmed.is_empty() || (trimmed.len() == 2 && trimmed[1] == b':');
    if root {
        Vec::new()
    } else {
        vec![b".", b".."]
    }
}

/// Fill a WIN32_FIND_DATAA for a host directory entry: its attributes
/// and 8.3 name (cAlternateFileName, empty for a name that is one) as
/// `fileattr::details` found them.
fn write_find_data(
    memory: &mut dyn GuestMemory,
    va: u32,
    name: &[u8],
    metadata: &std::fs::Metadata,
    (attributes, short): (u32, &str),
) {
    let mut bytes = vec![0u8; 320];
    bytes[0..4].copy_from_slice(&attributes.to_le_bytes());
    let (created, accessed, written) = metadata_times(metadata);
    bytes[4..12].copy_from_slice(&created.to_le_bytes());
    bytes[12..20].copy_from_slice(&accessed.to_le_bytes());
    bytes[20..28].copy_from_slice(&written.to_le_bytes());
    let size = if metadata.is_dir() { 0 } else { metadata.len() };
    bytes[28..32].copy_from_slice(&((size >> 32) as u32).to_le_bytes());
    bytes[32..36].copy_from_slice(&(size as u32).to_le_bytes());
    let n = name.len().min(259);
    bytes[44..44 + n].copy_from_slice(&name[..n]);
    let short = short.as_bytes();
    let n = short.len().min(13);
    bytes[304..304 + n].copy_from_slice(&short[..n]);
    let _ = memory.write_bytes(va, &bytes);
}

pub(crate) fn module_path(ctx: &ApiContext, module: u32) -> Vec<u8> {
    let program = ctx.shared.borrow().program_path.clone();
    if !program.is_empty() && (module == 0 || module == ctx.image_base) {
        return program;
    }
    if let Some(path) = crate::win32::module::module_path(ctx, module) {
        return path;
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
fn subsystem_version(memory: &mut dyn GuestMemory, base: u32) -> Option<u32> {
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

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_DISCARDED: u32 = 157;
const ERROR_NOT_LOCKED: u32 = 158;
const GMEM_MOVEABLE: u32 = 0x2;
const GMEM_ZEROINIT: u32 = 0x40;
const GMEM_MODIFY: u32 = 0x80;
const GMEM_DISCARDABLE: u32 = 0x100;
const LMEM_DISCARDABLE: u32 = 0xF00;
const GMEM_DDESHARE: u32 = 0x2000;
const GMEM_DISCARDED: u32 = 0x4000;

/// Write a moveable block's handle slot as Windows NT keeps it (Wine's
/// `struct mem_entry`): at the handle the data's address, before it the
/// flags (used, moveable, discardable, discarded) and the lock count, so
/// that a program reading `*(void **)hMem` finds its data (#661).
pub fn write_handle_slot(memory: &mut dyn GuestMemory, handle: u32, m: crate::win32::Moveable) {
    let flags = 0x1 | 0x2 | if m.discardable { 0x4 } else { 0 } | if m.data == 0 { 0x8 } else { 0 };
    let _ = memory.write_u32(handle - 4, flags | u32::from(m.lock) << 16);
    let _ = memory.write_u32(handle, m.data);
}

/// GlobalAlloc and LocalAlloc: a fixed block is its own pointer; a
/// GMEM_MOVEABLE one a handle of its own, its data reached with
/// GlobalLock, and of 0 bytes a discarded block (no data). GlobalAlloc
/// gives a fixed block of 0 bytes 1 (LocalAlloc 0), as Windows does.
pub fn global_alloc(ctx: &ApiContext, memory: &mut dyn GuestMemory, global: bool, flags: u32, size: u32) -> u32 {
    let fixed_size = if global && size == 0 { 1 } else { size };
    let wanted = if flags & GMEM_MOVEABLE != 0 { size } else { fixed_size };
    let data = if flags & GMEM_MOVEABLE != 0 && size == 0 {
        0
    } else {
        match crate::win32::vmem::heap_alloc(ctx, memory, wanted) {
            Some(data) => data,
            None => {
                set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
                return 0;
            }
        }
    };
    if data != 0 && flags & GMEM_ZEROINIT != 0 {
        let _ = memory.fill_bytes(data, 0, wanted as usize);
    }
    if flags & GMEM_MOVEABLE == 0 {
        return data;
    }
    let discardable = flags & if global { GMEM_DISCARDABLE } else { LMEM_DISCARDABLE } != 0;
    let heap = ctx.shared.borrow().heap.same();
    let Some(handle) = heap.new_moveable(data, discardable, global && flags & GMEM_DDESHARE != 0) else {
        if data != 0 {
            heap.free(data);
        }
        set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
        return 0;
    };
    write_handle_slot(memory, handle, heap.moveable(handle).unwrap_or_default());
    handle
}

/// A heap block's new size: where it is while that fits in what the
/// block takes (the bytes it gains zeroed if asked), else, if it may
/// move, a new block with its bytes (the old one freed). None if it
/// cannot (`address` 0: a new block, as HeapReAlloc has done here).
fn resize_block(ctx: &ApiContext, memory: &mut dyn GuestMemory, address: u32, size: u32, zero: bool, may_move: bool) -> Option<u32> {
    let heap = ctx.shared.borrow().heap.same();
    let old_size = heap.size_of(address).unwrap_or(0);
    if address != 0 && heap.resize_in_place(address, size) {
        if zero && size > old_size {
            let _ = memory.fill_bytes(address + old_size, 0, (size - old_size) as usize);
        }
        return Some(address);
    }
    if !may_move {
        return None;
    }
    let moved = crate::win32::vmem::heap_alloc(ctx, memory, size)?;
    if zero {
        let _ = memory.fill_bytes(moved, 0, size as usize);
    }
    if address != 0 {
        if let Some(bytes) = memory.read_bytes(address, old_size.min(size) as usize) {
            let _ = memory.write_bytes(moved, &bytes);
        }
        heap.free(address);
    }
    Some(moved)
}

/// GlobalReAlloc and LocalReAlloc, as Windows (Wine's kernelbase, which
/// its kernel32 heap tests pin): a fixed block grows where it is, and
/// moves only with GMEM_MOVEABLE (ERROR_NOT_ENOUGH_MEMORY otherwise); a
/// moveable one may move while it is not locked, keeps its handle, is
/// discarded by 0 bytes with GMEM_MOVEABLE and comes back with a size.
/// GMEM_MODIFY changes flags only (GlobalReAlloc's GMEM_MODIFY |
/// GMEM_MOVEABLE makes a fixed block moveable: a handle for its data).
pub fn global_realloc(ctx: &ApiContext, memory: &mut dyn GuestMemory, global: bool, handle: u32, size: u32, flags: u32) -> u32 {
    let heap = ctx.shared.borrow().heap.same();
    let discardable_flag = if global { GMEM_DISCARDABLE } else { LMEM_DISCARDABLE };
    let zero = flags & GMEM_ZEROINIT != 0;
    let Some(mut m) = heap.moveable(handle) else {
        if heap.size_of(handle).is_none() || heap.moveable_of_data(handle).is_some() {
            set_error(ctx, ERROR_INVALID_HANDLE);
            return 0;
        }
        if flags & GMEM_MODIFY != 0 {
            if global && flags & GMEM_MOVEABLE != 0 {
                let Some(moveable) = heap.new_moveable(handle, false, false) else {
                    set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
                    return 0;
                };
                write_handle_slot(memory, moveable, heap.moveable(moveable).unwrap_or_default());
                return moveable;
            }
            return handle;
        }
        if flags & discardable_flag != 0 {
            set_error(ctx, ERROR_INVALID_PARAMETER);
            return 0;
        }
        return match resize_block(ctx, memory, handle, size, zero, flags & GMEM_MOVEABLE != 0) {
            Some(address) => address,
            None => {
                set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
                0
            }
        };
    };
    if flags & GMEM_MODIFY != 0 {
        if flags & discardable_flag != 0 {
            m.discardable = true;
            heap.set_moveable(handle, m);
            write_handle_slot(memory, handle, m);
        }
        return handle;
    }
    // (GlobalReAlloc of a locked block to 0 bytes, or discardable, fails
    // without an error.)
    if global && m.lock != 0 && (size == 0 || flags & GMEM_DISCARDABLE != 0) {
        return 0;
    }
    if flags & discardable_flag != 0 {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return 0;
    }
    if size == 0 {
        if flags & GMEM_MOVEABLE == 0 || m.lock != 0 {
            set_error(ctx, ERROR_INVALID_PARAMETER);
            return 0;
        }
        if m.data != 0 {
            let data = m.data;
            m.data = 0;
            heap.set_moveable(handle, m);
            heap.free(data);
        }
        write_handle_slot(memory, handle, m);
        return handle;
    }
    let data = if m.data == 0 {
        crate::win32::vmem::heap_alloc(ctx, memory, size).inspect(|&data| {
            if zero {
                let _ = memory.fill_bytes(data, 0, size as usize);
            }
        })
    } else {
        resize_block(ctx, memory, m.data, size, zero, m.lock == 0 || flags & GMEM_MOVEABLE != 0)
    };
    let Some(data) = data else {
        set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
        return 0;
    };
    m.data = data;
    heap.set_moveable(handle, m);
    write_handle_slot(memory, handle, m);
    handle
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetTickCount"
        | "GetCurrentProcess"
        | "GetCurrentThread"
        | "GetCurrentProcessId"
        | "GetACP"
        | "GetOEMCP"
        | "GetProcessHeap" => 0,
        "Sleep"
        | "GetSystemTime"
        | "GetLocalTime"
        | "FreeLibrary"
        | "SetLastError"
        | "IsDBCSLeadByte"
        | "GlobalHandle"
        | "GlobalSize"
        | "LocalSize"
        | "GlobalAddAtomA"
        | "GlobalDeleteAtom"
        | "GlobalFindAtomA"
        | "AddAtomA"
        | "DeleteAtom"
        | "FindAtomA"
        | "LockResource"
        | "FreeResource"
        | "OutputDebugStringA"
        | "ResumeThread"
        | "InterlockedIncrement"
        | "InterlockedDecrement"
        | "CloseHandle"
        | "DeleteFileA"
        | "GetFileAttributesA"
        | "FindClose"
        | "_lclose"
        | "FlushFileBuffers"
        | "SetEndOfFile"
        | "LocalFree"
        | "GlobalFree"
        | "LocalLock"
        | "GlobalLock"
        | "LocalUnlock"
        | "GlobalUnlock"
        | "GlobalFlags"
        | "LocalFlags"
        | "LocalHandle"
        | "RemoveDirectoryA"
        | "GetModuleHandleA"
        | "GlobalCompact"
        | "LoadLibraryA"
        | "GetThreadPriority"
        | "SetCurrentDirectoryA"
        | "GetProcessVersion" => 1,
        "GetCurrentDirectoryA"
        | "FreeLibraryAndExitThread"
        | "GetTempPathA"
        | "LoadResource"
        | "SetFileAttributesA"
        | "MoveFileA"
        | "SetThreadPriority"
        | "IsBadReadPtr"
        | "IsBadWritePtr"
        | "IsBadStringPtrA"
        | "IsBadStringPtrW"
        | "FileTimeToSystemTime"
        | "SystemTimeToFileTime"
        | "GetFileSize"
        | "LocalAlloc"
        | "GlobalAlloc"
        | "FindFirstFileA"
        | "FindNextFileA"
        | "_lcreat"
        | "_lopen"
        | "SizeofResource"
        | "CreateDirectoryA"
        | "InterlockedExchange"
        | "CompareFileTime" => 2,
        "MulDiv" | "GetModuleFileNameA" | "FindResourceA"
        | "GlobalReAlloc" | "LocalReAlloc" | "RtlMoveMemory" | "RtlFillMemory"
        | "RtlZeroMemory" | "_lread" | "_lwrite" | "_llseek" | "GlobalGetAtomNameA"
        | "GetAtomNameA" | "CopyFileA" | "HeapAlloc" | "HeapFree" | "HeapSize"
        | "LoadLibraryExA" | "InterlockedCompareExchange" => match name {
            "RtlZeroMemory" => 2,
            _ => 3,
        },
        "SetFilePointer" | "GetFileTime" | "SetFileTime" | "GetFullPathNameA"
        | "GetTempFileNameA" | "HeapReAlloc" => 4,
        "LockFile" | "UnlockFile" | "ReadFile" | "WriteFile" | "GetDiskFreeSpaceA" | "GetDiskFreeSpaceW" => 5,
        "RaiseException" => 4,
        "SearchPathA" => 6,
        "DuplicateHandle" | "CreateFileA" => 7,
        "WideCharToMultiByte" => 8,
        _ => return None,
    })
}

/// Change the 32-bit value at `va` with `change` at once, as a `lock`
/// instruction would (the program's other threads may change it on other
/// CPUs meanwhile); the old value. Memory that cannot do that (an address
/// not aligned) is read and written.
pub fn interlocked_update(memory: &mut dyn GuestMemory, va: u32, mut change: impl FnMut(u32) -> u32) -> u32 {
    if let Some(old) = memory.update_u32(va, &mut change) {
        return old;
    }
    let old = memory.read_u32(va).unwrap_or(0);
    let _ = memory.write_u32(va, change(old));
    old
}

pub fn dispatch(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    name: &str,
    args: &[u32],
) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    match name {
        "GetTickCount" => ok(ctx.shared.borrow().ticks() as u32),
        "RaiseException" => {
            let count = args[2].min(15);
            let params: Vec<u32> = (0..count)
                .map(|i| memory.read_u32(args[3] + i * 4).unwrap_or(0))
                .collect();
            Some(crate::kernel::eh::raise(
                memory,
                args[0],
                args[1] & 1,
                &params,
                4,
            ))
        }
        // (Programs' Sleep goes to `sync`, first in the dispatch; a call
        // made here waits as that one does: the whole time, #448.)
        "Sleep" => crate::win32::sync::dispatch(ctx, memory, "Sleep", args),
        "GetCurrentProcess" => ok(0xFFFF_FFFF),
        "GetCurrentThread" => ok(0xFFFF_FFFE),
        "GetCurrentProcessId" => ok(ctx.shared.borrow().pid),
        // The Windows version a process was made for (#384: IE5's setup
        // wizard asks for its own when the install is done, and ended
        // there on an unimplemented import).
        "GetProcessVersion" => {
            let pid = args[0];
            if pid == 0 || pid == ctx.shared.borrow().pid {
                ok(subsystem_version(memory, ctx.image_base).unwrap_or(0x0004_0000))
            } else if crate::win32::kobj::with(|k| k.running(pid)) {
                // Another process's header is not read: the programs OTW
                // runs here were made for Windows 4.0 (95/NT 4) or later.
                ok(0x0004_0000)
            } else {
                set_error(ctx, 87);
                ok(0)
            }
        }
        "GetACP" => ok(1252),
        "GetOEMCP" => ok(crate::win32::unicode::OEMCP),
        "GetProcessHeap" => ok(0x0050_0001),
        "ResumeThread" => ok(0),
        "SetThreadPriority" => ok(1),
        // Every thread runs at normal priority.
        "GetThreadPriority" => ok(0),
        "FreeLibrary" => ok(1),
        // FreeLibraryAndExitThread(module, exit code) never returns.
        "FreeLibraryAndExitThread" => crate::win32::dispatch_with_memory(
            ctx,
            memory,
            "KERNEL32.dll",
            &crate::kernel::pe::ImportName::ByName("ExitThread".into()),
            &[args[1]],
            0,
        )
        .map(|o| ApiOutcome { arg_count: count, ..o }),
        "SetLastError" => {
            set_error(ctx, args[0]);
            ok(0)
        }
        "IsDBCSLeadByte" => ok(0),
        "OutputDebugStringA" => {
            let text = read_cstr(memory, args[0]);
            if std::env::var_os("OTW_DEBUG_STRINGS").is_some() {
                eprint!("[debug] {}", String::from_utf8_lossy(&text));
            }
            ok(0)
        }
        "IsBadReadPtr" | "IsBadWritePtr" => ok((args[0] == 0 && args[1] != 0) as u32),
        "IsBadStringPtrA" | "IsBadStringPtrW" => ok((args[0] == 0) as u32),
        // At once for the program's other threads too, which may run on
        // other CPUs and change the value with their own `lock` instructions
        // (a 32-bit process's threads have tasks of their own, #373).
        "InterlockedIncrement" | "InterlockedDecrement" => {
            let step = if name == "InterlockedIncrement" { 1u32 } else { u32::MAX };
            let old = interlocked_update(memory, args[0], |value| value.wrapping_add(step));
            ok(old.wrapping_add(step))
        }
        "InterlockedExchange" => {
            let new = args[1];
            ok(interlocked_update(memory, args[0], |_| new))
        }
        "InterlockedCompareExchange" => {
            // (destination, exchange, comparand): the value found.
            let (va, exchange, comparand) = (args[0], args[1], args[2]);
            match memory.compare_exchange_u32(va, comparand, exchange) {
                Some(Ok(found) | Err(found)) => ok(found),
                None => ok(interlocked_update(memory, va, |value| if value == comparand { exchange } else { value })),
            }
        }
        "MulDiv" => {
            let (a, b, c) = (
                args[0] as i32 as i64,
                args[1] as i32 as i64,
                args[2] as i32 as i64,
            );
            if c == 0 {
                return ok(u32::MAX);
            }
            let product = a * b;
            let half = c.abs() / 2;
            let result = if (product < 0) != (c < 0) {
                (product - if product < 0 { half } else { -half }) / c
            } else {
                (product + if product < 0 { -half } else { half }) / c
            };
            ok(result as i32 as u32)
        }
        "RtlMoveMemory" => {
            if let Some(bytes) = memory.read_bytes(args[1], args[2] as usize) {
                let _ = memory.write_bytes(args[0], &bytes);
            }
            ok(0)
        }
        "RtlFillMemory" => {
            let _ = memory.fill_bytes(args[0], args[2] as u8, args[1] as usize);
            ok(0)
        }
        "RtlZeroMemory" => {
            let _ = memory.fill_bytes(args[0], 0, args[1] as usize);
            ok(0)
        }

        // ── Memory ──
        "HeapAlloc" => {
            let size = args[2];
            // (A block of 0 bytes is a block, whose size is 0, #656.)
            let address = crate::win32::vmem::heap_alloc(ctx, memory, size).unwrap_or(0);
            if address != 0 && args[1] & 0x8 != 0 {
                let _ = memory.fill_bytes(address, 0, size as usize);
            }
            if address == 0 {
                set_error(ctx, 8);
            }
            ok(address)
        }
        "LocalAlloc" | "GlobalAlloc" => ok(global_alloc(ctx, memory, name == "GlobalAlloc", args[0], args[1])),
        "LocalLock" | "GlobalLock" => {
            let handle = args[0];
            let heap = ctx.shared.borrow().heap.same();
            match heap.moveable(handle) {
                // A fixed block is its own pointer (a resource's
                // "HGLOBAL" too, as Windows lets GlobalLock give it back).
                None => ok(handle),
                Some(m) if m.data == 0 => {
                    set_error(ctx, ERROR_DISCARDED);
                    ok(0)
                }
                Some(mut m) => {
                    m.lock = m.lock.saturating_add(1);
                    heap.set_moveable(handle, m);
                    write_handle_slot(memory, handle, m);
                    ok(m.data)
                }
            }
        }
        // TRUE while it is still locked; FALSE with NO_ERROR once it is
        // not, with ERROR_NOT_LOCKED if it was not (and LocalUnlock of a
        // fixed block); GlobalUnlock of a fixed block is TRUE.
        "LocalUnlock" | "GlobalUnlock" => {
            let handle = args[0];
            let heap = ctx.shared.borrow().heap.same();
            let Some(mut m) = heap.moveable(handle) else {
                if name == "GlobalUnlock" {
                    return ok(1);
                }
                set_error(ctx, ERROR_NOT_LOCKED);
                return ok(0);
            };
            if m.lock == 0 {
                set_error(ctx, ERROR_NOT_LOCKED);
                return ok(0);
            }
            m.lock -= 1;
            heap.set_moveable(handle, m);
            write_handle_slot(memory, handle, m);
            if m.lock == 0 {
                set_error(ctx, 0);
            }
            ok((m.lock != 0) as u32)
        }
        // The lock count, GMEM_DISCARDABLE (LMEM_DISCARDABLE),
        // GMEM_DISCARDED and GMEM_DDESHARE of a moveable block; 0 for a
        // fixed one.
        "LocalFlags" | "GlobalFlags" => {
            let Some(m) = ctx.shared.borrow().heap.moveable(args[0]) else { return ok(0) };
            let mut flags = u32::from(m.lock);
            if m.discardable {
                flags |= if name == "GlobalFlags" { GMEM_DISCARDABLE } else { LMEM_DISCARDABLE };
            }
            if m.data == 0 {
                flags |= GMEM_DISCARDED;
            }
            if m.ddeshare && name == "GlobalFlags" {
                flags |= GMEM_DDESHARE;
            }
            ok(flags)
        }
        // The handle of the block at a pointer: a moveable block's for its
        // data, a fixed block's (its own) for it (or a pointer into it).
        "GlobalHandle" | "LocalHandle" => {
            let pointer = args[0];
            if pointer == 0 {
                set_error(ctx, 87);
                return ok(0);
            }
            let heap = ctx.shared.borrow().heap.same();
            if heap.moveable(pointer).is_some() {
                return ok(pointer);
            }
            match heap.block_containing(pointer) {
                Some(block) => ok(heap.moveable_of_data(block).unwrap_or(block)),
                None => {
                    set_error(ctx, ERROR_INVALID_HANDLE);
                    ok(0)
                }
            }
        }
        "GlobalCompact" => ok(0x0100_0000),
        "HeapFree" => {
            let address = args[2];
            let heap = ctx.shared.borrow().heap.same();
            // (A moveable block's data is not a block of the heap's on
            // Windows: GlobalFree of its handle frees it.)
            if address != 0 && heap.moveable_of_data(address).is_none() {
                heap.free(address);
            }
            ok(1)
        }
        // NULL once freed; the handle back, with ERROR_INVALID_HANDLE,
        // for what is no block (a moveable block's data among them).
        "LocalFree" | "GlobalFree" => {
            let handle = args[0];
            if handle == 0 || ctx.shared.borrow().heap.global_free(handle) {
                return ok(0);
            }
            set_error(ctx, ERROR_INVALID_HANDLE);
            ok(handle)
        }
        // The size the block was asked for, as Windows answers (not the 16
        // bytes the heap rounds it to: CreateStreamOnHGlobal makes its
        // stream this long, #656). HeapSize of what is no block is
        // (SIZE_T)-1; GlobalSize of one, or of a discarded block, 0.
        "HeapSize" => ok(ctx.shared.borrow().heap.size_of(args[2]).unwrap_or(u32::MAX)),
        "LocalSize" | "GlobalSize" => {
            let handle = args[0];
            let heap = ctx.shared.borrow().heap.same();
            if let Some(m) = heap.moveable(handle) {
                return ok(if m.data == 0 { 0 } else { heap.size_of(m.data).unwrap_or(0) });
            }
            // (A moveable block's data answers too, as Windows 95 lets
            // it, not only its handle.)
            match heap.size_of(handle) {
                Some(size) => ok(size),
                None => {
                    set_error(ctx, ERROR_INVALID_HANDLE);
                    ok(0)
                }
            }
        }
        "LocalReAlloc" | "GlobalReAlloc" => {
            ok(global_realloc(ctx, memory, name == "GlobalReAlloc", args[0], args[1], args[2]))
        }
        "HeapReAlloc" => {
            // (HEAP_ZERO_MEMORY and HEAP_REALLOC_IN_PLACE_ONLY.)
            let (handle, size, zero, in_place) = (args[2], args[3], args[1] & 0x8 != 0, args[1] & 0x10 != 0);
            match resize_block(ctx, memory, handle, size, zero, !in_place) {
                Some(address) => ok(address),
                None => {
                    set_error(ctx, 8);
                    ok(0)
                }
            }
        }

        // ── Modules ──
        "GetModuleHandleA" => {
            if args[0] == 0 {
                return ok(ctx.image_base);
            }
            let requested =
                String::from_utf8_lossy(&crt::read_path(ctx, memory, args[0])).to_lowercase();
            // A full path names the module by its file name (hostfxr pins
            // itself by its path).
            let requested = requested.rsplit(['\\', '/']).next().unwrap_or_default().to_string();
            let requested_base = requested
                .trim_end_matches(".dll")
                .trim_end_matches(".exe")
                .to_string();
            let found = ctx.modules.borrow().iter().find(|m| {
                let n = m.name.to_lowercase();
                let n = std::path::Path::new(&n)
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or(n);
                n == requested
                    || n.trim_end_matches(".dll").trim_end_matches(".exe") == requested_base
            }).map(|m| m.image_base);
            // An API set (api-ms-win-core-synch-l1-2-0.dll, which Rust's
            // parking_lot asks for) is always there: it is its host DLL.
            let api_set = || {
                let set = requested.starts_with("api-ms-win-") || requested_base == "kernelbase";
                set.then(|| api_set_module(&requested)).flatten().and_then(|host| process_module_handle(ctx, host))
            };
            match found {
                Some(base) => ok(base),
                None => match process_module_handle(ctx, &requested).or_else(api_set) {
                    Some(handle) => {
                        if matches!(crate::kernel::memory::system_handle32_of(handle, ctx.shared.borrow().large_address_aware), crate::kernel::memory::NTDLL_HANDLE | crate::kernel::memory::KERNEL32_HANDLE64 | crate::kernel::memory::KERNEL32_HANDLE32) {
                            crate::win32::nt::ntdll_exports(ctx, memory);
                        }
                        ok(handle)
                    }
                    None => {
                        set_error(ctx, 126);
                        ok(0)
                    }
                },
            }
        }
        "LoadLibraryA" | "LoadLibraryExA" => {
            let requested = String::from_utf8_lossy(&crt::read_path(ctx, memory, args[0])).into_owned();
            let flags = if name == "LoadLibraryExA" { args[2] } else { 0 };
            match crate::win32::module::load_library(ctx, memory, &requested, flags) {
                Ok(handle) => {
                    if matches!(crate::kernel::memory::system_handle32_of(handle, ctx.shared.borrow().large_address_aware), crate::kernel::memory::NTDLL_HANDLE | crate::kernel::memory::KERNEL32_HANDLE64 | crate::kernel::memory::KERNEL32_HANDLE32) {
                        crate::win32::nt::ntdll_exports(ctx, memory);
                    }
                    ok(handle)
                }
                Err(error) => {
                    if std::env::var_os("OTW_TRACE_MODULES").is_some() {
                        eprintln!("[module] {requested}: error {error}");
                    }
                    set_error(ctx, error);
                    ok(0)
                }
            }
        }
        "GetModuleFileNameA" => {
            let path = crt::path_out(ctx, memory, &module_path(ctx, args[0]));
            let (bytes, length, truncated) = module_file_name(&path, args[2]);
            if !bytes.is_empty() {
                let _ = memory.write_bytes(args[1], &bytes);
            }
            if truncated {
                set_error(ctx, 122); // ERROR_INSUFFICIENT_BUFFER
            }
            ok(length)
        }

        // ── Resources ──
        "FindResourceA" => {
            let name_id = user::res_name(memory, args[1]);
            let kind = user::res_name(memory, args[2]);
            match user::find_resource_any(ctx, memory, args[0], &kind, &name_id) {
                Some((va, size)) => {
                    ctx.shared.borrow_mut().resource_sizes.insert(va, size);
                    ok(va)
                }
                None => {
                    set_error(ctx, 1814);
                    ok(0)
                }
            }
        }
        "LoadResource" => ok(args[1]),
        "LockResource" => ok(args[0]),
        "FreeResource" => ok(0),
        "SizeofResource" => ok(ctx
            .shared
            .borrow()
            .resource_sizes
            .get(&args[1])
            .copied()
            .unwrap_or(0)),

        // ── Atoms ──
        "GlobalAddAtomA" | "AddAtomA" | "GlobalFindAtomA" | "FindAtomA" => {
            if args[0] < 0x10000 {
                return ok(args[0]);
            }
            let text = String::from_utf8_lossy(&read_cstr(memory, args[0])).into_owned();
            if let Some(number) = text.strip_prefix('#').and_then(|n| n.parse::<u32>().ok()) {
                return ok(number);
            }
            let mut shared = ctx.shared.borrow_mut();
            let position = shared
                .global_atoms
                .iter()
                .position(|a| a.eq_ignore_ascii_case(&text));
            match position {
                Some(index) => ok(0xC000 + index as u32),
                None if name.contains("Find") => ok(0),
                None => {
                    shared.global_atoms.push(text);
                    ok(0xC000 + shared.global_atoms.len() as u32 - 1)
                }
            }
        }
        "GlobalGetAtomNameA" | "GetAtomNameA" => {
            let atom = args[0];
            let text = if atom < 0xC000 {
                Some(format!("#{atom}"))
            } else {
                ctx.shared
                    .borrow()
                    .global_atoms
                    .get((atom - 0xC000) as usize)
                    .cloned()
            };
            match text {
                Some(text) => {
                    let mut bytes = text.into_bytes();
                    bytes.truncate(args[2].saturating_sub(1) as usize);
                    let _ = write_cstr(memory, args[1], &bytes);
                    ok(bytes.len() as u32)
                }
                None => ok(0),
            }
        }
        "GlobalDeleteAtom" | "DeleteAtom" => ok(0),

        // ── Files ──
        "CreateFileA" => {
            let path = crt::read_path(ctx, memory, args[0]);
            let access = args[1];
            let disposition = args[4];
            // A file on a share (#479).
            if let Some(handle) = crate::win32::netfs::create_file(ctx, &path, access, disposition) {
                return ok(handle);
            }
            let (read, write, append) = file_access(access);
            let (create, truncate, must_not_exist) = match disposition {
                1 => (true, false, true),
                2 => (true, true, false),
                3 => (false, false, false),
                4 => (true, false, false),
                5 => (false, true, false),
                _ => (false, false, false),
            };
            let op = if write || create || truncate { FileOp::Write } else { FileOp::Read };
            let (uses, share) = (crate::win32::shares::uses(access), args[2]);
            // Found, checked and read (whole, on the bare-metal kernel)
            // without the process's lock (`slow`); the handle is made
            // with it, below.
            enum Failed {
                Resolve(u32),
                Missing,
                Sharing(u32),
                Open(u32),
            }
            let paths = crt::Paths::of(ctx);
            let null_device = crt::is_null_device(&path);
            let opened = crate::win32::slow::io(ctx, || {
                // Opening one that is there: not there is "not found"
                // whatever the caller's rights (#162).
                // A file OTW only shows on the drive (a font of its set),
                // opened with a right to change it beside its data (its
                // times and attributes, to delete it): the drive's own
                // copy, as for a write (#892).
                let op = if op == FileOp::Read && access & crt::CHANGING_RIGHTS != 0 && crt::shows_only(&paths.absolute(&path)) { FileOp::Write } else { op };
                let resolve = || if create { paths.resolve(&path, op) } else { paths.resolve_existing(&path, op) };
                // Emptied as it is opened (CREATE_ALWAYS,
                // TRUNCATE_EXISTING): a file a drive only shows is not
                // copied first (#933).
                let host = if truncate { crt::replacing_whole(resolve) } else { resolve() }.map_err(Failed::Resolve)?;
                let made = create && !host.exists();
                if std::env::var_os("OTW_TRACE_FILES").is_some() {
                    eprintln!("[file] CreateFile {:?} access {access:#x} disposition {disposition} -> {:?}", String::from_utf8_lossy(&path), host);
                }
                if !create && !host.exists() {
                    return Err(Failed::Missing);
                }
                // Share modes (`shares`): checked before the file is
                // touched (an open that truncates must not, if it may not
                // open).
                let share_key = (!host.is_dir()).then(|| host.to_string_lossy().into_owned());
                if let Some(key) = &share_key {
                    crate::win32::shares::with(|s| s.check(key, uses, share)).map_err(Failed::Sharing)?;
                }
                let file = if null_device {
                    None
                } else {
                    if truncate {
                        // (After the checks above: a call they refuse
                        // leaves the drive showing the host's file.)
                        crt::replace_shown(&host);
                    }
                    Some(crt::open_host_with(&host, read, write || create || truncate, create, truncate, must_not_exist, append).map_err(Failed::Open)?)
                };
                Ok((share_key, file, made))
            });
            let opened = match opened {
                Ok((share_key, file, made)) => {
                    // A new file: its creator owns it, and it has the DACL
                    // its SECURITY_ATTRIBUTES give, if any (#530).
                    if made && !null_device {
                        crate::win32::security::api::secure_new_file(ctx, memory, &path, args[3]);
                    }
                    Ok((share_key, file.map_or_else(|| crt::register_null_device(ctx), |file| crt::register_file(ctx, file))))
                }
                Err(Failed::Resolve(code)) => {
                    // A sandboxed process: its broker may open it for it
                    // (through its interception of NtCreateFile).
                    let text = String::from_utf8_lossy(&path).into_owned();
                    if let Some(handle) = (code == 5).then(|| crate::win32::ntfile::brokered_open(ctx, memory, &text, access, args[2], disposition, args[5])).flatten() {
                        set_error(ctx, 0);
                        return ok(handle);
                    }
                    set_error(ctx, code);
                    return ok(INVALID);
                }
                Err(Failed::Missing) => {
                    trace_io_path(&path, format_args!("not opened (access {access:#x}, disposition {disposition}): not found"));
                    set_error(ctx, 2);
                    return ok(INVALID);
                }
                Err(Failed::Sharing(code)) => {
                    trace_io_path(&path, format_args!("not opened (access {access:#x}, share {share:#x}): sharing violation"));
                    set_error(ctx, code);
                    return ok(INVALID);
                }
                Err(Failed::Open(code)) => Err(code),
            };
            match opened {
                Ok((share_key, handle)) => {
                    if let Some(key) = &share_key {
                        let pid = ctx.shared.borrow().pid;
                        if let Err(code) = crate::win32::shares::with(|s| s.open(key, (pid, handle), uses, share)) {
                            // Another thread opened it in between.
                            crt::close_file(ctx, handle);
                            set_error(ctx, code);
                            return ok(INVALID);
                        }
                    }
                    ctx.shared.borrow_mut().file_paths.insert(handle, path);
                    // Inheritable when its SECURITY_ATTRIBUTES says (#298).
                    crate::win32::spawn::set_own_inheritable(ctx, handle, crate::win32::sync::inherits(memory, args[3]));
                    trace_io(ctx, handle, format_args!("opened (access {access:#x}, share {share:#x}, disposition {disposition}, size {:?})", crt::file_size(ctx, handle)));
                    set_error(ctx, 0);
                    ok(handle)
                }
                Err(code) => {
                    trace_io_path(&path, format_args!("not opened (access {access:#x}, disposition {disposition}): error {code}"));
                    set_error(ctx, code);
                    ok(INVALID)
                }
            }
        }
        "_lopen" | "_lcreat" => {
            let path = crt::read_path(ctx, memory, args[0]);
            let result = if name == "_lcreat" {
                crt::open_file(ctx, &path, true, true, true, true, false)
            } else {
                let mode = args[1] & 3;
                crt::open_file(ctx, &path, mode != 1, mode != 0, false, false, false)
            };
            match result {
                Ok(handle) => {
                    ctx.shared.borrow_mut().file_paths.insert(handle, path);
                    ok(handle)
                }
                Err(code) => {
                    set_error(ctx, code);
                    ok(INVALID)
                }
            }
        }
        "CloseHandle" | "_lclose" => {
            trace_io(ctx, args[0], format_args!("closed"));
            // An event, mutex, semaphore, timer, thread or process handle
            // of this process's (#305).
            if name == "CloseHandle" && crate::win32::sync::close(ctx, args[0]) {
                ctx.shared.borrow_mut().own_inheritable.remove(&args[0]);
                return ok(1);
            }
            let pid = ctx.shared.borrow().pid;
            crate::win32::locks::with(|locks| locks.release(pid, Some(args[0])));
            crate::win32::shares::with(|shares| shares.release(pid, Some(args[0])));
            crate::win32::registry::transaction_closed(pid, args[0]);
            if name == "CloseHandle" && (crate::win32::keyed::close(ctx, args[0]) || crate::win32::procs::api::close_snapshot(ctx, args[0])) {
                // A keyed event's or a toolhelp snapshot's handle (#335).
                return ok(1);
            }
            if name == "CloseHandle" && crate::win32::registry::close_key(args[0]) {
                // An open registry key (a copy DuplicateHandle made, #329).
                return ok(1);
            }
            {
                let mut shared = ctx.shared.borrow_mut();
                shared.file_paths.remove(&args[0]);
                shared.own_inheritable.remove(&args[0]);
                // A folder's listing NtQueryDirectoryFile was going through.
                shared.finds.remove(&args[0]);
            }
            let closed = crt::close_file(ctx, args[0]);
            if !closed && name == "CloseHandle" && crate::win32::sync::was_closed(ctx, args[0]) {
                // Closed before (#305).
                set_error(ctx, 6); // ERROR_INVALID_HANDLE
                return ok(0);
            }
            ok(if name == "_lclose" {
                if closed {
                    0
                } else {
                    INVALID
                }
            } else {
                1
            })
        }
        "ReadFile" | "_lread" => {
            let overlapped = if name == "ReadFile" { args[4] } else { 0 };
            seek_to_overlapped(ctx, memory, args[0], overlapped);
            let at = crt::seek_file(ctx, args[0], 0, 1);
            let bytes = crt::read_file(ctx, args[0], args[2] as usize);
            trace_io(ctx, args[0], format_args!("read {} at {at:?}: {:?}", args[2], bytes.as_ref().map(Vec::len)));
            if let Some(bytes) = &bytes {
                finish_overlapped(ctx, memory, overlapped, bytes.len() as u32);
            }
            match bytes {
                Some(bytes) => {
                    let _ = memory.write_bytes(args[1], &bytes);
                    if name == "ReadFile" {
                        if args[3] != 0 {
                            let _ = memory.write_u32(args[3], bytes.len() as u32);
                        }
                        ok(1)
                    } else {
                        ok(bytes.len() as u32)
                    }
                }
                None => {
                    set_error(ctx, 6);
                    ok(if name == "ReadFile" { 0 } else { INVALID })
                }
            }
        }
        // _lwrite of no bytes ends the file where its pointer is (as
        // _hwrite does): Windows 95 Notepad saves over a longer file by
        // OpenFile (no OF_CREATE), _lwrite of the text, then _lwrite of 0.
        "_lwrite" if args[2] == 0 => {
            let ended = dispatch(ctx, memory, "SetEndOfFile", &[args[0]]).map_or(0, |r| r.value);
            ok(if ended != 0 { 0 } else { u32::MAX })
        }
        "WriteFile" | "_lwrite" => {
            let Some(bytes) = memory.read_bytes(args[1], args[2] as usize) else {
                return ok(0);
            };
            let overlapped = if name == "WriteFile" { args[4] } else { 0 };
            seek_to_overlapped(ctx, memory, args[0], overlapped);
            trace_io(ctx, args[0], format_args!("write {} at {:?}", bytes.len(), crt::seek_file(ctx, args[0], 0, 1)));
            let written = if (args[0] as i32) <= -10 && (args[0] as i32) >= -12 {
                use std::io::Write;
                let mut stdout = std::io::stdout().lock();
                let _ = stdout.write_all(&bytes);
                let _ = stdout.flush();
                Some(bytes.len())
            } else {
                crt::write_file(ctx, args[0], &bytes)
            };
            if let Some(count) = written {
                finish_overlapped(ctx, memory, overlapped, count as u32);
            }
            match written {
                Some(count) => {
                    if name == "WriteFile" {
                        if args[3] != 0 {
                            let _ = memory.write_u32(args[3], count as u32);
                        }
                        ok(1)
                    } else {
                        ok(count as u32)
                    }
                }
                None => {
                    set_error(ctx, 6);
                    ok(if name == "WriteFile" { 0 } else { INVALID })
                }
            }
        }
        "SetFilePointer" | "_llseek" => {
            let (offset, method) = if name == "_llseek" {
                (args[1] as i32 as i64, args[2])
            } else {
                let high = if args[2] != 0 {
                    memory.read_u32(args[2]).unwrap_or(0) as i32 as i64
                } else {
                    if (args[1] as i32) < 0 {
                        -1
                    } else {
                        0
                    }
                };
                ((high << 32) | args[1] as i64, args[3])
            };
            match crt::seek_file(ctx, args[0], offset, method) {
                Some(position) => {
                    if name == "SetFilePointer" && args[2] != 0 {
                        let _ = memory.write_u32(args[2], (position >> 32) as u32);
                    }
                    // NO_ERROR: a low part of 0xFFFFFFFF is a position.
                    set_error(ctx, 0);
                    ok(position as u32)
                }
                None => {
                    // A file, sought before its start: ERROR_NEGATIVE_SEEK.
                    // The CRT counts on it: opening a file for text
                    // read/write, it seeks to the end less one to look for
                    // a Ctrl+Z, and only an empty file's
                    // ERROR_NEGATIVE_SEEK lets the open go on.
                    let is_file = ctx.shared.borrow().files.contains_key(&args[0]);
                    set_error(ctx, if is_file { 131 } else { 6 });
                    ok(INVALID)
                }
            }
        }
        "GetFileSize" => match crt::file_size(ctx, args[0]) {
            Some(size) => {
                if args[1] != 0 {
                    let _ = memory.write_u32(args[1], (size >> 32) as u32);
                }
                ok(size as u32)
            }
            None => ok(INVALID),
        },
        "SetEndOfFile" => {
            let position = crt::seek_file(ctx, args[0], 0, 1);
            let done = {
                let shared = ctx.shared.borrow();
                match (shared.files.get(&args[0]), position) {
                    (Some(file), Some(position)) => file.set_len(position).is_ok(),
                    _ => false,
                }
            };
            after_handle_write(ctx, args[0]);
            trace_io(ctx, args[0], format_args!("set end at {position:?}: {done}"));
            ok(done as u32)
        }
        "FlushFileBuffers" => ok(1),
        // (file, offset low, high, length low, high): an exclusive lock
        // that does not wait.
        "LockFile" | "UnlockFile" => {
            let start = args[1] as u64 | (args[2] as u64) << 32;
            let length = args[3] as u64 | (args[4] as u64) << 32;
            match crate::win32::nt::lock_range(ctx, args[0], start, length, (name == "LockFile").then_some(true)) {
                Ok(()) => ok(1),
                Err(code) => {
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        // (file, &creation, &access, &write): NULL or a zero time leaves
        // one, as FILE_BASIC_INFORMATION's 0 (`time_to_set`, #738).
        "SetFileTime" => {
            let time = |memory: &mut dyn GuestMemory, va: u32| if va == 0 { 0 } else { read_filetime(memory, va) };
            let (created, accessed, written) = (time(memory, args[1]), time(memory, args[2]), time(memory, args[3]));
            match set_handle_times(ctx, args[0], created, accessed, written) {
                Ok(()) => ok(1),
                Err(code) => {
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        "GetFileTime" => {
            let metadata = ctx
                .shared
                .borrow()
                .files
                .get(&args[0])
                .and_then(|f| f.metadata().ok());
            let Some(metadata) = metadata else {
                return ok(0);
            };
            let (created, accessed, written) = handle_times(ctx, args[0], &metadata);
            write_filetime(memory, args[1], created);
            write_filetime(memory, args[2], accessed);
            write_filetime(memory, args[3], written);
            ok(1)
        }
        "DuplicateHandle" => {
            // GetCurrentThread's pseudo handle (or a thread's handle): a
            // real handle to that thread, signalled only when it ends. Qt
            // watches the threads it adopts with such handles and frees a
            // thread's data once its handle is signalled (#137); the pseudo
            // handle itself named no object, which every wait took as
            // signalled at once.
            //
            // Every copy is a handle of its own (#300): a process's or
            // thread's names the same one, a file's the same open file;
            // closing it leaves the source as it was. GetCurrentProcess's
            // pseudo handle gives a real handle to this process (how a
            // parent hands a child a handle to wait on it, #299).
            // (handle source process, source, target process, &new, access,
            // inherit, options)
            let me = ctx.shared.borrow().pid;
            if crate::win32::sync::was_closed(ctx, args[1]) {
                // A handle the program closed (#305).
                set_error(ctx, 6); // ERROR_INVALID_HANDLE
                return ok(0);
            }
            let duplicate = if args[1] == 0xFFFF_FFFE {
                crate::win32::sync::new_thread_handle(ctx, memory.current_thread())
            } else if args[1] == u32::MAX {
                crate::win32::sync::open_process(ctx, me)
            } else if let Some(thread) = crate::win32::sync::thread_of_handle(ctx, args[1]) {
                crate::win32::sync::new_thread_handle(ctx, thread)
            } else if let Some(handle) = crate::win32::sync::duplicate_own(ctx, args[1]) {
                handle
            } else if let Some(key) = crate::win32::registry::duplicate_key(args[1]) {
                // An open registry key: the same key opened again (#329).
                key
            } else if let Some(event) = crate::win32::keyed::duplicate(ctx, args[1]) {
                // A keyed event: another handle to it (#335).
                event
            } else if let Some(snapshot) = crate::win32::procs::api::duplicate_snapshot(ctx, args[1]) {
                // A toolhelp snapshot: the same one, read position and
                // all (#335).
                snapshot
            } else if crate::win32::registry::is_transaction(me, args[1]) {
                // A KTM transaction: it lives while either handle is open
                // (#335).
                let copy = ctx.shared.borrow_mut().alloc_handle();
                crate::win32::registry::duplicate_transaction(me, args[1], copy);
                copy
            } else if ctx.shared.borrow().finds.contains_key(&args[1]) {
                // A FindFirstFile search is no kernel object on Windows
                // (its handle points at the search's own data): it cannot
                // be duplicated (#329).
                set_error(ctx, 6); // ERROR_INVALID_HANDLE
                return ok(0);
            } else {
                let mut shared = ctx.shared.borrow_mut();
                let clone = shared.files.get(&args[1]).and_then(|f| f.try_clone().ok());
                match clone {
                    Some(file) => {
                        let handle = shared.alloc_handle() | 0x0070_0000;
                        shared.files.insert(handle, file);
                        if let Some(path) = shared.file_paths.get(&args[1]).cloned() {
                            shared.file_paths.insert(handle, path);
                        }
                        crate::win32::shares::with(|shares| shares.duplicate((me, args[1]), (me, handle)));
                        handle
                    }
                    // (Objects of other kinds: the same handle, as before.)
                    None => args[1],
                }
            };
            if duplicate != args[1] {
                // Inheritable as bInheritHandle says (WiX's Burn hands
                // its copy an inheritable duplicate of its file, #298).
                crate::win32::spawn::set_own_inheritable(ctx, duplicate, args[5] != 0);
                // DUPLICATE_CLOSE_SOURCE: the source is closed (a file,
                // or since #305 a process's or thread's handle).
                if args[6] & 1 != 0 && args[1] < 0xFFFF_FFFE {
                    let _ = dispatch(ctx, memory, "CloseHandle", &[args[1]]);
                }
            }
            if args[3] != 0 {
                let _ = memory.write_ptr(args[3], crate::kernel::syscall::widen(duplicate));
            }
            ok(1)
        }
        "GetFileAttributesA" => {
            let path = crt::read_path(ctx, memory, args[0]);
            if let Some(attributes) = crate::win32::netfs::attributes(ctx, &path) {
                return ok(attributes);
            }
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                let found = crt::host_path_in(ctx, &path).is_some_and(|p| p.exists());
                eprintln!("[file] GetFileAttributes {:?}: {}", String::from_utf8_lossy(&path), if found { "found" } else { "missing" });
            }
            let paths = crt::Paths::of(ctx);
            match crate::win32::slow::io(ctx, || paths.resolve(&path, FileOp::Read).map(|p| crate::win32::fileattr::of_path(&p))) {
                Ok(Some(attributes)) => ok(attributes),
                Ok(None) => {
                    set_error(ctx, 2);
                    ok(INVALID)
                }
                Err(code) => {
                    // A sandboxed process: its broker may ask for it
                    // (through its interception of NtQueryFullAttributesFile).
                    let text = String::from_utf8_lossy(&path).into_owned();
                    if let Some(found) = (code == 5).then(|| crate::win32::ntfile::brokered_attributes(ctx, memory, &text)).flatten() {
                        set_error(ctx, 0);
                        return ok(found.attributes);
                    }
                    set_error(ctx, code);
                    ok(INVALID)
                }
            }
        }
        // Read-only, hidden, system and archive are kept (`fileattr`,
        // #773); changing them is a change the process must be allowed to
        // make.
        "SetFileAttributesA" => {
            let path = crt::read_path(ctx, memory, args[0]);
            if let Some(done) = crate::win32::netfs::set_file_attributes(ctx, &path, args[1]) {
                return ok(done);
            }
            let paths = crt::Paths::of(ctx);
            let result = crate::win32::slow::io(ctx, || match paths.resolve_existing(&path, FileOp::Write) {
                Ok(host) if host.exists() => crate::win32::fileattr::set(&host, args[1]),
                Ok(_) => Err(2),
                Err(code) => Err(code),
            });
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] SetFileAttributes {:?} {:#x} -> {result:?}", String::from_utf8_lossy(&path), args[1]);
            }
            match result {
                Ok(()) => ok(1),
                Err(code) => {
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        "DeleteFileA" => {
            let path = crt::read_path(ctx, memory, args[0]);
            if let Some(done) = crate::win32::netfs::delete_file(ctx, &path) {
                return ok(done);
            }
            // Found, checked and deleted without the process's lock
            // (`slow`): Ok(deleted), Err((code, a sharing violation)).
            let paths = crt::Paths::of(ctx);
            let result = crate::win32::slow::io(ctx, || {
                let host = paths.resolve(&path, FileOp::Delete).map_err(|code| (code, false))?;
                // Not a read-only file (#773).
                if crate::win32::fileattr::read_only(&host) {
                    return Err((5, false));
                }
                // Not while a handle that does not share delete has it.
                crate::win32::shares::with(|s| s.may_delete(&host.to_string_lossy(), None)).map_err(|code| (code, true))?;
                let result = std::fs::remove_file(&host);
                if result.is_ok() {
                    crt::note_deleted(&host);
                }
                if std::env::var_os("OTW_TRACE_FILES").is_some() {
                    eprintln!("[file] DeleteFile {:?} ({host:?}) -> {result:?}", String::from_utf8_lossy(&path));
                }
                Ok(result.is_ok())
            });
            match result {
                Ok(removed) => {
                    if !removed {
                        set_error(ctx, 2);
                    }
                    ok(removed as u32)
                }
                // A sandboxed process: its broker may delete it.
                Err((5, false)) if brokered_delete(ctx, memory, &path) => {
                    set_error(ctx, 0);
                    ok(1)
                }
                Err((code, sharing)) => {
                    if sharing {
                        trace_io_path(&path, format_args!("not deleted: sharing violation"));
                    }
                    set_error(ctx, code);
                    ok(0)
                }
            }
        }
        "MoveFileA" | "CopyFileA" => {
            let from = crt::read_path(ctx, memory, args[0]);
            let to = crt::read_path(ctx, memory, args[1]);
            let from_op = if name == "MoveFileA" { FileOp::Delete } else { FileOp::Read };
            let moving = name == "MoveFileA";
            // MoveFileA has two arguments; only CopyFileA has bFailIfExists.
            let fail_if_exists = !moving && args.get(2).is_some_and(|&a| a != 0);
            // On a share, or between a share and a drive (#479).
            if let Some(done) = crate::win32::netfs::move_or_copy(ctx, &from, &to, moving, !moving && !fail_if_exists) {
                return ok(done);
            }
            // Moved or copied (whole, on the bare-metal kernel) without
            // the process's lock (`slow`): Ok(done), Err(error code).
            let paths = crt::Paths::of(ctx);
            let done = crate::win32::slow::io(ctx, || {
                // (The target is replaced whole: no copy first of a file
                // a drive only shows, #933.)
                let (from, to) = match (paths.resolve(&from, from_op), crt::replacing_whole(|| paths.resolve(&to, FileOp::Write))) {
                    (Err(code), _) | (_, Err(code)) => return Err(code),
                    (Ok(from), Ok(to)) => (from, to),
                };
                // A read-only file is not replaced (#773).
                if to.is_file() && crate::win32::fileattr::read_only(&to) && !(fail_if_exists && !moving) {
                    return Err(5);
                }
                if moving {
                    // The file, and the one it replaces, must allow
                    // deleting.
                    let (from_key, to_key) = (from.to_string_lossy().into_owned(), to.to_string_lossy().into_owned());
                    crate::win32::shares::with(|s| s.may_move(&from_key, to.exists().then_some(to_key.as_str())))?;
                    if crt::move_host(&from, &to).is_err() {
                        return Err(crt::move_error(&from, &to));
                    }
                    crate::win32::shares::with(|s| s.rename(&from_key, &to_key));
                    crate::win32::locks::with(|l| l.rename(&from_key, &to_key));
                    crt::note_moved(&from, &to);
                    Ok(true)
                } else if fail_if_exists && to.exists() {
                    Ok(false)
                } else {
                    // A copy is a new file: it inherits what its folder
                    // hands down, not the source's DACL (#536).
                    let new = !to.exists();
                    // (Never through a link to the host's file.)
                    if !crt::replace_shown(&to) {
                        return Err(5);
                    }
                    let copied = std::fs::copy(&from, &to).is_ok();
                    if copied && new {
                        crt::note_made(paths.token(), &to);
                    }
                    // With the source's attributes, as CopyFile copies them.
                    if copied {
                        crate::win32::fileattr::copy(&from, &to);
                    }
                    Ok(copied)
                }
            });
            let done = match done {
                // A sandboxed process: its broker may move it.
                Err(5) if moving && brokered_move(ctx, memory, &from, &to, false) => {
                    set_error(ctx, 0);
                    true
                }
                Err(code) => {
                    set_error(ctx, code);
                    false
                }
                Ok(done) => done,
            };
            ok(done as u32)
        }
        "CreateDirectoryA" | "RemoveDirectoryA" => {
            let path = crt::read_path(ctx, memory, args[0]);
            if let Some(done) = crate::win32::netfs::directory(ctx, &path, name == "CreateDirectoryA") {
                return ok(done);
            }
            // A folder that is there already is reported so, whoever asks
            // (before whether they may make folders in its parent):
            // NSIS makes each folder of a path in turn, and a standard
            // user may not make one in C:\ but finds C:\Users there.
            let paths = crt::Paths::of(ctx);
            if name == "CreateDirectoryA" && crate::win32::slow::io(ctx, || paths.resolve(&path, FileOp::Read).is_ok_and(|host| host.exists())) {
                if std::env::var_os("OTW_TRACE_FILES").is_some() {
                    eprintln!("[file] {name} {:?} -> already there", String::from_utf8_lossy(&path));
                }
                set_error(ctx, 183); // ERROR_ALREADY_EXISTS
                return ok(0);
            }
            // A folder that is the process's current directory is in use:
            // Windows does not remove it (NSIS installers remove
            // $INSTDIR, empty and current, before they write into it).
            if name == "RemoveDirectoryA" {
                let current = ctx.shared.borrow().current_dir.clone();
                if same_folder(&crt::absolute(ctx, &path), &current) {
                    if std::env::var_os("OTW_TRACE_FILES").is_some() {
                        eprintln!("[file] {name} {:?} -> the current directory: in use", String::from_utf8_lossy(&path));
                    }
                    set_error(ctx, 32); // ERROR_SHARING_VIOLATION
                    return ok(0);
                }
            }
            let op = if name == "CreateDirectoryA" { FileOp::CreateFolder } else { FileOp::Delete };
            let creating = name == "CreateDirectoryA";
            let result = crate::win32::slow::io(ctx, || {
                paths.resolve(&path, op).map(|p| {
                    if creating {
                        std::fs::create_dir(p)
                    } else {
                        let removed = std::fs::remove_dir(&p);
                        if removed.is_ok() {
                            crt::note_deleted(&p);
                        }
                        removed
                    }
                })
            });
            let result = match result {
                Ok(result) => result,
                Err(code) => {
                    set_error(ctx, code);
                    return ok(0);
                }
            };
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] {name} {:?} -> {result:?}", String::from_utf8_lossy(&path));
            }
            match result {
                Ok(()) => {
                    // A new folder: its creator owns it, and it has the
                    // DACL its SECURITY_ATTRIBUTES give, if any (#530).
                    if creating {
                        crate::win32::security::api::secure_new_file(ctx, memory, &path, args[1]);
                    }
                    ok(1)
                }
                Err(error) => {
                    set_error(
                        ctx,
                        match error.kind() {
                            std::io::ErrorKind::AlreadyExists => 183, // ERROR_ALREADY_EXISTS
                            std::io::ErrorKind::NotFound => 3,        // ERROR_PATH_NOT_FOUND
                            _ => 5,                                    // ERROR_ACCESS_DENIED
                        },
                    );
                    ok(0)
                }
            }
        }
        "FindFirstFileA" | "FindNextFileA" => {
            if name == "FindNextFileA" {
                // A search of a folder on a share (#479).
                if let Some(found) = crate::win32::netfs::find_next(ctx, memory, args[0], args[1]) {
                    return ok(found);
                }
                let mut shared = ctx.shared.borrow_mut();
                let Some(search) = shared.finds.get_mut(&args[0]) else {
                    drop(shared);
                    set_error(ctx, 6); // ERROR_INVALID_HANDLE
                    return ok(0);
                };
                let Some((entry_name, metadata)) = search.entries.get(search.next).cloned() else {
                    drop(shared);
                    set_error(ctx, 18); // ERROR_NO_MORE_FILES
                    return ok(0);
                };
                let (attributes, short) = search.details.get(search.next).cloned().unwrap_or_default();
                search.next += 1;
                drop(shared);
                let entry_name = crt::path_out(ctx, memory, &entry_name);
                write_find_data(memory, args[1], &entry_name, &metadata, (attributes, &short));
                return ok(1);
            }
            let path = crt::read_path(ctx, memory, args[0]);
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] FindFirstFile {:?}", String::from_utf8_lossy(&path));
            }
            if let Some(handle) = crate::win32::netfs::find_first(ctx, memory, &path, args[1]) {
                return ok(handle);
            }
            let split = path.iter().rposition(|b| *b == b'\\' || *b == b'/');
            let (pattern_dir, pattern) = match split {
                Some(p) => (path[..p].to_vec(), path[p + 1..].to_vec()),
                None => (Vec::new(), path.clone()),
            };
            // A bare name is looked for in the current directory.
            let current = ctx.shared.borrow().current_dir.clone();
            let dir = if pattern_dir.is_empty() { &current } else { &pattern_dir };
            let host_dir = match crt::resolve(ctx, dir, FileOp::List) {
                Ok(host) => host,
                Err(code) => {
                    // A sandboxed process: its broker may open the folder
                    // for it (through its interception of NtOpenFile), and
                    // what a handle to it lists is the process's to see.
                    match (code == 5).then(|| brokered_folder(ctx, memory, dir)).flatten() {
                        Some(host) => host,
                        None => {
                            set_error(ctx, code);
                            return ok(INVALID);
                        }
                    }
                }
            };
            // A file is no folder to search: Windows fails the search with
            // ERROR_DIRECTORY (STATUS_NOT_A_DIRECTORY), and finds no "."
            // in it. NSIS tests for a folder with IfFileExists "x\*.*":
            // given dots inside a file, Mozilla's installer took every file
            // in its core folder for a folder and copied none.
            if std::fs::metadata(&host_dir).is_ok_and(|meta| !meta.is_dir()) {
                set_error(ctx, 267); // ERROR_DIRECTORY
                return ok(INVALID);
            }
            let list = |d: &std::path::Path| -> Vec<(Vec<u8>, std::fs::Metadata)> {
                let mut found: Vec<(Vec<u8>, std::fs::Metadata)> = std::fs::read_dir(d)
                    .map(|it| it.filter_map(Result::ok).filter_map(|e| Some((e.file_name().to_string_lossy().as_bytes().to_vec(), crt::entry_metadata(&e).ok()?))).collect())
                    .unwrap_or_default();
                // By name or by 8.3 name (#775).
                crate::win32::fileattr::retain_found(d, &pattern, &mut found);
                found
            };
            // (Listed without the process's lock: `slow`.)
            let mut entries = crate::win32::slow::io(ctx, || list(&host_dir));
            // A virtualized program sees what it put in its virtual store
            // as if it were in the folder.
            if let Some(store) = crt::virtual_dir(ctx, dir) {
                for (entry_name, metadata) in list(&store) {
                    match entries.iter_mut().find(|(n, _)| otw_fs::filesystem::same_name(&String::from_utf8_lossy(n), &String::from_utf8_lossy(&entry_name))) {
                        Some(existing) => existing.1 = metadata,
                        None => entries.push((entry_name, metadata)),
                    }
                }
            }
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            // "." and ".." first, as Windows lists them in any folder but a
            // drive's root: an empty folder is still found. LibreOffice
            // opens its folders with FindFirstFile(folder\*.*) and takes
            // ERROR_FILE_NOT_FOUND for a folder it cannot open; its empty
            // share\uno_packages\cache\uno_packages stopped it starting
            // (#482).
            let dots: Vec<&[u8]> = dot_entries(dir).into_iter().filter(|dot| wildcard_match(&pattern, dot)).collect();
            if !dots.is_empty() {
                if let Ok(own) = std::fs::metadata(&host_dir) {
                    let parent = host_dir.parent().and_then(|parent| std::fs::metadata(parent).ok()).unwrap_or_else(|| own.clone());
                    let mut listed: Vec<(Vec<u8>, std::fs::Metadata)> =
                        dots.into_iter().map(|dot| (dot.to_vec(), if dot == b"." { own.clone() } else { parent.clone() })).collect();
                    listed.append(&mut entries);
                    entries = listed;
                }
            }
            if std::env::var_os("OTW_TRACE_FILES").is_some() {
                eprintln!("[file] FindFirstFile {:?} in {host_dir:?}: {} found", String::from_utf8_lossy(&pattern), entries.len());
            }
            // Their attributes and 8.3 names (#772, #773).
            let details = crate::win32::slow::io(ctx, || crate::win32::fileattr::details(&host_dir, &entries));
            match entries.first() {
                Some((entry_name, metadata)) => {
                    let entry_name = crt::path_out(ctx, memory, entry_name);
                    write_find_data(memory, args[1], &entry_name, metadata, (details[0].0, &details[0].1));
                    let mut shared = ctx.shared.borrow_mut();
                    let handle = shared.alloc_handle() | 0x0071_0000;
                    shared.finds.insert(handle, crate::win32::FindSearch { entries, next: 1, details });
                    ok(handle)
                }
                None => {
                    set_error(ctx, 2);
                    ok(INVALID)
                }
            }
        }
        "FindClose" => {
            crate::win32::netfs::find_close(ctx, args[0]);
            ctx.shared.borrow_mut().finds.remove(&args[0]);
            ok(1)
        }
        "GetCurrentDirectoryA" => {
            let current = ctx.shared.borrow().current_dir.clone();
            let current = crt::path_out(ctx, memory, &current);
            ok(crate::win32::copy_path(memory, args[1], args[0], &current))
        }
        "SetCurrentDirectoryA" => {
            let path = crt::absolute(ctx, &crt::read_path(ctx, memory, args[0]));
            // A folder on a share (#479).
            if let Some(done) = crate::win32::netfs::set_current_directory(ctx, &path) {
                return ok(done);
            }
            if let Err(code) = crt::resolve(ctx, &path, FileOp::List) {
                set_error(ctx, code);
                return ok(0);
            }
            if crt::host_path(&path).is_some_and(|p| p.is_dir()) {
                let mut path = path;
                while path.len() > 3 && path.ends_with(b"\\") {
                    path.pop();
                }
                ctx.shared.borrow_mut().current_dir = path;
                ok(1)
            } else {
                set_error(ctx, 3); // ERROR_PATH_NOT_FOUND
                ok(0)
            }
        }
        // The legacy user's C:\TEMP; a user's own temporary folder.
        "GetTempPathA" => {
            let token = ctx.shared.borrow().token.clone();
            let temp = if token.is_legacy() { String::from("C:\\TEMP") } else { crate::win32::security::profile::Folders::of(&token).temp };
            if let Some(path) = crt::host_path(temp.as_bytes()) {
                let _ = std::fs::create_dir_all(path);
            }
            let temp = crt::path_out(ctx, memory, format!("{temp}\\").as_bytes());
            ok(crate::win32::copy_path(memory, args[1], args[0], &temp))
        }
        "GetTempFileNameA" => {
            let mut directory = crt::read_path(ctx, memory, args[0]);
            if !directory.ends_with(b"\\") {
                directory.push(b'\\');
            }
            // (Three characters: a W function's may be any.)
            let prefix = crt::read_path(ctx, memory, args[1]);
            let prefix: Vec<u8> = String::from_utf8_lossy(&prefix).chars().take(3).collect::<String>().into_bytes();
            let mut unique = args[2];
            if unique == 0 {
                unique = (ctx.shared.borrow().ticks() as u32 & 0xFFFF).max(1);
            }
            let mut path = directory.clone();
            path.extend_from_slice(&prefix);
            path.extend_from_slice(format!("{unique:04X}.TMP").as_bytes());
            if args[2] == 0 {
                match crt::resolve(ctx, &path, FileOp::Write) {
                    Ok(host) => {
                        let created = std::fs::File::create(&host).map(|_| ());
                        if std::env::var_os("OTW_TRACE_FILES").is_some() {
                            eprintln!("[file] GetTempFileName {:?} ({host:?}) -> {created:?}", String::from_utf8_lossy(&path));
                        }
                    }
                    Err(code) => {
                        set_error(ctx, code);
                        return ok(0);
                    }
                }
            }
            let path = crt::path_out(ctx, memory, &path);
            let _ = write_cstr(memory, args[3], &path);
            ok(unique)
        }
        "GetFullPathNameA" => {
            let path = crt::read_path(ctx, memory, args[0]);
            let current = ctx.shared.borrow().current_dir.clone();
            let full = crt::path_out(ctx, memory, &crt::full_path_name(&current, &path));
            let length = crate::win32::copy_path(memory, args[2], args[1], &full);
            if args[3] != 0 && args[2] != 0 && length < args[1] {
                let file_part = full
                    .iter()
                    .rposition(|b| *b == b'\\')
                    .map(|p| p + 1)
                    .unwrap_or(0);
                let _ = memory.write_u32(args[3], args[2] + file_part as u32);
            }
            ok(length)
        }
        "SearchPathA" => {
            let file = crt::read_path(ctx, memory, args[1]);
            let mut extended = file.clone();
            if args[2] != 0 && !file.contains(&b'.') {
                extended.extend_from_slice(&crt::read_path(ctx, memory, args[2]));
            }
            for directory in [
                b"C:\\".as_slice(),
                b"C:\\WINDOWS\\",
                b"C:\\WINDOWS\\SYSTEM\\",
            ] {
                let candidate = [directory, extended.as_slice()].concat();
                if crt::host_path_in(ctx, &candidate)
                    .map(|p| p.exists())
                    .unwrap_or(false)
                {
                    let candidate = crt::path_out(ctx, memory, &candidate);
                    return ok(crate::win32::copy_path(
                        memory, args[4], args[3], &candidate,
                    ));
                }
            }
            set_error(ctx, 2);
            ok(0)
        }
        // The volume's free and total space, in its clusters of 512-byte
        // sectors (#482); a drive whose volume does not say, 800 MB free
        // of 1 GB in clusters of 4 KiB.
        "GetDiskFreeSpaceA" | "GetDiskFreeSpaceW" => {
            let letter = crate::win32::crt::root_letter(memory, args[0], name.ends_with('W'));
            let clusters = |bytes: u64, cluster: u32| (bytes / cluster.max(512) as u64).min(u32::MAX as u64) as u32;
            let (sectors, free, total) = crate::win32::crt::drive_space(letter)
                .map(|(free, total, cluster)| (cluster.max(512) / 512, clusters(free, cluster), clusters(total, cluster)))
                .unwrap_or((8, 200_000, 250_000));
            for (index, value) in [sectors, 512, free, total].iter().enumerate() {
                if args[index + 1] != 0 {
                    let _ = memory.write_u32(args[index + 1], *value);
                }
            }
            ok(1)
        }

        // ── Time ──
        "CompareFileTime" => {
            let a = read_filetime(memory, args[0]);
            let b = read_filetime(memory, args[1]);
            ok(match a.cmp(&b) {
                std::cmp::Ordering::Less => u32::MAX,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            })
        }
        "FileTimeToSystemTime" => {
            let value = read_filetime(memory, args[0]);
            let secs = (value / 10_000_000) as i64 - 11_644_473_600;
            let millis = ((value / 10_000) % 1000) as u16;
            let days = secs.div_euclid(86400);
            let rem = secs.rem_euclid(86400);
            // Reuse the CRT calendar conversion via localtime-style fields.
            let z = days + 719468;
            let era = z.div_euclid(146097);
            let doe = z - era * 146097;
            let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let day = doy - (153 * mp + 2) / 5 + 1;
            let month = if mp < 10 { mp + 3 } else { mp - 9 };
            let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
            let weekday = (days + 4).rem_euclid(7);
            let fields: [u16; 8] = [
                year as u16,
                month as u16,
                weekday as u16,
                day as u16,
                (rem / 3600) as u16,
                ((rem % 3600) / 60) as u16,
                (rem % 60) as u16,
                millis,
            ];
            let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
            let _ = memory.write_bytes(args[1], &bytes);
            ok(1)
        }
        "SystemTimeToFileTime" => {
            let bytes = memory
                .read_bytes(args[0], 16)
                .unwrap_or_else(|| vec![0; 16]);
            let Some(value) = crate::win32::lockless::system_time_to_filetime(&bytes) else {
                set_error(ctx, 87);
                return ok(0);
            };
            write_filetime(memory, args[1], value);
            ok(1)
        }
        // Local time is UTC (OTW's time zone).
        "GetSystemTime" | "GetLocalTime" => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            let filetime = filetime_from_unix(now.as_secs(), now.subsec_nanos());
            let scratch = user::scratch(ctx, 8);
            write_filetime(memory, scratch, filetime);
            let result = dispatch(ctx, memory, "FileTimeToSystemTime", &[scratch, args[0]]);
            user::free_scratch(ctx, scratch);
            result.map(|_| ApiOutcome::new(0, count))
        }

        // ── Strings ──
        "WideCharToMultiByte" => {
            // (code page, flags, source, units, destination, bytes,
            // lpDefaultChar, lpUsedDefaultChar.) No string, a length of
            // 0, a destination's size without one or below 0: an error
            // (as MultiByteToWideChar).
            if args[2] == 0 || args[3] == 0 || (args[4] == 0 && args[5] != 0) || (args[5] as i32) < 0 {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                return ok(0);
            }
            let length = args[3] as i32;
            let units: Vec<u16> = if length < 0 {
                let mut units = Vec::new();
                let mut offset = 0;
                while let Some(bytes) = memory.read_bytes(args[2] + offset, 2) {
                    let unit = u16::from_le_bytes([bytes[0], bytes[1]]);
                    units.push(unit);
                    offset += 2;
                    if unit == 0 || units.len() > 1 << 20 {
                        break;
                    }
                }
                units
            } else {
                memory
                    .read_bytes(args[2], length as usize * 2)
                    .unwrap_or_default()
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .collect()
            };
            // (A byte-order mark is left out of a code page's text, as
            // before.)
            let units: Vec<u16> = if args[0] == crate::win32::unicode::CP_UTF8 {
                units
            } else {
                units.into_iter().filter(|&unit| unit != 0xFEFF).collect()
            };
            let default = if args[6] != 0 { memory.read_bytes(args[6], 1).map(|b| b[0]) } else { None };
            // The code page asked for (without OTW's symbols, #695), its
            // best fits (#707).
            let (bytes, used) = match crate::win32::unicode::wide_to_multibyte(args[0], args[1], &units, default) {
                Ok(converted) => converted,
                Err(error) => {
                    ctx.shared.borrow_mut().last_error = error;
                    return ok(0);
                }
            };
            if args[7] != 0 {
                let _ = memory.write_u32(args[7], u32::from(used));
            }
            if args[5] == 0 {
                return ok(bytes.len() as u32);
            }
            if bytes.len() > args[5] as usize {
                // Too small: what fits (whole UTF-8 characters), and
                // ERROR_INSUFFICIENT_BUFFER.
                let mut fits = args[5] as usize;
                if args[0] == crate::win32::unicode::CP_UTF8 {
                    while fits > 0 && bytes[fits] & 0xC0 == 0x80 {
                        fits -= 1;
                    }
                }
                let _ = memory.write_bytes(args[4], &bytes[..fits]);
                ctx.shared.borrow_mut().last_error = 122;
                return ok(0);
            }
            let _ = memory.write_bytes(args[4], &bytes);
            ok(bytes.len() as u32)
        }
        _ => {
            let _ = ResName::Id(0);
            None
        }
    }
}

/// ReadFile and WriteFile with an OVERLAPPED: its offset says where in the
/// file (the operation itself finishes at once).
/// OTW_TRACE_IO=text: reads, writes and size changes of the open files
/// whose path contains `text` (any case), with where and how much.
fn trace_io(ctx: &ApiContext, handle: u32, what: core::fmt::Arguments<'_>) {
    if std::env::var_os("OTW_TRACE_IO").is_none() {
        return;
    }
    let path = ctx.shared.borrow().file_paths.get(&handle).cloned().unwrap_or_default();
    trace_io_path(&path, format_args!("{handle:#x} {what}"));
}

fn trace_io_path(path: &[u8], what: core::fmt::Arguments<'_>) {
    let Ok(filter) = std::env::var("OTW_TRACE_IO") else { return };
    let path = String::from_utf8_lossy(path);
    if path.to_ascii_lowercase().contains(&filter.to_ascii_lowercase()) {
        eprintln!("[io] {path}: {what}");
    }
}

fn seek_to_overlapped(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, overlapped: u32) {
    if overlapped == 0 {
        return;
    }
    let at = overlapped + 2 * memory.ptr_size();
    let offset = memory.read_u32(at).unwrap_or(0) as u64 | (memory.read_u32(at + 4).unwrap_or(0) as u64) << 32;
    use std::io::Seek;
    if let Some(handle) = ctx.shared.borrow_mut().files.get_mut(&file) {
        let _ = handle.seek(overlapped_seek(offset));
    }
}

/// Where an OVERLAPPED's offset puts the file's position:
/// 0xFFFFFFFF:FFFFFFFF (FILE_WRITE_TO_END_OF_FILE) is the end of the file
/// (#580), any other offset is from its start.
pub(crate) fn overlapped_seek(offset: u64) -> std::io::SeekFrom {
    if offset == u64::MAX {
        std::io::SeekFrom::End(0)
    } else {
        std::io::SeekFrom::Start(offset)
    }
}

/// What a CreateFile access mask opens a file for: (read, write, append).
/// Generic rights or the file's own (FILE_GENERIC_WRITE has no
/// GENERIC_WRITE bit); a handle with FILE_APPEND_DATA but neither
/// FILE_WRITE_DATA nor a generic right that has it writes every time at
/// the end of the file, wherever its position is: Rust's
/// `OpenOptions::append` opens so (FILE_GENERIC_WRITE less
/// FILE_WRITE_DATA), and its log lines each overwrote the last (#580).
pub(crate) fn file_access(access: u32) -> (bool, bool, bool) {
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const GENERIC_ALL: u32 = 0x1000_0000;
    const FILE_READ_DATA: u32 = 1;
    const FILE_WRITE_DATA: u32 = 2;
    const FILE_APPEND_DATA: u32 = 4;
    let overwrites = access & (GENERIC_WRITE | GENERIC_ALL | FILE_WRITE_DATA) != 0;
    let append = access & FILE_APPEND_DATA != 0 && !overwrites;
    let write = overwrites || append;
    let read = access & (GENERIC_READ | GENERIC_ALL | FILE_READ_DATA) != 0 || !write;
    (read, write, append)
}

/// Mark an OVERLAPPED operation finished: its status, byte count and event.
fn finish_overlapped(ctx: &ApiContext, memory: &mut dyn GuestMemory, overlapped: u32, bytes: u32) {
    if overlapped == 0 {
        return;
    }
    let size = memory.ptr_size();
    let _ = memory.write_ptr(overlapped, 0);
    let _ = memory.write_ptr(overlapped + size, bytes as u64);
    let event = memory.read_ptr(overlapped + 2 * size + 8).unwrap_or(0) as u32;
    if event & !1 != 0 {
        crate::win32::sync::signal(ctx, event & !1);
    }
}

/// DeleteFile of a file a sandboxed process's token may not delete: what
/// Windows' DeleteFile does, open it to delete with NtOpenFile (the
/// broker's interception, which asks the broker) and delete it through
/// that handle. Whether it was deleted.
pub fn brokered_delete(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u8]) -> bool {
    use crate::win32::ntfile;
    let text = String::from_utf8_lossy(path).into_owned();
    let Some(handle) = ntfile::brokered_open_existing(ctx, memory, &text, ntfile::OPEN_TO_DELETE, 7, ntfile::FOR_A_FILE | 0x4000) else {
        return false;
    };
    // The handle may delete it: deleted as its disposition would on its
    // close (unless another open handle does not share deleting).
    ntfile::close_handle(ctx, memory, handle);
    let Some(host) = crt::host_path(&crt::absolute(ctx, path)) else {
        return false;
    };
    crate::win32::slow::io(ctx, || {
        let deleted = crate::win32::shares::with(|s| s.may_delete(&host.to_string_lossy(), None)).is_ok() && std::fs::remove_file(&host).is_ok();
        if deleted {
            crt::note_deleted(&host);
        }
        deleted
    })
}

/// MoveFile(Ex) of a file a sandboxed process's token may not move: what
/// Windows' MoveFileEx does, open it to delete with NtOpenFile and rename
/// it with NtSetInformationFile(FileRenameInformation), both through the
/// broker's interceptions (which ask the broker). Whether it was moved.
pub fn brokered_move(ctx: &ApiContext, memory: &mut dyn GuestMemory, from: &[u8], to: &[u8], replace: bool) -> bool {
    use crate::win32::ntfile;
    let text = String::from_utf8_lossy(from).into_owned();
    let Some(handle) = ntfile::brokered_open_existing(ctx, memory, &text, ntfile::OPEN_TO_DELETE, 7, ntfile::FOR_A_FILE | 0x4000) else {
        return false;
    };
    // A handle another process (the broker) gave is taken in first.
    crate::win32::ipc::adopt_files(ctx, &[u64::from(handle)]);
    let moved = ntfile::brokered_rename(ctx, memory, handle, &String::from_utf8_lossy(to), replace);
    ntfile::close_handle(ctx, memory, handle);
    moved
}

/// The host folder of `dir` (a guest path) when a sandboxed process's
/// broker opened it for listing for the process (FindFirstFile opens the
/// folder with NtOpenFile, which the broker intercepts).
fn brokered_folder(ctx: &ApiContext, memory: &mut dyn GuestMemory, dir: &[u8]) -> Option<std::path::PathBuf> {
    use crate::win32::ntfile;
    let text = String::from_utf8_lossy(dir).into_owned();
    // FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_SHARE_DELETE.
    let handle = ntfile::brokered_open_existing(ctx, memory, &text, ntfile::OPEN_TO_LIST, 7, ntfile::FOR_A_FOLDER)?;
    ntfile::close_handle(ctx, memory, handle);
    crt::host_path(&crt::absolute(ctx, dir)).filter(|host| host.is_dir())
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::security::{Sid, Token};

    #[test]
    fn a_host_files_times_set_are_read_back_to_the_100_ns() {
        // #721: what SetElementTimes gives a root storage's file, as
        // metadata_times (GetFileTime, GetFileAttributesEx, Stat) reads it.
        let dir = ::std::env::temp_dir().join(format!("otw-set-times-{}", ::std::process::id()));
        ::std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("times.doc");
        ::std::fs::write(&file, b"x").unwrap();
        const READ: u64 = 0x01CD_0000_4000_0000; // 2012
        const WRITTEN: u64 = 0x01CC_F5B0_6F0A_4800 + 1_234_567; // 2012, odd 100 ns
        assert!(set_host_times(&file, None, Some(READ), Some(WRITTEN)));
        let (_, accessed, written) = metadata_times(&::std::fs::metadata(&file).unwrap());
        assert_eq!((accessed, written), (READ, WRITTEN));
        // None leaves a time; one before 1970 is set too.
        assert!(set_host_times(&file, None, None, Some(WRITTEN + 10_000_000)));
        assert_eq!(metadata_times(&::std::fs::metadata(&file).unwrap()).1, READ);
        assert!(set_host_times(&file, None, Some(5), None));
        // No such file: false.
        assert!(!set_host_times(&dir.join("none.doc"), None, Some(READ), None));
        let _ = ::std::fs::remove_dir_all(&dir);
    }

    /// A time before 1970 (#784) turns into a FILETIME and back to the
    /// 100 ns, as SetFileTime gives it and GetFileTime reads it, back to
    /// 1601; a host file keeps one (1965) and reads it back, where it read
    /// back as 1996 before.
    #[test]
    fn times_before_1970_turn_into_filetimes_and_back() {
        // 1965-06-15 12:00:00.1234567 UTC.
        const Y1965: u64 = 0x0198_990b_3a63_7687;
        const EPOCH: u64 = 116_444_736_000_000_000;
        for filetime in [Y1965, 1, EPOCH - 1, EPOCH, EPOCH + 1] {
            let time = time_of_filetime(filetime).unwrap();
            assert_eq!(filetime_of(time), filetime, "{filetime:#x}");
        }
        let y1965 = time_of_filetime(Y1965).unwrap();
        assert_eq!(::std::time::UNIX_EPOCH.duration_since(y1965).unwrap(), ::std::time::Duration::new(143_467_199, 876_543_300));
        // Below the 100 ns: the 100 ns it is in.
        assert_eq!(filetime_of(::std::time::UNIX_EPOCH - ::std::time::Duration::from_nanos(50)), EPOCH - 1);
        assert_eq!(filetime_of(::std::time::UNIX_EPOCH - ::std::time::Duration::from_nanos(100)), EPOCH - 1);
        let dir = ::std::env::temp_dir().join(format!("otw-old-times-{}", ::std::process::id()));
        ::std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("old.txt");
        ::std::fs::write(&file, b"x").unwrap();
        let opened = ::std::fs::OpenOptions::new().write(true).open(&file).unwrap();
        assert_eq!(set_file_times(&opened, None, Some(Y1965), Some(Y1965 + 1)), Ok(()));
        let (_, accessed, written) = metadata_times(&::std::fs::metadata(&file).unwrap());
        assert_eq!((accessed, written), (Y1965, Y1965 + 1));
        let _ = ::std::fs::remove_dir_all(&dir);
    }

    /// What a time of -1 and -2 do to a handle's kept times (#752).
    #[test]
    fn kept_times_follow_minus_one_and_minus_two() {
        use TimeToSet::*;
        let none = KeptTimes::default();
        let kept = none.after((10, 20), Leave, Keep);
        assert_eq!(kept, KeptTimes { accessed: None, written: Some(20) }, "-1 keeps the time as it is now");
        assert_eq!(kept.after((11, 99), Keep, Leave), KeptTimes { accessed: Some(11), written: Some(20) }, "a second -1 keeps the first");
        assert_eq!(kept.after((10, 20), Leave, Set(30)), KeptTimes { accessed: None, written: Some(30) }, "a time set while kept is kept");
        assert_eq!(kept.after((10, 20), Set(5), Leave), kept, "one not kept is not kept for being set");
        assert_eq!(kept.after((10, 20), Leave, Resume), none, "-2 lets it go");
        assert_eq!(kept.over((1, 2, 3)), (1, 2, 20));
        assert!(!none.any() && kept.any());
    }

    /// SetFileTime(-1) on a handle (#752): its own writes leave the time
    /// as it was, through GetFileTime, GetFileInformationByHandle(Ex) and
    /// after it closes; -2 lets them change it again; another handle's
    /// writes are not held.
    #[test]
    fn minus_one_stops_the_handles_own_updates() {
        for x64 in [false, true] {
            let root = crate::win32::crt::TestDir::drive("keep-file-time");
            let (ctx, mut m) = if x64 { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
            let k = |m: &mut crate::win32::nt6::testing::Sparse, name: &'static str, args: &[u32]| {
                if name.starts_with("GetFileInformationByHandle") {
                    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
                    return crate::win32::nt::call(&ctx, m, name, &wide).unwrap().value;
                }
                crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", crate::win32::ImportName::named(name), args, 0)
                    .unwrap_or_else(|| panic!("{name}"))
                    .value
            };
            let put = |m: &mut crate::win32::nt6::testing::Sparse, at: u32, value: u64| m.write_bytes(at, &value.to_le_bytes()).unwrap();
            let read = |m: &mut crate::win32::nt6::testing::Sparse, at: u32| u64::from_le_bytes(m.read_bytes(at, 8).unwrap().try_into().unwrap());
            const WRITTEN: u64 = 0x01CD_3F8F_D9A2_0000 + 1_234_567; // 2012
            m.write_bytes(0x2000, b"C:\\log.txt\0").unwrap();
            m.write_bytes(0x2100, b"payload").unwrap();
            let file = k(&mut m, "CreateFileA", &[0x2000, 0x4000_0000, 3, 0, 2, 0, 0]);
            assert_ne!(file, u32::MAX);
            put(&mut m, 0x2208, WRITTEN);
            assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0x2208]), 1);
            put(&mut m, 0x2228, u64::MAX);
            assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0x2228]), 1, "-1");
            assert_eq!(k(&mut m, "WriteFile", &[file, 0x2100, 7, 0x2180, 0]), 1);
            assert_eq!(k(&mut m, "SetEndOfFile", &[file]), 1);
            let host = || metadata_times(&::std::fs::metadata(root.join("log.txt")).unwrap()).2;
            assert_eq!(host(), WRITTEN, "x64 {x64}: the write left the time");
            assert_eq!(k(&mut m, "GetFileTime", &[file, 0, 0, 0x2310]), 1);
            assert_eq!(read(&mut m, 0x2310), WRITTEN);
            assert_eq!(k(&mut m, "GetFileInformationByHandle", &[file, 0x2400]), 1);
            assert_eq!(read(&mut m, 0x2400 + 20), WRITTEN, "ftLastWriteTime");
            // FileBasicInfo: the same write (and change) time (#778).
            assert_eq!(k(&mut m, "GetFileInformationByHandleEx", &[file, 0, 0x2500, 40]), 1);
            assert_eq!((read(&mut m, 0x2500 + 16), read(&mut m, 0x2500 + 24)), (WRITTEN, WRITTEN), "LastWriteTime, ChangeTime");
            assert_eq!(k(&mut m, "CloseHandle", &[file]), 1);
            assert_eq!(host(), WRITTEN, "nor did closing");
            assert!(ctx.shared.borrow().kept_times.is_empty(), "gone with the handle");
            // -2: the handle's writes date the file again.
            let file = k(&mut m, "CreateFileA", &[0x2000, 0x4000_0000, 3, 0, 3, 0, 0]);
            assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0x2228]), 1);
            put(&mut m, 0x2230, u64::MAX - 1);
            assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0x2230]), 1, "-2");
            assert_eq!(k(&mut m, "WriteFile", &[file, 0x2100, 7, 0x2180, 0]), 1);
            assert_eq!(k(&mut m, "CloseHandle", &[file]), 1);
            assert!(host() > WRITTEN + 10_000_000_000, "written now");
            // A folder opened for writing (FILE_FLAG_BACKUP_SEMANTICS), as
            // installers open one to date it: its times are set.
            ::std::fs::create_dir(root.join("Folder")).unwrap();
            m.write_bytes(0x2040, b"C:\\Folder\0").unwrap();
            let folder = k(&mut m, "CreateFileA", &[0x2040, 0x4000_0000, 3, 0, 3, 0x0200_0000, 0]);
            assert_ne!(folder, u32::MAX, "a folder opens for writing");
            assert_eq!(k(&mut m, "SetFileTime", &[folder, 0, 0, 0x2208]), 1);
            assert_eq!(k(&mut m, "CloseHandle", &[folder]), 1);
            assert_eq!(metadata_times(&::std::fs::metadata(root.join("Folder")).unwrap()).2, WRITTEN);
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
            drop(root);
        }
    }

    #[test]
    fn set_file_time_sets_what_get_file_time_and_find_first_file_read_back() {
        // #738: SetFileTime returned TRUE and did nothing, so an installer's
        // extracted files (7-Zip, NSIS set each one's times) were all dated
        // when they were written. 32- and 64-bit programs alike.
        for x64 in [false, true] {
            let root = crate::win32::crt::TestDir::drive("set-file-time");
            let (ctx, mut m) = if x64 { crate::win32::nt6::testing::x64() } else { crate::win32::nt6::testing::x86() };
            let k = |m: &mut crate::win32::nt6::testing::Sparse, name: &'static str, args: &[u32]| {
                if name == "SetFileInformationByHandle" {
                    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
                    return crate::win32::nt::call(&ctx, m, name, &wide).unwrap().value;
                }
                crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", crate::win32::ImportName::named(name), args, 0)
                    .unwrap_or_else(|| panic!("{name}"))
                    .value
            };
            m.write_bytes(0x2000, b"C:\\setup.dat\0").unwrap();
            // CreateFileA(name, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL), a write.
            let file = k(&mut m, "CreateFileA", &[0x2000, 0x4000_0000, 0, 0, 2, 0, 0]);
            assert_ne!(file, u32::MAX);
            m.write_bytes(0x2100, b"payload").unwrap();
            assert_eq!(k(&mut m, "WriteFile", &[file, 0x2100, 7, 0x2180, 0]), 1);
            // 2012, to the 100 ns (read after written: Linux's relatime
            // leaves such an access time).
            const ACCESSED: u64 = 0x01CD_4059_0423_8000 + 7_654_321;
            const WRITTEN: u64 = 0x01CD_3F8F_D9A2_0000 + 1_234_567;
            let put = |m: &mut crate::win32::nt6::testing::Sparse, at: u32, value: u64| m.write_bytes(at, &value.to_le_bytes()).unwrap();
            put(&mut m, 0x2200, ACCESSED);
            put(&mut m, 0x2208, WRITTEN);
            assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0x2200, 0x2208]), 1, "x64 {x64}");
            let times = |m: &mut crate::win32::nt6::testing::Sparse| {
                assert_eq!(k(m, "GetFileTime", &[file, 0x2300, 0x2308, 0x2310]), 1);
                let read = |m: &mut crate::win32::nt6::testing::Sparse, at: u32| u64::from_le_bytes(m.read_bytes(at, 8).unwrap().try_into().unwrap());
                (read(m, 0x2308), read(m, 0x2310))
            };
            assert_eq!(times(&mut m), (ACCESSED, WRITTEN));
            // NULL, 0 and -1 (0xFFFFFFFF'FFFFFFFF) leave a time as it is.
            put(&mut m, 0x2220, 0);
            put(&mut m, 0x2228, u64::MAX);
            assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0x2220, 0x2228]), 1);
            assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0]), 1);
            assert_eq!(times(&mut m), (ACCESSED, WRITTEN));
            // Another negative time: ERROR_INVALID_PARAMETER.
            put(&mut m, 0x2228, 0x8000_0000_0000_0000);
            assert_eq!(k(&mut m, "SetFileTime", &[file, 0, 0, 0x2228]), 0);
            assert_eq!(crate::win32::nt6::testing::last_error(&ctx), 87);
            assert_eq!(times(&mut m), (ACCESSED, WRITTEN));
            // SetFileInformationByHandle(FileBasicInfo): the same times.
            let mut basic = [0u8; 40];
            basic[16..24].copy_from_slice(&(WRITTEN + 10_000_000).to_le_bytes());
            m.write_bytes(0x2400, &basic).unwrap();
            assert_eq!(k(&mut m, "SetFileInformationByHandle", &[file, 0, 0x2400, 40]), 1);
            assert_eq!(times(&mut m), (ACCESSED, WRITTEN + 10_000_000));
            assert_eq!(k(&mut m, "SetFileInformationByHandle", &[file, 0, 0x2400, 36]), 0, "too short");
            assert_eq!(k(&mut m, "CloseHandle", &[file]), 1);
            // Closed: the times stay, and a search lists them.
            assert_eq!(metadata_times(&::std::fs::metadata(root.join("setup.dat")).unwrap()).2, WRITTEN + 10_000_000);
            assert_ne!(k(&mut m, "FindFirstFileA", &[0x2000, 0x3000]), u32::MAX);
            let found = m.read_bytes(0x3000, 28).unwrap();
            assert_eq!(u64::from_le_bytes(found[12..20].try_into().unwrap()), ACCESSED);
            assert_eq!(u64::from_le_bytes(found[20..28].try_into().unwrap()), WRITTEN + 10_000_000);
            // A handle that is none: ERROR_INVALID_HANDLE.
            assert_eq!(k(&mut m, "SetFileTime", &[0x7777, 0, 0, 0x2208]), 0);
            assert_eq!(crate::win32::nt6::testing::last_error(&ctx), 6);
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
            drop(root);
        }
    }

    #[test]
    fn basic_information_times_are_left_or_refused_as_windows_does() {
        assert_eq!(time_to_set(0), Ok(TimeToSet::Leave));
        assert_eq!(time_to_set(u64::MAX), Ok(TimeToSet::Keep), "-1");
        assert_eq!(time_to_set(u64::MAX - 1), Ok(TimeToSet::Resume), "-2");
        assert_eq!(time_to_set(0x8000_0000_0000_0000), Err(()));
        assert_eq!(time_to_set(1), Ok(TimeToSet::Set(1)));
    }

    #[test]
    fn a_large_address_aware_process_has_its_system_dlls_below_2_gib_and_4_gib_to_use() {
        // #250: KERNEL32's image and the other system DLLs' handles split
        // its upper 2 GiB, where 32-bit Firefox reserves 1 GiB.
        let ctx = ApiContext::default();
        assert_eq!(process_module_handle(&ctx, "kernel32.dll"), Some(0xBFF7_0000));
        assert_eq!(process_module_handle(&ctx, "user32.dll"), Some(0xBFF6_0000));
        ctx.shared.borrow_mut().large_address_aware = true;
        let kernel32 = process_module_handle(&ctx, "kernel32.dll").unwrap();
        let user32 = process_module_handle(&ctx, "user32.dll").unwrap();
        let kernelbase = process_module_handle(&ctx, "kernelbase.dll").unwrap();
        for handle in [kernel32, user32, kernelbase] {
            assert!(handle < 0x8000_0000, "{handle:#x}");
        }
        assert_eq!(kernel32, crate::kernel::memory::system_images32_for(true)[1].0, "where its image is");
        assert_eq!(kernelbase, crate::kernel::memory::system_images32_for(true)[2].0);
        assert_eq!(process_module_name(&ctx, kernel32), Some("KERNEL32.dll"));
        assert_eq!(process_module_name(&ctx, user32), Some("USER32.dll"));
        assert_eq!(process_module_name(&ctx, kernelbase), Some("KERNELBASE.dll"));
        // GetSystemInfo's lpMaximumApplicationAddress: 4 GiB, as under WOW64.
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        crate::win32::misc::dispatch(&ctx, &mut memory, "GetSystemInfo", &[0x100]).unwrap();
        assert_eq!(memory.read_u32(0x100 + 12), Some(0xFFFE_FFFF));
        ctx.shared.borrow_mut().large_address_aware = false;
        crate::win32::misc::dispatch(&ctx, &mut memory, "GetSystemInfo", &[0x100]).unwrap();
        assert_eq!(memory.read_u32(0x100 + 12), Some(0x7FFE_FFFF));
    }

    #[test]
    fn heap_and_global_blocks_are_the_size_the_program_asked_for() {
        // #656: GlobalSize of a 42-byte block was 48 (the heap's 16-byte
        // units), so CreateStreamOnHGlobal over it made a 48-byte stream.
        // What Windows answers, as Wine's kernel32 heap tests find.
        use crate::win32::nt6::testing::{call32, last_error, x86};
        let (ctx, mut m) = x86();
        let k = |m: &mut _, name: &str, args: &[u32]| call32(&ctx, m, "KERNEL32.dll", name, args) as u32;
        let heap = 0x1234;
        let global = k(&mut m, "GlobalAlloc", &[0, 42]);
        assert_eq!(k(&mut m, "GlobalSize", &[global]), 42);
        let local = k(&mut m, "LocalAlloc", &[0x40, 10]);
        assert_eq!(k(&mut m, "LocalSize", &[local]), 10);
        let block = k(&mut m, "HeapAlloc", &[heap, 0, 1]);
        assert_eq!(k(&mut m, "HeapSize", &[heap, 0, block]), 1);
        // A block of 0 bytes is a block of its own, of size 0.
        let empty = k(&mut m, "HeapAlloc", &[heap, 0, 0]);
        assert_ne!(empty, 0);
        assert_ne!(empty, block);
        assert_eq!(k(&mut m, "HeapSize", &[heap, 0, empty]), 0);
        let moveable = k(&mut m, "GlobalAlloc", &[0x2, 0]);
        assert_eq!(k(&mut m, "GlobalSize", &[moveable]), 0, "GMEM_MOVEABLE, 0 bytes");

        // HeapReAlloc: shrunk where it is, to the new size; grown where
        // it is while it fits in what it takes (the bytes it gains zeroed
        // with HEAP_ZERO_MEMORY), else moved with its bytes.
        let block = k(&mut m, "HeapAlloc", &[heap, 0, 20]);
        m.write_bytes(block, &[0xAA; 32]).unwrap();
        assert_eq!(k(&mut m, "HeapReAlloc", &[heap, 0, block, 5]), block);
        assert_eq!(k(&mut m, "HeapSize", &[heap, 0, block]), 5);
        assert_eq!(k(&mut m, "HeapReAlloc", &[heap, 0x8, block, 30]), block);
        assert_eq!(k(&mut m, "HeapSize", &[heap, 0, block]), 30);
        let bytes = m.read_bytes(block, 32).unwrap();
        assert_eq!(&bytes[..5], &[0xAA; 5], "kept");
        assert_eq!(&bytes[5..30], &[0; 25], "zeroed");
        assert_eq!(&bytes[30..], &[0xAA; 2], "past the block: left alone");
        // HEAP_REALLOC_IN_PLACE_ONLY that does not fit: no block, nothing
        // moved, ERROR_NOT_ENOUGH_MEMORY.
        assert_eq!(k(&mut m, "HeapReAlloc", &[heap, 0x10, block, 100]), 0);
        assert_eq!(last_error(&ctx), 8);
        assert_eq!(k(&mut m, "HeapSize", &[heap, 0, block]), 30);
        let moved = k(&mut m, "HeapReAlloc", &[heap, 0x8, block, 100]);
        assert_ne!(moved, block);
        assert_eq!(k(&mut m, "HeapSize", &[heap, 0, moved]), 100);
        assert_eq!(k(&mut m, "HeapSize", &[heap, 0, block]), u32::MAX, "the old block freed: (SIZE_T)-1, #661");
        let bytes = m.read_bytes(moved, 100).unwrap();
        assert_eq!(&bytes[..5], &[0xAA; 5]);
        assert!(bytes[5..].iter().all(|&b| b == 0), "the rest zeroed");
        // To 0 bytes: still a block, of size 0.
        let none = k(&mut m, "HeapReAlloc", &[heap, 0, moved, 0]);
        assert_ne!(none, 0);
        assert_eq!(k(&mut m, "HeapSize", &[heap, 0, none]), 0);

        // GlobalReAlloc and LocalReAlloc the same; GMEM_MODIFY changes
        // the flags only, not the size.
        assert_eq!(k(&mut m, "GlobalReAlloc", &[global, 40, 0x2]), global);
        assert_eq!(k(&mut m, "GlobalSize", &[global]), 40);
        assert_eq!(k(&mut m, "GlobalReAlloc", &[global, 1000, 0x80]), global);
        assert_eq!(k(&mut m, "GlobalSize", &[global]), 40);
        let grown = k(&mut m, "LocalReAlloc", &[local, 300, 0x42]);
        assert_eq!(k(&mut m, "LocalSize", &[grown]), 300);
        // A freed block, or none, has no size.
        assert_eq!(k(&mut m, "GlobalFree", &[global]), 0);
        assert_eq!(k(&mut m, "GlobalSize", &[global]), 0);
        assert_eq!(k(&mut m, "GlobalSize", &[0x1234_5670]), 0);
    }

    #[test]
    fn moveable_blocks_have_handles_of_their_own_as_on_windows() {
        // #661: what Wine's kernel32 heap tests find Windows does.
        use crate::win32::nt6::testing::{call32, last_error, x86};
        let (ctx, mut m) = x86();
        let k = |m: &mut _, name: &str, args: &[u32]| call32(&ctx, m, "KERNEL32.dll", name, args) as u32;
        let set_error = |ctx: &ApiContext, e| ctx.shared.borrow_mut().last_error = e;

        // GMEM_MOVEABLE: a handle, not the pointer; GlobalLock gives the
        // pointer and counts, GlobalHandle maps it back.
        let mem = k(&mut m, "GlobalAlloc", &[0x42, 10]); // GHND
        assert_ne!(mem, 0);
        assert_eq!(mem & 7, 4, "8-aligned plus 4, as NT's handles");
        assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0);
        assert_eq!(k(&mut m, "GlobalSize", &[mem]), 10);
        let ptr = k(&mut m, "GlobalLock", &[mem]);
        assert_ne!(ptr, 0);
        assert_ne!(ptr, mem);
        assert_eq!(m.read_u32(mem), Some(ptr), "*(void **)hMem is the data");
        assert_eq!(m.read_bytes(ptr, 10).unwrap(), vec![0; 10], "GMEM_ZEROINIT");
        assert_eq!(k(&mut m, "GlobalLock", &[mem]), ptr);
        assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 2, "locked twice");
        assert_eq!(k(&mut m, "GlobalHandle", &[ptr]), mem);
        assert_eq!(k(&mut m, "GlobalHandle", &[mem]), mem);
        assert_eq!(k(&mut m, "GlobalSize", &[ptr]), 10, "its data answers too");
        // GlobalUnlock: TRUE while still locked, FALSE and NO_ERROR once
        // not, FALSE and ERROR_NOT_LOCKED when it was not.
        assert_eq!(k(&mut m, "GlobalUnlock", &[mem]), 1);
        set_error(&ctx, 0xdead);
        assert_eq!(k(&mut m, "GlobalUnlock", &[mem]), 0);
        assert_eq!(last_error(&ctx), 0);
        assert_eq!(k(&mut m, "GlobalUnlock", &[mem]), 0);
        assert_eq!(last_error(&ctx), 158);
        assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0);
        // An unlocked moveable block moves when it grows, keeping its handle.
        m.write_bytes(ptr, b"0123456789").unwrap();
        assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 100, 0]), mem);
        let moved = k(&mut m, "GlobalLock", &[mem]);
        assert_ne!(moved, ptr);
        assert_eq!(m.read_bytes(moved, 10).unwrap(), b"0123456789");
        assert_eq!(k(&mut m, "GlobalSize", &[mem]), 100);
        // Locked, it may grow only where it is without GMEM_MOVEABLE.
        assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 1000, 0]), 0);
        assert_eq!(last_error(&ctx), 8);
        assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 1000, 0x2]), mem);
        assert_eq!(k(&mut m, "GlobalSize", &[mem]), 1000);
        // GlobalFree of its pointer is refused; of its handle, frees it.
        let data = k(&mut m, "GlobalLock", &[mem]);
        assert_eq!(k(&mut m, "GlobalFree", &[data]), data);
        assert_eq!(last_error(&ctx), 6);
        assert_eq!(k(&mut m, "GlobalFree", &[mem]), 0, "locked too");
        assert_eq!(k(&mut m, "GlobalFree", &[mem]), mem, "twice: no block");
        assert_eq!(last_error(&ctx), 6);
        assert_eq!(k(&mut m, "GlobalSize", &[mem]), 0);

        // 0 bytes moveable: discarded. GlobalLock NULL with ERROR_DISCARDED;
        // GlobalReAlloc gives it data again.
        let mem = k(&mut m, "GlobalAlloc", &[0x2, 0]);
        assert_ne!(mem, 0);
        assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0x4000, "GMEM_DISCARDED");
        assert_eq!(k(&mut m, "GlobalSize", &[mem]), 0);
        assert_eq!(k(&mut m, "GlobalLock", &[mem]), 0);
        assert_eq!(last_error(&ctx), 157);
        assert_eq!(m.read_u32(mem), Some(0));
        assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 20, 0x2]), mem);
        assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0);
        assert_eq!(k(&mut m, "GlobalSize", &[mem]), 20);
        assert_ne!(k(&mut m, "GlobalLock", &[mem]), 0);
        // Locked, it cannot be discarded; unlocked, with GMEM_MOVEABLE, it can.
        assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 0, 0x2]), 0);
        k(&mut m, "GlobalUnlock", &[mem]);
        assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 0, 0]), 0, "not without GMEM_MOVEABLE");
        assert_eq!(last_error(&ctx), 87);
        assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 0, 0x2]), mem);
        assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0x4000);
        assert_eq!(k(&mut m, "GlobalFree", &[mem]), 0);
        // GMEM_DISCARDABLE shows in the flags (LMEM_DISCARDABLE for Local).
        let mem = k(&mut m, "GlobalAlloc", &[0x102, 0]);
        assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0x4100);
        let local = k(&mut m, "LocalAlloc", &[0xF02, 4]);
        assert_eq!(k(&mut m, "LocalFlags", &[local]), 0xF00);
        assert_eq!(k(&mut m, "LocalSize", &[local]), 4);
        // GMEM_MODIFY | GMEM_DISCARDABLE makes a moveable block discardable.
        let mem = k(&mut m, "GlobalAlloc", &[0x2, 8]);
        assert_eq!(k(&mut m, "GlobalReAlloc", &[mem, 0, 0x180]), mem);
        assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0x100);

        // A fixed block: its own pointer and handle, never locked.
        let fixed = k(&mut m, "GlobalAlloc", &[0, 20]);
        assert_eq!(k(&mut m, "GlobalLock", &[fixed]), fixed);
        assert_eq!(k(&mut m, "GlobalHandle", &[fixed]), fixed);
        assert_eq!(k(&mut m, "GlobalFlags", &[fixed]), 0);
        assert_eq!(k(&mut m, "GlobalUnlock", &[fixed]), 1, "GlobalUnlock of a fixed block: TRUE");
        assert_eq!(k(&mut m, "LocalUnlock", &[fixed]), 0, "LocalUnlock: FALSE");
        assert_eq!(last_error(&ctx), 158);
        // GlobalAlloc's fixed block of 0 bytes is 1 (LocalAlloc's 0).
        let one = k(&mut m, "GlobalAlloc", &[0, 0]);
        assert_eq!(k(&mut m, "GlobalSize", &[one]), 1);
        let none = k(&mut m, "LocalAlloc", &[0, 0]);
        assert_eq!(k(&mut m, "LocalSize", &[none]), 0);
        // It grows where it is, but moves only with GMEM_MOVEABLE.
        assert_eq!(k(&mut m, "GlobalReAlloc", &[fixed, 32, 0]), fixed, "fits in its 32 bytes");
        assert_eq!(k(&mut m, "GlobalReAlloc", &[fixed, 33, 0]), 0, "GMEM_FIXED block doesn't allow resize");
        assert_eq!(last_error(&ctx), 8);
        assert_eq!(k(&mut m, "GlobalSize", &[fixed]), 32, "unchanged");
        let grown = k(&mut m, "GlobalReAlloc", &[fixed, 300, 0x2]);
        assert_ne!(grown, 0);
        assert_ne!(grown, fixed);
        assert_eq!(k(&mut m, "GlobalSize", &[grown]), 300);
        assert_eq!(k(&mut m, "GlobalReAlloc", &[grown, 10, 0x100]), 0, "GMEM_DISCARDABLE of a fixed block");
        assert_eq!(last_error(&ctx), 87);
        // GMEM_MODIFY | GMEM_MOVEABLE makes it moveable: a handle for it.
        let handle = k(&mut m, "GlobalReAlloc", &[grown, 0, 0x82]);
        assert_ne!(handle, grown);
        assert_eq!(k(&mut m, "GlobalLock", &[handle]), grown);
        assert_eq!(k(&mut m, "GlobalHandle", &[grown]), handle);
        assert_eq!(k(&mut m, "GlobalSize", &[handle]), 300);

        // What is no block: GlobalReAlloc and GlobalHandle fail with
        // ERROR_INVALID_HANDLE; HeapSize is (SIZE_T)-1.
        assert_eq!(k(&mut m, "GlobalReAlloc", &[0x1234_5670, 10, 0x2]), 0);
        assert_eq!(last_error(&ctx), 6);
        assert_eq!(k(&mut m, "GlobalHandle", &[0x1234_5670]), 0);
        assert_eq!(last_error(&ctx), 6);
        assert_eq!(k(&mut m, "HeapSize", &[0x1234, 0, 0x1234_5670]), u32::MAX);
        // A moveable block's data is no block of the heap's: HeapFree
        // leaves it.
        let mem = k(&mut m, "LocalAlloc", &[0x2, 16]);
        let data = k(&mut m, "LocalLock", &[mem]);
        k(&mut m, "HeapFree", &[0x1234, 0, data]);
        assert_eq!(k(&mut m, "LocalSize", &[mem]), 16);
        assert_eq!(k(&mut m, "LocalFree", &[mem]), 0);
    }

    #[test]
    fn the_subsystem_reads_a_moveable_hglobal_where_its_handle_says() {
        // #661: the clipboard, a stream on an HGLOBAL and an edit
        // control's EM_SETHANDLE take GMEM_MOVEABLE handles programs give
        // them; GlobalFree of either kind frees it.
        use crate::win32::nt6::testing::{call32, x86};
        let (ctx, mut m) = x86();
        let k = |m: &mut _, name: &str, args: &[u32]| call32(&ctx, m, "KERNEL32.dll", name, args) as u32;
        let mem = k(&mut m, "GlobalAlloc", &[0x2002, 6]); // GMEM_MOVEABLE | GMEM_DDESHARE
        assert_eq!(k(&mut m, "GlobalFlags", &[mem]), 0x2000, "GMEM_DDESHARE");
        let ptr = k(&mut m, "GlobalLock", &[mem]);
        m.write_bytes(ptr, b"hello\0").unwrap();
        k(&mut m, "GlobalUnlock", &[mem]);
        let heap = ctx.shared.borrow().heap.same();
        assert_eq!(heap.global_data(mem), Some((ptr, 6)));
        let fixed = k(&mut m, "GlobalAlloc", &[0, 3]);
        assert_eq!(heap.global_data(fixed), Some((fixed, 3)));
        assert_eq!(heap.global_data(ptr), None, "a moveable block's data is not an HGLOBAL");
        assert!(!heap.global_free(ptr));
        assert!(heap.global_free(mem));
        assert_eq!(heap.size_of(ptr), None, "its data freed");
        assert_eq!(heap.global_data(mem), None);
        assert!(heap.global_free(fixed));
        assert!(!heap.global_free(fixed));
    }

    #[test]
    fn get_process_version_gives_the_subsystem_version_of_the_program_s_header() {
        // #384: IE5's setup wizard (ie5wzd.exe) calls GetProcessVersion(0)
        // when the install is done; it was not implemented, and the wizard
        // ended there instead of showing its last pages.
        let mut ctx = ApiContext::default();
        ctx.image_base = 0x40_0000;
        ctx.shared.borrow_mut().pid = 0x1008;
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        memory.write_u32(0x40_003C, 0x80).unwrap();
        memory.write_u32(0x40_0080, 0x4550).unwrap();
        // Subsystem version 4.10.
        memory.write_bytes(0x40_0080 + 24 + 48, &[4, 0, 10, 0]).unwrap();
        for pid in [0, 0x1008] {
            let outcome = dispatch(&ctx, &mut memory, "GetProcessVersion", &[pid]).unwrap();
            assert_eq!((outcome.value, outcome.arg_count), (0x0004_000A, 1));
        }
        // A process that is not there: 0 (ERROR_INVALID_PARAMETER).
        let outcome = dispatch(&ctx, &mut memory, "GetProcessVersion", &[0x7FFF_0000]).unwrap();
        assert_eq!(outcome.value, 0);
        // An image without a PE header: Windows 4.0.
        ctx.image_base = 0x90_0000;
        assert_eq!(dispatch(&ctx, &mut memory, "GetProcessVersion", &[0]).unwrap().value, 0x0004_0000);
    }

    #[test]
    fn the_current_directory_is_the_same_folder_with_or_without_its_backslash() {
        assert!(same_folder(b"C:\\Program Files\\Notepad Next\\", b"c:\\program files\\notepad next"));
        assert!(same_folder(b"C:\\", b"C:\\"));
        assert!(!same_folder(b"C:\\Program Files\\Notepad Next", b"C:\\Program Files"));
        assert!(!same_folder(b"", b""));
    }

    #[test]
    fn a_module_name_too_long_for_the_buffer_is_cut_and_the_size_returned() {
        // The NSIS UAC plug-in starts with a one-character buffer and grows
        // it while the result is not less than the size; a 0 made it
        // restart the installer with no program name.
        assert_eq!(module_file_name(b"C:\\SETUP.EXE", 1), (vec![0], 1, true));
        assert_eq!(module_file_name(b"C:\\SETUP.EXE", 4), (b"C:\\\0".to_vec(), 4, true));
        assert_eq!(module_file_name(b"C:\\SETUP.EXE", 13), (b"C:\\SETUP.EXE\0".to_vec(), 12, false));
        assert_eq!(module_file_name(b"C:\\SETUP.EXE", 0), (vec![], 0, true));
    }

    /// Memory a program's other thread changes on another CPU: its
    /// `lock inc` lands between the subsystem's read and its
    /// compare-exchange (once), as it can since a 32-bit process's threads
    /// have tasks of their own (#373).
    struct OtherCpu {
        memory: crate::win32::nt6::testing::Sparse,
        /// What the other thread adds, before the next compare-exchange.
        adds: Option<u32>,
        exchanges: u32,
    }

    impl GuestMemory for OtherCpu {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn compare_exchange_u32(&mut self, va: u32, current: u32, new: u32) -> Option<Result<u32, u32>> {
            self.exchanges += 1;
            if let Some(add) = self.adds.take() {
                let value = self.memory.read_u32(va)?;
                self.memory.write_u32(va, value.wrapping_add(add))?;
            }
            let found = self.memory.read_u32(va)?;
            if found != current {
                return Some(Err(found));
            }
            self.memory.write_u32(va, new)?;
            Some(Ok(found))
        }
    }

    fn other_cpu(value: u32, adds: u32) -> OtherCpu {
        let mut memory = OtherCpu { memory: crate::win32::nt6::testing::Sparse::new(4), adds: Some(adds), exchanges: 0 };
        memory.write_u32(0x100, value).unwrap();
        memory
    }

    #[test]
    fn interlocked_calls_keep_what_another_cpu_changed_meanwhile() {
        // #373: a 32-bit program's threads run on several CPUs at once; its
        // kernel32!InterlockedIncrement (a call, where 64-bit code has an
        // instruction) read the counter and wrote it back, losing the
        // increment another thread's `lock inc` made between the two.
        let ctx = ApiContext::default();
        let mut memory = other_cpu(5, 1);
        assert_eq!(dispatch(&ctx, &mut memory, "InterlockedIncrement", &[0x100]).unwrap().value, 7);
        assert_eq!(memory.read_u32(0x100), Some(7));
        assert_eq!(memory.exchanges, 2, "looked again after the other CPU's change");

        let mut memory = other_cpu(5, 1);
        assert_eq!(dispatch(&ctx, &mut memory, "InterlockedDecrement", &[0x100]).unwrap().value, 5);
        assert_eq!(memory.read_u32(0x100), Some(5));

        // InterlockedExchange gives the value it replaced: the other
        // CPU's, not the one read before.
        let mut memory = other_cpu(5, 1);
        let outcome = dispatch(&ctx, &mut memory, "InterlockedExchange", &[0x100, 40]).unwrap();
        assert_eq!((outcome.value, outcome.arg_count), (6, 2));
        assert_eq!(memory.read_u32(0x100), Some(40));

        let mut memory = other_cpu(5, 3);
        let outcome = crate::win32::xp::dispatch(&ctx, &mut memory, "InterlockedExchangeAdd", &[0x100, 10]).unwrap();
        assert_eq!(outcome.value, 8);
        assert_eq!(memory.read_u32(0x100), Some(18));
    }

    #[test]
    fn interlocked_compare_exchange_replaces_only_the_value_it_expects() {
        // (destination, exchange, comparand) -> the value found; 32-bit
        // programs import it from KERNEL32 (#373).
        let ctx = ApiContext::default();
        assert_eq!(arg_count("InterlockedCompareExchange"), Some(3));
        let mut memory = other_cpu(5, 0);
        assert_eq!(dispatch(&ctx, &mut memory, "InterlockedCompareExchange", &[0x100, 9, 5]).unwrap().value, 5);
        assert_eq!(memory.read_u32(0x100), Some(9));
        // Another CPU made it 10 first: left as it is.
        let mut memory = other_cpu(9, 1);
        assert_eq!(dispatch(&ctx, &mut memory, "InterlockedCompareExchange", &[0x100, 1, 9]).unwrap().value, 10);
        assert_eq!(memory.read_u32(0x100), Some(10));
    }

    /// Memory of a few strings.
    struct Small(std::collections::BTreeMap<u32, u8>);

    impl GuestMemory for Small {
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
    }

    /// _lwrite of 0 bytes cuts the file at its pointer: what Windows 95
    /// Notepad's Save As over a longer file relies on (#740).
    #[test]
    fn lwrite_of_nothing_ends_the_file_there() {
        let root = crate::win32::crt::TestDir::drive("kernel32-lwrite");
        std::fs::write(root.join("old.txt"), b"hello\r\n").unwrap();
        let ctx = ApiContext::default();
        let mut memory = Small(Default::default());
        let _ = memory.write_bytes(0x100, b"C:\\old.txt\0");
        let _ = memory.write_bytes(0x200, b"x");
        // (Notepad's OpenFile without OF_CREATE:) the file as it is.
        let handle = dispatch(&ctx, &mut memory, "CreateFileA", &[0x100, 0xC000_0000, 3, 0, 3, 0x80, 0]).unwrap().value;
        assert_ne!(handle, INVALID);
        assert_eq!(dispatch(&ctx, &mut memory, "_lwrite", &[handle, 0x200, 1]).unwrap().value, 1);
        assert_eq!(dispatch(&ctx, &mut memory, "_lwrite", &[handle, 0x200, 0]).unwrap().value, 0);
        dispatch(&ctx, &mut memory, "_lclose", &[handle]);
        assert_eq!(std::fs::read(root.join("old.txt")).unwrap(), b"x");
    }

    /// Firefox's content process, as its sandbox (level 9) leaves it: every
    /// group deny-only, only the NULL SID (and a random one) restricting,
    /// untrusted integrity; its first thread impersonating a same-access
    /// token at low integrity until it lowers itself (RevertToSelf).
    #[test]
    fn a_sandboxed_content_process_cannot_open_files_outside_its_allowed_paths() {
        use crate::win32::security::{handles, token};
        let root = crate::win32::crt::TestDir::drive("kernel32-sandbox").kept();
        std::fs::create_dir_all(root.join("Users/U/Documents")).unwrap();
        std::fs::create_dir_all(root.join("Program Files/Mozilla Firefox")).unwrap();
        std::fs::write(root.join("Users/U/Documents/secret.txt"), b"secret").unwrap();
        std::fs::write(root.join("Program Files/Mozilla Firefox/omni.ja"), b"omni").unwrap();
        let user = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
        let groups: Vec<Sid> = user.groups().into_iter().map(|(sid, _)| sid).filter(|sid| sid.authority != 16).collect();
        let random = Sid::new(5, &[21, 9, 9, 9, 4242]);
        let mut lockdown = user.restricted(&groups, true, &[Sid::new(0, &[0]), random.clone()]);
        assert!(lockdown.set_integrity(token::LOW));
        let mut everything = groups.clone();
        everything.push(user.user.sid.clone());
        everything.push(random);
        let mut initial = user.restricted(&[], false, &everything);
        assert!(initial.set_integrity(token::LOW));
        initial.limits.impersonation = Some(token::SECURITY_IMPERSONATION);

        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().pid = 0x7301;
        ctx.shared.borrow_mut().token = lockdown;
        let mut memory = Small(Default::default());
        let mut open = |path: &str| {
            let _ = memory.write_bytes(0x100, &[path.as_bytes(), &[0]].concat());
            // CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, 0, OPEN_EXISTING, 0, 0)
            let handle = dispatch(&ctx, &mut memory, "CreateFileA", &[0x100, 0x8000_0000, 1, 0, 3, 0, 0]).unwrap().value;
            let error = ctx.shared.borrow().last_error;
            if handle != INVALID {
                dispatch(&ctx, &mut memory, "CloseHandle", &[handle]);
            }
            (handle != INVALID, error)
        };
        // Starting up, its thread impersonates the initial token: it reads
        // what the user may (writing nothing medium).
        handles::set_thread_token(0x7301, 1, Some(initial));
        assert_eq!(open("C:\\Users\\U\\Documents\\secret.txt"), (true, 0));
        assert_eq!(open("C:\\Program Files\\Mozilla Firefox\\omni.ja"), (true, 0));
        // Lowered (RevertToSelf): nothing outside what its broker opens.
        handles::set_thread_token(0x7301, 1, None);
        assert_eq!(open("C:\\Users\\U\\Documents\\secret.txt"), (false, 5));
        assert_eq!(open("C:\\Program Files\\Mozilla Firefox\\omni.ja"), (false, 5));
        // The user's own processes are not confined.
        ctx.shared.borrow_mut().token = user;
        assert_eq!(open("C:\\Users\\U\\Documents\\secret.txt"), (true, 0));
        handles::process_ended(0x7301);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn create_directory_says_a_folder_is_there_before_whether_one_may_be_made() {
        // NSIS's plug-ins folder: it makes C:\Users, C:\Users\U, ... in
        // turn and stops at any error but ERROR_ALREADY_EXISTS.
        let root = crate::win32::crt::TestDir::drive("kernel32-mkdir").kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        std::fs::create_dir_all(root.join("Users/U/AppData/Local/Temp")).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
        let mut memory = Small(Default::default());
        let mut mkdir = |path: &str| {
            let _ = memory.write_bytes(0x100, &[path.as_bytes(), &[0]].concat());
            let made = dispatch(&ctx, &mut memory, "CreateDirectoryA", &[0x100, 0]).unwrap().value;
            (made, ctx.shared.borrow().last_error)
        };
        assert_eq!(mkdir("C:\\Users"), (0, 183), "there, though a standard user may not make folders in C:\\");
        assert_eq!(mkdir("C:\\Users\\U\\AppData\\Local\\Temp"), (0, 183));
        assert_eq!(mkdir("C:\\Users\\U\\AppData\\Local\\Temp\\nsa1.tmp").0, 1);
        assert!(root.join("Users/U/AppData/Local/Temp/nsa1.tmp").is_dir());
        assert_eq!(mkdir("C:\\Program Files"), (0, 5), "not there, and not the user's to make");
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_folder_made_with_a_dacl_keeps_it_for_every_token() {
        // #530: an elevated program makes a folder under C:\ProgramData
        // with SECURITY_ATTRIBUTES whose descriptor is
        // D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA) (as the App Center's elevated
        // helper does, #512). Its standard user's programs may not put a
        // file or folder in it, nor replace one there; it may. Once it is
        // gone, a folder a user makes by that name is the user's again.
        use crate::win32::security::acl::{build, Ace, ACCESS_ALLOWED};
        use crate::win32::security::{descriptor, object_acl, sid};
        let root = crate::win32::crt::TestDir::drive("kernel32-dacl").kept();
        std::fs::create_dir_all(root.join("ProgramData")).unwrap();
        std::fs::create_dir_all(root.join("Users/U")).unwrap();
        let ctx = ApiContext::default();
        let standard = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
        let elevated = Token::user("A", Sid::new(5, &[21, 1, 2, 3, 1001]), true, "C:\\Users\\A", true);
        let mut memory = Small(Default::default());
        let all = |text: &str| Ace::new(ACCESS_ALLOWED, 3, 0x1F_01FF, Sid::parse(text).unwrap());
        let mut sd = descriptor::self_relative(None, None, Some(&build(&[all(sid::LOCAL_SYSTEM), all(sid::ADMINISTRATORS)])));
        sd[3] |= 0x10; // SE_DACL_PROTECTED (0x1000)
        let _ = memory.write_bytes(0x500, &sd);
        // SECURITY_ATTRIBUTES: length, descriptor, inherit.
        let _ = memory.write_u32(0x400, 12);
        let _ = memory.write_u32(0x404, 0x500);
        let _ = memory.write_u32(0x408, 0);
        let mut run = |token: &Token, name: &str, path: &str, rest: &[u32]| {
            ctx.shared.borrow_mut().token = token.clone();
            let _ = memory.write_bytes(0x100, &[path.as_bytes(), &[0]].concat());
            let mut args = vec![0x100];
            args.extend_from_slice(rest);
            ctx.shared.borrow_mut().last_error = 0;
            let value = dispatch(&ctx, &mut memory, name, &args).unwrap().value;
            if name == "CreateFileA" && value != u32::MAX {
                let _ = dispatch(&ctx, &mut memory, "CloseHandle", &[value]);
            }
            (value, ctx.shared.borrow().last_error)
        };
        let folder = "C:\\ProgramData\\Otw530Updater";
        assert_eq!(run(&elevated, "CreateDirectoryA", folder, &[0x400]).0, 1);
        let object = object_acl::file(folder).unwrap();
        assert!(object_acl::dacl(&object).is_some(), "kept");
        assert_eq!(object_acl::owner(&object).map(|o| o.to_string()).as_deref(), Some(sid::ADMINISTRATORS), "the administrators' folder");
        // CREATE_ALWAYS, GENERIC_WRITE.
        let file = format!("{folder}\\setup.exe");
        assert_eq!(run(&standard, "CreateFileA", &file, &[0x4000_0000, 0, 0, 2, 0x80, 0]), (u32::MAX, 5), "a standard user may not put one there");
        assert_eq!(run(&standard, "CreateDirectoryA", &format!("{folder}\\sub"), &[0]), (0, 5));
        assert_ne!(run(&elevated, "CreateFileA", &file, &[0x4000_0000, 0, 0, 2, 0x80, 0]).0, u32::MAX, "an administrator may");
        assert_eq!(object_acl::owner(&object_acl::file(&file).unwrap()).map(|o| o.to_string()).as_deref(), Some(sid::ADMINISTRATORS));
        assert_eq!(run(&standard, "CreateFileA", &file, &[0x4000_0000, 0, 0, 2, 0x80, 0]), (u32::MAX, 5), "nor replace it");
        assert_eq!(run(&standard, "CreateFileA", &file, &[0x8000_0000, 1, 0, 3, 0x80, 0]), (u32::MAX, 5), "nor read it");
        assert_eq!(run(&standard, "DeleteFileA", &file, &[]).0, 0);
        assert!(root.join("ProgramData/Otw530Updater/setup.exe").is_file());
        // Gone (removed behind OTW's back here), and made again by the user.
        std::fs::remove_dir_all(root.join("ProgramData/Otw530Updater")).unwrap();
        assert_eq!(run(&standard, "CreateDirectoryA", folder, &[0]).0, 1);
        assert_eq!(object_acl::dacl(&object), None, "the old folder's DACL went with it");
        assert_ne!(run(&standard, "CreateFileA", &file, &[0x4000_0000, 0, 0, 2, 0x80, 0]).0, u32::MAX);
        object_acl::forget_tree(&object);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_folder_made_for_administrators_stays_theirs_after_a_restart_a_rename_and_a_copy() {
        // #536: an elevated program makes C:\ProgramData\Otw536Updater with
        // D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA) and puts a file in it. After
        // a restart a standard user may still not write there; renamed, the
        // folder keeps its DACL, and the old name is free; a copy out of it
        // gets its new folder's, one into it the folder's; deleting
        // forgets what was kept.
        use crate::win32::security::acl::{build, Ace, ACCESS_ALLOWED};
        use crate::win32::security::{descriptor, object_acl, sid};
        let root = crate::win32::crt::TestDir::drive("kernel32-dacl-restart").kept();
        std::fs::create_dir_all(root.join("ProgramData")).unwrap();
        std::fs::create_dir_all(root.join("Users/U")).unwrap();
        std::fs::write(root.join("Users/U/notes.txt"), b"notes").unwrap();
        let ctx = ApiContext::default();
        let standard = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
        let elevated = Token::user("A", Sid::new(5, &[21, 1, 2, 3, 1001]), true, "C:\\Users\\A", true);
        let mut memory = Small(Default::default());
        let all = |text: &str| Ace::new(ACCESS_ALLOWED, 3, 0x1F_01FF, Sid::parse(text).unwrap());
        let mut sd = descriptor::self_relative(None, None, Some(&build(&[all(sid::LOCAL_SYSTEM), all(sid::ADMINISTRATORS)])));
        sd[3] |= 0x10; // SE_DACL_PROTECTED (0x1000)
        let _ = memory.write_bytes(0x500, &sd);
        let _ = memory.write_u32(0x400, 12);
        let _ = memory.write_u32(0x404, 0x500);
        let _ = memory.write_u32(0x408, 0);
        let mut run = |token: &Token, name: &str, paths: &[&str], rest: &[u32]| {
            ctx.shared.borrow_mut().token = token.clone();
            let mut args = Vec::new();
            for (i, path) in paths.iter().enumerate() {
                let at = 0x100 + 0x100 * i as u32;
                let _ = memory.write_bytes(at, &[path.as_bytes(), &[0]].concat());
                args.push(at);
            }
            args.extend_from_slice(rest);
            ctx.shared.borrow_mut().last_error = 0;
            let value = dispatch(&ctx, &mut memory, name, &args).unwrap().value;
            if name == "CreateFileA" && value != u32::MAX {
                let _ = dispatch(&ctx, &mut memory, "CloseHandle", &[value]);
            }
            (value, ctx.shared.borrow().last_error)
        };
        // CREATE_ALWAYS, GENERIC_WRITE; OPEN_EXISTING, GENERIC_READ.
        let (write, read) = ([0x4000_0000, 0, 0, 2, 0x80, 0], [0x8000_0000, 1, 0, 3, 0x80, 0]);
        let folder = "C:\\ProgramData\\Otw536Updater";
        let setup = format!("{folder}\\setup.exe");
        assert_eq!(run(&elevated, "CreateDirectoryA", &[folder], &[0x400]).0, 1);
        assert_ne!(run(&elevated, "CreateFileA", &[&setup], &write).0, u32::MAX);
        object_acl::restart();
        assert_eq!(run(&standard, "CreateFileA", &[&format!("{folder}\\new.exe")], &write), (u32::MAX, 5), "after a restart: still shut");
        assert_eq!(run(&standard, "CreateFileA", &[&setup], &read), (u32::MAX, 5));
        assert_eq!(run(&standard, "CreateDirectoryA", &[folder], &[0]), (0, 183), "and there, so not made again");
        assert_ne!(run(&elevated, "CreateFileA", &[&setup], &read).0, u32::MAX);
        // Renamed: the DACL goes with it; the old name is anyone's.
        let renamed = "C:\\ProgramData\\Otw536Checked";
        assert_eq!(run(&elevated, "MoveFileA", &[folder, renamed], &[]).0, 1);
        assert_eq!(run(&standard, "CreateFileA", &[&format!("{renamed}\\new.exe")], &write), (u32::MAX, 5));
        assert_eq!(run(&standard, "CreateFileA", &[&format!("{renamed}\\setup.exe")], &read), (u32::MAX, 5));
        assert_eq!(run(&standard, "CreateDirectoryA", &[folder], &[0]).0, 1);
        assert_ne!(run(&standard, "CreateFileA", &[&format!("{folder}\\mine.txt")], &write).0, u32::MAX);
        object_acl::restart();
        assert_eq!(run(&standard, "CreateFileA", &[&format!("{renamed}\\setup.exe")], &read), (u32::MAX, 5), "renamed, and restarted");
        // Copied out to the user's folder: the copy is the folder's, not
        // the source's. Copied in: the folder's.
        let copy = "C:\\Users\\U\\setup-copy.exe";
        assert_eq!(run(&elevated, "CopyFileA", &[&format!("{renamed}\\setup.exe"), copy], &[0]).0, 1);
        assert_ne!(run(&standard, "CreateFileA", &[copy], &read).0, u32::MAX);
        let into = format!("{renamed}\\notes.txt");
        assert_eq!(run(&elevated, "CopyFileA", &[r"C:\Users\U\notes.txt", &into], &[0]).0, 1);
        assert_eq!(run(&standard, "CreateFileA", &[&into], &read), (u32::MAX, 5));
        // A file moved out keeps what it inherited there (as on NTFS).
        let out = "C:\\Users\\U\\moved.txt";
        assert_eq!(run(&elevated, "MoveFileA", &[&into, out], &[]).0, 1);
        assert_eq!(run(&standard, "CreateFileA", &[out], &read), (u32::MAX, 5));
        assert_eq!(object_acl::dacl(&object_acl::file(&into).unwrap()), None);
        // Deleted: forgotten.
        assert_eq!(run(&elevated, "DeleteFileA", &[&format!("{renamed}\\setup.exe")], &[]).0, 1);
        assert_eq!(object_acl::owner(&object_acl::file(&format!("{renamed}\\setup.exe")).unwrap()), None);
        assert_eq!(run(&elevated, "RemoveDirectoryA", &[renamed], &[]).0, 1);
        assert_eq!(object_acl::dacl(&object_acl::file(renamed).unwrap()), None);
        object_acl::forget_tree(&object_acl::file(out).unwrap());
        object_acl::forget_tree(&object_acl::file(folder).unwrap());
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn what_a_user_makes_in_programdata_is_theirs_and_the_all_users_startup_is_shut() {
        // #537: Bob's program makes a folder and a file in C:\ProgramData;
        // Carol's may read them and add her own beside them, but not
        // replace or delete his; his may. Neither may put a program in the
        // all-users Startup folder; an elevated one may.
        let root = crate::win32::crt::TestDir::drive("kernel32-programdata").kept();
        std::fs::create_dir_all(root.join("ProgramData/Microsoft/Windows/Start Menu/Programs/Startup")).unwrap();
        std::fs::create_dir_all(root.join("Users/Bob")).unwrap();
        std::fs::create_dir_all(root.join("Users/Carol")).unwrap();
        let ctx = ApiContext::default();
        let bob = Token::user("Bob", Sid::new(5, &[21, 1, 2, 3, 1537]), false, "C:\\Users\\Bob", false);
        let carol = Token::user("Carol", Sid::new(5, &[21, 1, 2, 3, 1538]), false, "C:\\Users\\Carol", false);
        let elevated = Token::user("A", Sid::new(5, &[21, 1, 2, 3, 1539]), true, "C:\\Users\\A", true);
        let mut memory = Small(Default::default());
        let mut run = |token: &Token, name: &str, path: &str, rest: &[u32]| {
            ctx.shared.borrow_mut().token = token.clone();
            let _ = memory.write_bytes(0x100, &[path.as_bytes(), &[0]].concat());
            let mut args = vec![0x100];
            args.extend_from_slice(rest);
            ctx.shared.borrow_mut().last_error = 0;
            let value = dispatch(&ctx, &mut memory, name, &args).unwrap().value;
            if name == "CreateFileA" && value != u32::MAX {
                let _ = dispatch(&ctx, &mut memory, "CloseHandle", &[value]);
            }
            (value, ctx.shared.borrow().last_error)
        };
        // CREATE_ALWAYS, GENERIC_WRITE; OPEN_EXISTING, GENERIC_READ.
        let (write, read) = ([0x4000_0000, 0, 0, 2, 0x80, 0], [0x8000_0000, 1, 0, 3, 0x80, 0]);
        assert_eq!(run(&bob, "CreateDirectoryA", "C:\\ProgramData\\Otw537Bob", &[0]).0, 1);
        let settings = "C:\\ProgramData\\Otw537Bob\\settings.ini";
        assert_ne!(run(&bob, "CreateFileA", settings, &write).0, u32::MAX);
        assert_eq!(run(&carol, "CreateFileA", settings, &write), (u32::MAX, 5), "not hers to replace");
        assert_eq!(run(&carol, "DeleteFileA", settings, &[]), (0, 5));
        assert_ne!(run(&carol, "CreateFileA", settings, &read).0, u32::MAX, "but to read");
        assert_ne!(run(&carol, "CreateFileA", "C:\\ProgramData\\Otw537Bob\\carol.ini", &write).0, u32::MAX, "and to add her own");
        assert_eq!(run(&bob, "CreateFileA", "C:\\ProgramData\\Otw537Bob\\carol.ini", &write), (u32::MAX, 5), "which Bob may not replace");
        assert_ne!(run(&bob, "CreateFileA", settings, &write).0, u32::MAX, "his own");
        assert_ne!(run(&elevated, "CreateFileA", settings, &write).0, u32::MAX, "an administrator's");
        assert_eq!(run(&bob, "DeleteFileA", settings, &[]).0, 1);
        // The all-users Startup folder.
        let startup = "C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup\\run.lnk";
        assert_eq!(run(&bob, "CreateFileA", startup, &write), (u32::MAX, 5));
        assert_ne!(run(&elevated, "CreateFileA", startup, &write).0, u32::MAX);
        assert_ne!(run(&bob, "CreateFileA", startup, &read).0, u32::MAX, "read at logon");
        assert_eq!(run(&bob, "DeleteFileA", startup, &[]), (0, 5));
        crate::win32::security::object_acl::forget_tree(&crate::win32::security::object_acl::file("C:\\ProgramData\\Otw537Bob").unwrap());
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_file_that_is_not_there_is_not_found_before_access_is_denied() {
        // #162: a standard user deleting, opening, renaming or changing a
        // file that is not there in Program Files gets ERROR_FILE_NOT_FOUND,
        // as on Windows; one that is there is still access denied.
        let root = crate::win32::crt::TestDir::drive("kernel32-lookup").kept();
        std::fs::create_dir_all(root.join("Program Files/Mozilla Firefox")).unwrap();
        std::fs::write(root.join("Program Files/Mozilla Firefox/firefox.exe"), b"MZ").unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = Token::user("U", Sid::new(5, &[21, 1, 2, 3, 1000]), false, "C:\\Users\\U", false);
        let mut memory = Small(Default::default());
        let mut run = |name: &str, paths: &[&str], rest: &[u32]| {
            let mut args = Vec::new();
            for (i, path) in paths.iter().enumerate() {
                let at = 0x100 + 0x100 * i as u32;
                let _ = memory.write_bytes(at, &[path.as_bytes(), &[0]].concat());
                args.push(at);
            }
            args.extend_from_slice(rest);
            ctx.shared.borrow_mut().last_error = 0;
            let value = dispatch(&ctx, &mut memory, name, &args).unwrap().value;
            (value, ctx.shared.borrow().last_error)
        };
        let lock = "C:\\Program Files\\Mozilla Firefox\\updated.update_in_progress.lock";
        let exe = "C:\\Program Files\\Mozilla Firefox\\firefox.exe";
        assert_eq!(run("DeleteFileA", &[lock], &[]), (0, 2));
        assert_eq!(run("DeleteFileA", &["C:\\Program Files\\Gone\\x.lock"], &[]), (0, 3));
        assert_eq!(run("DeleteFileA", &[exe], &[]), (0, 5));
        assert_eq!(run("RemoveDirectoryA", &["C:\\Program Files\\Mozilla Firefox\\updated"], &[]), (0, 2));
        assert_eq!(run("MoveFileA", &[lock, "C:\\Users\\U\\x.lock"], &[]), (0, 2));
        assert_eq!(run("SetFileAttributesA", &[lock], &[0x80]), (0, 2));
        // CreateFileA(lock, GENERIC_WRITE, 0, 0, OPEN_EXISTING, 0, 0) and
        // the same with OPEN_ALWAYS (making it: denied).
        assert_eq!(run("CreateFileA", &[lock], &[0x4000_0000, 0, 0, 3, 0, 0]), (INVALID, 2));
        assert_eq!(run("CreateFileA", &[lock], &[0x4000_0000, 0, 0, 4, 0, 0]), (INVALID, 5));
        assert!(root.join("Program Files/Mozilla Firefox/firefox.exe").exists());
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn move_file_takes_two_arguments_and_copy_file_three() {
        // IE5's setup calls MoveFileA with its two arguments only; reading a
        // third (CopyFileA's bFailIfExists) went past the argument list.
        let root = crate::win32::crt::TestDir::drive("kernel32-move").kept();
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        std::fs::write(root.join("a.txt"), b"a").unwrap();
        let ctx = ApiContext::default();
        let mut memory = Small(Default::default());
        let _ = memory.write_bytes(0x100, b"C:\\a.txt\0");
        let _ = memory.write_bytes(0x200, b"C:\\b.txt\0");
        let _ = memory.write_bytes(0x300, b"C:\\c.txt\0");
        assert_eq!(dispatch(&ctx, &mut memory, "MoveFileA", &[0x100, 0x200]).unwrap().value, 1);
        assert!(root.join("b.txt").is_file() && !root.join("a.txt").exists());
        assert_eq!(dispatch(&ctx, &mut memory, "CopyFileA", &[0x200, 0x300, 0]).unwrap().value, 1);
        assert_eq!(dispatch(&ctx, &mut memory, "CopyFileA", &[0x200, 0x300, 1]).unwrap().value, 0, "bFailIfExists");
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Seeking before a file's start fails with ERROR_NEGATIVE_SEEK, and a
    /// seek that works sets NO_ERROR. The CRT opens a file for text
    /// read/write by seeking to its end less one (a Ctrl+Z check) and goes
    /// on only when an empty file answers ERROR_NEGATIVE_SEEK: Mozilla's
    /// maintenance service lost its whole log to error 6.
    #[test]
    fn seeking_before_the_start_is_error_negative_seek() {
        let root = crate::win32::crt::TestDir::drive("kernel32-seek").kept();
        std::fs::create_dir_all(&root).unwrap();
        let ctx = ApiContext::default();
        let mut memory = Small(Default::default());
        let _ = memory.write_bytes(0x100, b"C:\\log.txt\0");
        // CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL).
        let file = dispatch(&ctx, &mut memory, "CreateFileA", &[0x100, 0xC000_0000, 0, 0, 2, 0, 0]).unwrap().value;
        assert_ne!(file, u32::MAX);
        // SetFilePointer(file, -1, &high = -1, FILE_END) on the empty file.
        let _ = memory.write_u32(0x200, u32::MAX);
        assert_eq!(dispatch(&ctx, &mut memory, "SetFilePointer", &[file, u32::MAX, 0x200, 2]).unwrap().value, u32::MAX);
        assert_eq!(ctx.shared.borrow().last_error, 131, "ERROR_NEGATIVE_SEEK");
        assert_eq!(dispatch(&ctx, &mut memory, "SetFilePointer", &[file, u32::MAX, 0, 0]).unwrap().value, u32::MAX, "-1 from the start");
        assert_eq!(ctx.shared.borrow().last_error, 131);
        // A good seek: NO_ERROR.
        assert_eq!(dispatch(&ctx, &mut memory, "SetFilePointer", &[file, 0, 0, 2]).unwrap().value, 0);
        assert_eq!(ctx.shared.borrow().last_error, 0);
        // Not a file at all: ERROR_INVALID_HANDLE.
        assert_eq!(dispatch(&ctx, &mut memory, "SetFilePointer", &[0x7777, 0, 0, 0]).unwrap().value, u32::MAX);
        assert_eq!(ctx.shared.borrow().last_error, 6);
        let _ = dispatch(&ctx, &mut memory, "CloseHandle", &[file]);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn file_access_reads_generic_and_specific_rights() {
        // (read, write, append)
        assert_eq!(file_access(0x8000_0000), (true, false, false), "GENERIC_READ");
        assert_eq!(file_access(0x4000_0000), (false, true, false), "GENERIC_WRITE");
        assert_eq!(file_access(0xC000_0000), (true, true, false));
        assert_eq!(file_access(0), (true, false, false), "no data rights: reads");
        assert_eq!(file_access(0x12_0114), (false, true, true), "Rust's append: FILE_GENERIC_WRITE less FILE_WRITE_DATA");
        assert_eq!(file_access(0x12_0114 | 0x8000_0000), (true, true, true), "and GENERIC_READ");
        assert_eq!(file_access(4), (false, true, true), "FILE_APPEND_DATA alone");
        assert_eq!(file_access(0x12_0116), (false, true, false), "FILE_GENERIC_WRITE: writes where the position is");
        assert_eq!(file_access(4 | 0x4000_0000), (false, true, false), "GENERIC_WRITE has FILE_WRITE_DATA");
        assert_eq!(file_access(0x1F_01FF), (true, true, false), "FILE_ALL_ACCESS");
        assert_eq!(file_access(0x1000_0000), (true, true, false), "GENERIC_ALL");
        assert_eq!(file_access(3), (true, true, false), "FILE_READ_DATA | FILE_WRITE_DATA");
    }

    #[test]
    fn an_overlapped_offset_of_all_ones_is_the_end_of_the_file() {
        use std::io::SeekFrom;
        assert_eq!(overlapped_seek(u64::MAX), SeekFrom::End(0), "FILE_WRITE_TO_END_OF_FILE");
        assert_eq!(overlapped_seek(0), SeekFrom::Start(0));
        assert_eq!(overlapped_seek(0xFFFF_FFFF), SeekFrom::Start(0xFFFF_FFFF));
    }

    /// A file on a test drive and calls on it.
    struct Appending {
        root: std::path::PathBuf,
        ctx: ApiContext,
        memory: Small,
    }

    impl Appending {
        fn new(name: &str) -> Self {
            let root = crate::win32::crt::TestDir::drive(name).kept();
            std::fs::create_dir_all(&root).unwrap();
            let mut memory = Small(Default::default());
            let _ = memory.write_bytes(0x100, b"C:\\log.txt\0");
            Self { root, ctx: ApiContext::default(), memory }
        }
        fn call(&mut self, name: &str, args: &[u32]) -> u32 {
            dispatch(&self.ctx, &mut self.memory, name, args).unwrap().value
        }
        /// CreateFileA("C:\\log.txt", access, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, disposition, 0, NULL).
        fn open(&mut self, access: u32, disposition: u32) -> u32 {
            let file = self.call("CreateFileA", &[0x100, access, 3, 0, disposition, 0x80, 0]);
            assert_ne!(file, INVALID, "access {access:#x}: error {}", self.ctx.shared.borrow().last_error);
            file
        }
        fn write(&mut self, file: u32, text: &str, overlapped: u32) {
            let _ = self.memory.write_bytes(0x400, text.as_bytes());
            assert_eq!(self.call("WriteFile", &[file, 0x400, text.len() as u32, 0x200, overlapped]), 1);
            assert_eq!(self.memory.read_u32(0x200), Some(text.len() as u32));
        }
        fn seek(&mut self, file: u32, offset: u32, method: u32) -> u32 {
            self.call("SetFilePointer", &[file, offset, 0, method])
        }
        fn contents(&self) -> String {
            String::from_utf8(std::fs::read(self.root.join("log.txt")).unwrap()).unwrap()
        }
    }

    impl Drop for Appending {
        fn drop(&mut self) {
            crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// Rust's `OpenOptions::new().create(true).append(true)` opens with
    /// FILE_GENERIC_WRITE less FILE_WRITE_DATA and OPEN_ALWAYS: each line
    /// app-center-gui logged so overwrote the one before (#580).
    const RUST_APPEND: u32 = 0x12_0114;

    #[test]
    fn a_file_opened_to_append_only_is_written_at_its_end() {
        let mut t = Appending::new("kernel32-append");
        for line in ["start\n", "loop\n", "msg 0x800b\n"] {
            let file = t.open(RUST_APPEND, 4);
            t.write(file, line, 0);
            t.call("CloseHandle", &[file]);
        }
        assert_eq!(t.contents(), "start\nloop\nmsg 0x800b\n");
        // Opened so on a file that is there (OPEN_EXISTING): it writes too.
        let file = t.open(RUST_APPEND, 3);
        t.write(file, "more\n", 0);
        t.call("CloseHandle", &[file]);
        assert_eq!(t.contents(), "start\nloop\nmsg 0x800b\nmore\n");
        // CREATE_ALWAYS still empties it first.
        let file = t.open(RUST_APPEND, 2);
        t.write(file, "new\n", 0);
        t.write(file, "two\n", 0);
        t.call("CloseHandle", &[file]);
        assert_eq!(t.contents(), "new\ntwo\n");
    }

    #[test]
    fn a_seek_on_a_handle_that_appends_does_not_move_its_writes() {
        let mut t = Appending::new("kernel32-append-seek");
        let file = t.open(RUST_APPEND | 0x8000_0000, 4);
        t.write(file, "one\n", 0);
        assert_eq!(t.seek(file, 0, 0), 0, "SetFilePointer(0, FILE_BEGIN)");
        t.write(file, "two\n", 0);
        assert_eq!(t.seek(file, 1, 0), 1);
        t.write(file, "three\n", 0);
        assert_eq!(t.contents(), "one\ntwo\nthree\n");
        // It reads where it is put, though.
        assert_eq!(t.seek(file, 4, 0), 4);
        assert_eq!(t.call("ReadFile", &[file, 0x600, 4, 0x200, 0]), 1);
        assert_eq!(t.memory.read_bytes(0x600, 4).unwrap(), b"two\n");
        // An OVERLAPPED offset of 0 on it: still the end.
        let _ = t.memory.write_bytes(0x300, &[0u8; 20]);
        t.write(file, "four\n", 0x300);
        assert_eq!(t.contents(), "one\ntwo\nthree\nfour\n");
        // Its copy (DuplicateHandle) appends as well.
        assert_eq!(t.call("DuplicateHandle", &[u32::MAX, file, u32::MAX, 0x210, 0, 0, 2]), 1);
        let copy = t.memory.read_u32(0x210).unwrap();
        assert_ne!(copy, file);
        assert_eq!(t.seek(copy, 0, 0), 0);
        t.write(copy, "five\n", 0);
        t.call("CloseHandle", &[copy]);
        t.call("CloseHandle", &[file]);
        assert_eq!(t.contents(), "one\ntwo\nthree\nfour\nfive\n");
    }

    #[test]
    fn two_handles_appending_to_one_file_keep_each_other_s_lines() {
        let mut t = Appending::new("kernel32-append-two");
        let first = t.open(RUST_APPEND, 4);
        let second = t.open(RUST_APPEND, 4);
        t.write(first, "a1\n", 0);
        t.write(second, "b1\n", 0);
        t.write(first, "a2\n", 0);
        t.write(second, "b2\n", 0);
        t.call("CloseHandle", &[first]);
        t.call("CloseHandle", &[second]);
        assert_eq!(t.contents(), "a1\nb1\na2\nb2\n");
    }

    #[test]
    fn an_overlapped_write_at_all_ones_goes_to_the_end_of_the_file() {
        // FILE_WRITE_TO_END_OF_FILE in Offset/OffsetHigh, on a handle that
        // writes where it is told (GENERIC_WRITE).
        let mut t = Appending::new("kernel32-append-overlapped");
        let file = t.open(0xC000_0000, 2);
        t.write(file, "abc", 0);
        let _ = t.memory.write_bytes(0x300, &[0u8; 20]);
        // OVERLAPPED (32-bit): Internal, InternalHigh, Offset, OffsetHigh, hEvent.
        let _ = t.memory.write_u32(0x308, u32::MAX);
        let _ = t.memory.write_u32(0x30C, u32::MAX);
        t.write(file, "def", 0x300);
        assert_eq!(t.contents(), "abcdef");
        // Offset 0: over the start, as before.
        let _ = t.memory.write_u32(0x308, 0);
        let _ = t.memory.write_u32(0x30C, 0);
        t.write(file, "X", 0x300);
        t.call("CloseHandle", &[file]);
        assert_eq!(t.contents(), "Xbcdef");
    }

    #[test]
    fn a_loaded_module_is_found_by_its_full_path() {
        // dotnet.exe pins hostfxr.dll with GetModuleHandleExW(PIN, path).
        let ctx = ApiContext::default();
        let image = crate::kernel::pe::PeImage::parse(crate::kernel::pe::testing::pe(true, true, &[], &[])).unwrap();
        ctx.modules.borrow_mut().push(crate::win32::LoadedModule::at("hostfxr.dll".into(), &image, 0x5001_0000));
        let mut memory = Small(Default::default());
        let path = b"C:\\Program Files\\dotnet\\host\\fxr\\8.0.34\\hostfxr.dll\0";
        let _ = memory.write_bytes(0x100, path);
        assert_eq!(dispatch(&ctx, &mut memory, "GetModuleHandleA", &[0x100]).unwrap().value, 0x5001_0000);
        let _ = memory.write_bytes(0x100, b"HOSTFXR\0");
        assert_eq!(dispatch(&ctx, &mut memory, "GetModuleHandleA", &[0x100]).unwrap().value, 0x5001_0000);
        let _ = memory.write_bytes(0x100, b"C:\\x\\hostpolicy.dll\0");
        assert_eq!(dispatch(&ctx, &mut memory, "GetModuleHandleA", &[0x100]).unwrap().value, 0);

        // ANGLE finds its own module by an address in it, through the A
        // form (GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS).
        let found = crate::win32::unicode::dispatch(&ctx, &mut memory, "kernel32.dll", "GetModuleHandleExA", &[4, 0x5001_0040, 0x200], 0);
        assert_eq!(found.unwrap().value, 1);
        assert_eq!(memory.read_u32(0x200), Some(0x5001_0000));
    }

    #[test]
    fn processes_started_apart_read_the_same_clocks() {
        // Firefox stamps an input event or a vertical blank with
        // QueryPerformanceCounter in its parent process and reads the
        // stamp in a content process started later: on Windows both count
        // from the machine's start. Counted from each process's start, the
        // parent's stamps were tens of seconds in the content process's
        // future (#79).
        let parent = ApiContext::default();
        let mut memory = Small(Default::default());
        let tick = |ctx: &ApiContext, memory: &mut Small| dispatch(ctx, memory, "GetTickCount", &[]).unwrap().value;
        let counter = |ctx: &ApiContext, memory: &mut Small| {
            crate::win32::xp::dispatch(ctx, memory, "QueryPerformanceCounter", &[0x200]).unwrap();
            u64::from_le_bytes(memory.read_bytes(0x200, 8).unwrap().try_into().unwrap())
        };
        // The parent has been running a while when the child starts.
        let (parent_tick, parent_counter) = (tick(&parent, &mut memory), counter(&parent, &mut memory));
        std::thread::sleep(std::time::Duration::from_millis(60));
        let child = ApiContext::default();
        let (child_tick, child_counter) = (tick(&child, &mut memory), counter(&child, &mut memory));
        assert!(child_tick >= parent_tick + 50, "the child's GetTickCount went on from the parent's: {parent_tick} then {child_tick}");
        assert!(child_counter >= parent_counter + 50_000, "and its performance counter: {parent_counter} then {child_counter}");
        // Read at the same moment, the two processes agree.
        let (a, b) = (tick(&parent, &mut memory), tick(&child, &mut memory));
        assert!(b.abs_diff(a) <= 2, "{a} and {b}");
        let (a, b) = (counter(&parent, &mut memory), counter(&child, &mut memory));
        assert!(b >= a && b - a < 20_000, "{a} and {b}");
    }

    /// #892: no file call changes a file OTW only shows on the drive (a
    /// font of its own set in C:\WINDOWS\Fonts: on a host a committed
    /// file of `fonts/`, which LibreOffice's installer wrote over, #891).
    /// Each call that would write, replace, rename, delete or mark such a
    /// file acts on the drive's own file of that name, which is what the
    /// program sees there afterwards; OTW's file keeps its bytes, its
    /// time and its permissions.
    #[test]
    fn no_file_call_changes_a_font_otw_only_shows() {
        use crate::win32::{GuestMemory, ImportName};
        let drive = crate::win32::crt::TestDir::drive("fonts-untouched");
        ::std::fs::create_dir_all(drive.join("TEMP")).unwrap();
        ::std::fs::create_dir_all(drive.join("WINDOWS/Fonts")).unwrap();
        let ctx = crate::win32::ApiContext::default();
        let mut m = crate::win32::nt6::testing::Sparse::new(4);
        let api = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, strings: &[&str], rest: &[u32]| -> (u32, u32) {
            let mut args = Vec::new();
            for (i, text) in strings.iter().enumerate() {
                // (Away from where a W function's wrapper keeps its A copies.)
                let at = 0x0001_0000 + 0x4000 * i as u32;
                if name.ends_with('W') {
                    m.write_bytes(at, &crate::win32::nt6::testing::wide(text)).unwrap();
                } else {
                    m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
                }
                args.push(at);
            }
            args.extend_from_slice(rest);
            ctx.shared.borrow_mut().last_error = 0;
            let value = crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value;
            (value, ctx.shared.borrow().last_error)
        };
        let call = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| -> (u32, u32) {
            ctx.shared.borrow_mut().last_error = 0;
            let value = if name == "SetFileInformationByHandle" {
                let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
                crate::win32::nt::call(&ctx, m, name, &wide).unwrap().value
            } else {
                crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
            };
            (value, ctx.shared.borrow().last_error)
        };
        // OTW's file of a name, and all a call could change of it.
        let otws = |name: &str| crate::win32::fonts::db().host_path(name).unwrap_or_else(|| panic!("{name} is in OTW's set"));
        let state = |name: &str| {
            let path = otws(name);
            let metadata = ::std::fs::metadata(&path).unwrap();
            (::std::fs::read(&path).unwrap(), metadata.modified().unwrap(), metadata.permissions().readonly(), crate::win32::fileattr::of(&path, &metadata))
        };
        let guest = |name: &str| format!("C:\\WINDOWS\\Fonts\\{name}");
        let own = |name: &str| drive.join("WINDOWS/Fonts").join(name);
        let fresh = |tag: &str| -> String {
            ::std::fs::write(drive.join("TEMP").join(tag), format!("an installer's {tag}")).unwrap();
            format!("C:\\TEMP\\{tag}")
        };
        const NAMES: [&str; 12] = [
            "DejaVuSans.ttf", "Carlito-Regular.ttf", "Carlito-Bold.ttf", "Caladea-Regular.ttf", "Caladea-Bold.ttf", "LiberationSans-Regular.ttf",
            "LiberationSans-Bold.ttf", "LiberationSerif-Regular.ttf", "LiberationMono-Regular.ttf", "DejaVuSerif.ttf", "DejaVuSansMono.ttf", "Gelasio-Regular.ttf",
        ];
        let before: Vec<_> = NAMES.iter().map(|name| state(name)).collect();
        for name in NAMES {
            assert_eq!(api(&mut m, "GetFileAttributesA", &[&guest(name)], &[]).1, 0, "{name} shows in the fonts folder");
            assert!(!own(name).exists());
        }

        // Opened to write and written: the drive's copy (#891).
        let file = api(&mut m, "CreateFileA", &[&guest(NAMES[0])], &[0x4000_0000, 3, 0, 3, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        m.write_bytes(0x3000, b"written").unwrap();
        assert_eq!(call(&mut m, "WriteFile", &[file, 0x3000, 7, 0x3100, 0]).0, 1);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert!(::std::fs::read(own(NAMES[0])).unwrap().starts_with(b"written"));
        // Made anew there (CREATE_ALWAYS), as an installer puts its font.
        let file = api(&mut m, "CreateFileA", &[&guest(NAMES[1])], &[0x4000_0000, 0, 0, 2, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert_eq!(::std::fs::read(own(NAMES[1])).unwrap(), b"");
        // Copied over, moved over, moved over with MoveFileEx, replaced.
        let source = fresh("copy.ttf");
        assert_eq!(api(&mut m, "CopyFileA", &[&source, &guest(NAMES[2])], &[0]), (1, 0));
        assert_eq!(::std::fs::read(own(NAMES[2])).unwrap(), b"an installer's copy.ttf");
        let source = fresh("move.ttf");
        assert_eq!(api(&mut m, "MoveFileA", &[&source, &guest(NAMES[3])], &[]).0, 1);
        assert_eq!(::std::fs::read(own(NAMES[3])).unwrap(), b"an installer's move.ttf");
        let source = fresh("moveex.ttf");
        assert_eq!(api(&mut m, "MoveFileExA", &[&source, &guest(NAMES[4])], &[1]).0, 1);
        assert_eq!(::std::fs::read(own(NAMES[4])).unwrap(), b"an installer's moveex.ttf");
        let source = fresh("replace.ttf");
        assert_eq!(api(&mut m, "ReplaceFileW", &[&guest(NAMES[5]), &source], &[0, 0, 0, 0]), (1, 0));
        assert_eq!(::std::fs::read(own(NAMES[5])).unwrap(), b"an installer's replace.ttf");
        // What the program put there is what it reads back.
        let file = api(&mut m, "CreateFileA", &[&guest(NAMES[2])], &[0x8000_0000, 1, 0, 3, 0, 0]).0;
        assert_eq!(call(&mut m, "ReadFile", &[file, 0x3200, 64, 0x3100, 0]).0, 1);
        assert_eq!(m.read_bytes(0x3200, 23).unwrap(), b"an installer's copy.ttf");
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        // Moved away or deleted: OTW's file does not go.
        assert_eq!(api(&mut m, "MoveFileA", &[&guest(NAMES[6]), "C:\\TEMP\\taken.ttf"], &[]).0, 0);
        assert_eq!(api(&mut m, "MoveFileExA", &[&guest(NAMES[6]), "C:\\TEMP\\taken.ttf"], &[1]).0, 0);
        assert!(!drive.join("TEMP/taken.ttf").exists());
        assert_eq!(api(&mut m, "DeleteFileA", &[&guest(NAMES[6])], &[]).0, 0);
        assert_eq!(api(&mut m, "MoveFileExA", &[&guest(NAMES[6])], &[0, 0]).0, 0, "MoveFileEx to nowhere deletes");
        assert_eq!(api(&mut m, "RemoveDirectoryA", &[&guest(NAMES[6])], &[]).0, 0);
        // Its attributes set: the drive's copy is read-only.
        assert_eq!(api(&mut m, "SetFileAttributesA", &[&guest(NAMES[7])], &[1]), (1, 0));
        assert!(crate::win32::fileattr::read_only(&own(NAMES[7])));
        assert_eq!(::std::fs::read(own(NAMES[7])).unwrap(), before[7].0, "a copy of what was shown");
        // Its times set through a handle opened to read: refused, as for
        // a handle without FILE_WRITE_ATTRIBUTES (a host would touch a
        // file through a handle opened to read).
        m.write_bytes(0x3300, &0x01D0_0000_0000_0000u64.to_le_bytes()).unwrap();
        let file = api(&mut m, "CreateFileA", &[&guest(NAMES[8])], &[0x8000_0000, 1, 0, 3, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        assert_eq!(call(&mut m, "SetFileTime", &[file, 0, 0, 0x3300]), (0, 5));
        // (FILE_BASIC_INFO: four times, then the attributes.)
        m.write_bytes(0x3400, &[0u8; 40]).unwrap();
        m.write_bytes(0x3400 + 32, &1u32.to_le_bytes()).unwrap();
        assert_eq!(call(&mut m, "SetFileInformationByHandle", &[file, 0, 0x3400, 40]).0, 0);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert!(!own(NAMES[8]).exists(), "nothing was changed: no copy");
        // Opened with FILE_WRITE_ATTRIBUTES and dated: the drive's copy.
        let file = api(&mut m, "CreateFileA", &[&guest(NAMES[9])], &[0x100, 7, 0, 3, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        assert_eq!(call(&mut m, "SetFileTime", &[file, 0, 0, 0x3300]).0, 1);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert_eq!(metadata_times(&::std::fs::metadata(own(NAMES[9])).unwrap()).2, 0x01D0_0000_0000_0000);
        assert_eq!(::std::fs::read(own(NAMES[9])).unwrap(), before[9].0);
        // A folder made by a font's name: there already.
        assert_eq!(api(&mut m, "CreateDirectoryA", &[&guest(NAMES[10])], &[0]), (0, 183));
        // The host file itself is never opened to write, whoever asks.
        for (write, create, truncate, append) in [(true, false, false, false), (false, true, false, false), (true, false, true, false), (true, false, false, true)] {
            assert_eq!(crt::open_host_with(&otws(NAMES[11]), true, write, create, truncate, false, append).err(), Some(5));
        }
        assert!(crt::open_host(&otws(NAMES[11]), true, false, false, false, false).is_ok(), "it is read");

        for (name, before) in NAMES.iter().zip(&before) {
            assert!(state(name) == *before, "{name}: OTW's own file was changed");
        }
    }

    /// #894: the hosted runner shows the folder of a program started from
    /// outside drive C: as drive D:. No file call changes that folder (the
    /// checkout's `binaries/guests`, a folder of installers): each call
    /// that writes, replaces, renames, deletes or marks acts on the
    /// drive's own folder, where the program finds what it did; the host
    /// folder keeps its names, bytes, times and permissions.
    #[cfg(unix)]
    #[test]
    fn no_file_call_changes_the_host_folder_a_drive_shows() {
        use crate::win32::{GuestMemory, ImportName};
        let drive = crate::win32::crt::TestDir::drive("shown-drive");
        ::std::fs::create_dir_all(drive.join("TEMP")).unwrap();
        // The host folder: files, a folder with a file and a folder in it.
        let host = crate::win32::crt::TestDir::new("shown-folder");
        const FILES: [&str; 12] =
            ["write.txt", "new.txt", "copied.txt", "moved.txt", "movedex.txt", "replaced.txt", "deleted.txt", "away.txt", "marked.txt", "dated.txt", "handle.txt", "Sub/inner.txt"];
        ::std::fs::create_dir_all(host.join("Sub/Deep")).unwrap();
        ::std::fs::create_dir_all(host.join("Empty")).unwrap();
        ::std::fs::write(host.join("Sub/Deep/low.txt"), b"the host's low.txt").unwrap();
        for name in FILES {
            ::std::fs::write(host.join(name), format!("the host's {name}")).unwrap();
        }
        // All a call could change of the folder: every entry's name, kind,
        // bytes, time and permissions.
        fn state(folder: &::std::path::Path, out: &mut Vec<(String, Option<Vec<u8>>, ::std::time::SystemTime, u32)>) {
            use ::std::os::unix::fs::PermissionsExt;
            let mut entries: Vec<_> = ::std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()).collect();
            entries.sort();
            for path in entries {
                let metadata = ::std::fs::symlink_metadata(&path).unwrap();
                let bytes = metadata.is_file().then(|| ::std::fs::read(&path).unwrap());
                out.push((path.display().to_string(), bytes, metadata.modified().unwrap(), metadata.permissions().mode()));
                if metadata.is_dir() {
                    state(&path, out);
                }
            }
        }
        let host_state = || {
            let mut out = Vec::new();
            state(&host, &mut out);
            out
        };
        // (An old time, so that a touch would show.)
        let old = ::std::time::SystemTime::UNIX_EPOCH + ::std::time::Duration::from_secs(1_000_000_000);
        for name in FILES {
            ::std::fs::File::options().write(true).open(host.join(name)).unwrap().set_modified(old).unwrap();
        }
        let before = host_state();
        assert_eq!(before.len(), 16);
        // Drive D: shows it, as the runner sets it up.
        let view = crate::win32::crt::TestDir::new("shown-view");
        crt::test_show_as_drive(b'D', &view, &host);
        let own = |name: &str| view.join(name);
        let is_own = |name: &str| ::std::fs::symlink_metadata(own(name)).is_ok_and(|m| !m.file_type().is_symlink());

        let ctx = crate::win32::ApiContext::default();
        let mut m = crate::win32::nt6::testing::Sparse::new(4);
        let api = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, strings: &[&str], rest: &[u32]| -> (u32, u32) {
            let mut args = Vec::new();
            for (i, text) in strings.iter().enumerate() {
                let at = 0x0001_0000 + 0x4000 * i as u32;
                if name.ends_with('W') {
                    m.write_bytes(at, &crate::win32::nt6::testing::wide(text)).unwrap();
                } else {
                    m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
                }
                args.push(at);
            }
            args.extend_from_slice(rest);
            ctx.shared.borrow_mut().last_error = 0;
            let value = crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value;
            (value, ctx.shared.borrow().last_error)
        };
        let call = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| -> (u32, u32) {
            ctx.shared.borrow_mut().last_error = 0;
            let value = if name == "SetFileInformationByHandle" {
                let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
                crate::win32::nt::call(&ctx, m, name, &wide).unwrap().value
            } else {
                crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
            };
            (value, ctx.shared.borrow().last_error)
        };
        let guest = |name: &str| format!("D:\\{}", name.replace('/', "\\"));
        let fresh = |tag: &str| -> String {
            ::std::fs::write(drive.join("TEMP").join(tag), format!("a program's {tag}")).unwrap();
            format!("C:\\TEMP\\{tag}")
        };
        let read = |m: &mut crate::win32::nt6::testing::Sparse, path: &str| -> Vec<u8> {
            let file = api(m, "CreateFileA", &[path], &[0x8000_0000, 1, 0, 3, 0, 0]).0;
            assert_ne!(file, u32::MAX, "{path}");
            assert_eq!(call(m, "ReadFile", &[file, 0x3200, 64, 0x3100, 0]).0, 1);
            let length = m.read_u32(0x3100).unwrap();
            assert_eq!(call(m, "CloseHandle", &[file]).0, 1);
            m.read_bytes(0x3200, length as usize).unwrap()
        };

        // The drive shows the folder: every file is there and reads as the
        // host's, in any case, in the folder below too; the drive lists it.
        for name in FILES {
            assert_eq!(api(&mut m, "GetFileAttributesA", &[&guest(name)], &[]).0 & 0x10, 0, "{name} is a file there");
            assert_eq!(read(&mut m, &guest(name)), format!("the host's {name}").into_bytes());
        }
        assert_eq!(read(&mut m, "d:\\SUB\\deep\\LOW.TXT"), b"the host's low.txt");
        assert_eq!(api(&mut m, "GetFileAttributesA", &["D:\\Sub"], &[]).0 & 0x10, 0x10, "a folder");
        let found = api(&mut m, "FindFirstFileA", &["D:\\*"], &[0x5000]).0;
        assert_ne!(found, u32::MAX);
        let mut listed = Vec::new();
        loop {
            let attributes = m.read_u32(0x5000).unwrap();
            let size = m.read_u32(0x5000 + 32).unwrap();
            let name = String::from_utf8_lossy(m.read_bytes(0x5000 + 44, 260).unwrap().split(|&b| b == 0).next().unwrap()).into_owned();
            if name != "." && name != ".." {
                listed.push((name, attributes & 0x10 != 0, size));
            }
            if call(&mut m, "FindNextFileA", &[found, 0x5000]).0 == 0 {
                break;
            }
        }
        call(&mut m, "FindClose", &[found]);
        listed.sort();
        let folders: Vec<&str> = listed.iter().filter(|(_, folder, _)| *folder).map(|(name, ..)| name.as_str()).collect();
        assert_eq!(folders, ["Empty", "Sub"], "{listed:?}");
        assert!(listed.contains(&("write.txt".to_string(), false, "the host's write.txt".len() as u32)), "a file with its size, not a link: {listed:?}");
        assert_eq!(listed.len(), 13, "{listed:?}");
        assert!(host_state() == before, "reading changed the host folder");

        // Opened to write and written: the drive's own copy, which starts
        // as the host's file.
        let file = api(&mut m, "CreateFileA", &[&guest("write.txt")], &[0xC000_0000, 3, 0, 3, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        m.write_bytes(0x3000, b"WRITTEN").unwrap();
        assert_eq!(call(&mut m, "WriteFile", &[file, 0x3000, 7, 0x3100, 0]).0, 1);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert!(is_own("write.txt"));
        assert_eq!(read(&mut m, &guest("write.txt")), b"WRITTENt's write.txt");
        assert_eq!(::std::fs::metadata(own("marked.txt")).unwrap().modified().unwrap(), old, "(the links show the host's times)");
        // Made anew (CREATE_ALWAYS) over a file, and where there is none.
        let file = api(&mut m, "CreateFileA", &[&guest("new.txt")], &[0x4000_0000, 0, 0, 2, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert_eq!(read(&mut m, &guest("new.txt")), b"");
        let file = api(&mut m, "CreateFileA", &["D:\\made.txt"], &[0x4000_0000, 0, 0, 1, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert!(is_own("made.txt") && !host.join("made.txt").exists());
        // A file made in a folder of the host's: the folder is the drive's
        // own from then on, and still shows what the host's holds.
        let file = api(&mut m, "CreateFileA", &["D:\\Sub\\Deep\\made.txt"], &[0x4000_0000, 0, 0, 1, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert!(is_own("Sub") && is_own("Sub/Deep") && is_own("Sub/Deep/made.txt") && !is_own("Sub/inner.txt"));
        assert!(!host.join("Sub/Deep/made.txt").exists());
        assert_eq!(read(&mut m, "D:\\Sub\\Deep\\low.txt"), b"the host's low.txt");
        assert_eq!(read(&mut m, &guest("Sub/inner.txt")), b"the host's Sub/inner.txt");
        // Copied over, moved over, moved over with MoveFileEx, replaced.
        let source = fresh("copy.txt");
        assert_eq!(api(&mut m, "CopyFileA", &[&source, &guest("copied.txt")], &[0]), (1, 0));
        assert_eq!(read(&mut m, &guest("copied.txt")), b"a program's copy.txt");
        let source = fresh("move.txt");
        assert_eq!(api(&mut m, "MoveFileExA", &[&source, &guest("moved.txt")], &[1]).0, 1);
        assert_eq!(read(&mut m, &guest("moved.txt")), b"a program's move.txt");
        let source = fresh("moveex.txt");
        assert_eq!(api(&mut m, "MoveFileExA", &[&source, &guest("movedex.txt")], &[3]).0, 1);
        assert_eq!(read(&mut m, &guest("movedex.txt")), b"a program's moveex.txt");
        let source = fresh("replace.txt");
        assert_eq!(api(&mut m, "ReplaceFileW", &[&guest("replaced.txt"), &source], &[0, 0, 0, 0]), (1, 0));
        assert_eq!(read(&mut m, &guest("replaced.txt")), b"a program's replace.txt");
        // Deleted: gone from the drive.
        assert_eq!(api(&mut m, "DeleteFileA", &[&guest("deleted.txt")], &[]).0, 1);
        assert_eq!(api(&mut m, "GetFileAttributesA", &[&guest("deleted.txt")], &[]), (u32::MAX, 2));
        // Renamed on the drive, and moved off it to drive C:, where it is
        // a file of its own that a later write changes.
        assert_eq!(api(&mut m, "MoveFileA", &[&guest("away.txt"), "D:\\renamed.txt"], &[]).0, 1);
        assert_eq!(read(&mut m, "D:\\renamed.txt"), b"the host's away.txt");
        assert_eq!(api(&mut m, "GetFileAttributesA", &[&guest("away.txt")], &[]), (u32::MAX, 2));
        assert_eq!(api(&mut m, "MoveFileA", &["D:\\renamed.txt", "C:\\TEMP\\taken.txt"], &[]).0, 1);
        let taken = drive.join("TEMP/taken.txt");
        assert!(::std::fs::symlink_metadata(&taken).unwrap().is_file(), "a file, not a link to the host's");
        assert_eq!(::std::fs::read(&taken).unwrap(), b"the host's away.txt");
        assert_eq!(api(&mut m, "GetFileAttributesA", &["D:\\renamed.txt"], &[]), (u32::MAX, 2));
        // A folder of the host's moved off the drive: copied whole.
        assert_eq!(api(&mut m, "MoveFileA", &["D:\\Sub", "C:\\TEMP\\Sub"], &[]).0, 1);
        for (name, bytes) in [("inner.txt", &b"the host's Sub/inner.txt"[..]), ("Deep/low.txt", b"the host's low.txt"), ("Deep/made.txt", b"")] {
            let moved = drive.join("TEMP/Sub").join(name);
            assert!(::std::fs::symlink_metadata(&moved).unwrap().is_file(), "{name}");
            assert_eq!(::std::fs::read(&moved).unwrap(), bytes, "{name}");
        }
        assert_eq!(api(&mut m, "GetFileAttributesA", &["D:\\Sub"], &[]), (u32::MAX, 2));
        // Its attributes set: the drive's copy is read-only.
        assert_eq!(api(&mut m, "SetFileAttributesA", &[&guest("marked.txt")], &[1]), (1, 0));
        assert!(is_own("marked.txt") && crate::win32::fileattr::read_only(&own("marked.txt")));
        assert_eq!(read(&mut m, &guest("marked.txt")), b"the host's marked.txt");
        // Its times set through a handle opened to read: refused, as for
        // a handle without FILE_WRITE_ATTRIBUTES (a host would touch the
        // file through it).
        m.write_bytes(0x3300, &0x01D0_0000_0000_0000u64.to_le_bytes()).unwrap();
        let file = api(&mut m, "CreateFileA", &[&guest("handle.txt")], &[0x8000_0000, 1, 0, 3, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        assert_eq!(call(&mut m, "SetFileTime", &[file, 0, 0, 0x3300]), (0, 5));
        m.write_bytes(0x3400, &[0u8; 40]).unwrap();
        m.write_bytes(0x3400 + 32, &1u32.to_le_bytes()).unwrap();
        assert_eq!(call(&mut m, "SetFileInformationByHandle", &[file, 0, 0x3400, 40]).0, 0);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert!(!is_own("handle.txt"), "nothing was changed: no copy");
        // Opened with FILE_WRITE_ATTRIBUTES and dated: the drive's copy.
        let file = api(&mut m, "CreateFileA", &[&guest("dated.txt")], &[0x100, 7, 0, 3, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        assert_eq!(call(&mut m, "SetFileTime", &[file, 0, 0, 0x3300]).0, 1);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert!(is_own("dated.txt"));
        assert_eq!(metadata_times(&::std::fs::metadata(own("dated.txt")).unwrap()).2, 0x01D0_0000_0000_0000);
        // Folders: one made, the host's empty one removed, one made in it
        // before that refused as on any drive.
        assert_eq!(api(&mut m, "CreateDirectoryA", &["D:\\Made"], &[0]), (1, 0));
        assert!(is_own("Made") && !host.join("Made").exists());
        assert_eq!(api(&mut m, "CreateDirectoryA", &["D:\\Empty\\In"], &[0]), (1, 0));
        assert!(!host.join("Empty/In").exists());
        assert_eq!(api(&mut m, "RemoveDirectoryA", &["D:\\Empty"], &[]).0, 0, "not empty now");
        assert_eq!(api(&mut m, "RemoveDirectoryA", &["D:\\Empty\\In"], &[]).0, 1);
        assert_eq!(api(&mut m, "RemoveDirectoryA", &["D:\\Empty"], &[]).0, 1);
        assert_eq!(api(&mut m, "GetFileAttributesA", &["D:\\Empty"], &[]), (u32::MAX, 2));
        // The host's file itself is never opened to write, whoever asks
        // and whatever path led to it.
        for (write, create, truncate, append) in [(true, false, false, false), (false, true, false, false), (true, false, true, false), (true, false, false, true)] {
            assert_eq!(crt::open_host_with(&own("handle.txt"), true, write, create, truncate, false, append).err(), Some(5));
            assert_eq!(crt::open_host_with(&host.join("handle.txt"), true, write, create, truncate, false, append).err(), Some(5));
        }
        assert!(crt::open_host(&own("handle.txt"), true, false, false, false, false).is_ok(), "it is read");

        assert!(host_state() == before, "the host folder was changed:\n{:#?}\nwas\n{before:#?}", host_state());
    }

    /// #933, what #894 left. On a drive that shows a host folder:
    /// a handle opened to read stays a handle to the host's file when
    /// another open makes the path the drive's own copy, so its times are
    /// still not set through it, nor through a copy of it
    /// (DuplicateHandle); and a call that replaces a file whole makes no
    /// copy of the host's file first: one that fails leaves the drive
    /// showing the host's file, one that works leaves the new file.
    #[cfg(unix)]
    #[test]
    fn a_read_handle_keeps_off_the_host_file_and_a_replaced_file_is_not_copied() {
        use crate::win32::{GuestMemory, ImportName};
        let drive = crate::win32::crt::TestDir::drive("shown933-drive");
        ::std::fs::create_dir_all(drive.join("TEMP")).unwrap();
        let host = crate::win32::crt::TestDir::new("shown933-folder");
        const FILES: [&str; 7] = ["handle.txt", "renamed.txt", "busy.txt", "kept.txt", "there.txt", "always.txt", "cut.txt"];
        let old = ::std::time::SystemTime::UNIX_EPOCH + ::std::time::Duration::from_secs(1_000_000_000);
        for name in FILES {
            ::std::fs::write(host.join(name), format!("the host's {name}")).unwrap();
            ::std::fs::File::options().write(true).open(host.join(name)).unwrap().set_modified(old).unwrap();
        }
        let host_is_as_it_was = || {
            FILES.iter().all(|name| {
                ::std::fs::read(host.join(name)).unwrap() == format!("the host's {name}").into_bytes() && ::std::fs::metadata(host.join(name)).unwrap().modified().unwrap() == old
            }) && ::std::fs::read_dir(host.join(".")).unwrap().count() == FILES.len()
        };
        let view = crate::win32::crt::TestDir::new("shown933-view");
        crt::test_show_as_drive(b'D', &view, &host);
        let own = |name: &str| view.join(name);
        let is_own = |name: &str| ::std::fs::symlink_metadata(own(name)).is_ok_and(|m| !m.file_type().is_symlink());

        let ctx = crate::win32::ApiContext::default();
        let mut m = crate::win32::nt6::testing::Sparse::new(4);
        let api = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, strings: &[&str], rest: &[u32]| -> (u32, u32) {
            let mut args = Vec::new();
            for (i, text) in strings.iter().enumerate() {
                let at = 0x0001_0000 + 0x4000 * i as u32;
                m.write_bytes(at, &[text.as_bytes(), &[0]].concat()).unwrap();
                args.push(at);
            }
            args.extend_from_slice(rest);
            ctx.shared.borrow_mut().last_error = 0;
            let value = crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value;
            (value, ctx.shared.borrow().last_error)
        };
        let call = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| -> (u32, u32) {
            ctx.shared.borrow_mut().last_error = 0;
            let value = if name == "SetFileInformationByHandle" {
                let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
                crate::win32::nt::call(&ctx, m, name, &wide).unwrap().value
            } else {
                crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value
            };
            (value, ctx.shared.borrow().last_error)
        };
        let fresh = |tag: &str| -> String {
            ::std::fs::write(drive.join("TEMP").join(tag), format!("a program's {tag}")).unwrap();
            format!("C:\\TEMP\\{tag}")
        };
        m.write_bytes(0x3300, &0x01D0_0000_0000_0000u64.to_le_bytes()).unwrap();
        m.write_bytes(0x3400, &[0u8; 40]).unwrap();
        m.write_bytes(0x3400 + 16, &0x01D0_0000_0000_0000u64.to_le_bytes()).unwrap();

        // A handle opened to read, sharing everything; then one opened to
        // write: the path is the drive's own copy, the first handle still
        // the host's file.
        let reader = api(&mut m, "CreateFileA", &["D:\\handle.txt"], &[0x8000_0000, 7, 0, 3, 0, 0]).0;
        assert_ne!(reader, u32::MAX);
        let writer = api(&mut m, "CreateFileA", &["D:\\handle.txt"], &[0xC000_0000, 7, 0, 3, 0, 0]).0;
        assert_ne!(writer, u32::MAX);
        assert!(is_own("handle.txt") && !crt::shows_only(b"D:\\handle.txt"));
        assert_eq!(call(&mut m, "SetFileTime", &[reader, 0, 0, 0x3300]), (0, 5), "the first handle is on the host's file");
        assert_eq!(call(&mut m, "SetFileInformationByHandle", &[reader, 0, 0x3400, 40]).0, 0);
        // Its copy as well.
        assert_eq!(call(&mut m, "DuplicateHandle", &[u32::MAX, reader, u32::MAX, 0x3500, 0, 0, 2]).0, 1);
        let copy = m.read_u32(0x3500).unwrap();
        assert_ne!(copy, reader);
        assert_eq!(call(&mut m, "SetFileTime", &[copy, 0, 0, 0x3300]), (0, 5));
        assert_eq!(call(&mut m, "SetFileInformationByHandle", &[copy, 0, 0x3400, 40]).0, 0);
        assert!(host_is_as_it_was());
        // The handle opened to write dates the drive's copy.
        assert_eq!(call(&mut m, "SetFileTime", &[writer, 0, 0, 0x3300]).0, 1);
        for handle in [reader, copy, writer] {
            assert_eq!(call(&mut m, "CloseHandle", &[handle]).0, 1);
        }
        assert_eq!(metadata_times(&::std::fs::metadata(own("handle.txt")).unwrap()).2, 0x01D0_0000_0000_0000);
        // The file renamed under a handle opened to read: the handle's
        // path shows nothing, the handle is the host's file all the same.
        let reader = api(&mut m, "CreateFileA", &["D:\\renamed.txt"], &[0x8000_0000, 7, 0, 3, 0, 0]).0;
        assert_ne!(reader, u32::MAX);
        assert_eq!(api(&mut m, "MoveFileA", &["D:\\renamed.txt", "D:\\elsewhere.txt"], &[]).0, 1);
        assert_eq!(call(&mut m, "SetFileTime", &[reader, 0, 0, 0x3300]), (0, 5));
        assert_eq!(call(&mut m, "CloseHandle", &[reader]).0, 1);
        assert!(host_is_as_it_was());

        // Replaced whole, and refused: nothing was copied, the drive
        // still shows the host's file. CREATE_ALWAYS on a file another
        // handle does not share for writing;
        let holder = api(&mut m, "CreateFileA", &["D:\\busy.txt"], &[0x8000_0000, 1, 0, 3, 0, 0]).0;
        assert_ne!(holder, u32::MAX);
        assert_eq!(api(&mut m, "CreateFileA", &["D:\\busy.txt"], &[0x4000_0000, 7, 0, 2, 0, 0]), (u32::MAX, 32));
        assert!(!is_own("busy.txt"), "no copy for an open that failed");
        assert_eq!(call(&mut m, "ReadFile", &[holder, 0x3200, 64, 0x3100, 0]).0, 1);
        let length = m.read_u32(0x3100).unwrap() as usize;
        assert_eq!(m.read_bytes(0x3200, length).unwrap(), b"the host's busy.txt");
        assert_eq!(call(&mut m, "CloseHandle", &[holder]).0, 1);
        // CopyFile that must not replace; MoveFileEx without
        // MOVEFILE_REPLACE_EXISTING.
        let source = fresh("copy.txt");
        assert_eq!(api(&mut m, "CopyFileA", &[&source, "D:\\kept.txt"], &[1]).0, 0);
        assert!(!is_own("kept.txt"));
        assert_eq!(api(&mut m, "MoveFileExA", &[&source, "D:\\there.txt"], &[0]), (0, 183));
        assert!(!is_own("there.txt"));
        // And done: the new file is the drive's, with what was written
        // and nothing of the host's file (CREATE_ALWAYS,
        // TRUNCATE_EXISTING, CopyFile).
        let file = api(&mut m, "CreateFileA", &["D:\\always.txt"], &[0x4000_0000, 0, 0, 2, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        m.write_bytes(0x3000, b"NEW").unwrap();
        assert_eq!(call(&mut m, "WriteFile", &[file, 0x3000, 3, 0x3100, 0]).0, 1);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert!(is_own("always.txt"));
        assert_eq!(::std::fs::read(own("always.txt")).unwrap(), b"NEW");
        let file = api(&mut m, "CreateFileA", &["D:\\cut.txt"], &[0x4000_0000, 0, 0, 5, 0, 0]).0;
        assert_ne!(file, u32::MAX);
        assert_eq!(call(&mut m, "CloseHandle", &[file]).0, 1);
        assert!(is_own("cut.txt"));
        assert_eq!(::std::fs::read(own("cut.txt")).unwrap(), b"");
        assert_eq!(api(&mut m, "CopyFileA", &[&source, "D:\\kept.txt"], &[0]), (1, 0));
        assert!(is_own("kept.txt"));
        assert_eq!(::std::fs::read(own("kept.txt")).unwrap(), b"a program's copy.txt");
        assert_eq!(api(&mut m, "MoveFileExA", &[&source, "D:\\there.txt"], &[1]).0, 1);
        assert!(is_own("there.txt"));
        assert_eq!(::std::fs::read(own("there.txt")).unwrap(), b"a program's copy.txt");
        assert!(host_is_as_it_was());
    }

    /// #1096: two tests running side by side, each with a default
    /// context, are two processes. Their file handles have the same
    /// numbers (each context starts its handles at the same value); one
    /// closing its handle must not let go of the other's share mode or
    /// byte-range lock, which the kernel-wide tables key by process and
    /// handle.
    #[test]
    fn parallel_default_contexts_keep_their_own_shares_and_locks() {
        use crate::win32::{GuestMemory, ImportName};
        let opened = ::std::sync::Barrier::new(2);
        let closed = ::std::sync::Barrier::new(2);
        let handles = ::std::sync::Mutex::new(Vec::new());
        let run = |closes: bool| {
            // (One name on each test's own drive C:: two files, as
            // locks and shares both go by the host file, #1110.)
            let drive = crate::win32::crt::TestDir::drive("parallel-shares");
            ::std::fs::write(drive.join("shared.txt"), b"a test's file").unwrap();
            let ctx = crate::win32::ApiContext::default();
            let mut m = crate::win32::nt6::testing::Sparse::new(4);
            m.write_bytes(0x1_0000, b"C:\\shared.txt\0").unwrap();
            let call = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| -> (u32, u32) {
                ctx.shared.borrow_mut().last_error = 0;
                let value = crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value;
                (value, ctx.shared.borrow().last_error)
            };
            // Read and write, sharing reading only; then the first 16
            // bytes locked.
            // (No test fails before both have waited: the other would
            // wait for ever.)
            let handle = call(&mut m, "CreateFileA", &[0x1_0000, 0xC000_0000, 1, 0, 3, 0, 0]).0;
            let locked = call(&mut m, "LockFile", &[handle, 0, 0, 16, 0]).0;
            handles.lock().unwrap().push(handle);
            opened.wait();
            let closed_it = closes.then(|| call(&mut m, "CloseHandle", &[handle]).0);
            closed.wait();
            assert_ne!(handle, u32::MAX);
            assert_eq!(locked, 1);
            assert_ne!(closed_it, Some(0));
            if !closes {
                // Its handle still keeps writers out and the range locked.
                assert_eq!(call(&mut m, "CreateFileA", &[0x1_0000, 0x4000_0000, 7, 0, 3, 0, 0]), (u32::MAX, 32), "the share mode went with the other test's handle");
                let reader = call(&mut m, "CreateFileA", &[0x1_0000, 0x8000_0000, 7, 0, 3, 0, 0]).0;
                assert_ne!(reader, u32::MAX);
                assert_eq!(call(&mut m, "LockFile", &[reader, 0, 0, 16, 0]), (0, 33), "the lock went with the other test's handle");
                for handle in [reader, handle] {
                    assert_eq!(call(&mut m, "CloseHandle", &[handle]).0, 1);
                }
            }
        };
        ::std::thread::scope(|scope| {
            let keeper = scope.spawn(|| run(false));
            let closer = scope.spawn(|| run(true));
            let (keeper, closer) = (keeper.join(), closer.join());
            if let Err(panic) = keeper.and(closer) {
                ::std::panic::resume_unwind(panic);
            }
        });
        let handles = handles.into_inner().unwrap();
        assert_eq!(handles[0], handles[1], "both contexts' handles have the same number");
    }
}
