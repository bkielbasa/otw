//! SHLWAPI's string functions against Windows' answers to `api1941.c`
//! (testdata/api1941-windows.txt), as a 32-bit and a 64-bit program call
//! them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, field, fill, lines, ordinal_count, put, quoted, shown, unshown, Sparse};
use crate::win32::GuestMemory;

const SHLWAPI: &str = "SHLWAPI.dll";
const BUF: u32 = 0x2000;
const FMT: u32 = 0x1000;
const ARG: u32 = 0x1100;
const VA: u32 = 0x1200;
const A: u32 = 0x3000;
const B: u32 = 0x3100;

fn error(ctx: &crate::win32::ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

#[test]
fn bounded_printf_cuts_to_the_buffer_and_says_minus_one() {
    let mut checked = 0;
    for (ctx, mut m) in both() {
        for line in lines("wvnsprintf").into_iter().chain(lines("wnsprintf")) {
            let name = line.split(' ').next().unwrap();
            let wide = name.ends_with('W');
            let size: u32 = field(line, "cch").parse().unwrap();
            put(&mut m, FMT, "%s-%d", wide);
            put(&mut m, ARG, "hello", wide);
            let shown_count = quoted(line, "out").replace("\\u0000", "0").len();
            fill(&mut m, BUF, shown_count, wide);
            let ret = if name.starts_with("wv") {
                let _ = m.write_ptr(VA, u64::from(ARG));
                let _ = m.write_ptr(VA + m.ptr_size(), 42);
                api(&ctx, &mut m, SHLWAPI, name, &[BUF, size, FMT, VA])
            } else {
                let mut args = vec![BUF, size, FMT, ARG, 42];
                args.resize(19, 0);
                api(&ctx, &mut m, SHLWAPI, name, &args)
            };
            assert_eq!(ret as i32, field(line, "ret").parse::<i32>().unwrap(), "{line}");
            assert_eq!(shown(&mut m, BUF, shown_count, wide), quoted(line, "out"), "{line}");
            checked += 1;
        }
    }
    assert_eq!(checked, 2 * 18);
}

#[test]
fn conversions_cut_as_windows_cuts_them() {
    let mut checked = 0;
    for (ctx, mut m) in both() {
        for line in ["SHAnsiToUnicode", "SHUnicodeToAnsi", "SHAnsiToAnsi", "SHUnicodeToUnicode"].iter().flat_map(|p| lines(p)) {
            let name = line.split(' ').next().unwrap();
            let (wide_in, wide_out) = (name.starts_with("SHUnicode"), name.ends_with("Unicode"));
            let size: u32 = field(line, "cch").parse().unwrap();
            put(&mut m, A, "hello", wide_in);
            fill(&mut m, BUF, 8, wide_out);
            ctx.shared.borrow_mut().last_error = 0xDEAD;
            let ret = api(&ctx, &mut m, SHLWAPI, name, &[A, BUF, size]);
            assert_eq!(ret.to_string(), field(line, "ret"), "{line}");
            assert_eq!(error(&ctx).to_string(), field(line, "err"), "{line}");
            assert_eq!(shown(&mut m, BUF, 8, wide_out), quoted(line, "out"), "{line}");
            checked += 1;
        }
    }
    assert_eq!(checked, 2 * 24);
    // Their ordinals, which programs import them by.
    for (ordinal, count) in [(215, 3), (217, 3), (345, 3), (346, 3), (29, 1), (156, 2), (593, 2)] {
        assert_eq!(ordinal_count("SHLWAPI.dll", ordinal), Some(count), "#{ordinal}");
    }
}

/// The two texts of a `cmp` line.
fn pair(line: &str) -> (String, String) {
    let parts: Vec<&str> = line.split('"').collect();
    (unshown(parts[1]), unshown(parts[3]))
}

#[test]
fn ordinal_comparisons_give_the_difference_and_chrcmpi_the_sign() {
    for (ctx, mut m) in both() {
        for line in lines("cmp ") {
            let (a, b) = pair(line);
            for (key, name, wide, n) in [
                ("StrCmpCW", "StrCmpCW", true, None),
                ("StrCmpICW", "StrCmpICW", true, None),
                ("StrCmpNCW2", "StrCmpNCW", true, Some(2)),
                ("StrCmpNICW2", "StrCmpNICW", true, Some(2)),
                ("StrCmpCA", "StrCmpCA", false, None),
                ("StrCmpICA", "StrCmpICA", false, None),
            ] {
                put(&mut m, A, &a, wide);
                put(&mut m, B, &b, wide);
                let args: Vec<u32> = [A, B].into_iter().chain(n).collect();
                let ret = api(&ctx, &mut m, SHLWAPI, name, &args) as i32;
                assert_eq!(ret.to_string(), field(line, key), "{key}: {line}");
            }
            let first = |s: &str| s.chars().next().map_or(0, |c| c as u32);
            let cp = |s: &str| super::super::testing::ansi(s).first().copied().map_or(0, u32::from);
            assert_eq!((api(&ctx, &mut m, SHLWAPI, "ChrCmpIW", &[first(&a), first(&b)]) as i32).to_string(), field(line, "ChrCmpIW"), "{line}");
            assert_eq!((api(&ctx, &mut m, SHLWAPI, "ChrCmpIA", &[cp(&a), cp(&b)]) as i32).to_string(), field(line, "ChrCmpIA"), "{line}");
        }
    }
}

#[test]
fn str_is_intl_equal_says_whether_the_first_characters_are_equal() {
    // #2764 (WinMerge). The A one over the same texts, which are all in
    // the code page.
    let mut checked = 0;
    for (ctx, mut m) in both() {
        for line in lines("cmp ") {
            let (a, b) = pair(line);
            for (name, wide) in [("StrIsIntlEqualW", true), ("StrIsIntlEqualA", false)] {
                put(&mut m, A, &a, wide);
                put(&mut m, B, &b, wide);
                for case_sensitive in [1, 0] {
                    let ret = api(&ctx, &mut m, SHLWAPI, name, &[case_sensitive, A, B, 2]);
                    let key = format!("StrIsIntlEqualW{case_sensitive}");
                    assert_eq!(ret.to_string(), field(line, &key), "{name}: {line}");
                    checked += 1;
                }
            }
        }
    }
    assert_eq!(checked, 2 * 9 * 4);
}

#[test]
fn is_char_space_is_windows_set() {
    for (ctx, mut m) in both() {
        for line in lines("IsCharSpaceW ") {
            let parts: Vec<&str> = line.split(' ').collect();
            let unit = u32::from_str_radix(parts[1], 16).unwrap();
            assert_eq!(api(&ctx, &mut m, SHLWAPI, "IsCharSpaceW", &[unit]).to_string(), parts[3], "{line}");
        }
        let spaces: Vec<u32> = lines("IsCharSpaceA ").iter().map(|l| u32::from_str_radix(l.split(' ').nth(1).unwrap(), 16).unwrap()).collect();
        for byte in 0..256 {
            assert_eq!(api(&ctx, &mut m, SHLWAPI, "IsCharSpaceA", &[byte]) == 1, spaces.contains(&byte), "{byte:02X}");
        }
    }
}

#[test]
fn appending_and_copying_take_the_counts_as_windows_does() {
    let mut checked = 0;
    for (ctx, mut m) in both() {
        for line in ["StrNCat", "StrCatBuff", "StrCpyNW"].iter().flat_map(|p| lines(p)) {
            let name = line.split(' ').next().unwrap();
            let wide = name.ends_with('W');
            let count: u32 = field(line, "cch").parse().unwrap();
            let shown_count = if name == "StrCpyNW" { 6 } else { 8 };
            fill(&mut m, BUF, shown_count, wide);
            let ret = if name == "StrCpyNW" {
                put(&mut m, A, "abcd", true);
                api(&ctx, &mut m, SHLWAPI, name, &[BUF, A, count])
            } else {
                put(&mut m, BUF, "ab", wide);
                put(&mut m, A, "cdef", wide);
                api(&ctx, &mut m, SHLWAPI, name, &[BUF, A, count])
            };
            assert_eq!(ret, BUF, "{line}: the destination");
            assert_eq!(shown(&mut m, BUF, shown_count, wide), quoted(line, "out"), "{line}");
            checked += 1;
        }
    }
    assert_eq!(checked, 2 * 30);
}

#[test]
fn trimming_moves_what_is_left_and_spans_count() {
    for (ctx, mut m) in both() {
        for line in lines("StrTrimW ") {
            let text = unshown(line.split('"').nth(1).unwrap());
            fill(&mut m, BUF, text.len() + 1, true);
            put(&mut m, BUF, &text, true);
            put(&mut m, A, " x", true);
            let ret = api(&ctx, &mut m, SHLWAPI, "StrTrimW", &[BUF, A]);
            assert_eq!(ret.to_string(), field(line, "ret"), "{line}");
            assert_eq!(shown(&mut m, BUF, text.len() + 1, true), quoted(line, "out"), "{line}");
        }
        // "StrSpnW abcde ab -> 2; ..."
        for part in lines("StrSpnW abcde")[0].split("; ") {
            let words: Vec<&str> = part.split(' ').collect();
            let wide = words[0].ends_with('W');
            put(&mut m, A, words[1], wide);
            put(&mut m, B, words[2], wide);
            assert_eq!(api(&ctx, &mut m, SHLWAPI, words[0], &[A, B]).to_string(), words[4], "{part}");
        }
        // StrTrimA too, and the plain copies and StrDup.
        put(&mut m, BUF, "--ab-", false);
        put(&mut m, A, "-", false);
        assert_eq!(api(&ctx, &mut m, SHLWAPI, "StrTrimA", &[BUF, A]), 1);
        assert_eq!(super::super::testing::get(&mut m, BUF, false), "ab");
        put(&mut m, A, "xyz", true);
        assert_eq!(api(&ctx, &mut m, SHLWAPI, "StrCpyW", &[BUF, A]), BUF);
        assert_eq!(api(&ctx, &mut m, SHLWAPI, "StrCatW", &[BUF, A]), BUF);
        assert_eq!(super::super::testing::get(&mut m, BUF, true), "xyzxyz");
        for wide in [false, true] {
            let name = if wide { "StrDupW" } else { "StrDupA" };
            put(&mut m, A, "dup", wide);
            let copy = api(&ctx, &mut m, SHLWAPI, name, &[A]);
            assert!(copy != 0 && copy != A, "{name}");
            assert_eq!(super::super::testing::get(&mut m, copy, wide), "dup");
            assert_eq!(api(&ctx, &mut m, SHLWAPI, name, &[0]), 0, "{name}(NULL)");
        }
    }
}

#[test]
fn the_locales_comparisons_of_a_texts_are_the_w_ones() {
    for (ctx, mut m) in both() {
        let ask = |m: &mut Sparse, name: &str, a: &str, b: &str, n: u32| {
            put(m, A, a, false);
            put(m, B, b, false);
            api(&ctx, m, SHLWAPI, name, &[A, B, n]) as i32
        };
        assert_eq!(ask(&mut m, "StrCmpNA", "abcx", "abcy", 3), 0);
        assert!(ask(&mut m, "StrCmpNA", "abc", "abd", 3) < 0);
        assert_eq!(ask(&mut m, "StrCmpNIA", "ABCx", "abcy", 3), 0);
        assert!(ask(&mut m, "StrCmpNIA", "b", "A", 1) > 0);
    }
}
