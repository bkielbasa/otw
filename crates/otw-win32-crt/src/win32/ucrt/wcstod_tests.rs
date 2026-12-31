//! wcstod and `_wcstod_l` (#1884) as `api1884.c` round `wcstod-*`
//! (`testdata/api1884-windows.txt`) and `r2-wcstod`
//! (`testdata/api1884-r2-windows.txt`) printed: the value, where the
//! number ends and errno, for every text the probe read, with the C locale
//! (and a NULL one, the same). (The `de-DE` lines, a decimal comma, are
//! left out: OTW's locales have no decimal point of their own.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::parse::parse_float_ranged;
use super::tests::{errno_of, Threads};
use super::*;

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/api1884-windows.txt");
const R2: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/api1884-r2-windows.txt");

const TEXTS: [&str; 26] = [
    "1.5",
    "  -2.5e3x",
    "1,5",
    "inf",
    "-INFINITY",
    "nan",
    "nan(123)",
    "0x1p3",
    "0x1.8P-1z",
    "",
    "   ",
    "abc",
    "+.5",
    "5.",
    ".",
    "1e",
    "1e+",
    "1e400",
    "-1e-400",
    "4.9e-324",
    "1.7976931348623157e308",
    "123456789012345678901234567890",
    "\u{0661}\u{0662}",
    "\t\n 7",
    "1\u{00a0}",
    "0.1",
];

const R2_TEXTS: [&str; 10] = [
    "\u{0661}.\u{0665}",
    "\u{06F1}\u{06F2}",
    "\u{0967}\u{0968}",
    "\u{FF11}\u{FF12}",
    "\u{09E7}",
    "\u{0E51}",
    "\u{0130}",
    "1\u{0662}3",
    "-\u{0661}e\u{0662}",
    "0x\u{0661}",
];

/// (value, end, errno) of a `v=.. end=.. errno=..` line.
fn expected(line: &str) -> (f64, usize, u32) {
    let field = |name: &str| line.split(' ').find_map(|w| w.strip_prefix(name)).unwrap_or_else(|| panic!("{line}"));
    (field("v=").parse().unwrap(), field("end=").parse().unwrap(), field("errno=").parse().unwrap())
}

fn check(text: &str, line: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    let (value, end, range) = parse_float_ranged(&units);
    let (want, want_end, want_errno) = expected(line);
    assert!(value.to_bits() == want.to_bits() || (value.is_nan() && want.is_nan()), "{text:?}: {value} for {want} ({line})");
    assert_eq!((end, if range { ERANGE } else { 0 }), (want_end, want_errno), "{text:?} ({line})");
}

#[test]
fn every_text_reads_as_windows_wcstod_reads_it() {
    for (i, text) in TEXTS.iter().enumerate() {
        for form in ["wcstod-plain", "wcstod-l-c", "wcstod-l-null"] {
            let head = format!("{form} {i} ");
            check(text, WINDOWS.lines().find(|l| l.starts_with(&head)).unwrap());
        }
    }
}

#[test]
fn digits_of_other_scripts_are_read_as_digits() {
    for (i, text) in R2_TEXTS.iter().enumerate() {
        let head = format!("r2-wcstod {i} ");
        check(text, R2.lines().find(|l| l.starts_with(&head)).unwrap());
    }
}

#[test]
fn wcstod_l_sets_errno_out_of_range_and_says_where_the_number_ends() {
    let ctx = ApiContext::default();
    let mut m = Threads { thread: 1, ..Threads::default() };
    let put = |m: &mut Threads, text: &str| {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        m.write_bytes(0x1000, &units).unwrap();
    };
    for (name, text, end, errno) in [("_wcstod_l", "1e400", 5, ERANGE), ("_wcstod_l", "0x1.8P-1z", 8, 0), ("wcstod", "-1e-400", 7, ERANGE), ("_wcstof_l", "0.5x", 3, 0)] {
        put(&mut m, text);
        call(&ctx, &mut m, "_set_errno", &[0]).unwrap();
        m.write_u32(0x2000, 0).unwrap();
        // (text, &end, locale: NULL)
        call(&ctx, &mut m, name, &[0x1000, 0x2000, 0]).unwrap();
        assert_eq!(m.read_u32(0x2000).unwrap(), 0x1000 + 2 * end, "{name} {text}");
        assert_eq!(errno_of(&ctx, &mut m).0, errno, "{name} {text}");
    }
    // `wcstod-l-c null-end`: no end pointer.
    put(&mut m, "2.25");
    assert!(call(&ctx, &mut m, "_wcstod_l", &[0x1000, 0, 0]).is_some());
    assert!(WINDOWS.contains("wcstod-l-c null-end v=2.25 errno=0"));
}
