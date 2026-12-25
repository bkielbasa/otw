//! SHLWAPI's character and substring searches against every `find` line
//! of Windows' answers to `conf2229.c` (testdata/conf2229-windows-x64.txt;
//! x86's are the same), as a 32-bit and a 64-bit program call them: the
//! A and W forms OTW had (StrChrW, StrStrIA, ...) as well as those #2229
//! added.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, both, put};

const WINDOWS: &str = include_str!("../testdata/conf2229-windows-x64.txt");
const SHLWAPI: &str = "SHLWAPI.dll";
const TEXT: u32 = 0x1000;
const SEARCH: u32 = 0x1200;
/// The probe's string (its é and É in the code page, 1252).
const S: &str = "Hello, World \u{e9}t\u{c9}";
/// The probe's search strings, by index.
const SUBS: [&str; 6] = ["World", "world", "o", "", "xyz", "\u{c9}t"];

/// One `find` line's call: the offset found in characters, or None.
fn replay(ctx: &crate::win32::ApiContext, m: &mut super::super::testing::Sparse, name: &str, case: &str) -> Option<u32> {
    let wide = name.ends_with('W');
    let size = if wide { 2 } else { 1 };
    put(m, TEXT, S, wide);
    let words: Vec<&str> = case.split(' ').collect();
    let at = |k: u32| TEXT + k * size;
    let character = |text: &str| -> u32 {
        match text {
            "o" | "O" | "H" => u32::from(text.as_bytes()[0]),
            "0" => 0,
            hex => u32::from_str_radix(hex.trim_start_matches("0x"), 16).unwrap(),
        }
    };
    let search = |m: &mut super::super::testing::Sparse, text: &str| {
        put(m, SEARCH, text, wide);
        SEARCH
    };
    let reverse = name.starts_with("StrRChr") || name.starts_with("StrRStr");
    let args: Vec<u32> = match (words.as_slice(), name) {
        (["null"], _) if reverse => vec![0, 0, u32::from(b'o')],
        (["null"], n) if n.starts_with("StrChrN") => vec![0, u32::from(b'o'), 5],
        (["null"], _) => vec![0, u32::from(b'o')],
        (["null1"], _) => vec![0, search(m, "o")],
        (["null2"], _) if reverse => vec![TEXT, 0, 0],
        (["null2"], _) => vec![TEXT, 0],
        ([c, n], _) if name.starts_with("StrChrN") => vec![TEXT, character(c), n.parse().unwrap()],
        ([end, c], _) if end.starts_with("end=") && name.contains("Chr") => vec![TEXT, at(end[4..].parse().unwrap()), character(c)],
        ([end, i], _) if end.starts_with("end=") => {
            let sub = if *i == "H" { "H" } else { SUBS[i.parse::<usize>().unwrap()] };
            vec![TEXT, at(end[4..].parse().unwrap()), search(m, sub)]
        }
        ([c], _) if name.contains("Chr") && reverse => vec![TEXT, 0, character(c)],
        ([c], _) if name.contains("Chr") => vec![TEXT, character(c)],
        ([i], _) if reverse => vec![TEXT, 0, search(m, SUBS[i.parse::<usize>().unwrap()])],
        ([i], _) => vec![TEXT, search(m, SUBS[i.parse::<usize>().unwrap()])],
        _ => panic!("{name} {case}"),
    };
    let found = api(ctx, m, SHLWAPI, name, &args);
    (found != 0).then(|| (found - TEXT) / size)
}

#[test]
fn the_searches_find_what_windows_finds() {
    let mut checked = 0;
    for (ctx, mut m) in both() {
        for line in WINDOWS.lines().filter_map(|l| l.strip_prefix("find ")) {
            let (call, value) = line.split_once(": ").unwrap();
            let (name, case) = call.split_once(' ').unwrap();
            let expected = if value == "null" { None } else { Some(value.parse::<u32>().unwrap()) };
            assert_eq!(replay(&ctx, &mut m, name, case), expected, "{} {line}", m.1);
            checked += 1;
        }
    }
    assert_eq!(checked, 2 * 159);
}
