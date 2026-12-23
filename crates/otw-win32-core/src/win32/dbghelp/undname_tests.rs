//! UnDecorateSymbolName against Windows' answers (`dbg1613.c`, run
//! 51344621535: every `UnDecorate` line of both builds).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const X64: &str = include_str!("../testdata/dbg1613-x64-windows.txt");
const X86: &str = include_str!("../testdata/dbg1613-x86-windows.txt");

/// `UnDecorate 0xFLAGS "NAME" -> LENGTH err=E "TEXT"`.
fn cases(text: &str) -> Vec<(u32, String, usize, u32, String)> {
    text.lines()
        .filter_map(|line| line.strip_prefix("UnDecorate 0x"))
        .filter_map(|rest| {
            let (flags, rest) = rest.split_once(" \"")?;
            let (name, rest) = rest.split_once("\" -> ")?;
            let (length, rest) = rest.split_once(" err=")?;
            let (error, out) = rest.split_once(" \"")?;
            Some((u32::from_str_radix(flags, 16).ok()?, name.into(), length.parse().ok()?, error.parse().ok()?, out.strip_suffix('"')?.into()))
        })
        .collect()
}

#[test]
fn every_measured_name_reads_as_on_windows() {
    for text in [X64, X86] {
        let cases = cases(text);
        assert!(cases.len() > 200, "the measured lines: {}", cases.len());
        for (flags, name, length, error, out) in cases {
            match undecorate(&name, flags) {
                None => assert_eq!((error, length), (87, 0), "{name} {flags:#x}"),
                Some(text) => {
                    assert_eq!(text, out, "{name} {flags:#x}");
                    assert_eq!(text.len(), length, "{name} {flags:#x}");
                }
            }
        }
    }
}

#[test]
fn a_short_buffer_takes_two_characters_fewer() {
    // `UnDecorate size=5 -> 3 ... bytes 69 6e 74 00`, `plain size=5 -> 3`.
    assert!(X64.contains("UnDecorate size=5 -> 3 err=48879 bytes 69 6e 74 00 5a 5a"));
    assert!(X64.contains("UnDecorate plain size=5 -> 3 err=48879 bytes 70 6c 61 00 5a 5a"));
    assert_eq!(fit(&undecorate("?f@@YAHH@Z", 0).unwrap(), 5), "int");
    assert_eq!(fit("plain_name", 5), "pla");
    assert_eq!(fit("x", 1), "");
}

#[test]
fn names_beyond_the_measured_read_too() {
    assert_eq!(undecorate("?f@@YAXV?$vector@H@std@@@Z", 0).unwrap(), "void __cdecl f(class std::vector<int>)");
    assert_eq!(undecorate("?f@@YAX$$QAH@Z", 0).unwrap(), "void __cdecl f(int &&)");
    // What this cannot read stays as it is.
    assert_eq!(undecorate("?f@@YAX?Q@Z", 0).unwrap(), "?f@@YAX?Q@Z");
}
