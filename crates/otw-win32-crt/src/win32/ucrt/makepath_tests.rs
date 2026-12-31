//! `_makepath`, `_wmakepath`, `_memicmp`, `_getmbcp` and
//! `_get_heap_handle` against Windows' answers to `conf2229.c`
//! (testdata/conf2229-windows-x64.txt for a 64-bit program, -x86 for a
//! 32-bit one), MSVCRT's lines and the UCRT's alike.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::GuestMemory;

const X64: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/conf2229-windows-x64.txt");
const X86: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/conf2229-windows-x86.txt");
const PAIRS: [(&[u8], &[u8]); 8] = [
    (b"ABCdef", b"abcDEF"), (b"abc", b"abd"), (b"abd", b"abc"), (b"a[", b"A{"), (b"A_", b"aa"), (b"\xC9", b"\xE9"),
    (b"ab\0x", b"AB\0y"), (b"Zz", b"zZ"),
];
const PARTS: [[Option<&str>; 4]; 9] = [
    [Some("c"), Some("\\tmp"), Some("file"), Some("txt")],
    [Some("c:"), Some("tmp\\"), Some("file"), Some(".txt")],
    [None, None, Some("f"), None],
    [Some(""), Some("dir"), Some(""), Some("ext")],
    [Some("cd"), Some("/a/b/"), Some("n"), Some("e")],
    [Some("c"), Some("dir/"), Some("n.x"), Some("e")],
    [None, Some("\\"), None, Some("..")],
    [Some("z"), None, None, None],
    [None, Some("dir"), Some("name"), Some("")],
];

fn value(ctx: &crate::win32::ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    // (The UCRT's dispatch, as a program's call reaches these.)
    crate::win32::ucrt::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
}

fn put(m: &mut Sparse, at: u32, text: &str, wide: bool) {
    let bytes: Vec<u8> = if wide { text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } else { text.bytes().chain([0]).collect() };
    let _ = m.write_bytes(at, &bytes);
}

fn get(m: &mut Sparse, at: u32, wide: bool) -> String {
    if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr(m, at))
    } else {
        String::from_utf8_lossy(&crate::win32::read_cstr(m, at)).into_owned()
    }
}

#[test]
fn the_runtimes_answer_as_windows_does() {
    let mut checked = 0;
    for ((ctx, mut m), windows) in [(x86(), X86), (x64(), X64)] {
        for dll in ["msvcrt.dll", "ucrtbase.dll"] {
            let answer = |case: &str| {
                let prefix = format!("crt {dll} {case}: ");
                windows.lines().find_map(|l| l.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("{case}"))
            };
            for (i, (a, b)) in PAIRS.iter().enumerate() {
                let _ = m.write_bytes(0x1000, a);
                let _ = m.write_bytes(0x1100, b);
                let got = value(&ctx, &mut m, "_memicmp", &[0x1000, 0x1100, a.len() as u64]) as u32 as i32;
                assert_eq!(got.to_string(), answer(&format!("_memicmp {i}")), "{dll} {} {i}", m.1);
                checked += 1;
            }
            assert_eq!(value(&ctx, &mut m, "_memicmp", &[0x1000, 0x1100, 0]).to_string(), answer("_memicmp count0"));
            for (i, parts) in PARTS.iter().enumerate() {
                for wide in [false, true] {
                    let mut args = vec![0x2000u64];
                    for (k, part) in parts.iter().enumerate() {
                        match part {
                            Some(text) => {
                                let at = 0x1000 + 0x100 * k as u32;
                                put(&mut m, at, text, wide);
                                args.push(at.into());
                            }
                            None => args.push(0),
                        }
                    }
                    let name = if wide { "_wmakepath" } else { "_makepath" };
                    value(&ctx, &mut m, name, &args);
                    assert_eq!(format!("\"{}\"", get(&mut m, 0x2000, wide)), answer(&format!("{name} {i}")), "{i}");
                    checked += 1;
                }
            }
            assert_eq!(value(&ctx, &mut m, "_getmbcp", &[]).to_string(), answer("_getmbcp"));
        }
        let import = crate::kernel::pe::ImportName::ByName("GetProcessHeap".into());
        let heap = crate::win32::dispatch_with_memory(&ctx, &mut m, "KERNEL32.dll", &import, &[], 0).unwrap().value;
        assert_ne!(heap, 0);
        assert_eq!(value(&ctx, &mut m, "_get_heap_handle", &[]), u64::from(heap), "the process heap");
    }
    assert_eq!(checked, 2 * 2 * (8 + 18));
}

#[test]
fn memicmp_of_null_is_an_error_and_makepath_s_adds_the_drives_colon() {
    let (ctx, mut m) = x64();
    assert_eq!(value(&ctx, &mut m, "_memicmp", &[0, 0x1100, 3]), 0x7FFF_FFFF);
    put(&mut m, 0x1000, "c", false);
    put(&mut m, 0x1100, "dir", false);
    put(&mut m, 0x1200, "name", false);
    assert_eq!(value(&ctx, &mut m, "_makepath_s", &[0x2000, 64, 0x1000, 0x1100, 0x1200, 0]), 0);
    assert_eq!(get(&mut m, 0x2000, false), "c:dir\\name");
    for name in ["_memicmp", "_makepath", "_wmakepath", "_getmbcp", "_get_heap_handle"] {
        assert!(crate::win32::msvcrt::arg_count(name).is_some() && crate::win32::msvcrt64::arg_count(name).is_some(), "{name}");
    }
}
