//! Functions Windows exports from more DLLs than the one OTW has them in
//! (`win32::also_exported`, #2486): an import of one from the other DLL
//! resolves for a 32-bit and a 64-bit program and runs the code the DLL
//! OTW has it in runs. Here because only this crate has every DLL family
//! registered.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::also_exported::{host, owner, tables};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const TEXT: u64 = 0x1_0000;
const OTHER: u64 = 0x2_0000;
const OUT: u64 = 0x3_0000;

/// A 32-bit and a 64-bit process.
fn both() -> [(ApiContext, Sparse); 2] {
    [x86(), x64()]
}

/// The argument count of `dll!name` as the process's CPU hook asks it.
fn count(ctx: &ApiContext, m: &Sparse, dll: &str, name: &str) -> Option<usize> {
    let import = ImportName::ByName(name.into());
    if m.1 == 8 {
        SystemCalls::arg_count64(ctx, dll, &import)
    } else {
        SystemCalls::arg_count(ctx, dll, &import)
    }
}

/// `dll!name` called as the process's program calls its import: the
/// value (whole in a 64-bit process).
fn call(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u64]) -> u64 {
    let import = ImportName::ByName(name.into());
    let bits = m.1 * 8;
    assert_eq!(count(ctx, m, dll, name), Some(args.len()), "{dll}!{name}'s arguments ({bits}-bit)");
    let args = if m.1 == 8 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
    let outcome = SystemCalls::call(ctx, m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{dll}!{name} is not served ({bits}-bit)"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn wide(m: &mut Sparse, va: u64, text: &str) {
    let bytes: Vec<u8> = text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
    let _ = m.write_bytes_at(va, &bytes);
}

/// Each row's names are in the order its search needs, the DLL OTW has
/// them in has each (so the row is no dead name), has it itself (no row
/// leads to another), and the other DLL's import has the same count for
/// a 32-bit and a 64-bit program.
#[test]
fn every_function_of_the_tables_is_its_owners_with_its_count() {
    let (whole, rows) = tables();
    let mut served = std::collections::HashSet::new();
    for (ctx, m) in both() {
        for (dll, in_dll, names) in rows {
            assert!(names.windows(2).all(|pair| pair[0] < pair[1]), "{dll}'s names of {in_dll} are not in byte order");
            for name in *names {
                let own = count(&ctx, &m, in_dll, name);
                assert_eq!(count(&ctx, &m, dll, name), own, "{dll}!{name} ({}-bit)", m.1 * 8);
                assert_eq!(owner(in_dll, name), None, "{in_dll}!{name} is another DLL's too");
                if own.is_some() {
                    served.insert((*in_dll, *name));
                }
            }
        }
    }
    for (dll, in_dll) in whole {
        assert!(whole.iter().all(|(other, _)| !other.eq_ignore_ascii_case(in_dll)), "{dll}'s {in_dll} is another's");
    }
    for (_, in_dll, names) in rows {
        for name in *names {
            assert!(served.contains(&(*in_dll, *name)), "{in_dll}!{name} is no function of OTW's");
        }
    }
}

/// An ordinal is each DLL's own, and a name that is in no row the DLL's.
#[test]
fn only_the_named_functions_are_another_dlls() {
    assert_eq!(owner("KERNEL32.DLL", "RegCloseKey"), Some("ADVAPI32.dll"));
    assert_eq!(owner("kernel32.dll", "#17"), None);
    assert_eq!(owner("kernel32.dll", "RegCopyTreeW"), None, "ADVAPI32's alone on Windows");
    assert_eq!(owner("kernel32.dll", "CharNextA"), None, "KERNELBASE's, not KERNEL32's");
    assert_eq!(owner("user32.dll", "RegCloseKey"), None);
    // GetProcAddress: the owner first, then the DLL whose functions it has.
    assert_eq!(host("KernelBase.dll", "CharNextA"), "USER32.dll");
    assert_eq!(host("KernelBase.dll", "CreateFileW"), "KERNEL32.dll");
    assert_eq!(host("user32.dll", "CharNextA"), "user32.dll");
    // An API set's function is its host's.
    for (ctx, m) in both() {
        assert_eq!(count(&ctx, &m, "kernel32.dll", "RegCopyTreeW"), None);
        assert_eq!(count(&ctx, &m, "api-ms-win-core-string-l2-1-0.dll", "CharNextA"), Some(1), "{}-bit", m.1 * 8);
    }
}

/// The registry's functions from KERNEL32 and KERNELBASE are ADVAPI32's:
/// a key that is not there and a handle that is none get its answers.
#[test]
fn the_registrys_functions_of_kernel32_and_kernelbase_are_advapi32s() {
    const HKEY_CURRENT_USER: u64 = 0x8000_0001;
    for (ctx, mut m) in both() {
        wide(&mut m, TEXT, "Software\\OTW-2486\\No such key");
        let mut answers = Vec::new();
        for dll in ["ADVAPI32.dll", "KERNEL32.dll", "kernelbase.dll"] {
            let _ = m.write_bytes_at(OUT, &[0xAA; 8]);
            let opened = call(&ctx, &mut m, dll, "RegOpenKeyExW", &[HKEY_CURRENT_USER, TEXT, 0, 0x2_0019, OUT]);
            let closed = call(&ctx, &mut m, dll, "RegCloseKey", &[0x1234_5678]);
            let flushed = call(&ctx, &mut m, dll, "RegFlushKey", &[0x1234_5678]);
            answers.push((opened as u32, closed as u32, flushed as u32, m.read_bytes_at(OUT, 8).unwrap()));
        }
        assert_eq!(answers[0].0, 2, "ERROR_FILE_NOT_FOUND ({}-bit)", m.1 * 8);
        assert_eq!(answers[1], answers[0], "KERNEL32's ({}-bit)", m.1 * 8);
        assert_eq!(answers[2], answers[0], "KERNELBASE's ({}-bit)", m.1 * 8);
    }
}

/// The universal C runtime's integer conversions and exception state
/// that OTW has in MSVCRT are MSVCRT's, from ucrtbase.dll and from its
/// API sets.
#[test]
fn the_c_runtimes_conversions_of_ucrtbase_are_msvcrts() {
    for (ctx, mut m) in both() {
        let bits = m.1 * 8;
        wide(&mut m, TEXT, "-4711x");
        for dll in ["MSVCRT.dll", "ucrtbase.dll", "api-ms-win-crt-convert-l1-1-0.dll"] {
            let _ = m.write_bytes_at(OUT, &[0xAA; 32]);
            // (OTW's MSVCRT has the conversions for 32-bit programs alone:
            // a 64-bit one finds them in neither.)
            if m.1 == 8 {
                assert_eq!(count(&ctx, &m, dll, "_itoa"), count(&ctx, &m, "MSVCRT.dll", "_itoa"), "{dll} ({bits}-bit)");
                continue;
            }
            assert_eq!(call(&ctx, &mut m, dll, "_itoa", &[255, OUT, 16]), OUT, "{dll} ({bits}-bit)");
            assert_eq!(m.read_bytes_at(OUT, 3).unwrap(), b"ff\0", "{dll} ({bits}-bit)");
            assert_eq!(call(&ctx, &mut m, dll, "_itow", &[42, OUT, 10]), OUT, "{dll} ({bits}-bit)");
            assert_eq!(m.read_bytes_at(OUT, 6).unwrap(), [b'4', 0, b'2', 0, 0, 0], "{dll} ({bits}-bit)");
            assert_eq!(call(&ctx, &mut m, dll, "_wtol", &[TEXT]) as u32, -4711i32 as u32, "{dll} ({bits}-bit)");
        }
        for dll in ["ucrtbase.dll", "api-ms-win-crt-private-l1-1-0.dll"] {
            // (OTW has it for 64-bit programs alone.)
            assert_eq!(count(&ctx, &m, dll, "__uncaught_exception"), count(&ctx, &m, "MSVCRT.dll", "__uncaught_exception"), "{dll} ({bits}-bit)");
            if m.1 == 8 {
                assert_eq!(call(&ctx, &mut m, dll, "__uncaught_exception", &[]) as u8, 0, "{dll} ({bits}-bit)");
            }
            assert_eq!(count(&ctx, &m, dll, "_CxxThrowException"), count(&ctx, &m, "MSVCRT.dll", "_CxxThrowException"), "{dll} ({bits}-bit)");
            assert!(count(&ctx, &m, dll, "_CxxThrowException").is_some(), "{dll} ({bits}-bit)");
            // (The multibyte functions are the runtime's own: not MSVCRT's.)
            assert_eq!(count(&ctx, &m, dll, "_mbsdup"), None, "{dll} ({bits}-bit)");
        }
    }
}

/// What USP10 and GDI32 answer three Uniscribe calls: Latin text is not
/// complex, no out pointers are refused, an empty cache is freed.
fn uniscribe(ctx: &ApiContext, m: &mut Sparse, dll: &str) -> [u32; 3] {
    wide(m, TEXT, "plain");
    let _ = m.write_bytes_at(OUT, &[0; 16]);
    [
        call(ctx, m, dll, "ScriptIsComplex", &[TEXT, 5, 1]) as u32,
        call(ctx, m, dll, "ScriptGetProperties", &[0, 0]) as u32,
        call(ctx, m, dll, "ScriptFreeCache", &[OUT]) as u32,
    ]
}

/// Uniscribe's functions from GDI32 (Windows 10 and later) are USP10's.
#[test]
fn uniscribes_functions_of_gdi32_are_usp10s() {
    for (ctx, mut m) in both() {
        let own = uniscribe(&ctx, &mut m, "USP10.dll");
        assert_eq!(own, [1, 0x8007_0057, 0], "S_FALSE, E_INVALIDARG, S_OK ({}-bit)", m.1 * 8);
        assert_eq!(uniscribe(&ctx, &mut m, "GDI32.dll"), own, "GDI32's ({}-bit)", m.1 * 8);
        // GDI32's own are GDI32's still.
        assert_eq!(owner("gdi32.dll", "TextOutW"), None);
        assert!(count(&ctx, &m, "gdi32.dll", "TextOutW").is_some());
    }
}

/// Every function gdi32full.dll has by name is GDI32's (and Uniscribe's
/// USP10's through it); its ordinals are its own.
#[test]
fn gdi32fulls_functions_are_gdi32s() {
    assert_eq!(owner("gdi32full.dll", "TextOutW"), Some("GDI32.dll"));
    assert_eq!(owner("GDI32FULL.DLL", "ScriptShape"), Some("USP10.dll"));
    assert_eq!(owner("gdi32full.dll", "#1000"), None);
    for (ctx, mut m) in both() {
        let bits = m.1 * 8;
        for name in ["TextOutW", "CreateFontIndirectW", "BitBlt", "GetDeviceCaps", "ScriptShape"] {
            assert!(count(&ctx, &m, "gdi32full.dll", name).is_some(), "{name} ({bits}-bit)");
            assert_eq!(count(&ctx, &m, "gdi32full.dll", name), count(&ctx, &m, "GDI32.dll", name), "{name} ({bits}-bit)");
        }
        assert_eq!(count(&ctx, &m, "gdi32full.dll", "CharNextA"), None, "not USER32's ({bits}-bit)");
        // The same stock object, and a brush made by one deleted by the other.
        let stock = call(&ctx, &mut m, "GDI32.dll", "GetStockObject", &[0]);
        assert_ne!(stock, 0, "{bits}-bit");
        assert_eq!(call(&ctx, &mut m, "gdi32full.dll", "GetStockObject", &[0]), stock, "{bits}-bit");
        let brush = call(&ctx, &mut m, "gdi32full.dll", "CreateSolidBrush", &[0x0000_FF00]);
        assert_ne!(brush, 0, "{bits}-bit");
        assert_eq!(call(&ctx, &mut m, "GDI32.dll", "DeleteObject", &[brush]) as u32, 1, "{bits}-bit");
        assert_eq!(uniscribe(&ctx, &mut m, "gdi32full.dll"), uniscribe(&ctx, &mut m, "USP10.dll"), "{bits}-bit");
    }
}

/// A provider opened, asked its hash's length and closed, and the FIPS
/// mode, through `dll`: the statuses and what was written.
fn hash_provider(ctx: &ApiContext, m: &mut Sparse, dll: &str) -> Vec<u32> {
    wide(m, TEXT, "SHA256");
    wide(m, OTHER, "HashDigestLength");
    let _ = m.write_bytes_at(OUT, &[0; 32]);
    let opened = call(ctx, m, dll, "BCryptOpenAlgorithmProvider", &[OUT, TEXT, 0, 0]) as u32;
    let provider = m.read_bytes_at(OUT, m.1 as usize).unwrap().iter().rev().fold(0u64, |value, &byte| value << 8 | u64::from(byte));
    let asked = call(ctx, m, dll, "BCryptGetProperty", &[provider, OTHER, OUT + 16, 4, OUT + 24, 0]) as u32;
    let length = m.read_u32(OUT as u32 + 16).unwrap_or(0);
    let closed = call(ctx, m, dll, "BCryptCloseAlgorithmProvider", &[provider, 0]) as u32;
    let fips = call(ctx, m, dll, "BCryptGetFipsAlgorithmMode", &[OUT + 28]) as u32;
    vec![opened, u32::from(provider != 0), asked, length, closed, fips]
}

/// The BCrypt* functions NCRYPT forwards are BCRYPT's.
#[test]
fn ncrypts_bcrypt_functions_are_bcrypts() {
    for (ctx, mut m) in both() {
        let own = hash_provider(&ctx, &mut m, "bcrypt.dll");
        assert_eq!(own, [0, 1, 0, 32, 0, 0], "SHA-256's 32 bytes ({}-bit)", m.1 * 8);
        assert_eq!(hash_provider(&ctx, &mut m, "ncrypt.dll"), own, "NCRYPT's ({}-bit)", m.1 * 8);
    }
}

/// The shell's functions that windows.storage.dll holds are SHELL32's: a
/// program file's name, an item list's size and its copy.
#[test]
fn windows_storages_shell_functions_are_shell32s() {
    for (ctx, mut m) in both() {
        let bits = m.1 * 8;
        wide(&mut m, TEXT, "C:\\Tools\\run.exe");
        wide(&mut m, OTHER, "C:\\Tools\\read.txt");
        // An item list of one item of 6 bytes, and its end.
        let _ = m.write_bytes_at(OUT, &[6, 0, 1, 2, 3, 4, 0, 0]);
        let mut answers = Vec::new();
        for dll in ["SHELL32.dll", "windows.storage.dll"] {
            let exe = call(&ctx, &mut m, dll, "PathIsExe", &[TEXT]) as u32;
            let text = call(&ctx, &mut m, dll, "PathIsExe", &[OTHER]) as u32;
            let size = call(&ctx, &mut m, dll, "ILGetSize", &[OUT]) as u32;
            let copy = call(&ctx, &mut m, dll, "ILClone", &[OUT]);
            let copied = m.read_bytes_at(copy, 8).unwrap_or_default();
            call(&ctx, &mut m, dll, "SHFree", &[copy]);
            answers.push((exe, text, size, copy != 0 && copy != OUT, copied));
        }
        assert_eq!(answers[0], (1, 0, 8, true, vec![6, 0, 1, 2, 3, 4, 0, 0]), "{bits}-bit");
        assert_eq!(answers[1], answers[0], "windows.storage's ({bits}-bit)");
    }
}

/// SHELL32's string searches are SHLWAPI's; the error object OLE32 and
/// combase export is OLEAUT32's; combase's stub buffer methods RPCRT4's.
#[test]
fn shell32s_searches_and_ole32s_error_object_are_their_owners() {
    for (ctx, mut m) in both() {
        let bits = m.1 * 8;
        wide(&mut m, OTHER, "Needle in a haystack");
        wide(&mut m, TEXT, "HAY");
        assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "StrStrIW", &[OTHER, TEXT]), OTHER + 24, "{bits}-bit");
        assert_eq!(call(&ctx, &mut m, "SHELL32.dll", "StrStrW", &[OTHER, TEXT]), 0, "{bits}-bit");
        for dll in ["OLEAUT32.dll", "ole32.dll", "combase.dll"] {
            let _ = m.write_bytes_at(OUT, &[0; 8]);
            assert_eq!(call(&ctx, &mut m, dll, "CreateErrorInfo", &[OUT]) as u32, 0, "{dll} ({bits}-bit)");
            assert_ne!(m.read_bytes_at(OUT, m.1 as usize).unwrap(), vec![0; m.1 as usize], "{dll}'s object ({bits}-bit)");
        }
        assert_eq!(host("combase.dll", "CStdStubBuffer_AddRef"), "RPCRT4.dll");
        assert_eq!(host("combase.dll", "CoCreateInstance"), "OLE32.dll");
        assert_eq!(count(&ctx, &m, "combase.dll", "CStdStubBuffer_AddRef"), count(&ctx, &m, "rpcrt4.dll", "CStdStubBuffer_AddRef"), "{bits}-bit");
    }
}

/// KERNELBASE's functions of USER32 and SHLWAPI are theirs.
#[test]
fn kernelbases_functions_of_user32_and_shlwapi_are_theirs() {
    for (ctx, mut m) in both() {
        let _ = m.write_bytes_at(TEXT, b"abc\0");
        wide(&mut m, OTHER, "Needle in a haystack");
        wide(&mut m, OUT, "HAY");
        for (in_dll, name, args, answer) in [
            ("USER32.dll", "CharNextA", vec![TEXT], TEXT + 1),
            ("USER32.dll", "CharPrevA", vec![TEXT, TEXT + 2], TEXT + 1),
            ("SHLWAPI.dll", "StrStrIW", vec![OTHER, OUT], OTHER + 2 * 12),
            ("SHLWAPI.dll", "StrStrW", vec![OTHER, OUT], 0),
        ] {
            assert_eq!(call(&ctx, &mut m, in_dll, name, &args), answer, "{in_dll}!{name} ({}-bit)", m.1 * 8);
            assert_eq!(call(&ctx, &mut m, "KERNELBASE.dll", name, &args), answer, "KERNELBASE!{name} ({}-bit)", m.1 * 8);
        }
    }
}
