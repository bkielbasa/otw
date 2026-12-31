//! What #2256 added to MSVCRT.DLL: a 32-bit program's maths and scanf
//! functions, the version variables, `_mbctype`, `_environ` for a 64-bit
//! program and the functions the UCRT part gives both (Windows' answers:
//! testdata/conf2256-windows-x64.txt and -x86).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{x64, x86};

const X64: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/conf2256-windows-x64.txt");
const X86: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/conf2256-windows-x86.txt");

fn answer<'a>(windows: &'a str, key: &str) -> &'a str {
    let prefix = format!("{key}:");
    windows.lines().find_map(|l| l.strip_prefix(prefix.as_str())).map(str::trim).unwrap_or_else(|| panic!("no line {key}"))
}

fn named(name: &str) -> ImportName {
    ImportName::ByName(name.into())
}

#[test]
fn a_32_bit_programs_maths_go_through_the_x87_code() {
    // A double takes two stack slots; the result is loaded onto the x87
    // stack by the code bound to the import.
    for name in ["sqrt", "floor", "ceil", "sin", "cos", "exp", "log", "fabs"] {
        assert_eq!(arg_count(name), Some(2), "{name}");
        assert!(x87_native("msvcrt.dll", name).is_some(), "{name}");
    }
    assert_eq!(arg_count("pow"), Some(4));
    assert_eq!(arg_count("ldexp"), Some(3));
    // Not MSVCRT's (32-bit MSVCRT.DLL has no float forms), not another DLL's.
    assert_eq!(arg_count("sqrtf"), None);
    assert!(x87_native("msvcrt.dll", "sqrtf").is_none());
    assert!(x87_native("kernel32.dll", "sqrt").is_none());
    // sqrt(2.25) leaves 1.5 in EDX:EAX for that code.
    let (ctx, mut m) = x86();
    let bits = 2.25f64.to_bits();
    let outcome = call(&ctx, &mut m, &named("sqrt"), &[bits as u32, (bits >> 32) as u32]).unwrap();
    assert_eq!((outcome.wide, outcome.arg_count), (Some(1.5f64.to_bits()), 0));
}

#[test]
fn a_32_bit_programs_sscanf_fills_the_pointers_after_the_format() {
    let (ctx, mut m) = x86();
    let _ = m.write_bytes(0x1000, b"12 abc\0");
    let _ = m.write_bytes(0x1100, b"%d %s\0");
    let mut args = vec![0x1000, 0x1100, 0x2000, 0x2100];
    args.resize(2 + 24, 0);
    let outcome = call(&ctx, &mut m, &named("sscanf"), &args).unwrap();
    assert_eq!((outcome.value, outcome.arg_count), (2, 0));
    assert_eq!(m.read_u32(0x2000), Some(12));
    assert_eq!(crate::win32::read_cstr(&mut m, 0x2100), b"abc");
    for name in ["sscanf", "swscanf", "fscanf", "fwscanf"] {
        assert_eq!(arg_count(name), Some(2 + 24), "{name}");
    }
}

#[test]
fn the_version_variables_say_what_getversionex_says() {
    // Windows: _winver is major << 8 | minor, _osver the build.
    let version: Vec<u32> = answer(X86, "data msvcrt.dll GetVersionEx").split(' ').map(|v| v.parse().unwrap()).collect();
    let hex = |name: &str| u32::from_str_radix(answer(X86, &format!("data msvcrt.dll {name}")), 16).unwrap();
    assert_eq!(hex("_winver"), version[0] << 8 | version[1]);
    assert_eq!((hex("_winmajor"), hex("_winminor"), hex("_osver"), hex("_osplatform")), (version[0], version[1], version[2], version[3]));
    for (ctx, mut m) in [x86(), x64()] {
        let v = crate::win32::unicode::compat_version(&ctx);
        for (name, value) in [("_osver", v.build), ("_winver", v.major << 8 | v.minor), ("_winmajor", v.major), ("_winminor", v.minor), ("_osplatform", v.platform)] {
            let at = variable(&ctx, &mut m, name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(m.read_u32(at), Some(value), "{name}");
            assert_eq!(variable(&ctx, &mut m, name), Some(at), "one variable");
        }
    }
}

#[test]
fn mbctype_follows_setmbcp_and_a_64_bit_environ_is_a_list() {
    let (ctx, mut m) = x64();
    let table = variable(&ctx, &mut m, "_mbctype").unwrap();
    assert_eq!(m.read_bytes(table + 0x82, 1), Some(vec![0]), "no multibyte page: 0x81 leads nothing");
    assert_eq!(crate::win32::msvcrt64::call(&ctx, &mut m, "_setmbcp", &[932]).unwrap().wide, Some(0));
    let windows: Vec<u8> = answer(X64, "mbcs msvcrt.dll cp932 _mbctype").split(' ').map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
    assert_eq!(m.read_bytes(table, 257).unwrap(), windows);
    // _environ: a pointer to the list, which _get_environ gives too
    // (Windows: "_get_environ: 0 _environ").
    let environ = variable(&ctx, &mut m, "_environ").unwrap();
    let list = m.read_ptr(environ).unwrap();
    assert_ne!(list, 0);
    assert_eq!(crate::win32::msvcrt64::call(&ctx, &mut m, "_get_environ", &[0x3000]).unwrap().wide, Some(0));
    assert_eq!(m.read_ptr(0x3000), Some(list));
    assert_eq!(answer(X64, "data msvcrt.dll _get_environ"), "0 _environ");
    assert_eq!(get_environ(&ctx, &mut m, "_get_environ", 0), 22, "EINVAL");
}

#[test]
fn msvcrt_has_the_functions_its_tests_stopped_at() {
    for name in [
        "_setmbcp", "_ismbblead", "_mbslen", "_searchenv", "_wsearchenv", "_tempnam", "tmpnam", "_ecvt", "_fcvt", "_atodbl",
        "_strdate", "_strtime", "_wstrdate", "_wstrtime", "_strncoll", "_strnicoll", "_wcsncoll", "_wcsnicoll", "wcstok",
        "_tolower_l", "_creat", "_getw", "_gmtime32", "_mkgmtime32", "_memicmp_l", "_get_environ", "ctime", "_splitpath",
        "_mbclen", "_filbuf", "_flsbuf",
    ] {
        assert!(arg_count(name).is_some(), "32-bit {name}");
        assert!(crate::win32::msvcrt64::arg_count(name).is_some(), "64-bit {name}");
    }
    // A 64-bit MSVCRT's `gmtime` reads a 64-bit time (Windows: 2^32 is in
    // 2106); a 32-bit one's zone variables have functions.
    assert_eq!(answer(X64, "times msvcrt.dll gmtime 2^32 0"), "16 28 6 7 1 206 0 37 0");
    assert_eq!(answer(X86, "times msvcrt.dll __p__timezone"), "present");
    assert_eq!(answer(X64, "times msvcrt.dll __p__timezone"), "absent");
    for name in ["__p__timezone", "__p__daylight", "__p__dstbias"] {
        assert_eq!(arg_count(name), Some(0), "{name}");
        assert_eq!(crate::win32::msvcrt64::arg_count(name), None, "{name}");
    }
    let (ctx, mut m) = x64();
    // _splitpath: the parts, as `_splitpath_s` gives them.
    let _ = m.write_bytes(0x4000, b"c:\\dir\\name.ext\0");
    crate::win32::msvcrt64::call(&ctx, &mut m, "_splitpath", &[0x4000, 0x4100, 0x4200, 0x4300, 0x4400]).unwrap();
    let part = |m: &mut crate::win32::nt6::testing::Sparse, at: u32| String::from_utf8_lossy(&crate::win32::read_cstr(m, at)).into_owned();
    assert_eq!((part(&mut m, 0x4100), part(&mut m, 0x4200), part(&mut m, 0x4300), part(&mut m, 0x4400)), ("c:".into(), "\\dir\\".into(), "name".into(), ".ext".into()));
    // _mbclen: two bytes for a lead byte of the page `_setmbcp` set.
    let _ = m.write_bytes(0x4500, &[0x82, 0xA0, 0]);
    assert_eq!(crate::win32::msvcrt64::call(&ctx, &mut m, "_mbclen", &[0x4500]).unwrap().wide, Some(1));
    crate::win32::msvcrt64::call(&ctx, &mut m, "_setmbcp", &[932]).unwrap();
    assert_eq!(crate::win32::msvcrt64::call(&ctx, &mut m, "_mbclen", &[0x4500]).unwrap().wide, Some(2));
    let _ = m.write_bytes(0x1000, &0x1_0000_0000u64.to_le_bytes());
    let tm = crate::win32::msvcrt64::call(&ctx, &mut m, "gmtime", &[0x1000]).unwrap().wide.unwrap() as u32;
    let fields: Vec<String> = (0..9).map(|k| (m.read_u32(tm + k * 4).unwrap() as i32).to_string()).collect();
    assert_eq!(fields.join(" "), answer(X64, "times msvcrt.dll gmtime 2^32 0"));
}
