//! `currency` against what Windows answered `vsc2197.c cur`
//! (`testdata/vsc2197-windows.txt`; Server 2025 and 2022, x86 and x64
//! alike): en-US, the invariant locale, names Windows does not know, and
//! the program's own CURRENCYFMTs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::{call, last_error, read_wide, wide, x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/vsc2197-windows.txt");

fn windows(version: &str, bits: &str, case: &str) -> String {
    let prefix = format!("{version} {bits} cur {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(prefix.as_str())).unwrap_or_else(|| panic!("no {prefix}")).to_string()
}

/// The last line of `case` (the probe prints `fmt-pos2` twice: of its
/// own format first, then in the loop over the orders).
fn windows_last(version: &str, bits: &str, case: &str) -> String {
    let prefix = format!("{version} {bits} cur {case}: ");
    WINDOWS.lines().filter_map(|line| line.strip_prefix(prefix.as_str())).last().unwrap_or_else(|| panic!("no {prefix}")).to_string()
}

const LOCALE: u32 = 0x1000;
const VALUE: u32 = 0x1100;
const FORMAT: u32 = 0x1200;
const STRINGS: u32 = 0x1300;
const OUT: u32 = 0x2000;
const NULL: u32 = 0xFFFF_FFFF;

/// The probe's CURRENCYFMTW: (digits, leading zero, grouping, negative,
/// positive, a decimal separator or none).
type Fmt = (u32, u32, u32, u32, u32, bool);

fn put_format(m: &mut Sparse, (digits, leading, grouping, negative, positive, decimal): Fmt) {
    let wide_ptr = m.ptr_size() == 8;
    let ptr = if wide_ptr { 8 } else { 4 };
    m.write_bytes(STRINGS, &wide(".")).unwrap();
    m.write_bytes(STRINGS + 0x10, &wide(",")).unwrap();
    m.write_bytes(STRINGS + 0x20, &wide("EUR")).unwrap();
    m.write_u32(FORMAT, digits).unwrap();
    m.write_u32(FORMAT + 4, leading).unwrap();
    m.write_u32(FORMAT + 8, grouping).unwrap();
    let strings = if wide_ptr { 16 } else { 12 };
    m.write_ptr(FORMAT + strings, if decimal { u64::from(STRINGS) } else { 0 }).unwrap();
    m.write_ptr(FORMAT + strings + ptr, u64::from(STRINGS + 0x10)).unwrap();
    m.write_u32(FORMAT + strings + 2 * ptr, negative).unwrap();
    m.write_u32(FORMAT + strings + 2 * ptr + 4, positive).unwrap();
    m.write_ptr(FORMAT + strings + 2 * ptr + 8, u64::from(STRINGS + 0x20)).unwrap();
}

/// GetCurrencyFormatEx's answer as the probe prints it: `locale` NULL as
/// NULL, `value` NULL as no value.
fn cur(ctx: &ApiContext, m: &mut Sparse, locale: u32, flags: u32, value: &str, format: Option<Fmt>, size: u32) -> String {
    let value_at = if value == "<null>" {
        0
    } else {
        m.write_bytes(VALUE, &wide(value)).unwrap();
        VALUE
    };
    let format_at = format.map_or(0, |f| {
        put_format(m, f);
        FORMAT
    });
    m.write_bytes(OUT, &[0; 128]).unwrap();
    ctx.shared.borrow_mut().last_error = 0;
    let locale_at = if locale == NULL { 0 } else { u64::from(locale) };
    let r = call(ctx, m, "GetCurrencyFormatEx", &[locale_at, u64::from(flags), u64::from(value_at), u64::from(format_at), u64::from(OUT), u64::from(size)]);
    let out = if r != 0 && size != 0 { read_wide(m, OUT) } else { String::new() };
    format!("ret {r} err {} out [{out}]", last_error(ctx))
}

fn name(m: &mut Sparse, text: &str) -> u32 {
    m.write_bytes(LOCALE, &wide(text)).unwrap();
    LOCALE
}

#[test]
fn en_us_formats_and_refuses_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        for version in ["2025", "2022"] {
            let w = |case: &str| windows(version, bits, case);
            for (value, case) in [
                ("1234.5", "en-us"), ("-1234.5", "en-us-neg"), ("0", "en-us-zero"), ("-0", "en-us-neg-zero"),
                ("0.005", "en-us-round-down"), ("0.995", "en-us-round-up"), ("1234567890123.456", "en-us-long"),
                (".5", "en-us-leading-dot"), ("5.", "en-us-trailing-dot"), ("00012", "en-us-leading-zeros"),
                ("12a", "en-us-bad"), ("1,234", "en-us-comma"), (" 12", "en-us-space"), ("+12", "en-us-plus"),
                ("1e3", "en-us-exp"), ("", "en-us-empty"), ("<null>", "null-value"),
            ] {
                let locale = name(&mut m, "en-US");
                assert_eq!(cur(&ctx, &mut m, locale, 0, value, None, 128), w(case), "{case}");
            }
            for (size, case) in [(0, "en-us-size0"), (5, "en-us-short"), (9, "en-us-exact-no-nul"), (10, "en-us-exact")] {
                let locale = name(&mut m, "en-US");
                assert_eq!(cur(&ctx, &mut m, locale, 0, "1234.5", None, size), w(case), "{case}");
            }
            let locale = name(&mut m, "en-US");
            assert_eq!(cur(&ctx, &mut m, locale, 0x8000_0000, "1234.5", None, 128), w("en-us-nouseroverride"));
            assert_eq!(cur(&ctx, &mut m, locale, 0x10, "1234.5", None, 128), w("en-us-flag10"));
            let locale = name(&mut m, "xx-XX");
            assert_eq!(cur(&ctx, &mut m, locale, 0, "1234.5", None, 128), w("bad-locale"));
            assert_eq!(cur(&ctx, &mut m, NULL, 0, "1234.5", None, 128), w("null-locale"));
            let locale = name(&mut m, "");
            assert_eq!(cur(&ctx, &mut m, locale, 0, "-1234.5", None, 128), w("invariant-neg"));
        }
    }
}

#[test]
fn a_program_s_own_format_is_followed_as_on_windows() {
    for (bits, (ctx, mut m)) in [("x64", x64()), ("x86", x86())] {
        for version in ["2025", "2022"] {
            let w = |case: &str| windows(version, bits, case);
            let locale = name(&mut m, "en-US");
            let mut f = |value: &str, fmt: Fmt, flags: u32| cur(&ctx, &mut m, locale, flags, value, Some(fmt), 128);
            assert_eq!(f("-1234567.5", (3, 0, 32, 8, 3, true), 0), w("fmt-neg8-grp32"));
            assert_eq!(f("0.25", (3, 0, 32, 8, 3, true), 0), w("fmt-noleadingzero"));
            assert_eq!(f("-1234567.5", (3, 0, 0, 15, 2, true), 0), w("fmt-neg15-grp0"));
            assert_eq!(f("1234567.5", (3, 0, 0, 15, 2, true), 0), w("fmt-pos2"));
            assert_eq!(f("-1", (3, 0, 0, 16, 2, true), 0), w("fmt-neg16"));
            assert_eq!(f("1", (3, 0, 0, 0, 4, true), 0), w("fmt-pos4"));
            assert_eq!(f("1", (10, 0, 0, 0, 0, true), 0), w("fmt-digits10"));
            assert_eq!(f("-1234.5", (0, 0, 3, 0, 0, true), 0), w("fmt-digits0"));
            assert_eq!(f("-1234.4", (0, 0, 3, 0, 0, true), 0), w("fmt-digits0-down"));
            assert_eq!(f("1234567", (0, 0, 30, 0, 0, true), 0), w("fmt-grp30"));
            assert_eq!(f("1234567890", (0, 0, 321, 0, 0, true), 0), w("fmt-grp321"));
            assert_eq!(f("1", (0, 0, 3, 0, 0, true), 0x8000_0000), w("fmt-with-flags"));
            assert_eq!(f("1", (0, 0, 3, 0, 0, false), 0), w("fmt-null-sep"));
            for negative in 0..16 {
                assert_eq!(f("-1234.5", (2, 0, 3, negative, 0, true), 0), w(&format!("fmt-neg{negative}")));
            }
            for positive in 0..4 {
                assert_eq!(f("1234.5", (2, 0, 3, 15, positive, true), 0), windows_last(version, bits, &format!("fmt-pos{positive}")));
            }
        }
    }
}

#[test]
fn the_a_and_w_functions_take_an_lcid_as_on_windows() {
    let (ctx, mut m) = x86();
    m.write_bytes(VALUE, b"-1234.5\0").unwrap();
    ctx.shared.borrow_mut().last_error = 0;
    let r = call(&ctx, &mut m, "GetCurrencyFormatA", &[0x0409, 0, u64::from(VALUE), 0, u64::from(OUT), 64]);
    let out = String::from_utf8(crate::win32::read_cstr(&mut m, OUT)).unwrap();
    assert_eq!(format!("ret {r} err {} out [{out}]", last_error(&ctx)), windows("2025", "x86", "a-0409"));
    m.write_bytes(VALUE, &wide("-1234.5")).unwrap();
    let r = call(&ctx, &mut m, "GetCurrencyFormatW", &[0x0409, 0, u64::from(VALUE), 0, 0, 0]);
    assert_eq!(format!("ret {r} err {}", last_error(&ctx)), windows("2025", "x86", "w-0409-size"));
}

#[test]
fn groupings_read_as_windows_spells_them() {
    assert_eq!(grouping_of_number(3), (vec![3], true));
    assert_eq!(grouping_of_number(30), (vec![3], false));
    assert_eq!(grouping_of_number(321), (vec![3, 2, 1], true));
    assert_eq!(grouping_of_number(0), (vec![], false));
    assert_eq!(grouping_of_text("3;0"), (vec![3], true));
    assert_eq!(grouping_of_text("3;2;0"), (vec![3, 2], true));
    assert_eq!(grouping_of_text("3"), (vec![3], false));
}
