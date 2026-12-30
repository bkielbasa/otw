//! The Windows version a program is told, and whether it needs Windows NT.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Functions Windows 95 has only as stubs that fail: a program that
/// imports one is a Unicode program, built for Windows NT (7-Zip and
/// IrfanView, say, refuse to run on Windows 95).
const NT_ONLY: &[&str] = &[
    "CreateFileW",
    "CreateProcessW",
    "LoadLibraryW",
    "RegisterClassW",
    "RegisterClassExW",
    "CreateWindowExW",
    "DialogBoxParamW",
    "CreateDialogParamW",
    "GetMessageW",
    "PeekMessageW",
    "DispatchMessageW",
];

/// Whether a 32-bit program needs Windows NT: it says so in its header
/// (subsystem version 5 or later: Windows 2000 and up), it imports
/// functions that only NT has (`NT_ONLY`), or its manifest has what only
/// Windows Vista and later read: an execution level or the versions of
/// Windows it supports. An ANSI NSIS installer has only the last:
/// OpenSCAD's, of a 64-bit program, was told of no WOW64 and ended with
/// "your machine is 32 bits" (#3004).
pub fn needs_nt(image: &crate::kernel::pe::PeImage) -> bool {
    let header = |offset: usize| -> Option<u16> {
        let pe = u32::from_le_bytes(image.bytes.get(0x3C..0x40)?.try_into().ok()?) as usize;
        let at = pe + 24 + offset;
        Some(u16::from_le_bytes(image.bytes.get(at..at + 2)?.try_into().ok()?))
    };
    // MajorSubsystemVersion, 48 bytes into the optional header.
    if header(48).is_some_and(|major| major >= 5) {
        return true;
    }
    let imports = image.imports.iter().any(|dll| {
        let system = ["kernel32.dll", "user32.dll"].iter().any(|n| dll.dll.eq_ignore_ascii_case(n));
        system && dll.names.iter().any(|name| name.as_str().is_some_and(|n| NT_ONLY.contains(&n)))
    });
    imports || image.requests_execution_level() || !image.supported_os().is_empty()
}

/// Whether an image calls NTDLL's native system calls (`Nt*`), which
/// Windows 95 has none of: the MSYS2 and Cygwin runtime (msys-2.0.dll)
/// does, and a 32-bit program built on it (MinGit's dash.exe, ls.exe)
/// imports only that DLL, with an older subsystem version (#1894).
pub fn imports_native_calls(image: &crate::kernel::pe::PeImage) -> bool {
    image.imports.iter().any(|dll| {
        dll.dll.eq_ignore_ascii_case("ntdll.dll") && dll.names.iter().any(|name| name.as_str().is_some_and(|n| n.starts_with("Nt") && n.len() > 2 && n.as_bytes()[2].is_ascii_uppercase()))
    })
}

/// The Windows version programs are told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OsVersion {
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub platform: u32,
    pub service_pack: u32,
}

/// Windows 95 (4.0.950) for 32-bit programs, and Windows 10 (10.0.19045)
/// for those that need Windows NT (`needs_nt`: current installers refuse
/// anything older) and for 64-bit programs (which cannot run on Windows 95
/// and require it too).
pub fn os_version(ctx: &ApiContext) -> OsVersion {
    let shared = ctx.shared.borrow();
    if shared.x64 || shared.needs_nt {
        OsVersion { major: 10, minor: 0, build: 19045, platform: 2, service_pack: 0 }
    } else {
        OsVersion { major: 4, minor: 0, build: 950, platform: 1, service_pack: 0 }
    }
}

/// What GetVersion(Ex) and VerifyVersionInfo tell a program (#131): on
/// Windows 8.1 and later, the version its manifest says it supports
/// (`<supportedOS>`) at most: 6.3 (build 9600) with Windows 8.1 the
/// newest, 6.2 (Windows 8, build 9200) with an older one or none, the
/// real version with Windows 10. RtlGetVersion (and KUSER_SHARED_DATA)
/// tell the real version (`os_version`): that is how such programs tell
/// Windows 10 from 8. A program told Windows 95 is told it everywhere.
pub fn compat_version(ctx: &ApiContext) -> OsVersion {
    let supported = ctx.shared.borrow().supported_os;
    lowered_version(os_version(ctx), supported)
}

/// `real`, as a program whose manifest's newest supported Windows is
/// `supported` is told it.
pub fn lowered_version(real: OsVersion, supported: Option<crate::kernel::resources::SupportedOs>) -> OsVersion {
    use crate::kernel::resources::SupportedOs;
    if real.platform != 2 || (real.major, real.minor) < (6, 3) {
        return real;
    }
    match supported {
        Some(SupportedOs::Windows10) => real,
        Some(SupportedOs::Windows81) => OsVersion { major: 6, minor: 3, build: 9600, ..real },
        _ => OsVersion { major: 6, minor: 2, build: 9200, ..real },
    }
}

/// Fills the OSVERSIONINFO at `info` (its size field already set by the
/// caller) with `version`: major, minor, build, platform, an empty CSD
/// string, and, when the size says it is the Ex form (OSVERSIONINFOEX,
/// RTL_OSVERSIONINFOEXW), the service pack, an empty suite mask and
/// VER_NT_WORKSTATION. As ntdll's RtlGetVersion does it: any other size is
/// taken for the short form, and of the string only its terminator is
/// written, not its 128 characters. Avalonia's structure has ANSI ones and
/// ends at byte 148; what follows it is the caller's stack (#2707,
/// `scripts/windows-oracle/rtlver2707.c`).
/// (`info` whole: a 64-bit program's may be above 4 GiB, #2080.)
pub fn write_version_info(memory: &mut dyn GuestMemory, info: u64, version: &OsVersion, wide: bool) {
    let size = memory.read_u32_at(info).unwrap_or(0);
    for (offset, value) in [(4, version.major), (8, version.minor), (12, version.build), (16, version.platform)] {
        let _ = memory.write_u32_at(info + offset, value);
    }
    let (short, terminator) = if wide { (SHORT_W, 2) } else { (SHORT_A, 1) };
    let _ = memory.write_bytes_at(info + 20, &[0u8; 2][..terminator]);
    if size == short + EX {
        // wServicePackMajor, wServicePackMinor, wSuiteMask, wProductType
        // (VER_NT_WORKSTATION).
        let _ = memory.write_bytes_at(info + u64::from(short), &[version.service_pack as u8, 0, 0, 0, 0, 0, 1]);
    }
}

/// The sizes of OSVERSIONINFOW and OSVERSIONINFOA, and what their Ex forms
/// have more.
const SHORT_W: u32 = 276;
const SHORT_A: u32 = 148;
const EX: u32 = 8;

/// GetVersionExW/A: `write_version_info` for the two sizes the structure
/// may have (the Ex form's reserved byte written too); any other fails
/// with ERROR_INSUFFICIENT_BUFFER and nothing written. The version it tells
/// may be a lowered one (`compat_version`, #43, #131).
pub fn get_version_ex(ctx: &ApiContext, memory: &mut dyn GuestMemory, info: u64, wide: bool) -> u32 {
    let short = if wide { SHORT_W } else { SHORT_A };
    let size = memory.read_u32_at(info).unwrap_or(0);
    if size != short && size != short + EX {
        ctx.shared.borrow_mut().last_error = 122;
        return 0;
    }
    write_version_info(memory, info, &compat_version(ctx), wide);
    if size == short + EX {
        let _ = memory.write_bytes_at(info + u64::from(short + EX) - 1, &[0]);
    }
    1
}

/// `VerifyVersionInfo(info, type mask, condition mask low, high)`, against
/// the version the program is told (`compat_version`).
pub fn verify_version(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    // (The structure whole, before the condition mask's two halves, #2094.)
    let ok = version_matches(memory, crate::win32::x64::whole_arg(ctx, args, 0), args, wide, compat_version(ctx));
    if !ok {
        ctx.shared.borrow_mut().last_error = 0x47E; // ERROR_OLD_WIN_VERSION
    }
    u32::from(ok)
}

/// Whether `ours` meets what `(info, type mask, condition mask low, high)`
/// asks, as VerifyVersionInfo and ntdll's RtlVerifyVersionInfo compare:
/// the structure at `info`, `args[0]` whole (#2080).
pub fn version_matches(memory: &mut dyn GuestMemory, info: u64, args: &[u32], wide: bool, ours: OsVersion) -> bool {
    let types = args[1];
    let mask = args[2] as u64 | (args[3] as u64) << 32;
    let condition = |bit: u32| ((mask >> (bit.trailing_zeros() * 3)) & 7) as u32;
    let csd = if wide { 256 } else { 128 };
    let read = |memory: &mut dyn GuestMemory, offset: u32, size: u32| -> u32 {
        let bytes = memory.read_bytes_at(info + u64::from(offset), size as usize).unwrap_or_default();
        bytes.iter().rev().fold(0, |value, &b| value << 8 | b as u32)
    };
    let compare = |ours: u64, theirs: u64, how: u32| match how {
        1 => ours == theirs,
        2 => ours > theirs,
        3 => ours >= theirs,
        4 => ours < theirs,
        5 => ours <= theirs,
        _ => true,
    };
    // Major, minor and service pack compare as one version number, with
    // the condition of the most significant part asked about.
    let parts = [
        (2u32, ours.major, read(memory, 4, 4)),
        (1, ours.minor, read(memory, 8, 4)),
        (0x20, ours.service_pack, read(memory, 20 + csd, 2)),
        (0x10, 0, read(memory, 22 + csd, 2)),
    ];
    let asked: Vec<_> = parts.iter().filter(|(bit, _, _)| types & bit != 0).collect();
    let mut ok = true;
    if let Some(first) = asked.first() {
        let pack = |values: &[u32]| values.iter().fold(0u64, |acc, &v| acc << 16 | v as u64 & 0xFFFF);
        let mine: Vec<u32> = asked.iter().map(|p| p.1).collect();
        let theirs: Vec<u32> = asked.iter().map(|p| p.2).collect();
        ok &= compare(pack(&mine), pack(&theirs), condition(first.0));
    }
    if types & 4 != 0 {
        ok &= compare(ours.build as u64, read(memory, 12, 4) as u64, condition(4));
    }
    if types & 8 != 0 {
        ok &= compare(ours.platform as u64, read(memory, 16, 4) as u64, condition(8));
    }
    if types & 0x80 != 0 {
        ok &= compare(1, read(memory, 26 + csd, 1) as u64, condition(0x80));
    }
    ok
}
