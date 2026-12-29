//! PathCompactPath and PathCompactPathEx (#2540) against Windows' answers
//! to `heidi2804.c`'s `compact` part.

use super::super::testing::{api, both, get, put};
use super::*;

const KEPT: &str = include_str!("testdata/heidi2804-compact-windows.txt");
const PATH: u32 = 0x1_0000;
const OUT: u32 = 0x2_0000;
const SIZE: u32 = 0x3_0000;
/// ANSI_FIXED_FONT, the probe's.
const FIXED_FONT: u32 = 11;

/// A quoted text of a kept line.
fn text(line: &str) -> &str {
    &line[line.find('"').unwrap() + 1..line.rfind('"').unwrap()]
}

/// Each kept line: its path, "dx" or "cch", the number, the answer and
/// the text left.
fn cases() -> Vec<(&'static str, &'static str, u32, u32, &'static str)> {
    let mut path = "";
    let mut out = Vec::new();
    for line in KEPT.lines() {
        if line.starts_with("path ") {
            path = text(line);
        } else if let Some(case) = line.strip_prefix("  ") {
            let mut words = case.split(' ');
            let (kind, number, answer) = (words.next().unwrap(), words.next().unwrap(), words.next().unwrap());
            out.push((path, kind, number.parse().unwrap(), answer.parse().unwrap(), text(line)));
        }
    }
    assert!(out.len() > 50, "{}", out.len());
    out
}

#[test]
fn a_path_is_made_to_fit_as_windows_makes_it() {
    for (ctx, mut m) in both() {
        let bits = m.1 * 8;
        let hdc = api(&ctx, &mut m, "GDI32.dll", "CreateCompatibleDC", &[0]);
        let font = api(&ctx, &mut m, "GDI32.dll", "GetStockObject", &[FIXED_FONT]);
        api(&ctx, &mut m, "GDI32.dll", "SelectObject", &[hdc, font]);
        put(&mut m, PATH, "M", true);
        api(&ctx, &mut m, "GDI32.dll", "GetTextExtentPoint32W", &[hdc, PATH, 1, SIZE]);
        let pitch = m.read_u32(SIZE).unwrap();
        for (path, kind, number, answer, shown) in cases() {
            for (letter, wide) in [("A", false), ("W", true)] {
                put(&mut m, PATH, path, wide);
                put(&mut m, OUT, "(as it was)", wide);
                let (given, at) = if kind == "dx" {
                    (api(&ctx, &mut m, "SHLWAPI.dll", &format!("PathCompactPath{letter}"), &[hdc, PATH, number * pitch]), PATH)
                } else {
                    (api(&ctx, &mut m, "SHLWAPI.dll", &format!("PathCompactPathEx{letter}"), &[OUT, PATH, number, 0]), OUT)
                };
                assert_eq!((given, get(&mut m, at, wide).as_str()), (answer, shown), "{bits}-bit {letter} {path} {kind} {number}");
            }
        }
    }
}

/// No path: 1; no DC: a memory DC's font; a width below 0: as it is.
#[test]
fn no_path_no_dc_and_no_width_are_windows() {
    assert!(KEPT.contains("no path: W 1 A 1") && KEPT.contains("no DC: as a new memory DC 1"));
    for (ctx, mut m) in both() {
        for (letter, wide) in [("A", false), ("W", true)] {
            let name = format!("PathCompactPath{letter}");
            let path = "C:\\one\\two\\three\\file.txt";
            let mut fit = |hdc: u32, width: u32| {
                put(&mut m, PATH, path, wide);
                assert_eq!(api(&ctx, &mut m, "SHLWAPI.dll", &name, &[hdc, PATH, width]), 1);
                get(&mut m, PATH, wide)
            };
            assert_eq!(fit(0, (-1i32) as u32), path);
            let shown = fit(0, 100);
            assert!(shown.contains("...") && shown != path, "{shown}");
            let hdc = api(&ctx, &mut m, "GDI32.dll", "CreateCompatibleDC", &[0]);
            put(&mut m, PATH, path, wide);
            api(&ctx, &mut m, "SHLWAPI.dll", &name, &[hdc, PATH, 100]);
            assert_eq!(get(&mut m, PATH, wide), shown);
            assert_eq!(api(&ctx, &mut m, "SHLWAPI.dll", &name, &[hdc, 0, 100]), 1);
        }
    }
}
