//! The C functions of #2328 against Windows' answers to `cxx2327.c`
//! (testdata/crt2328-windows.txt: msvcrt.dll's lines, which ucrtbase.dll
//! and the x64 build repeat; ucrtbase.dll's where it differs).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{bounded, tempname};
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/crt2328-windows.txt");

const S1: &[u8] = b"a\x81\x40b\x82\xA0c\0";
const S2: &[u8] = b"ab\x81\0";
const S3: &[u8] = b"\x81\x40\x81\x40\x81\x40\x81\x40\x81\x40\0";
const S1_AT: u64 = 0x2000;
const S2_AT: u64 = 0x2040;
const S3_AT: u64 = 0x2080;
const OUT: u64 = 0x2100;
const SPARE: u64 = 0x2200;

/// Memory with the first floating-point register: the argument a call
/// reads and the result it leaves.
struct Fp {
    m: Sparse,
    argument: u64,
    result: u64,
}

impl GuestMemory for Fp {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.m.ptr_size()
    }
    fn xmm(&mut self, index: usize) -> u64 {
        if index == 0 { self.argument } else { 0 }
    }
    fn set_xmm0(&mut self, bits: u64) {
        self.result = bits;
    }
}

fn both() -> [(ApiContext, Fp); 2] {
    [x86(), x64()].map(|(ctx, m)| {
        let mut m = Fp { m, argument: 0, result: 0 };
        for (at, text) in [(S1_AT, S1), (S2_AT, S2), (S3_AT, S3)] {
            m.write_bytes_at(at, text).unwrap();
        }
        (ctx, m)
    })
}

/// The kept lines that begin with `prefix`: what follows it up to the
/// first ": ", and the answer after.
fn lines(prefix: &str) -> Vec<(&'static str, &'static str)> {
    let found: Vec<_> = WINDOWS.lines().filter_map(|line| line.strip_prefix(prefix)?.split_once(": ")).collect();
    assert!(!found.is_empty(), "no line {prefix}");
    found
}

fn answer(key: &str) -> &'static str {
    let prefix = format!("{key}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no line {key}"))
}

fn call(ctx: &ApiContext, m: &mut Fp, name: &str, args: &[u64]) -> u64 {
    crate::win32::ucrt::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
}

fn int(ctx: &ApiContext, m: &mut Fp, name: &str, args: &[u64]) -> i32 {
    call(ctx, m, name, args) as u32 as i32
}

fn errno_at(ctx: &ApiContext, m: &mut Fp) -> u32 {
    crate::win32::ucrt::errno_block(ctx, m)
}

fn clear_errno(ctx: &ApiContext, m: &mut Fp) {
    let at = errno_at(ctx, m);
    m.write_u32(at, 0).unwrap();
}

fn errno(ctx: &ApiContext, m: &mut Fp) -> u32 {
    let at = errno_at(ctx, m);
    m.read_u32(at).unwrap()
}

fn hex(m: &mut Fp, at: u64, count: usize) -> String {
    m.read_bytes_at(at, count).unwrap().iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
}

fn fresh(m: &mut Fp) {
    m.write_bytes_at(OUT, &[b'x'; 16]).unwrap();
}

/// A count as the probe printed it: -1 is the largest `size_t`.
fn count(m: &Fp, text: &str) -> u64 {
    match text.parse::<i64>().unwrap() {
        -1 if m.ptr_size() == 4 => 0xFFFF_FFFF,
        -1 => u64::MAX,
        value => value as u64,
    }
}

fn join<T: ToString>(values: impl IntoIterator<Item = T>) -> String {
    values.into_iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ")
}

#[test]
fn the_counted_multibyte_copies_follow_the_code_page_as_on_windows() {
    for (ctx, mut m) in both() {
        let bits = m.ptr_size() * 8;
        for page in [0u64, 932] {
            call(&ctx, &mut m, "_setmbcp", &[page]);
            let key = |what: &str| format!("mbs msvcrt.dll cp{page} {what}");
            for (name, source, at, shown) in [("_mbsncpy", "s1", S1_AT, 12), ("_mbsncpy", "s2", S2_AT, 8), ("_mbsnbcpy", "s1", S1_AT, 12)] {
                for (n, bytes) in lines(&key(&format!("{name} {source} "))) {
                    fresh(&mut m);
                    assert_eq!(call(&ctx, &mut m, name, &[OUT, at, n.parse().unwrap()]), OUT);
                    assert_eq!(hex(&mut m, OUT, shown), bytes, "{bits}-bit cp{page} {name} {source} {n}");
                }
            }
            for name in ["_mbsncpy_s", "_mbsnbcpy_s"] {
                for (case, result) in lines(&key(&format!("{name} size "))) {
                    let (room, wanted) = case.split_once(" count ").unwrap();
                    let wanted = count(&m, wanted);
                    fresh(&mut m);
                    clear_errno(&ctx, &mut m);
                    let r = int(&ctx, &mut m, name, &[OUT, room.parse().unwrap(), S1_AT, wanted]);
                    let line = format!("{r} errno {}: {}", errno(&ctx, &mut m), hex(&mut m, OUT, 10));
                    assert_eq!(line, result, "{bits}-bit cp{page} {name} size {case}");
                }
            }
            fresh(&mut m);
            clear_errno(&ctx, &mut m);
            let r = int(&ctx, &mut m, "_mbsncpy_s", &[OUT, 8, S2_AT, 3]);
            assert_eq!(format!("{r} errno {}: {}", errno(&ctx, &mut m), hex(&mut m, OUT, 8)), answer(&key("_mbsncpy_s s2")), "{bits}-bit cp{page}");
            if page == 932 {
                clear_errno(&ctx, &mut m);
                let r = int(&ctx, &mut m, "_mbsncpy_s", &[0, 8, S1_AT, 3]);
                assert_eq!(format!("{r} errno {}", errno(&ctx, &mut m)), answer(&key("_mbsncpy_s NULL destination")));
                fresh(&mut m);
                clear_errno(&ctx, &mut m);
                let r = int(&ctx, &mut m, "_mbsncpy_s", &[OUT, 8, 0, 3]);
                assert_eq!(format!("{r} errno {}: {}", errno(&ctx, &mut m), hex(&mut m, OUT, 4)), answer(&key("_mbsncpy_s NULL source")));
                clear_errno(&ctx, &mut m);
                let r = int(&ctx, &mut m, "_mbsncpy_s", &[0, 0, 0, 0]);
                assert_eq!(format!("{r} errno {}", errno(&ctx, &mut m)), answer(&key("_mbsncpy_s nothing")));
            }

            assert_eq!(join((0..=9).map(|n| call(&ctx, &mut m, "_mbsnlen", &[S1_AT, n]))), answer(&key("_mbsnlen s1")), "{bits}-bit cp{page}");
            assert_eq!(join((0..=4).map(|n| call(&ctx, &mut m, "_mbsnlen", &[S2_AT, n]))), answer(&key("_mbsnlen s2")), "{bits}-bit cp{page}");
            m.write_bytes_at(SPARE, b"\x81\x40\0\x81\x41\0\0").unwrap();
            let compared = [(S1_AT, S1_AT), (S1_AT, S2_AT), (S2_AT, S1_AT), (SPARE, SPARE + 3)];
            assert_eq!(join(compared.map(|(a, b)| int(&ctx, &mut m, "_mbscmp_l", &[a, b, 0]))), answer(&key("_mbscmp_l")), "{bits}-bit cp{page}");
            assert_eq!(join(compared.map(|(a, b)| int(&ctx, &mut m, "_mbscmp", &[a, b]))), answer(&key("_mbscmp_l")));
            let next = [S1_AT, S1_AT + 1, S2_AT + 2, SPARE + 6].map(|at| match call(&ctx, &mut m, "_mbsnextc_l", &[at, 0]) {
                0 => String::from("0"),
                c => format!("{c:#x}"),
            });
            assert_eq!(next.join(" "), answer(&key("_mbsnextc_l")), "{bits}-bit cp{page}");

            for (case, result) in lines(&key("_mbccpy_s ")) {
                let copied = SPARE + 0x40;
                m.write_u32_at(copied, -9i32 as u32).unwrap();
                fresh(&mut m);
                clear_errno(&ctx, &mut m);
                let (args, shown, counted): ([u64; 4], usize, bool) = match case {
                    "a lead byte alone" => ([OUT, 4, copied, S2_AT + 2], 4, true),
                    "no count" => ([OUT, 4, 0, S1_AT], 0, false),
                    "NULL destination" => ([0, 4, copied, S1_AT], 0, true),
                    "NULL source" => ([OUT, 4, copied, 0], 4, true),
                    _ => match case.strip_prefix("one byte, size ") {
                        Some(room) => ([OUT, room.parse().unwrap(), copied, S1_AT], 4, true),
                        None => ([OUT, case.strip_prefix("size ").unwrap().parse().unwrap(), copied, S1_AT + 1], 4, true),
                    },
                };
                let r = int(&ctx, &mut m, "_mbccpy_s", &args);
                let mut line = r.to_string();
                if counted {
                    line.push_str(&format!(" copied {}", m.read_u32_at(copied).unwrap() as i32));
                }
                line.push_str(&format!(" errno {}", errno(&ctx, &mut m)));
                if shown != 0 {
                    line.push_str(&format!(": {}", hex(&mut m, OUT, shown)));
                }
                assert_eq!(line, format!("{result}"), "{bits}-bit cp{page} _mbccpy_s {case}");
            }

            // The NUL after a lead byte that ends the string is its
            // second byte.
            let trail = |ctx: &ApiContext, m: &mut Fp, name: &str| join((0..=10).map(|n| int(ctx, m, name, &[S3_AT, S3_AT + n])));
            assert_eq!(trail(&ctx, &mut m, "_ismbstrail"), answer(&key("_ismbstrail s3")), "{bits}-bit cp{page}");
            if page == 932 {
                assert_eq!(trail(&ctx, &mut m, "_ismbslead"), answer(&key("_ismbslead s3")));
            }
            for name in ["_ismbstrail", "_ismbslead"] {
                let past = [(S2_AT, 3), (S2_AT, 4), (S1_AT, 8)].map(|(text, index)| int(&ctx, &mut m, name, &[text, text + index]));
                assert_eq!(join(past), answer(&key(&format!("{name} past the end"))), "{bits}-bit cp{page} {name}");
            }
        }
        call(&ctx, &mut m, "_setmbcp", &[0]);
    }
}

#[test]
fn the_bounded_fills_stop_at_the_strings_end_as_on_windows() {
    for (ctx, mut m) in both() {
        let bits = m.ptr_size() * 8;
        let key = |what: &str| format!("strings msvcrt.dll {what}");
        for (name, wide) in [("_strnset_s", false), ("_strset_s", false), ("_wcsnset_s", true), ("_wcsset_s", true)] {
            for (case, result) in lines(&key(&format!("{name} "))) {
                let text: Vec<u8> = if wide {
                    "abc\0zzz\0".encode_utf16().flat_map(u16::to_le_bytes).collect()
                } else {
                    b"hello\0zzzz\0".to_vec()
                };
                m.write_bytes_at(OUT, &text).unwrap();
                clear_errno(&ctx, &mut m);
                let star = u64::from(b'*');
                let (args, shown): (Vec<u64>, bool) = match case {
                    "NULL" if name == "_strnset_s" => (vec![0, 8, star, 2], false),
                    "NULL" if name == "_wcsnset_s" => (vec![0, 4, star, 2], false),
                    "NULL" => (vec![0, 4, star], false),
                    "NULL, nothing" => (vec![0, 0, star, 0], false),
                    _ => {
                        let sizes = case.strip_prefix("size ").unwrap();
                        match sizes.split_once(" count ") {
                            Some((room, wanted)) => (vec![OUT, room.parse().unwrap(), star, wanted.parse().unwrap()], true),
                            None => (vec![OUT, sizes.parse().unwrap(), star], true),
                        }
                    }
                };
                let r = int(&ctx, &mut m, name, &args);
                let mut line = format!("{r} errno {}", errno(&ctx, &mut m));
                if shown {
                    line.push_str(&format!(": {}", hex(&mut m, OUT, if wide { 12 } else { 8 })));
                }
                assert_eq!(line, format!("{result}"), "{bits}-bit {name} {case}");
            }
        }
    }
}

#[test]
fn atof_l_and_logb_give_windows_doubles_and_errno() {
    for (ctx, mut m) in both() {
        let bits = m.ptr_size() * 8;
        for dll in ["msvcrt.dll", "ucrtbase.dll"] {
            let _runtime = (dll == "msvcrt.dll").then(|| super::invalid::msvcrt(&ctx, m.current_thread()));
            for (text, result) in lines(&format!("strings {dll} _atof_l \"")) {
                let text = text.strip_suffix('"').unwrap();
                m.write_bytes_at(SPARE, &[text.as_bytes(), &[0]].concat()).unwrap();
                clear_errno(&ctx, &mut m);
                call(&ctx, &mut m, "_atof_l", &[SPARE, 0]);
                let (value, error) = (m.result, errno(&ctx, &mut m));
                assert_eq!(format!("{value:016x} errno {error}"), result, "{bits}-bit _atof_l {text}");
            }
        }
        for (name, prefix, least) in [
            ("_logb", "strings msvcrt.dll _logb ", 8),
            ("logb", "strings ucrtbase.dll logb ", 8),
            // (Its errno for a NaN, #2387.)
            ("_logb", "strings ucrtbase.dll _logb ", 1),
        ] {
            let _runtime = prefix.contains("msvcrt").then(|| super::invalid::msvcrt(&ctx, m.current_thread()));
            let cases = lines(prefix);
            assert!(cases.len() >= least, "{name}: {}", cases.len());
            for (value, result) in cases {
                m.argument = u64::from_str_radix(value, 16).unwrap();
                clear_errno(&ctx, &mut m);
                call(&ctx, &mut m, name, &[]);
                let (answer, error) = (m.result, errno(&ctx, &mut m));
                assert_eq!(format!("{answer:016x} errno {error}"), result, "{bits}-bit {name} {value}");
            }
        }
    }
    // A 32-bit program passes the double on its stack and takes the
    // result from the x87 stack: both known to the 32-bit side.
    assert_eq!(crate::win32::msvcrt::arg_count("_logb"), Some(2));
    assert_eq!(crate::win32::msvcrt::arg_count("_atof_l"), Some(2));
}

#[test]
fn stringtold_reads_a_long_double_rounded_as_windows_does() {
    let cases = lines("stringtold msvcrt.dll __STRINGTOLD \"");
    assert_eq!(cases.len(), 20);
    for (ctx, mut m) in both() {
        let bits = m.ptr_size() * 8;
        let _ = &ctx;
        for (case, result) in &cases {
            let (text, flags) = case.split_once("\" flags ").unwrap();
            m.write_bytes_at(SPARE, &[text.as_bytes(), &[0]].concat()).unwrap();
            m.write_bytes_at(OUT, &[0x5A; 16]).unwrap();
            let end = SPARE + 0x80;
            m.write_ptr_at(end, 1).unwrap();
            let r = bounded::stringtold(&mut m, &[OUT, end, SPARE, flags.parse().unwrap()]);
            let read = match m.read_ptr_at(end).unwrap() {
                1 => -1,
                at => (at - SPARE) as i64,
            };
            let code = if r == 0 { String::from("0") } else { format!("{r:#x}") };
            assert_eq!(format!("{code} end {read}: {}", hex(&mut m, OUT, 12)), *result, "{bits}-bit {text}");
        }
    }
    // Ties go to the even mantissa; a denormal keeps the bits it has.
    let read = |text: &str| bounded::long_double(text.as_bytes()).0;
    // 2^64 + 1 is a tie between 2^64 and 2^64 + 2: even wins.
    assert_eq!(read("18446744073709551617"), [0, 0, 0, 0, 0, 0, 0, 0x80, 0x3F, 0x40]);
    assert_eq!(read("18446744073709551619"), [2, 0, 0, 0, 0, 0, 0, 0x80, 0x3F, 0x40]);
    assert_eq!(read("-0.25"), [0, 0, 0, 0, 0, 0, 0, 0x80, 0xFD, 0xBF]);
    assert_eq!(bounded::long_double(b"."), ([0; 10], 0, 4));
    assert_eq!(bounded::long_double(b"-"), ([0; 10], 0, 4));
    assert_eq!(bounded::long_double(b"5.e"), ([0, 0, 0, 0, 0, 0, 0, 0xA0, 0x01, 0x40], 2, 0));

    // MSVCRT alone has it: both of its builds, not the UCRT.
    let (ctx, mut m) = x86();
    m.write_bytes(0x3000, b"1.5\0").unwrap();
    let import = ImportName::ByName("__STRINGTOLD".into());
    let outcome = crate::win32::msvcrt::call(&ctx, &mut m, &import, &[0x3100, 0, 0x3000, 0]).unwrap();
    assert_eq!((outcome.value, outcome.arg_count), (0, 0));
    assert_eq!(m.read_bytes(0x3100, 10).unwrap(), [0, 0, 0, 0, 0, 0, 0, 0xC0, 0xFF, 0x3F]);
    let (ctx, mut m) = x64();
    m.write_bytes(0x3000, b"1e5000\0").unwrap();
    assert_eq!(crate::win32::msvcrt64::call(&ctx, &mut m, "__STRINGTOLD", &[0x3100, 0, 0x3000, 0]).unwrap().wide, Some(2));
    assert!(crate::win32::ucrt::arg_count("__STRINGTOLD").is_none());
}

#[test]
fn data_a_program_imports_by_name_is_filled_in_at_its_first_call() {
    use crate::kernel::syscall::DataImport;
    use crate::win32::msvcrt;
    // The loader leaves room; the pointer before a vtable is its
    // run-time type information's.
    assert_eq!(msvcrt::data_import("_osver"), Some(DataImport::Zeroed { before: 0, size: 4 }));
    assert_eq!(msvcrt::data_import("_winver"), Some(DataImport::Zeroed { before: 0, size: 4 }));
    assert_eq!(msvcrt::data_import("_mbctype"), Some(DataImport::Zeroed { before: 0, size: 257 }));
    assert_eq!(msvcrt::data_import("??_7bad_cast@@6B@"), Some(DataImport::Zeroed { before: 8, size: 16 }));
    assert_eq!(msvcrt::data_import("??_7type_info@@6B@"), None, "MSVCRT.DLL does not export it");
    assert!(msvcrt::fills_at_first_call("_mbctype") && !msvcrt::fills_at_first_call("_acmdln"));

    for (mut ctx, mut m) in [x86(), x64()] {
        let p = m.ptr_size();
        let (table, version, vtable) = (0x5000u32, 0x5200u32, 0x5308u32);
        ctx.builtin = ::std::rc::Rc::new(::std::collections::HashMap::from([
            ("__dynamic_base".to_string(), 0x7000_0000),
            (msvcrt::IMPORTED_BLOCKS.to_string(), 1),
            ("__variable__mbctype".to_string(), table),
            ("__variable__osver".to_string(), version),
            ("__variable_??_7bad_cast@@6B@".to_string(), vtable),
        ]));
        let call = |ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]| -> u64 {
            if m.ptr_size() == 8 {
                return crate::win32::msvcrt64::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap();
            }
            let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            u64::from(msvcrt::call(ctx, m, &ImportName::ByName(name.into()), &narrow).unwrap_or_else(|| panic!("{name}")).value)
        };
        assert_eq!(m.read_u32(version), Some(0), "nothing before the first call");
        // The first call: the version is there, the table is the one
        // `_setmbcp` changes.
        call(&ctx, &mut m, "_setmbcp", &[932]);
        let build = m.read_u32(version).unwrap();
        assert_eq!(build, crate::win32::unicode::compat_version(&ctx).build, "the system's build number");
        assert_ne!(build, 0);
        assert_eq!(msvcrt::variable(&ctx, &mut m, "_osver"), Some(version));
        assert_eq!(msvcrt::variable(&ctx, &mut m, "_mbctype"), Some(table));
        let lead = m.read_bytes(table + 1 + 0x81, 1).unwrap()[0];
        assert_ne!(lead, 0, "0x81 starts a character in code page 932");
        call(&ctx, &mut m, "_setmbcp", &[0]);
        assert_eq!(m.read_bytes(table + 1 + 0x81, 1).unwrap()[0], 0);
        // The vtable the program imports is the one its objects get, with
        // its type information before it and its functions in it.
        m.write_bytes(0x6000, b"x\0").unwrap();
        let constructor = if p == 8 { "??0bad_cast@@QEAA@PEBD@Z" } else { "??0bad_cast@@QAE@PBD@Z" };
        call(&ctx, &mut m, constructor, &[0x6100, 0x6000]);
        assert_eq!(m.read_ptr(0x6100), Some(u64::from(vtable)));
        assert_eq!(msvcrt::variable(&ctx, &mut m, "??_7bad_cast@@6B@"), Some(vtable));
        assert_ne!(m.read_ptr(vtable - p), Some(0), "the locator");
        assert_ne!(m.read_ptr(vtable), Some(0), "the deleting destructor");
        assert_ne!(m.read_ptr(vtable + p), Some(0), "what");
    }
}

#[test]
fn msvcrts_tmpnam_names_the_root_folder_and_counts_in_base_32() {
    let process = WINDOWS.lines().find_map(|line| line.strip_prefix("temporary msvcrt.dll process ")).unwrap();
    let process = process.split(' ').next().unwrap().parse::<u32>().unwrap();
    for (ctx, mut m) in [x86(), x64()] {
        ctx.shared.borrow_mut().pid = process;
        let wanted: Vec<(u32, &str)> = lines("temporary msvcrt.dll tmpnam ").into_iter().map(|(n, name)| (n.parse().unwrap(), name)).collect();
        assert_eq!(wanted.len(), 6);
        for n in 0..=33u32 {
            // The runtime's own buffer for NULL, the caller's otherwise.
            let buffer = if n % 2 == 0 { 0 } else { 0x4000 };
            let at = tempname::msvcrt_tmpnam(&ctx, &mut m, buffer, false);
            assert!(at != 0 && (buffer == 0 || at == buffer));
            let name = String::from_utf8(crate::win32::ucrt::cstr(&mut m, at)).unwrap();
            if let Some((_, measured)) = wanted.iter().find(|(index, _)| *index == n) {
                assert_eq!(name, *measured, "call {n}");
            }
        }
        let wide = tempname::msvcrt_tmpnam(&ctx, &mut m, 0, true);
        assert_eq!(m.read_bytes_at(wide, 4).unwrap(), [b'\\', 0, b's', 0]);
    }
    // The program's import of `tmpnam` from MSVCRT gets this form; the
    // UCRT's stays the one in the folder for temporary files.
    let (ctx, mut m) = x86();
    ctx.shared.borrow_mut().pid = process;
    let import = ImportName::ByName("tmpnam".into());
    let at = crate::win32::msvcrt::call(&ctx, &mut m, &import, &[0]).unwrap().value;
    assert_eq!(String::from_utf8(crate::win32::ucrt::cstr(&mut m, u64::from(at))).unwrap(), answer("temporary msvcrt.dll tmpnam 0"));
    let (ctx, mut m) = x64();
    ctx.shared.borrow_mut().pid = process;
    let at = crate::win32::msvcrt64::call(&ctx, &mut m, "tmpnam", &[0]).unwrap().wide.unwrap();
    assert_eq!(String::from_utf8(crate::win32::ucrt::cstr(&mut m, at)).unwrap(), answer("temporary msvcrt.dll tmpnam 0"));
}
