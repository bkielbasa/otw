//! The C runtime functions #2256 and #2257 added, against Windows'
//! answers to `conf2256.c` (testdata/conf2256-windows-x64.txt for a 64-bit
//! program, -x86 for a 32-bit one; msvcrt.dll's lines and ucrtbase.dll's).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{chars, fcvt, mbcs, tempname, time32};
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const X64: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/conf2256-windows-x64.txt");
const X86: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/conf2256-windows-x86.txt");
const DLLS: [&str; 2] = ["msvcrt.dll", "ucrtbase.dll"];

/// What Windows printed after `key: `.
fn answer<'a>(windows: &'a str, key: &str) -> &'a str {
    let prefix = format!("{key}:");
    windows.lines().find_map(|l| l.strip_prefix(prefix.as_str())).map(str::trim).unwrap_or_else(|| panic!("no line {key}"))
}

fn value(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    crate::win32::ucrt::call(ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap()
}

fn int(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> i32 {
    value(ctx, m, name, args) as u32 as i32
}

fn errno_of(ctx: &ApiContext, m: &mut Sparse) -> u32 {
    let block = crate::win32::ucrt::errno_block(ctx, m);
    m.read_u32(block).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ")
}

fn join<T: ToString>(values: impl IntoIterator<Item = T>) -> String {
    values.into_iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ")
}

const S1: &[u8] = b"a\x81\x40b\x82\xA0c";
const S2: &[u8] = b"ab\xB1\xB2\x81";
const SET: &[u8] = b"a\x81\x40";
const CHARS: [u32; 28] = [
    0x20, 0x41, 0x61, 0x7E, 0xA1, 0xB1, 0xDF, 0x8140, 0x8260, 0x8281, 0x829F, 0x82A0, 0x82F1, 0x8340, 0x8393, 0x8396,
    0x889F, 0x9872, 0x989F, 0xEAA4, 0x2121, 0x2422, 0x2522, 0x3021, 0x7E7E, 0x8540, 0x817F, 0xFFFF,
];

#[test]
fn the_multibyte_functions_follow_the_code_page_as_on_windows() {
    let mut checked = 0;
    for ((ctx, mut m), windows) in [(x86(), X86), (x64(), X64)] {
        for dll in DLLS {
            // (65001 is left out: MSVCRT refuses it, the UCRT takes it.)
            for page in [1, 932, 1252, 936, 949, 950, 0, 99999, -3, -2] {
                let key = |what: &str| format!("mbcs {dll} cp{page} {what}");
                if page != 1 {
                    assert_eq!(int(&ctx, &mut m, "_setmbcp", &[page as u32 as u64]).to_string(), answer(windows, &key("_setmbcp")), "{page}");
                }
                assert_eq!(int(&ctx, &mut m, "_getmbcp", &[]).to_string(), answer(windows, &key("_getmbcp")), "{page}");
                if page == 99999 || page < 0 {
                    continue;
                }
                for (what, name, kind) in [("_ismbblead", "_ismbblead", None), ("_ismbbtrail", "_ismbbtrail", None), ("_mbbtype0", "_mbbtype", Some(0)), ("_mbbtype1", "_mbbtype", Some(1)), ("_mbbtype2", "_mbbtype", Some(2))] {
                    let map: String = (0..256u64)
                        .map(|c| match kind {
                            None => char::from(b'0' + u8::from(int(&ctx, &mut m, name, &[c]) != 0)),
                            Some(kind) => match int(&ctx, &mut m, name, &[c, kind]) {
                                v if v < 0 => 'x',
                                v => char::from(b'0' + v as u8),
                            },
                        })
                        .collect();
                    assert_eq!(map, answer(windows, &key(what)), "{dll} cp{page} {what}");
                    checked += 1;
                }
                for (label, text) in [("s1", S1), ("s2", S2)] {
                    let at = 0x1000u64;
                    let length = text.len() as u64;
                    let _ = m.write_bytes(0x1000, &[text, &[0, 0, 0]].concat());
                    let _ = m.write_bytes(0x1100, &[SET, &[0]].concat());
                    let case = |what: &str| key(&format!("{what} {label}"));
                    assert_eq!(int(&ctx, &mut m, "_mbslen", &[at]).to_string(), answer(windows, &case("_mbslen")), "{page} {label}");
                    let next = join((0..length).map(|i| format!("{:x}", value(&ctx, &mut m, "_mbsnextc", &[at + i]))));
                    assert_eq!(next, answer(windows, &case("_mbsnextc")), "{page} {label}");
                    let inc = join((0..6u64).map(|n| value(&ctx, &mut m, "_mbsninc", &[at, n]) as i64 - at as i64));
                    assert_eq!(inc, answer(windows, &case("_mbsninc")), "{page} {label}");
                    let kinds = join((0..length + 2).map(|i| int(&ctx, &mut m, "_mbsbtype", &[at, i])));
                    assert_eq!(kinds, answer(windows, &case("_mbsbtype")), "{page} {label}");
                    for name in ["_ismbslead", "_ismbstrail"] {
                        let got = join((0..length).map(|i| int(&ctx, &mut m, name, &[at, at + i])));
                        assert_eq!(got, answer(windows, &case(name)), "{page} {label} {name}");
                    }
                    assert_eq!(int(&ctx, &mut m, "_mbsspn", &[at, 0x1100]).to_string(), answer(windows, &case("_mbsspn")), "{page} {label}");
                    let found = value(&ctx, &mut m, "_mbsspnp", &[at, 0x1100]);
                    assert_eq!(if found == 0 { -1 } else { found as i64 - at as i64 }.to_string(), answer(windows, &case("_mbsspnp")), "{page} {label}");
                    for i in 0..length {
                        let _ = m.write_bytes(0x1200, &[0xEE; 4]);
                        value(&ctx, &mut m, "_mbccpy", &[0x1200, at + i]);
                        assert_eq!(hex(&m.read_bytes(0x1200, 3).unwrap()), answer(windows, &key(&format!("_mbccpy {label} {i}"))), "{page} {label} {i}");
                    }
                    assert_eq!(value(&ctx, &mut m, "_mbsrev", &[at]), at);
                    assert_eq!(hex(&m.read_bytes(0x1000, text.len()).unwrap()), answer(windows, &case("_mbsrev")), "{page} {label}");
                    checked += 9;
                }
                for name in ["_ismbcl0", "_ismbcl1", "_ismbcl2", "_ismbclegal", "_ismbckata", "_ismbchira", "_mbbtombc", "_mbctombb", "_mbcjistojms", "_mbcjmstojis", "_mbctohira", "_mbctokata", "_mbctolower", "_mbctoupper"] {
                    let got = join(CHARS.iter().map(|&c| format!("{:x}", value(&ctx, &mut m, name, &[u64::from(c)]))));
                    assert_eq!(got, answer(windows, &key(name)), "{dll} cp{page} {name}");
                    checked += 1;
                }
                if page == 932 {
                    let table = join((0x20..0xE0u64).map(|c| format!("{:x}", value(&ctx, &mut m, "_mbbtombc", &[c]))));
                    assert_eq!(table, answer(windows, &key("_mbbtombc table")));
                    let back = join((0x8140..0x8400u64).filter_map(|c| {
                        let single = value(&ctx, &mut m, "_mbctombb", &[c]);
                        (single != c).then(|| format!("{c:x}={single:x}"))
                    }));
                    assert_eq!(back, answer(windows, &key("_mbctombb table")));
                }
            }
        }
    }
    assert_eq!(checked, 2 * 2 * 7 * (5 + 18 + 14));
}

#[test]
fn the_mbctype_table_has_windows_lead_and_trail_bits() {
    for page in [932u32, 936, 949, 950] {
        let windows: Vec<u8> = answer(X64, &format!("mbcs msvcrt.dll cp{page} _mbctype")).split(' ').map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
        assert_eq!(mbcs::table(page), windows, "{page}");
    }
    // No multibyte page: the ASCII letters' bits (Windows marks the code
    // page's other letters too).
    let windows: Vec<u8> = answer(X64, "mbcs msvcrt.dll cp0 _mbctype").split(' ').map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
    assert_eq!(mbcs::table(0), windows);
}

#[test]
fn characters_tokens_and_collations_answer_as_windows_does() {
    const CS: [u32; 15] = [0x41, 0x5A, 0x61, 0x7A, 0x31, 0x5B, 0x40, 0x20, 9, 10, 0xA0, 0xC9, 0xE9, 0, 255];
    const PAIRS: [(&str, &str); 6] = [("abc", "abd"), ("ABC", "abd"), ("a", "B"), ("B", "a"), ("abc", "ABC"), ("a_", "aB")];
    let mut checked = 0;
    for ((ctx, mut m), windows) in [(x86(), X86), (x64(), X64)] {
        for dll in DLLS {
            let key = |what: &str| format!("chars {dll} {what}");
            for (name, flag) in [("_tolower", false), ("_toupper", false), ("isblank", true), ("iswblank", true), ("_isblank_l", true), ("_iswblank_l", true), ("_tolower_l", false), ("_toupper_l", false)] {
                let windows = answer(windows, &key(name));
                if windows == "absent" {
                    continue;
                }
                let got = join(CS.iter().map(|&c| {
                    let v = value(&ctx, &mut m, name, &[u64::from(c), 0]) as u32;
                    format!("{:x}", if flag { u32::from(v != 0) } else { v })
                }));
                assert_eq!(got, windows, "{dll} {name}");
                checked += 1;
            }
            for mask in [1u32, 2, 4, 8, 0x10, 0x20, 0x40, 0x80, 0x100, 0x103, 0x8000] {
                let got = join(CS.iter().map(|&c| format!("{:x}", value(&ctx, &mut m, "_isctype", &[u64::from(c), u64::from(mask)]))));
                assert_eq!(got, answer(windows, &key(&format!("_isctype {mask:x}"))), "{mask:x}");
            }
            // (MSVCRT's `_wcsnicoll` of no characters and a 32-bit
            // MSVCRT's `_memicmp_l` differ from the UCRT's; the UCRT's
            // are checked.)
            if dll == "ucrtbase.dll" {
                for (i, (a, b)) in PAIRS.iter().enumerate() {
                    for n in 0..=3u64 {
                        for name in ["_memicmp_l", "_strnicmp_l", "_strncoll", "_strnicoll", "_wcsncoll", "_wcsnicoll"] {
                            let wide = name.starts_with("_wcs");
                            crate::win32::nt6::write_text(&mut m, 0x1000, a, wide);
                            crate::win32::nt6::write_text(&mut m, 0x1100, b, wide);
                            let got = int(&ctx, &mut m, name, &[0x1000, 0x1100, n, 0]);
                            assert_eq!(got.to_string(), answer(windows, &key(&format!("{name} {i} {n}"))), "{name} {i} {n}");
                            checked += 1;
                        }
                    }
                }
            }
            // wcstok: the tokens of " a,b  c," and then of another string.
            crate::win32::nt6::write_text(&mut m, 0x2000, " a,b  c,", true);
            crate::win32::nt6::write_text(&mut m, 0x2100, " ,", true);
            crate::win32::nt6::write_text(&mut m, 0x2200, "x y", true);
            crate::win32::nt6::write_text(&mut m, 0x2300, " ", true);
            let offset = |token: u64, base: u64| if token == 0 { -1 } else { (token as i64 - base as i64) / 2 };
            let mut token = value(&ctx, &mut m, "wcstok", &[0x2000, 0x2100, 0x2400]);
            for i in 0..4 {
                assert_eq!(offset(token, 0x2000).to_string(), answer(windows, &key(&format!("wcstok {i}"))), "{i}");
                if token == 0 {
                    break;
                }
                token = value(&ctx, &mut m, "wcstok", &[0, 0x2100, 0x2400]);
            }
            assert_eq!(hex(&m.read_bytes(0x2000, 18).unwrap()), answer(windows, &key("wcstok text")));
            // (MSVCRT's own context.)
            let first = super::wcstok_static(&ctx, &mut m, 0x2200, 0x2300);
            assert_eq!(offset(first, 0x2200).to_string(), answer(windows, &key("wcstok other")));
            let second = super::wcstok_static(&ctx, &mut m, 0, 0x2300);
            assert_eq!(offset(second, 0x2200).to_string(), answer(windows, &key("wcstok other next")));
        }
    }
    assert_eq!(checked, 2 * (4 + 8 + 6 * 4 * 6));
    assert_eq!(chars::isctype(u32::from(b'A'), 0x103), 1);
}

#[test]
fn ecvt_and_fcvt_give_windows_digits() {
    const VALUES: [f64; 12] = [0.0, 1.0, 123.456, 0.00123, -9.995, 1e21, 0.5, 99.999, -0.0, 1e-10, 2.5, 0.05];
    let mut checked = 0;
    for windows in [X86, X64] {
        for dll in DLLS {
            for (i, &v) in VALUES.iter().enumerate() {
                // (MSVCRT gives 17 digits and then zeros: its 20 are not
                // the UCRT's.)
                for digits in [0, 1, 3, 10, 20, -1, -3].into_iter().filter(|d| *d != 20 || dll == "ucrtbase.dll") {
                    let sign = u8::from(v.is_sign_negative());
                    let (text, point) = fcvt::ecvt(v, digits);
                    assert_eq!(format!("\"{text}\" {point} {sign}"), answer(windows, &format!("cvt {dll} _ecvt {i} {digits}")), "_ecvt {v} {digits}");
                    let (text, point) = fcvt::fcvt(v, digits);
                    assert_eq!(format!("\"{text}\" {point} {sign}"), answer(windows, &format!("cvt {dll} _fcvt {i} {digits}")), "_fcvt {v} {digits}");
                    checked += 2;
                }
            }
        }
    }
    assert_eq!(checked, 2 * (12 * 6 * 2 + 12 * 7 * 2));
    // _atodbl: the UCRT's lines (MSVCRT reads no hexadecimal or "inf").
    let (ctx, mut m) = x64();
    for (i, text) in ["1.5e3", "  -2.25x", "abc", "", "1e400", "1e-400", "0x10", "inf"].iter().enumerate() {
        crate::win32::nt6::write_text(&mut m, 0x1000, text, false);
        let result = int(&ctx, &mut m, "_atodbl", &[0x2000, 0x1000]);
        let stored = f64::from_bits(u64::from_le_bytes(m.read_bytes(0x2000, 8).unwrap().try_into().unwrap()));
        let shown = if stored.is_infinite() { "inf".to_owned() } else { format!("{stored}") };
        assert_eq!(format!("{result} {shown}"), answer(X64, &format!("cvt ucrtbase.dll _atodbl {i}")), "{text}");
    }
}

#[test]
fn the_control_word_keeps_what_controlfp_may_change() {
    for ((ctx, mut m), windows) in [(x86(), X86), (x64(), X64)] {
        let key = |what: &str| format!("fp ucrtbase.dll _controlfp {what}");
        let mut control = |new: u64, mask: u64| format!("{:x}", value(&ctx, &mut m, "_controlfp", &[new, mask]));
        let before = control(0, 0);
        assert_eq!(before, answer(windows, &key("start")));
        assert_eq!(control(0x200, 0x300), answer(windows, &key("round up")));
        assert_eq!(control(0, 0), answer(windows, &key("read")));
        assert_eq!(control(0x300 | 0x20000, 0x300 | 0x30000), answer(windows, &key("chop, 24 bits")));
        assert_eq!(control(0x80000, 0x80000), answer(windows, &key("denormal bit")));
        assert_eq!(control(0xFFF0_0000, 0xFFF0_0000), answer(windows, &key("unknown bits")));
        assert_eq!(control(u64::from_str_radix(&before, 16).unwrap(), 0xFFFF_FFFF), answer(windows, &key("restored")));
        assert_eq!(value(&ctx, &mut m, "_statusfp", &[]).to_string(), answer(windows, "fp ucrtbase.dll _statusfp clear"));
        assert_eq!(value(&ctx, &mut m, "fetestexcept", &[0x3F]).to_string(), answer(windows, "fp ucrtbase.dll fetestexcept clear"));
        assert_eq!(value(&ctx, &mut m, "feclearexcept", &[0x3F]).to_string(), answer(windows, "fp ucrtbase.dll feclearexcept all"));
    }
    // A 32-bit program's two words.
    let (ctx, mut m) = x86();
    assert_eq!(value(&ctx, &mut m, "__control87_2", &[0, 0, 0x1000, 0x1004]), 1);
    let words = format!("1 {:x} {:x}", m.read_u32(0x1000).unwrap(), m.read_u32(0x1004).unwrap());
    assert_eq!(words, answer(X86, "fp ucrtbase.dll __control87_2 read"));
}

#[test]
fn dates_and_32_bit_times_answer_as_windows_does() {
    const STAMPS: [i32; 7] = [0, 86399, 86400, 951782400, 1700000000, 0x7FFF_FFFF, 43200];
    const MADE: [[i32; 9]; 8] = [
        [0, 0, 0, 1, 0, 70, 0, 0, 0], [59, 59, 23, 31, 11, 99, 0, 0, 0], [0, 0, 0, 29, 1, 100, 0, 0, 0], [70, 61, 25, 32, 12, 100, 0, 0, 0],
        [0, 0, 0, 1, 0, 69, 0, 0, 0], [7, 14, 3, 19, 0, 138, 0, 0, 0], [8, 14, 3, 19, 0, 138, 0, 0, 0], [0, 0, 0, 1, 0, 70, 0, 0, 1],
    ];
    let shape = |text: &str| text.chars().map(|c| if c.is_ascii_digit() { '9' } else { c }).collect::<String>();
    for ((ctx, mut m), windows) in [(x86(), X86), (x64(), X64)] {
        for dll in DLLS {
            let key = |what: &str| format!("times {dll} {what}");
            for (i, &stamp) in STAMPS.iter().enumerate() {
                assert_eq!(join(time32::gmtime32(stamp).unwrap()), answer(windows, &key(&format!("_gmtime32 {i}"))), "{stamp}");
                let _ = m.write_bytes(0x1000, &stamp.to_le_bytes());
                assert_eq!(int(&ctx, &mut m, "_gmtime32_s", &[0x2000, 0x1000]).to_string(), answer(windows, &key(&format!("_gmtime32_s {i} ret"))));
                let fields = join((0..9).map(|k| m.read_u32(0x2000 + k * 4).unwrap() as i32));
                assert_eq!(fields, answer(windows, &key(&format!("_gmtime32_s {i}"))), "{stamp}");
            }
            assert_eq!(join(time32::gmtime32(-1).unwrap()), answer(windows, &key("_gmtime32 -1 0")));
            assert_eq!(time32::gmtime32(-2), None, "documented: no time before 1970");
            for (i, tm) in MADE.iter().enumerate() {
                let bytes: Vec<u8> = tm.iter().flat_map(|v| v.to_le_bytes()).collect();
                let _ = m.write_bytes(0x2000, &bytes);
                assert_eq!(int(&ctx, &mut m, "_mkgmtime32", &[0x2000]).to_string(), answer(windows, &key(&format!("_mkgmtime32 {i} ret"))), "{i}");
                let fields = join((0..9).map(|k| m.read_u32(0x2000 + k * 4).unwrap() as i32));
                assert_eq!(fields, answer(windows, &key(&format!("_mkgmtime32 {i}"))), "{i}");
            }
            // The date and the time, by their shape.
            for (name, wide) in [("_strdate", false), ("_strtime", false), ("_wstrdate", true), ("_wstrtime", true)] {
                let _ = m.write_bytes(0x3000, &[b'x'; 40]);
                assert_eq!(value(&ctx, &mut m, name, &[0x3000]), 0x3000);
                let text = crate::win32::nt6::read_text(&mut m, 0x3000, wide);
                let windows = answer(windows, &key(name));
                assert!(windows.contains(&format!("\"{}\"", shape(&text))), "{name}: {text} against {windows}");
            }
            for name in ["_strdate_s", "_strtime_s"] {
                for size in 8..=10u64 {
                    let _ = m.write_bytes(0x3000, &[b'x'; 40]);
                    let result = int(&ctx, &mut m, name, &[0x3000, size]);
                    let text = crate::win32::nt6::read_text(&mut m, 0x3000, false);
                    let errno = if result == 0 { 0 } else { errno_of(&ctx, &mut m) };
                    assert_eq!(format!("{result} errno {errno} \"{}\"", shape(&text)), answer(windows, &key(&format!("{name} {size}"))), "{name} {size}");
                }
            }
        }
    }
    assert_eq!(time32::date_text(&[5, 4, 3, 9, 0, 126, 0, 0, 0]), "01/09/26");
    assert_eq!(time32::time_text(&[5, 4, 3, 9, 0, 126, 0, 0, 0]), "03:04:05");
}

#[test]
fn beginthread_refuses_no_start_and_temporary_names_are_made_as_windows_makes_them() {
    for ((ctx, mut m), windows) in [(x86(), X86), (x64(), X64)] {
        let ones = if m.1 == 8 { u64::MAX } else { u64::from(u32::MAX) };
        assert_eq!(value(&ctx, &mut m, "_beginthread", &[0, 0, 0]), ones);
        let errno = errno_of(&ctx, &mut m);
        assert_eq!(format!("-1 errno {errno}"), answer(windows, "threads ucrtbase.dll _beginthread NULL"));
        // No file of the name anywhere: an empty string and ENOENT.
        crate::win32::nt6::write_text(&mut m, 0x1000, "otw2256-none.tmp", false);
        crate::win32::nt6::write_text(&mut m, 0x1100, "OTW_NO_SUCH_VARIABLE", false);
        let _ = m.write_bytes(0x1200, b"xxxx");
        value(&ctx, &mut m, "_searchenv", &[0x1000, 0x1100, 0x1200]);
        let errno = errno_of(&ctx, &mut m);
        let text = crate::win32::nt6::read_text(&mut m, 0x1200, false);
        assert_eq!(format!("\"{text}\" errno {errno}"), answer(windows, "temps ucrtbase.dll _searchenv no variable"));
    }
    assert_eq!(tempname::join("C:\\dir", "pre1"), "C:\\dir\\pre1");
    assert_eq!(tempname::join("\\", "pre1"), "\\pre1", "P_tmpdir, as Windows' \"no such folder\" line");
    assert_eq!(tempname::join("C:\\dir\\", "f.tmp"), "C:\\dir\\f.tmp", "a folder with a backslash, as Windows' line");
    assert_eq!(tempname::base32(0), "0");
    assert_eq!(tempname::base32(33), "11");
    assert_eq!(tempname::base32(0x7FFF), "vvv");
}
