//! FoldString called as a program calls it, against Windows' answers to
//! `conf2255 k32` (#2260).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{api, put};
use crate::win32::ntdll_more::testing::{answer, both};
use crate::win32::GuestMemory;

const K32: &str = "KERNEL32.dll";
const TEXT: u32 = 0x1000;
const OUT: u32 = 0x3_0000;

#[test]
fn fold_string_w_answers_as_windows() {
    // (flags, text, room): conf2255's cases, in order.
    let cases = [
        (0x80, "\u{661}\u{662}\u{FF11}\u{B2}x", 16), (0x10, "\u{FF21}\u{FB01}\u{2460}\u{B5}", 16), (0x20, "e\u{301}o\u{308}z", 16),
        (0x40, "\u{E9}\u{C5}z", 16), (0x2000, "\u{C6}\u{FB01}\u{153}\u{DF}z", 16), (0, "abc", 16), (0x60, "abc", 16), (0x80, "abc", 0),
        (0x80, "abcd", 2), (0x90, "\u{FF11}\u{FF21}", 16), (0x2010, "\u{FB01}", 16), (0x1, "abc", 16), (0x80, "", 16), (0x40, "\u{E9}", 0),
        (0x2000, "\u{C6}", 1), (0x30, "\u{FF21}", 16), (0x50, "\u{FF21}", 16),
    ];
    for (ctx, mut m, windows) in both() {
        for (index, &(flags, text, room)) in cases.iter().enumerate() {
            put(&mut m, TEXT, text, true);
            m.write_bytes(OUT, &[0x23; 64]).unwrap();
            ctx.shared.borrow_mut().last_error = 0xBEEF;
            let length = api(&ctx, &mut m, K32, "FoldStringW", &[flags, TEXT, u32::MAX, OUT, room]);
            let bytes = m.read_bytes(OUT, 18).unwrap();
            let shown: String = bytes.chunks(2).map(|c| match u16::from_le_bytes([c[0], c[1]]) {
                unit @ 0x20..=0x7E if unit != 0x5C => char::from(unit as u8).to_string(),
                unit => format!("\\u{unit:04X}"),
            }).collect();
            let printed = format!("{length} error {} {shown}", ctx.shared.borrow().last_error);
            assert_eq!(printed, answer(windows, &format!("k32 FoldStringW {flags:X} {index} room {room}")));
        }
        let mut tried = |args: &[u32]| {
            ctx.shared.borrow_mut().last_error = 0xBEEF;
            let value = api(&ctx, &mut m, K32, "FoldStringW", args);
            format!("{value} error {}", ctx.shared.borrow().last_error)
        };
        assert_eq!(tried(&[0x80, OUT, u32::MAX, OUT, 16]), answer(windows, "k32 FoldStringW inplace"));
        assert_eq!(tried(&[0x80, 0, u32::MAX, OUT, 16]), answer(windows, "k32 FoldStringW nosource"));
        assert_eq!(tried(&[0x80, TEXT, 0, OUT, 16]), answer(windows, "k32 FoldStringW zerocount"));
        // (`kern2260 fold`: a room below 0; a count below -1 is a text with its NUL.)
        assert_eq!(tried(&[0x80, TEXT, u32::MAX, OUT, u32::MAX]), "0 error 87");
        assert_eq!(tried(&[0x80, TEXT, -2i32 as u32, 0, 0]), "2 error 48879");
        // A count: no more than that, and no NUL.
        put(&mut m, TEXT, "\u{661}xyz", true);
        assert_eq!(api(&ctx, &mut m, K32, "FoldStringW", &[0x80, TEXT, 2, OUT, 16]), 2);
        assert_eq!(m.read_bytes(OUT, 4).unwrap(), [0x31, 0, 0x78, 0]);
    }
}

#[test]
fn fold_string_a_goes_through_the_code_page() {
    for (ctx, mut m, windows) in both() {
        let mut fold = |flags: u32, text: &[u8], room: u32| {
            m.write_bytes(TEXT, text).unwrap();
            m.write_bytes(OUT, b"######").unwrap();
            ctx.shared.borrow_mut().last_error = 0xBEEF;
            let length = api(&ctx, &mut m, K32, "FoldStringA", &[flags, TEXT, u32::MAX, if room == 0 { 0 } else { OUT }, room]);
            let shown: String = m.read_bytes(OUT, 6).unwrap().iter().map(|&b| if (0x20..0x7F).contains(&b) { char::from(b).to_string() } else { format!("\\x{b:02X}") }).collect();
            (format!("{length} error {}", ctx.shared.borrow().last_error), shown)
        };
        let whole = |(result, shown): (String, String)| format!("{result} {shown}");
        assert_eq!(whole(fold(0x80, b"a\xB2\xB9z\0", 16)), answer(windows, "k32 FoldStringA digits"));
        assert_eq!(whole(fold(0x40, b"\xE9z\0", 16)), answer(windows, "k32 FoldStringA composite"));
        assert_eq!(fold(0x80, b"abc\0", 0).0, answer(windows, "k32 FoldStringA size"));
        assert_eq!(fold(0, b"abc\0", 16).0, answer(windows, "k32 FoldStringA noflags"));
    }
}
