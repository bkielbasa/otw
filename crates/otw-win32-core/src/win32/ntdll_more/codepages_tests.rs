//! The conversions and counted strings against Windows' answers to
//! `ntdll2255 str`, as a 32-bit and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{answer, both, call, counted, header, status, text, unicode, Sparse, ROUND2};
use crate::win32::{GuestMemory, GuestMemoryAt};

const A: u64 = 0x1_0000;
const B: u64 = 0x2_0000;
const OUT: u64 = 0x3_0000;
const GOT: u64 = 0x4_0000;
const TEXT: u64 = 0x5_0000;

fn hexes(m: &mut Sparse, va: u64, count: usize) -> String {
    m.read_bytes_at(va, count).unwrap().iter().map(|b| format!("{b:02X}")).collect()
}

fn units(m: &mut Sparse, va: u64, count: usize) -> String {
    m.read_bytes_at(va, count * 2).unwrap().chunks_exact(2).map(|c| format!("{:02X}{:02X}", c[1], c[0])).collect()
}

fn wide(text: &[u16]) -> Vec<u8> {
    text.iter().flat_map(|u| u.to_le_bytes()).collect()
}

fn fill(m: &mut Sparse) {
    m.write_bytes_at(OUT, &[0x23; 128]).unwrap();
    m.write_u32_at(GOT, 77).unwrap();
}

/// `name` of (OUT, room, &got, source, its bytes), and the size asked
/// with no destination, as the probe printed them.
fn convert(name: &str, source: &[u8], room: u64) -> Vec<String> {
    both()
        .into_iter()
        .map(|(ctx, mut m, _)| {
            m.write_bytes_at(TEXT, &[source, &[0]].concat()).unwrap();
            fill(&mut m);
            let count = source.len() as u64;
            let first = status(&ctx, &mut m, name, &[OUT, room, GOT, TEXT, count]);
            let got = m.read_u32_at(GOT).unwrap();
            let shown = if name == "RtlUTF8ToUnicodeN" { units(&mut m, OUT, 5) } else { hexes(&mut m, OUT, 12) };
            let second = status(&ctx, &mut m, name, &[0, 0, GOT, TEXT, count]);
            format!("{first:08X} {got} {shown} size {second:08X} {}", m.read_u32_at(GOT).unwrap())
        })
        .collect()
}

#[test]
fn utf8_becomes_utf16_as_on_windows() {
    let cases: [(&str, &[u8], u64); 15] = [
        ("ascii", b"abc", 64), ("two", b"\xC5\xBB", 64), ("three", b"\xE2\x82\xAC", 64), ("four", b"\xF0\x9F\x98\x80", 64), ("ff", b"a\xFFb", 64),
        ("cut", b"a\xE2\x82", 64), ("cutmid", b"\xE2\x82bc", 64), ("surrogate", b"\xED\xA0\x80", 64), ("overlong", b"\xC0\x80", 64), ("cutfour", b"\xF0\x9F\x98", 64),
        ("short", b"abc", 4), ("odd", b"abc", 5), ("pair", b"\xF0\x9F\x98\x80", 2), ("empty", b"", 64), ("shortbad", b"\xFFbc", 4),
    ];
    for (name, source, room) in cases {
        for ours in convert("RtlUTF8ToUnicodeN", source, room) {
            assert_eq!(ours, answer(ROUND2, &format!("str RtlUTF8ToUnicodeN {name}")), "{name}");
        }
    }
    for (ctx, mut m, _) in both() {
        assert_eq!(format!("{:08X}", status(&ctx, &mut m, "RtlUTF8ToUnicodeN", &[OUT, 64, GOT, 0, 0])), answer(ROUND2, "str RtlUTF8ToUnicodeN nosource"));
        assert_eq!(format!("{:08X}", status(&ctx, &mut m, "RtlUTF8ToUnicodeN", &[0, 0, 0, TEXT, 1])), answer(ROUND2, "str RtlUTF8ToUnicodeN nothing"));
    }
}

#[test]
fn utf16_becomes_utf8_as_on_windows() {
    let all: &[u16] = &[0x61, 0x17B, 0x20AC, 0xD83D, 0xDE00];
    let high: &[u16] = &[0x61, 0xD83D, 0x62];
    let cases: [(&str, &[u16], usize, u64); 9] = [
        ("all", all, 10, 64), ("high", high, 6, 64), ("low", &[0xDE00, 0x62], 4, 64), ("end", &[0x61, 0xD83D], 4, 64), ("short", all, 10, 5),
        ("shortpair", all, 10, 8), ("odd", all, 3, 64), ("empty", all, 0, 64), ("shorthigh", high, 6, 3),
    ];
    for (name, source, count, room) in cases {
        for ours in convert("RtlUnicodeToUTF8N", &wide(source)[..count], room) {
            assert_eq!(ours, answer(ROUND2, &format!("str RtlUnicodeToUTF8N {name}")), "{name}");
        }
    }
}

#[test]
fn the_code_page_conversions_are_windows() {
    let source = wide(&[0x61, 0xE9, 0x20AC, 0x142, 0x416]);
    for (ctx, mut m, _) in both() {
        for (line, room) in [("RtlUpcaseUnicodeToMultiByteN", 64), ("RtlUnicodeToOemN", 64), ("RtlUnicodeToOemN short", 2), ("RtlUpcaseUnicodeToOemN", 64)] {
            m.write_bytes_at(TEXT, &source).unwrap();
            fill(&mut m);
            let got = status(&ctx, &mut m, line.split(' ').next().unwrap(), &[OUT, room, GOT, TEXT, 10]);
            assert_eq!(format!("{got:08X} {} {}", m.read_u32_at(GOT).unwrap(), hexes(&mut m, OUT, 6)), answer(ROUND2, &format!("str {line}")), "{line}");
        }
        for (line, room) in [("RtlOemToUnicodeN", 64), ("RtlOemToUnicodeN short", 5)] {
            m.write_bytes_at(TEXT, b"a\x82\xE1\xC4").unwrap();
            fill(&mut m);
            let got = status(&ctx, &mut m, "RtlOemToUnicodeN", &[OUT, room, GOT, TEXT, 4]);
            assert_eq!(format!("{got:08X} {} {}", m.read_u32_at(GOT).unwrap(), units(&mut m, OUT, 5)), answer(ROUND2, &format!("str {line}")), "{line}");
        }
        assert_eq!(status(&ctx, &mut m, "RtlMultiByteToUnicodeSize", &[GOT, TEXT, 3]), 0);
        assert_eq!(m.read_u32_at(GOT), Some(6));
        assert_eq!(status(&ctx, &mut m, "RtlUnicodeToMultiByteSize", &[GOT, TEXT, 10]), 0);
        assert_eq!(m.read_u32_at(GOT), Some(5));
    }
}

#[test]
fn counted_strings_are_converted_as_on_windows() {
    let names = [
        "RtlUnicodeStringToOemString", "RtlUpcaseUnicodeStringToOemString", "RtlUpcaseUnicodeStringToAnsiString", "RtlUnicodeStringToCountedOemString",
        "RtlUpcaseUnicodeStringToCountedOemString", "RtlUnicodeStringToUTF8String",
    ];
    for (ctx, mut m, _) in both() {
        for name in names {
            for (case, source) in [("text", "ab\u{E9}"), ("empty", ""), ("unmapped", "a\u{416}")] {
                unicode(&mut m, B, source);
                m.write_bytes_at(A, &[0; 16]).unwrap();
                let got = status(&ctx, &mut m, name, &[A, B, 1]);
                let (length, maximum, buffer) = header(&mut m, A);
                let shown = if buffer == 0 { "none".into() } else { hexes(&mut m, buffer, maximum.into()) };
                assert_eq!(format!("{got:08X} {length} {maximum} {shown}"), answer(ROUND2, &format!("str {name} {case}")), "{name} {case}");
                call(&ctx, &mut m, "RtlFreeOemString", &[A]);
            }
            unicode(&mut m, B, "ab\u{E9}");
            for room in 2..=4 {
                let buffer = counted(&mut m, A, b"#", room);
                let got = status(&ctx, &mut m, name, &[A, B, 0]);
                let (length, maximum, _) = header(&mut m, A);
                assert_eq!(format!("{got:08X} {length} {maximum} {}", hexes(&mut m, buffer, 5)), answer(ROUND2, &format!("str {name} room{room}")), "{name} {room}");
            }
        }
        for (name, source) in [("RtlOemStringToUnicodeString", &b"ab\x82"[..]), ("RtlUTF8StringToUnicodeString", b"ab\xC3\xA9")] {
            counted(&mut m, B, source, source.len() as u16 + 1);
            let got = status(&ctx, &mut m, name, &[A, B, 1]);
            let (length, maximum, buffer) = header(&mut m, A);
            assert_eq!(format!("{got:08X} {length} {maximum} {}", units(&mut m, buffer, 4)), answer(ROUND2, &format!("str {name} text")));
            let buffer = counted(&mut m, A, b"##", 6);
            let got = status(&ctx, &mut m, name, &[A, B, 0]);
            assert_eq!(format!("{got:08X} 2 6 {}", units(&mut m, buffer, 4)), answer(ROUND2, &format!("str {name} room6")));
            assert_eq!(header(&mut m, A).0, 2);
        }
        counted(&mut m, A, b"abc", 4);
        unicode(&mut m, B, "abc");
        let sizes: Vec<String> = [("RtlxAnsiStringToUnicodeSize", A), ("RtlxUnicodeStringToAnsiSize", B), ("RtlxOemStringToUnicodeSize", A), ("RtlUnicodeStringToOemSize", B)]
            .iter()
            .map(|(name, string)| status(&ctx, &mut m, name, &[*string]).to_string())
            .collect();
        assert_eq!(sizes.join(" "), answer(ROUND2, "str sizes"));
    }
}

#[test]
fn strings_compare_hash_and_search_as_on_windows() {
    for (ctx, mut m, _) in both() {
        let pairs = ["abc", "ABC", "abd", "ab", "", "\u{E9}", "\u{C9}"];
        let mut compared = Vec::new();
        for two in pairs.windows(2) {
            text(&mut m, A, two[0], true);
            text(&mut m, B, two[1], true);
            let mut one = |fold| status(&ctx, &mut m, "RtlCompareUnicodeStrings", &[A, two[0].chars().count() as u64, B, two[1].chars().count() as u64, fold]) as i32;
            compared.push(format!("{}/{}", one(0), one(1)));
        }
        assert_eq!(compared.join(" "), answer(ROUND2, "str RtlCompareUnicodeStrings"));
        unicode(&mut m, A, "Kernel32.dll");
        for algorithm in 0..3 {
            let mut one = |fold| {
                let got = status(&ctx, &mut m, "RtlHashUnicodeString", &[A, fold, algorithm, GOT]);
                format!("{got:08X} {:08X}", m.read_u32_at(GOT).unwrap())
            };
            assert_eq!(format!("{} folded {}", one(0), one(1)), answer(ROUND2, &format!("str RtlHashUnicodeString {algorithm}")));
        }
        // (Both cases of a letter, ASCII only; a prefix of either.)
        counted(&mut m, A, b"ab\xE9", 4);
        counted(&mut m, B, b"AB\xC9d", 5);
        assert_eq!(status(&ctx, &mut m, "RtlPrefixString", &[A, B, 1]), 0);
        counted(&mut m, A, b"ab", 3);
        assert_eq!([0, 1].map(|fold| status(&ctx, &mut m, "RtlPrefixString", &[A, B, fold])), [0, 1]);
        assert_eq!(status(&ctx, &mut m, "RtlEqualString", &[A, B, 1]), 0, "another length");
        counted(&mut m, B, b"AB", 3);
        assert_eq!([0, 1].map(|fold| status(&ctx, &mut m, "RtlEqualString", &[A, B, fold])), [0, 1]);
        for flags in 0..8 {
            let mut one = |string: &str, set: &str| {
                unicode(&mut m, A, string);
                unicode(&mut m, B, set);
                let got = status(&ctx, &mut m, "RtlFindCharInUnicodeString", &[flags, A, B, GOT]);
                format!("{got:08X} {:04X}", m.read_u32_at(GOT).unwrap() as u16)
            };
            assert_eq!(format!("{} none {}", one("C:\\dir\\File.txt", "\\F"), one("xyz", "q")), answer(ROUND2, &format!("str RtlFindCharInUnicodeString {flags}")), "{flags}");
        }
        let lower: Vec<String> = [0x41, 0x7A, 0xC9, 0x416, 0x130].iter().map(|&u| format!("{:04X}", status(&ctx, &mut m, "RtlDowncaseUnicodeChar", &[u]))).collect();
        assert_eq!(lower.join(" "), answer(ROUND2, "str RtlDowncaseUnicodeChar"));
    }
}

#[test]
fn a_string_is_validated_and_initialized() {
    for (ctx, mut m, _) in both() {
        let ptr = u64::from(m.1);
        let mut valid = Vec::new();
        // (flags, length, maximum, whether it has a buffer; `None`: no string)
        let cases = [(0, Some((24u16, 26u16, true))), (1, Some((24, 26, true))), (0, None), (0, Some((3, 26, true))), (0, Some((4, 2, true))), (0, Some((2, 3, true))), (0, Some((2, 4, false))), (0, Some((0, 0, false)))];
        for (flags, string) in cases {
            if let Some((length, maximum, buffer)) = string {
                m.write_u32_at(A, u32::from(length) | u32::from(maximum) << 16).unwrap();
                m.write_bytes_at(A + ptr, &(if buffer { TEXT } else { 0 }).to_le_bytes()[..ptr as usize]).unwrap();
            }
            valid.push(format!("{:08X}", status(&ctx, &mut m, "RtlValidateUnicodeString", &[flags, if string.is_some() { A } else { 0 }])));
        }
        assert_eq!(valid.join(" "), answer(ROUND2, "str RtlValidateUnicodeString"));
        text(&mut m, TEXT, "abc", false);
        for name in ["RtlInitAnsiStringEx", "RtlInitStringEx", "RtlInitUTF8StringEx"] {
            assert_eq!(status(&ctx, &mut m, name, &[A, TEXT]), 0);
            assert_eq!(header(&mut m, A), (3, 4, TEXT), "{name}");
            assert_eq!(status(&ctx, &mut m, name, &[A, 0]), 0);
            assert_eq!(header(&mut m, A), (0, 0, 0), "{name}");
        }
        m.write_bytes_at(TEXT, &[b'x'; 0xFFFF]).unwrap();
        m.write_bytes_at(TEXT + 0xFFFF, &[0]).unwrap();
        assert_eq!(status(&ctx, &mut m, "RtlInitAnsiStringEx", &[A, TEXT]), 0xC000_0106, "too long");
    }
}

#[test]
fn short_names_are_told_as_on_windows() {
    let names = ["FILE.TXT", "file.txt", "LONGNAME1.TXT", "A B.TXT", "A.B.C", ".A", "A.", "", ".", "..", "A+B", "NAME.LONG", "A*B", "\u{416}.TXT"];
    for (ctx, mut m, _) in both() {
        for (index, name) in names.iter().enumerate() {
            unicode(&mut m, A, name);
            let buffer = counted(&mut m, B, b"", 12);
            m.write_u32_at(GOT, 9).unwrap();
            let legal = status(&ctx, &mut m, "RtlIsNameLegalDOS8Dot3", &[A, B, GOT]);
            let ours = format!("{legal} spaces {} {}", m.read_u32_at(GOT).unwrap(), header(&mut m, B).0);
            assert_eq!(ours, answer(ROUND2, &format!("str RtlIsNameLegalDOS8Dot3 {index}")), "{name}");
            if index == 1 {
                assert_eq!(m.read_bytes_at(buffer, 8).unwrap(), b"FILE.TXT");
            }
        }
        unicode(&mut m, A, "FILE");
        assert_eq!(status(&ctx, &mut m, "RtlIsNameLegalDOS8Dot3", &[A, 0, 0]), 1);
    }
}
