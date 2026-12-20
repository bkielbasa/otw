//! CompareString, lstrcmp, LCMapString's sort keys, CompareStringOrdinal and FindNLSString as programs call them (#700).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{call32, Sparse};
use crate::win32::{ApiContext, GuestMemory};

const A: u64 = 0x1000;
const B: u64 = 0x2000;
const OUT: u64 = 0x3000;

/// A 32- or 64-bit process with `a` and `b` written at A and B (UTF-16
/// with a NUL, and in ANSI 0x100 after).
fn process(x64: bool, a: &str, b: &str) -> (ApiContext, Sparse) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let mut m = Sparse::new(if x64 { 8 } else { 4 });
    for (at, text) in [(A, a), (B, b)] {
        let wide: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        m.write_bytes(at as u32, &wide).unwrap();
        let narrow: Vec<u8> = text.chars().map(|c| c as u32 as u8).chain([0]).collect();
        m.write_bytes(at as u32 + 0x800, &narrow).unwrap();
    }
    (ctx, m)
}

fn call(x64: bool, ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
    if x64 {
        let call = crate::kernel::syscall::Args::new(args.to_vec(), true);
        let outcome = crate::win32::x64::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &call, 0).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(outcome.value as u64)
    } else {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        call32(ctx, m, "KERNEL32.dll", name, &narrow)
    }
}

fn compare_w(x64: bool, flags: u64, a: &str, b: &str) -> u64 {
    let (ctx, mut m) = process(x64, a, b);
    call(x64, &ctx, &mut m, "CompareStringW", &[0x400, flags, A, u32::MAX as u64, B, u32::MAX as u64])
}

const NEG: u64 = u32::MAX as u64;

#[test]
fn compare_string_w_and_ex_in_windows_order() {
    for x64 in [false, true] {
        assert_eq!(compare_w(x64, 0, "a", "B"), 1, "x64 {x64}");
        assert_eq!(compare_w(x64, 0, "AAA", "aaa"), 3);
        assert_eq!(compare_w(x64, 1, "\u{C9}clair", "zebra"), 1, "NORM_IGNORECASE: É with E");
        assert_eq!(compare_w(x64, 0, "co-op", "coop"), 3);
        assert_eq!(compare_w(x64, 0x1000, "co-op", "coop"), 1, "SORT_STRINGSORT");
        assert_eq!(compare_w(x64, 8, "file2", "file10"), 1, "SORT_DIGITSASNUMBERS");
        assert_eq!(compare_w(x64, 2, "r\u{E9}sum\u{E9}", "resume"), 2, "NORM_IGNORENONSPACE");
        assert_eq!(compare_w(x64, 4, "a-b c", "abc"), 2, "NORM_IGNORESYMBOLS");
        assert_eq!(compare_w(x64, 0x2_0000, "cat", "\u{FF43}\u{FF41}\u{FF54}"), 2, "NORM_IGNOREWIDTH");
        assert_eq!(compare_w(x64, 0x1_0000, "\u{30d5}", "\u{3075}"), 2, "NORM_IGNOREKANATYPE");
        assert_eq!(compare_w(x64, 0x10, "i", "I"), 2, "LINGUISTIC_IGNORECASE");
        assert_eq!(compare_w(x64, 0x20, "\u{E1}", "a"), 2, "LINGUISTIC_IGNOREDIACRITIC");
        assert_eq!(compare_w(x64, 0x800_0000, "NULL", "NULL"), 2, "NORM_LINGUISTIC_CASING");
        // Counted, with NULs that count for nothing.
        let (ctx, mut m) = process(x64, "a\0x", "a");
        m.write_bytes(A as u32, &[b'a', 0, 0, 0, b'x', 0]).unwrap();
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, 0, A, 3, B, 1]), 3);
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, 0, A, 2, B, 1]), 2);
        // CompareStringEx: a locale name.
        let (ctx, mut m) = process(x64, "a", "B");
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringEx", &[0, 0, A, NEG, B, NEG, 0, 0, 0]), 1);
    }
}

#[test]
fn flags_it_does_not_take_and_null_strings_fail() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(x64, "a", "b");
        ctx.shared.borrow_mut().last_error = 0xdead;
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, 0x100, A, NEG, B, NEG]), 0, "LCMAP_LOWERCASE");
        assert_eq!(ctx.shared.borrow().last_error, 1004);
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, 0, 0, NEG, B, NEG]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 87);
        ctx.shared.borrow_mut().last_error = 0xdead;
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, 8, A, NEG, A, NEG]), 2, "SORT_DIGITSASNUMBERS");
        assert_eq!(ctx.shared.borrow().last_error, 0xdead, "kept");
        // CompareStringA: no SORT_DIGITSASNUMBERS.
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringA", &[0x400, 8, A + 0x800, NEG, A + 0x800, NEG]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 1004);
    }
}

#[test]
fn compare_string_a_and_lstrcmp() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(x64, "a", "B");
        let (a, b) = (A + 0x800, B + 0x800);
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringA", &[0x400, 0, a, NEG, b, NEG]), 1);
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringA", &[0x400, 0x4000_0000, a, NEG, b, NEG]), 1, "LOCALE_USE_CP_ACP");
        assert_eq!(call(x64, &ctx, &mut m, "lstrcmpW", &[A, B]) as u32 as i32, -1);
        assert_eq!(call(x64, &ctx, &mut m, "lstrcmpW", &[B, A]) as u32, 1);
        assert_eq!(call(x64, &ctx, &mut m, "lstrcmpA", &[a, b]) as u32 as i32, -1);
        assert_eq!(call(x64, &ctx, &mut m, "lstrcmpiW", &[A, A]) as u32, 0);
        assert_eq!(call(x64, &ctx, &mut m, "lstrcmpW", &[0, 0]) as u32, 0, "NULL and NULL");
        assert_eq!(call(x64, &ctx, &mut m, "lstrcmpW", &[A, 0]) as u32, 1);
        assert_eq!(call(x64, &ctx, &mut m, "lstrcmpA", &[0, a]) as u32 as i32, -1);
        let (ctx, mut m) = process(x64, "#", ".");
        assert_eq!(call(x64, &ctx, &mut m, "lstrcmpiA", &[A + 0x800, B + 0x800]) as u32 as i32, -1, "# before .");
        let (ctx, mut m) = process(x64, "_", "a");
        assert_eq!(call(x64, &ctx, &mut m, "lstrcmpiA", &[A + 0x800, B + 0x800]) as u32 as i32, -1, "symbols before letters");
        assert_eq!(call(x64, &ctx, &mut m, "lstrcmpiW", &[A, B]) as u32 as i32, -1);
        let (ctx, mut m) = process(x64, "\u{C9}clair", "zebra");
        assert_eq!(call(x64, &ctx, &mut m, "lstrcmpiW", &[A, B]) as u32 as i32, -1);
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringA", &[0x400, 1, A + 0x800, NEG, B + 0x800, NEG]), 1, "É in ANSI");
    }
}

#[test]
fn compare_string_ordinal_stays_code_units() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(x64, "a", "B");
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, NEG, B, NEG, 0]), 3, "a after B");
        let (ctx, mut m) = process(x64, "_", "a");
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, NEG, B, NEG, 1]), 3, "_ after A");
        let (ctx, mut m) = process(x64, "test", "TeSt");
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, NEG, B, NEG, 1]), 2);
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, NEG, B, NEG, 0]), 3);
        let (ctx, mut m) = process(x64, "co-op", "coop");
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[B, NEG, A, NEG, 0]), 3, "coop after co-op");
        let (ctx, mut m) = process(x64, "\u{DF}", "SS");
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, NEG, B, NEG, 1]), 3, "ß stays itself");
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringOrdinal", &[0, 0, B, NEG, 0]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 87);
    }
}

#[test]
fn sort_keys_as_lcmapstring_gives_them() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(x64, "abc", "ABC");
        let need = call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x400, A, NEG, OUT, 0]);
        assert_eq!(need, 14, "three letters, the levels' ends and the 0");
        assert_eq!(call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x400, A, NEG, OUT, 64]), need);
        assert_eq!(m.read_bytes(OUT as u32, need as usize).unwrap(), crate::win32::collate::nls::sort_key(&[0x61, 0x62, 0x63], 0).bytes());
        assert_eq!(call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x400, A, NEG, OUT, 2]), 0, "too small");
        assert_eq!(ctx.shared.borrow().last_error, 122);
        // NORM_IGNORECASE: "ABC"'s key is "abc"'s.
        let lower = call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x401, A, NEG, OUT, 64]);
        let key = m.read_bytes(OUT as u32, lower as usize).unwrap();
        assert_eq!(call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x401, B, NEG, OUT, 64]), lower);
        assert_eq!(m.read_bytes(OUT as u32, lower as usize).unwrap(), key);
        // The ANSI one and LCMapStringEx give the same bytes.
        assert_eq!(call(x64, &ctx, &mut m, "LCMapStringA", &[0x400, 0x400, A + 0x800, NEG, OUT, 64]), need);
        assert_eq!(call(x64, &ctx, &mut m, "LCMapStringEx", &[0, 0x400, A, NEG, OUT, 64, 0, 0, 0]), need);
    }
}

#[test]
fn find_nls_string_finds_linguistically() {
    for x64 in [false, true] {
        let (ctx, mut m) = process(x64, "x-oss-security", "-oss");
        let at = call(x64, &ctx, &mut m, "FindNLSStringEx", &[0, 0x40_0000, A, NEG, B, NEG, OUT, 0, 0, 0]);
        assert_eq!(at, 1);
        assert_eq!(m.read_u32(OUT as u32), Some(4));
        let (ctx, mut m) = process(x64, "\u{1e69}ource", "s\u{323}\u{307}ource");
        assert_eq!(call(x64, &ctx, &mut m, "FindNLSStringEx", &[0, 0x40_0000, A, NEG, B, NEG, OUT, 0, 0, 0]), 0);
        assert_eq!(m.read_u32(OUT as u32), Some(6), "the length in the source");
        let (ctx, mut m) = process(x64, "Hello World", "world");
        assert_eq!(call(x64, &ctx, &mut m, "FindNLSString", &[0x400, 0x40_0001, A, NEG, B, NEG, OUT]), 6);
        assert_eq!(call(x64, &ctx, &mut m, "FindNLSString", &[0x400, 0x40_0000, A, NEG, B, NEG, OUT]) as u32, u32::MAX);
        assert_eq!(call(x64, &ctx, &mut m, "FindNLSStringEx", &[0, 0x40_0000, 0, NEG, B, NEG, OUT, 0, 0, 0]) as u32, u32::MAX);
        assert_eq!(ctx.shared.borrow().last_error, 87);
    }
}

// COLLATE.EXE's tables (collate.c until #1048), which it checks on
// Windows too: Wine's tests of these functions that pass on Windows
// (dlls/kernel32/tests/locale.c), Microsoft's examples of the flags
// and #700's. 368 checks a program; all of them are below, asked as
// a 32- and a 64-bit program asks.
use crate::win32::collate::nls::{
    FIND_ENDSWITH, FIND_FROMEND, FIND_FROMSTART, FIND_STARTSWITH, LINGUISTIC_IGNORECASE, LINGUISTIC_IGNOREDIACRITIC, NORM_IGNORECASE,
    NORM_IGNOREKANATYPE, NORM_IGNORENONSPACE, NORM_IGNORESYMBOLS, NORM_IGNOREWIDTH, NORM_LINGUISTIC_CASING, SORT_DIGITSASNUMBERS, SORT_STRINGSORT,
};
const LESS: u64 = 1;
const EQUAL: u64 = 2;
const GREATER: u64 = 3;
/// flags, a, its length (-1: to its NUL), b, its length, CSTR_*.
const PAIRS: &[(u32, &str, i32, &str, i32, u64)] = &[
    (0, "EndDialog", -1, "_Property", -1, GREATER),
    (0, "osp_vba.sreg0070", -1, "_IEWWBrowserComp", -1, GREATER),
    (0, "r", -1, "\\", -1, GREATER),
    (0, "osp_vba.sreg0031", -1, "OriginalDatabase", -1, GREATER),
    (0, "AAA", -1, "aaa", -1, GREATER),
    (0, "AAA", -1, "aab", -1, LESS),
    (0, "AAA", -1, "Aab", -1, LESS),
    (0, ".AAA", -1, "Aab", -1, LESS),
    (0, ".AAA", -1, "A.ab", -1, LESS),
    (0, "aa", -1, "AB", -1, LESS),
    (0, "aa", -1, "Aab", -1, LESS),
    (0, "aB", -1, "Aab", -1, GREATER),
    (0, "Ba", -1, "bab", -1, LESS),
    (0, "{100}{83}{71}{71}{71}", -1, "Global_DataAccess_JRO", -1, LESS),
    (0, "a", -1, "{", -1, GREATER),
    (0, "A", -1, "{", -1, GREATER),
    (0, "3.5", 0, "4.0", -1, LESS),
    (0, "3.5", -1, "4.0", -1, LESS),
    (0, "3.520.4403.2", -1, "4.0.2927.10", -1, LESS),
    // Hyphens and apostrophes: word sort leaves them to the end
    (0, "-o", -1, "/m", -1, GREATER),
    (0, "/m", -1, "-o", -1, LESS),
    (SORT_STRINGSORT, "-o", -1, "/m", -1, LESS),
    (SORT_STRINGSORT, "/m", -1, "-o", -1, GREATER),
    (0, "'o", -1, "/m", -1, GREATER),
    (SORT_STRINGSORT, "'o", -1, "/m", -1, LESS),
    (0, "'o", -1, "-o", -1, LESS),
    (SORT_STRINGSORT, "'o", -1, "-o", -1, LESS),
    (0, "'", -1, "-", -1, LESS),
    (0, "`o", -1, "/m", -1, GREATER),
    (SORT_STRINGSORT, "`o", -1, "/m", -1, GREATER),
    (0, "`o", -1, "-m", -1, LESS),
    (SORT_STRINGSORT, "`o", -1, "-m", -1, GREATER),
    (0, "co-op", -1, "coop", -1, GREATER),
    (0, "co-op", -1, "cop", -1, LESS),
    (SORT_STRINGSORT, "co-op", -1, "coop", -1, LESS),
    (0, "don't", -1, "dont", -1, GREATER),
    // Counted strings and NULs (nothing to sorting)
    (0, "aLuZkUtZ", 8, "aLuZkUtZ", 9, EQUAL),
    (0, "aLuZkUtZ", 7, "aLuZkUtZ\0A", 10, LESS),
    (0, "a-", 3, "a\0", 3, GREATER),
    (0, "a'", 3, "a\0", 3, GREATER),
    (SORT_STRINGSORT, "a-", 3, "a\0", 3, GREATER),
    (NORM_IGNORESYMBOLS, "a.", 3, "a\0", 3, EQUAL),
    (NORM_IGNORESYMBOLS, "a ", 3, "a\0", 3, EQUAL),
    (0, "a", 1, "a\0\0", 4, EQUAL),
    (0, "a\0\0", 4, "a", 2, EQUAL),
    (0, "a", 1, "a\0x", 4, LESS),
    (0, "a\0x", 4, "a", 1, GREATER),
    (0, "ABC\0\u{EE}", 3, "ABC\0\u{FF}", 3, EQUAL),
    (0, "ABC\0\u{EE}", 5, "ABC\0\u{FF}", 3, GREATER),
    (0, "ABC\0\u{EE}", 5, "ABC\0\u{FF}", 5, LESS),
    // Accents beside their letters, composed or not
    (0, "ABC\0\u{EE}", 4, "\u{C1}BC", 4, LESS),
    (0, "ABC\0\u{EE}", 4, "A\u{301}BC", 5, LESS),
    (0, "\u{C1}BC", 4, "A\u{301}BC", 5, EQUAL),
    (NORM_IGNORENONSPACE, "ABC\0\u{EE}", 3, "\u{C1}BC", 4, EQUAL),
    (NORM_IGNORENONSPACE, "ABC\0\u{EE}", 4, "A\u{301}BC", 5, EQUAL),
    (0, "ABC\0\u{EE}", 4, "A\0BC", 4, EQUAL),
    (0, "A\0BC", 4, "\u{C1}BC", 4, LESS),
    (0, "\u{C9}clair", -1, "zebra", -1, LESS),
    (NORM_IGNORECASE, "\u{C9}clair", -1, "zebra", -1, LESS),
    (0, "resume", -1, "r\u{E9}sum\u{E9}", -1, LESS),
    (0, "a b", -1, "\u{103} a", -1, GREATER),
    (0, "a \u{103}", -1, "A a", -1, GREATER),
    (0, "c", -1, "\u{109}", -1, LESS),
    (0, "\u{C6}", -1, "AE", -1, EQUAL),
    (LINGUISTIC_IGNOREDIACRITIC, "r\u{E9}sum\u{E9}", -1, "resume", -1, EQUAL),
    (NORM_IGNORENONSPACE, "r\u{E9}sum\u{E9}", -1, "resume", -1, EQUAL),
    // Case: small letters first, only where nothing else differs
    (0, "a", -1, "A", -1, LESS),
    (0, "z", -1, "Z", -1, LESS),
    (0, "a", -1, "B", -1, LESS),
    (NORM_IGNORECASE, "Salut", -1, "SaLuT", -1, EQUAL),
    (NORM_IGNORECASE, "Salut", -1, "Salute", -1, LESS),
    (NORM_IGNORECASE, "Salut", -1, "hola", -1, GREATER),
    (NORM_IGNORECASE, "haha", -1, "hoho", 0, GREATER),
    (NORM_IGNORECASE, "#", -1, ".", -1, LESS),
    (NORM_IGNORECASE, "_", -1, ".", -1, GREATER),
    (LINGUISTIC_IGNORECASE, "i", -1, "I", -1, EQUAL),
    (NORM_IGNORECASE, "i", -1, "\u{130}", -1, LESS),
    (NORM_IGNORECASE, "\u{130}", -1, "\u{131}", -1, GREATER),
    (NORM_LINGUISTIC_CASING, "NULL", -1, "NULL", -1, EQUAL),
    // Width and kana
    (0, "R", -1, "\u{FF32}", -1, LESS),
    (NORM_IGNOREWIDTH, "cat", -1, "\u{FF43}\u{FF41}\u{FF54}", -1, EQUAL),
    (0, "\u{30D5}", -1, "\u{3075}", -1, LESS),
    (NORM_IGNOREKANATYPE, "\u{30D5}", -1, "\u{3075}", -1, EQUAL),
    (0, "\u{30BF}", -1, "\u{FF80}", -1, GREATER),
    (NORM_IGNOREWIDTH, "\u{30BF}", -1, "\u{FF80}", -1, EQUAL),
    (0, "\u{31FB}", -1, "\u{30E9}", -1, LESS),
    (NORM_IGNORENONSPACE, "\u{31FB}", -1, "\u{30E9}", -1, EQUAL),
    (0, "\u{30D3}", -1, "\u{30D4}", -1, LESS),
    (0, "\u{305A} a", -1, "\u{30BA} A", -1, LESS),
    (0, "\u{30B1}\u{30F6}", -1, "\u{FF79}\u{30B1}", -1, LESS),
    (0, "\u{30A6}\u{30A8}", -1, "\u{FF73}\u{3048}", -1, LESS),
    // Symbols and digits
    (NORM_IGNORESYMBOLS, "a-b c.d", -1, "abcd", -1, EQUAL),
    (0, "1230", -1, "321", -1, LESS),
    (SORT_DIGITSASNUMBERS, "1230", -1, "321", -1, GREATER),
    (SORT_DIGITSASNUMBERS, "file2", -1, "file10", -1, LESS),
    (0, "file2", -1, "file10", -1, GREATER),
    (0, "Stra\u{DF}e", -1, "Strasse", -1, EQUAL),
];
const FINDS: &[(u32, &str, &str, i32, i32)] = &[
    (FIND_FROMSTART, "SimpleSimple", "Simple", 0, 6),
    (FIND_FROMEND, "SimpleSimple", "Simp", 6, 4),
    (FIND_STARTSWITH, "SimpleSimple", "Simp", 0, 4),
    (FIND_ENDSWITH, "SimpleSimple", "Simple", 6, 6),
    (FIND_ENDSWITH, "SimpleSimple", "Simp", -1, -2),
    (FIND_FROMSTART, "\u{1E69}ource", "s\u{323}\u{307}ource", 0, 6),
    (FIND_FROMSTART, "abq\u{307}\u{323}uote\n", "q\u{323}\u{307}uote", 2, 7),
    (FIND_STARTSWITH, "--Option", "--", 0, 2),
    (FIND_ENDSWITH, "Option--", "--", 6, 2),
    (FIND_FROMSTART, "----", "--", 0, 2),
    (FIND_FROMEND, "----", "--", 2, 2),
    (FIND_FROMSTART, "opt1--opt2--opt3", "--", 4, 2),
    (FIND_FROMEND, "opt1--opt2--opt3", "--", 10, 2),
    (FIND_FROMSTART, "x-oss-security", "x-oss-", 0, 6),
    (FIND_FROMSTART, "x-oss-security", "-oss", 1, 4),
    (FIND_FROMSTART, "x-oss-security", "-oss--", -1, -2),
    (FIND_FROMEND, "x-oss-oss2", "-oss", 5, 4),
    (FIND_FROMSTART | NORM_IGNORECASE, "Hello World", "WORLD", 6, 5),
    (FIND_FROMSTART | NORM_IGNORENONSPACE, "caf\u{E9} noir", "cafe", 0, 4),
];
/// A length as the program passes it.
fn len(n: i32) -> u64 {
    n as u32 as u64
}

/// How the LCMAP_SORTKEY keys of the texts at A and B order, as
/// CSTR_*: the guest's key_order.
fn key_order(x64: bool, ctx: &ApiContext, m: &mut Sparse, flags: u32) -> u64 {
    let key = |m: &mut Sparse, at: u64| {
        let size = call(x64, ctx, m, "LCMapStringEx", &[0, (0x400 | flags) as u64, at, NEG, OUT, 512, 0, 0, 0]);
        m.read_bytes(OUT as u32, size as usize).unwrap()
    };
    let (a, b) = (key(m, A), key(m, B));
    match a.cmp(&b) {
        core::cmp::Ordering::Less => LESS,
        core::cmp::Ordering::Equal => EQUAL,
        core::cmp::Ordering::Greater => GREATER,
    }
}

#[test]
fn collate_guest_pairs_compare_as_on_windows() {
    for x64 in [false, true] {
        for &(flags, a, alen, b, blen, expected) in PAIRS {
            let (ctx, mut m) = process(x64, a, b);
            let what = format!("x64 {x64}: {flags:#x} {a:?} {alen} {b:?} {blen}");
            ctx.shared.borrow_mut().last_error = 0xdead_beef;
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringW", &[0x400, flags as u64, A, len(alen), B, len(blen)]), expected, "CompareStringW {what}");
            assert_eq!(call(x64, &ctx, &mut m, "CompareStringEx", &[0, flags as u64, A, len(alen), B, len(blen), 0, 0, 0]), expected, "CompareStringEx {what}");
            if alen == -1 && blen == -1 {
                assert_eq!(key_order(x64, &ctx, &mut m, flags), expected, "sort keys {what}");
            }
        }
        // A locale's name: the invariant one (L"") and en-US.
        let (ctx, mut m) = process(x64, "a", "B");
        m.write_bytes(0x4000, &[0, 0]).unwrap();
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringEx", &[0x4000, 0, A, NEG, B, NEG, 0, 0, 0]), LESS, "invariant");
        let name: Vec<u8> = "en-US\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        m.write_bytes(0x4000, &name).unwrap();
        assert_eq!(call(x64, &ctx, &mut m, "CompareStringEx", &[0x4000, 0, A, NEG, B, NEG, 0, 0, 0]), LESS, "en-US");
        // The keys with NORM_IGNORECASE.
        let (ctx, mut m) = process(x64, "\u{E9}clair", "zebra");
        assert_eq!(key_order(x64, &ctx, &mut m, NORM_IGNORECASE), LESS);
        let (ctx, mut m) = process(x64, "ABC", "abc");
        assert_eq!(key_order(x64, &ctx, &mut m, NORM_IGNORECASE), EQUAL);
        // LCMapStringW(LCMAP_SORTKEY): the size asked for is the size
        // given, the key ends with a 0.
        let need = call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x400, B, NEG, 0, 0]);
        assert_eq!(call(x64, &ctx, &mut m, "LCMapStringW", &[0x400, 0x400, B, NEG, OUT, 64]), need);
        assert!(need > 0 && m.read_bytes(OUT as u32 + need as u32 - 1, 1).unwrap() == [0]);
    }
}

#[test]
fn collate_guest_ansi_ordinal_and_lstrcmp_checks() {
    for x64 in [false, true] {
        let ansi = |flags: u64, a: &str, alen: i32, b: &str, blen: i32| {
            let (ctx, mut m) = process(x64, a, b);
            call(x64, &ctx, &mut m, "CompareStringA", &[0x800, flags, A + 0x800, len(alen), B + 0x800, len(blen)])
        };
        assert_eq!(ansi(0, "a", -1, "B", -1), LESS);
        assert_eq!(ansi(0, "-o", -1, "/m", -1), GREATER);
        assert_eq!(ansi(0, "a", 1, "a\0x", 4), LESS);
        assert_eq!(ansi(0, "ABC\0\u{EE}", 5, "ABC\0\u{FF}", 5), LESS);
        assert_eq!(ansi(0x4000_0000, "NULL", -1, "NULL", -1), EQUAL, "LOCALE_USE_CP_ACP");
        assert_eq!(ansi(1, "\u{C9}clair", -1, "zebra", -1), LESS);

        let lstr = |name: &str, a: Option<&str>, b: Option<&str>| {
            let (ctx, mut m) = process(x64, a.unwrap_or(""), b.unwrap_or(""));
            let narrow = if name.ends_with('A') { 0x800 } else { 0 };
            let at = |text: Option<&str>, at: u64| if text.is_some() { at + narrow } else { 0 };
            call(x64, &ctx, &mut m, name, &[at(a, A), at(b, B)]) as u32 as i32
        };
        for (name, a, b, expected) in [
            ("lstrcmpW", Some("a"), Some("B"), -1),
            ("lstrcmpW", Some("B"), Some("a"), 1),
            ("lstrcmpW", Some("a"), Some("A"), -1),
            ("lstrcmpW", Some("abc"), Some("abc"), 0),
            ("lstrcmpW", Some("co-op"), Some("coop"), 1),
            ("lstrcmpiW", Some("a"), Some("A"), 0),
            ("lstrcmpiW", Some("a"), Some("B"), -1),
            ("lstrcmpiW", Some("_"), Some("a"), -1),
            ("lstrcmpiW", Some("\u{C9}clair"), Some("zebra"), -1),
            ("lstrcmpW", None, None, 0),
            ("lstrcmpW", Some(""), None, 1),
            ("lstrcmpW", None, Some(""), -1),
            ("lstrcmpA", Some("a"), Some("B"), -1),
            ("lstrcmpA", Some(""), Some(""), 0),
            ("lstrcmpA", Some(""), None, 1),
            ("lstrcmpA", None, Some(""), -1),
            ("lstrcmpiA", Some("#"), Some("."), -1),
            ("lstrcmpiA", Some("a"), Some("B"), -1),
            ("lstrcmpiA", Some("_"), Some("a"), -1),
        ] {
            assert_eq!(lstr(name, a, b), expected, "x64 {x64}: {name}({a:?}, {b:?})");
        }

        let ordinal = |a: &str, alen: i32, b: &str, blen: i32, ignore_case: u64| {
            let (ctx, mut m) = process(x64, a, b);
            call(x64, &ctx, &mut m, "CompareStringOrdinal", &[A, len(alen), B, len(blen), ignore_case])
        };
        assert_eq!(ordinal("test", -1, "TeSt", -1, 0), GREATER);
        assert_eq!(ordinal("test", -1, "TeSt", -1, 1), EQUAL);
        assert_eq!(ordinal("test", 3, "TeSt", -1, 1), LESS);
        assert_eq!(ordinal("a\0a", 3, "a\0b", 3, 0), LESS);
        assert_eq!(ordinal("bill's", -1, "bills", -1, 0), LESS);
        assert_eq!(ordinal("coop", -1, "co-op", -1, 0), GREATER);
        assert_eq!(ordinal("a", -1, "B", -1, 0), GREATER);
        assert_eq!(ordinal("_", -1, "a", -1, 1), GREATER);
        assert_eq!(ordinal("\u{102}", -1, "\u{201}", -1, 1), LESS);
    }
}

/// strings_sorted of Wine's test_sorting: lstrcmpA, CompareStringA and
/// the sort keys all give it.
#[test]
fn collate_guest_strings_sort_the_same_three_ways() {
    const STRINGS: [&str; 28] =
        ["C", "\"", "9", "'", "}", "-", "7", "+", "`", "1", "a", "5", "\\", "8", "B", "3", "_", "6", "{", "2", "c", "4", "!", "0", "A", ":", "b", "."];
    const SORTED: [&str; 28] =
        ["'", "-", "!", "\"", ".", ":", "\\", "_", "`", "{", "}", "+", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "A", "b", "B", "c", "C"];
    for x64 in [false, true] {
        for how in ["lstrcmpA", "CompareStringA", "sort keys"] {
            let mut strings = STRINGS;
            strings.sort_by(|a, b| {
                let (ctx, mut m) = process(x64, a, b);
                let (a, b) = (A + 0x800, B + 0x800);
                let order = match how {
                    "lstrcmpA" => call(x64, &ctx, &mut m, "lstrcmpA", &[a, b]) as u32 as i32,
                    "CompareStringA" => call(x64, &ctx, &mut m, "CompareStringA", &[0, 0, a, NEG, b, NEG]) as i32 - 2,
                    _ => {
                        let key = |m: &mut Sparse, at: u64| {
                            let size = call(x64, &ctx, m, "LCMapStringA", &[0, 0x400, at, NEG, OUT, 256]);
                            m.read_bytes(OUT as u32, size as usize).unwrap()
                        };
                        let (ka, kb) = (key(&mut m, a), key(&mut m, b));
                        ka.cmp(&kb) as i32
                    }
                };
                order.cmp(&0)
            });
            assert_eq!(strings, SORTED, "x64 {x64}: sorted by {how}");
        }
    }
}

#[test]
fn collate_guest_finds() {
    for x64 in [false, true] {
        for (i, &(flags, source, value, expected, found)) in FINDS.iter().enumerate() {
            let (ctx, mut m) = process(x64, source, value);
            // The length is untouched where nothing is found.
            m.write_u32(OUT as u32, -2i32 as u32).unwrap();
            let at = call(x64, &ctx, &mut m, "FindNLSStringEx", &[0, flags as u64, A, NEG, B, NEG, OUT, 0, 0, 0]);
            assert_eq!(at as u32 as i32, expected, "x64 {x64}: find {i}");
            assert_eq!(m.read_u32(OUT as u32).unwrap() as i32, found, "x64 {x64}: find {i}'s length");
        }
        let (ctx, mut m) = process(x64, "Hello World", "world");
        assert_eq!(call(x64, &ctx, &mut m, "FindNLSString", &[0x400, (FIND_FROMSTART | NORM_IGNORECASE) as u64, A, NEG, B, NEG, OUT]), 6);
        assert_eq!(m.read_u32(OUT as u32), Some(5));
    }
}

/// The C runtime in the "C" locale: code units.
#[test]
fn collate_guest_c_runtime_collation_is_code_units() {
    let crt = |name: &str, a: &str, b: &str| {
        let (ctx, mut m) = process(true, a, b);
        let narrow = if name.contains("str") { 0x800 } else { 0 };
        let outcome = crate::win32::ucrt::call(&ctx, &mut m, name, &[A + narrow, B + narrow]).unwrap_or_else(|| panic!("{name}"));
        outcome.wide.unwrap_or(outcome.value as u64) as u32 as i32
    };
    assert!(crt("wcscoll", "a", "B") > 0);
    assert!(crt("strcoll", "a", "B") > 0);
    assert!(crt("_wcsicoll", "a", "B") < 0);
    assert!(crt("_stricoll", "_", "a") < 0);
    assert_eq!(crt("_wcsicoll", "ABC", "abc"), 0);
}
