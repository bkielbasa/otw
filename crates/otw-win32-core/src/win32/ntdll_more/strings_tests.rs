//! The run-time library's strings, integers, GUIDs, conversions, CRC and
//! random numbers against Windows' answers to `conf2255 str`, as a
//! 32-bit and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{answer, both, bytes, call, counted, header, hex, status, text, unicode, wides, words, Sparse};
use crate::win32::GuestMemory;

const A: u64 = 0x1_0000;
const B: u64 = 0x2_0000;
const OUT: u64 = 0x3_0000;
const TEXT: u64 = 0x4_0000;

#[test]
fn init_string_counts_the_text_and_takes_null() {
    for (ctx, mut m, windows) in both() {
        text(&mut m, TEXT, "hello", false);
        call(&ctx, &mut m, "RtlInitString", &[A, TEXT]);
        assert_eq!(header(&mut m, A), (5, 6, TEXT));
        assert_eq!(answer(windows, "str RtlInitString hello"), "5 6 same=1");
        call(&ctx, &mut m, "RtlInitString", &[A, 0]);
        assert_eq!(header(&mut m, A), (0, 0, 0));
        assert_eq!(answer(windows, "str RtlInitString null"), "0 0 null=1");
        text(&mut m, TEXT, "abc", true);
        assert_eq!(status(&ctx, &mut m, "RtlInitUnicodeStringEx", &[A, TEXT]), hex(words(windows, "str RtlInitUnicodeStringEx abc")[0]));
        assert_eq!(header(&mut m, A), (6, 8, TEXT));
        assert_eq!(status(&ctx, &mut m, "RtlInitUnicodeStringEx", &[A, 0]), 0);
        assert_eq!(header(&mut m, A), (0, 0, 0));
    }
}

#[test]
fn compare_string_gives_the_first_difference_or_the_lengths() {
    let pairs: [(&[u8], &[u8]); 8] = [(b"abc", b"abd"), (b"abc", b"ABC"), (b"abc", b"abcd"), (b"b", b"abc"), (b"", b"a"), (b"same", b"same"), (b"a\xE9", b"a\xC9"), (b"Zeta", b"alpha")];
    for (ctx, mut m, windows) in both() {
        for (index, (first, second)) in pairs.iter().enumerate() {
            counted(&mut m, A, first, first.len() as u16 + 1);
            counted(&mut m, B, second, second.len() as u16 + 1);
            let line = words(windows, &format!("str RtlCompareString {index}"));
            for (ignore_case, expected) in [(0u64, line[0]), (1, line[1])] {
                assert_eq!(status(&ctx, &mut m, "RtlCompareString", &[A, B, ignore_case]) as i32, expected.parse::<i32>().unwrap(), "{index} {ignore_case}");
            }
        }
    }
}

#[test]
fn upper_char_and_upper_string_change_ascii_letters_only() {
    for (ctx, mut m, windows) in both() {
        let line = words(windows, "str RtlUpperChar");
        for (index, &c) in [b'a', b'z', b'A', b'1', b'{', 0xE9, 0xFF, 0xDF, 0xB5, 0x9A].iter().enumerate() {
            assert_eq!(call(&ctx, &mut m, "RtlUpperChar", &[u64::from(c)]) as u8, hex(line[index]) as u8, "{c:#x}");
        }
        for function in ["RtlUpperString", "RtlCopyString"] {
            for (case, room) in [("short", 3u16), ("room", 10)] {
                counted(&mut m, B, b"hello\xE9", 7);
                let buffer = counted(&mut m, A, b"", room);
                call(&ctx, &mut m, function, &[A, B]);
                let line = words(windows, &format!("str {function} {case}"));
                assert_eq!(header(&mut m, A).0, line[0].parse::<u16>().unwrap(), "{function} {case}");
                assert_eq!(bytes(&mut m, buffer, 8), *line.last().unwrap(), "{function} {case}");
            }
        }
        counted(&mut m, A, b"ab", 10);
        call(&ctx, &mut m, "RtlCopyString", &[A, 0]);
        assert_eq!(header(&mut m, A).0, answer(windows, "str RtlCopyString null").parse::<u16>().unwrap());
    }
}

#[test]
fn appending_what_does_not_fit_changes_nothing() {
    for (ctx, mut m, windows) in both() {
        for (index, more) in ["cd", "cde", ""].iter().enumerate() {
            for function in ["RtlAppendAsciizToString", "RtlAppendStringToString"] {
                let buffer = counted(&mut m, A, b"ab", 4);
                let source = if function == "RtlAppendAsciizToString" {
                    text(&mut m, TEXT, more, false);
                    TEXT
                } else {
                    counted(&mut m, B, more.as_bytes(), more.len() as u16 + 1);
                    B
                };
                let line = words(windows, &format!("str {function} {index}"));
                assert_eq!(status(&ctx, &mut m, function, &[A, source]), hex(line[0]), "{function} {more}");
                assert_eq!(header(&mut m, A).0, line[1].parse::<u16>().unwrap());
                assert_eq!(bytes(&mut m, buffer, 6), line[2]);
            }
        }
        counted(&mut m, A, b"ab", 4);
        assert_eq!(status(&ctx, &mut m, "RtlAppendAsciizToString", &[A, 0]), hex(words(windows, "str RtlAppendAsciizToString 3")[0]));
    }
}

#[test]
fn create_unicode_string_copies_the_text_into_the_heap() {
    for (ctx, mut m, windows) in both() {
        text(&mut m, TEXT, "abc", true);
        assert_eq!(call(&ctx, &mut m, "RtlCreateUnicodeString", &[A, TEXT]) as u8, 1);
        let (length, maximum, buffer) = header(&mut m, A);
        assert_ne!(buffer, TEXT);
        assert_eq!(format!("1 {length} {maximum} text={}", wides(&mut m, buffer, 4)), answer(windows, "str RtlCreateUnicodeString abc"));
        call(&ctx, &mut m, "RtlFreeUnicodeString", &[A]);
        assert_eq!(header(&mut m, A), (0, 0, 0));
        text(&mut m, TEXT, "", true);
        assert_eq!(call(&ctx, &mut m, "RtlCreateUnicodeString", &[A, TEXT]) as u8, 1);
        let (length, maximum, _) = header(&mut m, A);
        assert_eq!(format!("1 {length} {maximum}"), answer(windows, "str RtlCreateUnicodeString empty"));
    }
}

#[test]
fn char_to_integer_reads_a_sign_a_prefix_and_digits() {
    let cases: [(&str, u64); 25] = [
        ("123", 0), ("  -42", 0), ("0x1F", 0), ("0o17", 0), ("0b101", 0), ("+7", 0), ("12abc", 0), ("ff", 16), ("zz", 0), ("", 0),
        ("077", 0), ("077", 8), ("12", 7), ("4294967296", 0), ("-", 0), ("0x", 0), ("\t\n 9", 0), ("1 2", 0), ("0X1f", 0), ("19", 8),
        ("0x10", 16), ("-0x10", 0), ("2147483648", 10), ("101", 2), ("G", 16),
    ];
    for (ctx, mut m, windows) in both() {
        for (index, (digits, base)) in cases.iter().enumerate() {
            text(&mut m, TEXT, digits, false);
            let _ = m.write_bytes_at(OUT, &0xDEADu32.to_le_bytes());
            let line = words(windows, &format!("str RtlCharToInteger {index} {base}"));
            assert_eq!(status(&ctx, &mut m, "RtlCharToInteger", &[TEXT, *base, OUT]), hex(line[0]), "{digits:?} base {base}");
            assert_eq!(m.read_u32(OUT as u32), Some(line[1].parse::<u32>().unwrap()), "{digits:?} base {base}");
        }
        text(&mut m, TEXT, "12", false);
        assert_eq!(status(&ctx, &mut m, "RtlCharToInteger", &[TEXT, 0, 0]), hex(answer(windows, "str RtlCharToInteger novalue")));
        let wide: [(&str, u64); 10] = [("123", 0), (" -0x1f", 0), ("0b11", 0), ("12z", 0), ("", 0), ("ff", 16), ("0o17", 0), ("12", 7), ("+5", 10), ("z", 0)];
        for (index, (digits, base)) in wide.iter().enumerate() {
            unicode(&mut m, A, digits);
            let _ = m.write_bytes_at(OUT, &0xDEADu32.to_le_bytes());
            let line = words(windows, &format!("str RtlUnicodeStringToInteger {index} {base}"));
            assert_eq!(status(&ctx, &mut m, "RtlUnicodeStringToInteger", &[A, *base, OUT]), hex(line[0]), "{digits:?} base {base}");
            assert_eq!(m.read_u32(OUT as u32), Some(line[1].parse::<u32>().unwrap()), "{digits:?} base {base}");
        }
    }
}

#[test]
fn integer_to_char_writes_digits_and_a_terminator_when_there_is_room() {
    let cases: [(u32, u32, i32); 13] = [
        (123, 10, 10), (255, 16, 10), (5, 2, 10), (0, 10, 10), (123, 10, 3), (123, 10, 2), (123, 0, 10), (123, 7, 10),
        (0xFFFF_FFFF, 10, 20), (0xFFFF_FFFF, 16, 8), (64, 8, 10), (123, 10, 0), (35, 36, 10),
    ];
    for (ctx, mut m, windows) in both() {
        for (value, base, length) in cases {
            let _ = m.write_bytes_at(OUT, &[b'#'; 32]);
            let line = words(windows, &format!("str RtlIntegerToChar {value} {base} {length}"));
            assert_eq!(status(&ctx, &mut m, "RtlIntegerToChar", &[u64::from(value), u64::from(base), length as u32 as u64, OUT]), hex(line[0]), "{value} {base} {length}");
            assert_eq!(bytes(&mut m, OUT, 12), line[1], "{value} {base} {length}");
        }
        assert_eq!(status(&ctx, &mut m, "RtlIntegerToChar", &[1, 10, 4, 0]), hex(answer(windows, "str RtlIntegerToChar nobuffer")));
        for (value, base, room) in [(123u64, 10u64, 16u16), (123, 10, 6), (123, 10, 4), (255, 16, 16), (7, 2, 16), (9, 3, 16), (0, 0, 16), (123, 10, 8)] {
            let buffer = counted(&mut m, A, b"", room);
            let line = words(windows, &format!("str RtlIntegerToUnicodeString {value} {base} room {room}"));
            assert_eq!(status(&ctx, &mut m, "RtlIntegerToUnicodeString", &[value, base, A]), hex(line[0]), "{value} {base} {room}");
            assert_eq!(header(&mut m, A).0, line[1].parse::<u16>().unwrap());
            assert_eq!(wides(&mut m, buffer, 5), line[2], "{value} {base} {room}");
        }
        for (case, value, base, shown) in [("big", 0x0123_4567_89AB_CDEFu64, 16u64, 16usize), ("max", u64::MAX, 0, 21)] {
            let buffer = counted(&mut m, A, b"", 60);
            let line = words(windows, &format!("str RtlInt64ToUnicodeString {case}"));
            assert_eq!(status(&ctx, &mut m, "RtlInt64ToUnicodeString", &[value, base, A]), hex(line[0]));
            assert_eq!(header(&mut m, A).0, line[1].parse::<u16>().unwrap());
            assert_eq!(wides(&mut m, buffer, shown), line[2]);
        }
    }
}

#[test]
fn the_code_page_conversions_convert_what_fits() {
    for (ctx, mut m, windows) in both() {
        for room in [20u64, 6, 4, 3, 0] {
            let _ = m.write_bytes_at(OUT, &[0x23; 32]);
            let _ = m.write_bytes_at(B, &0xDEADu32.to_le_bytes());
            let _ = m.write_bytes_at(TEXT, b"ab\x80");
            let line = words(windows, &format!("str RtlMultiByteToUnicodeN room {room}"));
            assert_eq!(status(&ctx, &mut m, "RtlMultiByteToUnicodeN", &[OUT, room, B, TEXT, 3]), hex(line[0]));
            assert_eq!(m.read_u32(B as u32), Some(line[1].parse::<u32>().unwrap()), "room {room}");
            assert_eq!(wides(&mut m, OUT, 4), line[2], "room {room}");
        }
        let _ = m.write_bytes_at(TEXT, b"xy");
        assert_eq!(status(&ctx, &mut m, "RtlMultiByteToUnicodeN", &[OUT, 20, 0, TEXT, 2]), 0, "no size pointer");
        assert_eq!(wides(&mut m, OUT, 2), "xy");
        for room in [10u64, 3, 2, 1, 0] {
            let _ = m.write_bytes_at(OUT, &[b'#'; 32]);
            text(&mut m, TEXT, "a\u{20AC}\u{4E00}", true);
            let line = words(windows, &format!("str RtlUnicodeToMultiByteN room {room}"));
            assert_eq!(status(&ctx, &mut m, "RtlUnicodeToMultiByteN", &[OUT, room, B, TEXT, 6]), hex(line[0]));
            assert_eq!(m.read_u32(B as u32), Some(line[1].parse::<u32>().unwrap()), "room {room}");
            assert_eq!(bytes(&mut m, OUT, 4), line[2], "room {room}");
        }
        // An odd count of bytes: the half character is left.
        let _ = m.write_bytes_at(OUT, &[b'#'; 32]);
        text(&mut m, TEXT, "abc", true);
        let line = words(windows, "str RtlUnicodeToMultiByteN odd");
        assert_eq!(status(&ctx, &mut m, "RtlUnicodeToMultiByteN", &[OUT, 10, B, TEXT, 5]), hex(line[0]));
        assert_eq!((m.read_u32(B as u32), bytes(&mut m, OUT, 4).as_str()), (Some(line[1].parse::<u32>().unwrap()), line[2]));
        // RtlAnsiCharToUnicodeChar takes a character and moves the pointer on.
        let _ = m.write_bytes_at(TEXT, b"A\xE9\0");
        let ptr = m.1 as usize;
        let _ = m.write_bytes_at(A, &TEXT.to_le_bytes()[..ptr]);
        let first = call(&ctx, &mut m, "RtlAnsiCharToUnicodeChar", &[A]) as u16;
        let second = call(&ctx, &mut m, "RtlAnsiCharToUnicodeChar", &[A]) as u16;
        let moved = m.read_u32(A as u32).unwrap() as u64 - TEXT;
        assert_eq!(format!("{first:04X} {second:04X} moved={moved}"), answer(windows, "str RtlAnsiCharToUnicodeChar"));
    }
}

#[test]
fn a_guid_is_read_from_exactly_its_braced_form() {
    let texts = [
        "{01234567-89AB-CDEF-0123-456789ABCDEF}", "{01234567-89ab-cdef-0123-456789abcdef}", "01234567-89AB-CDEF-0123-456789ABCDEF",
        "{01234567-89AB-CDEF-0123-456789ABCDE}", "{0123456G-89AB-CDEF-0123-456789ABCDEF}", "{01234567-89AB-CDEF-0123-456789ABCDEF}x",
        "{01234567 89AB-CDEF-0123-456789ABCDEF}", "",
    ];
    for (ctx, mut m, windows) in both() {
        for (index, guid) in texts.iter().enumerate() {
            unicode(&mut m, A, guid);
            let _ = m.write_bytes_at(OUT, &[0x11; 16]);
            let line = words(windows, &format!("str RtlGUIDFromString {index}"));
            assert_eq!(status(&ctx, &mut m, "RtlGUIDFromString", &[A, OUT]), hex(line[0]), "{guid}");
            assert_eq!(bytes(&mut m, OUT, 16), line[1], "{guid}");
        }
        unicode(&mut m, A, texts[0]);
        assert_eq!(status(&ctx, &mut m, "RtlGUIDFromString", &[A, OUT]), 0);
        let line = words(windows, "str RtlStringFromGUID");
        assert_eq!(status(&ctx, &mut m, "RtlStringFromGUID", &[OUT, B]), hex(line[0]));
        let (length, maximum, buffer) = header(&mut m, B);
        assert_eq!((length.to_string().as_str(), maximum.to_string().as_str()), (line[1], line[2]));
        assert_eq!(wides(&mut m, buffer, usize::from(length) / 2), line[3]);
    }
}

#[test]
fn memory_is_compared_by_ulongs_and_the_crc_is_continued() {
    for (ctx, mut m, windows) in both() {
        let block: Vec<u8> = [0x1122_3344u32, 0x1122_3344, 0x1122_3344, 0x1122_3345, 0x1122_3344].iter().flat_map(|w| w.to_le_bytes()).collect();
        let _ = m.write_bytes_at(TEXT, &block);
        for length in [16u64, 12, 8, 7, 5, 4, 3, 0, 20] {
            assert_eq!(call(&ctx, &mut m, "RtlCompareMemoryUlong", &[TEXT, length, 0x1122_3344]), answer(windows, &format!("str RtlCompareMemoryUlong {length}")).parse::<u64>().unwrap(), "{length}");
        }
        assert_eq!(call(&ctx, &mut m, "RtlCompareMemoryUlong", &[TEXT, 16, 0x4433_2211]), 0);
        let crc = |m: &mut Sparse, initial: u32, data: &[u8]| {
            let _ = m.write_bytes_at(TEXT, data);
            status(&ctx, m, "RtlComputeCrc32", &[u64::from(initial), TEXT, data.len() as u64])
        };
        for (case, data) in [("empty", &b""[..]), ("a", b"a"), ("abc", b"abc"), ("digits", b"123456789")] {
            assert_eq!(crc(&mut m, 0, data), hex(answer(windows, &format!("str RtlComputeCrc32 {case}"))), "{case}");
        }
        let chained = words(windows, "str RtlComputeCrc32 chained");
        let first = crc(&mut m, 0, b"abc");
        assert_eq!(crc(&mut m, first, b"def"), hex(chained[0]));
        assert_eq!(crc(&mut m, 0, b"abcdef"), hex(chained[2]));
        assert_eq!(crc(&mut m, 0xFFFF_FFFF, b"abc"), hex(answer(windows, "str RtlComputeCrc32 seeded")));
    }
}

#[test]
fn uniform_is_windows_sequence_and_the_small_answers_are_windows() {
    for (ctx, mut m, windows) in both() {
        for seed in [0u32, 1, 2, 3, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF, 12345, 0x7FFF_FFFE, 0x1234_5678, 0x7FFF_FFFD, 0x4000_0000] {
            let _ = m.write_bytes_at(OUT, &seed.to_le_bytes());
            let line = words(windows, &format!("str RtlUniform {seed:08X}"));
            assert_eq!(status(&ctx, &mut m, "RtlUniform", &[OUT]), hex(line[0]), "{seed:#x}");
            assert_eq!(m.read_u32(OUT as u32), Some(hex(line[2])), "the seed is the result");
        }
        let _ = m.write_bytes_at(OUT, &1u32.to_le_bytes());
        call(&ctx, &mut m, "RtlRandom", &[OUT]);
        assert_ne!(m.read_u32(OUT as u32), Some(1), "RtlRandom moves its seed on");
        let all: Vec<String> = [(3u64, 1u64), (1, 3), (0, 0), (3, 0)].iter().map(|&(g, d)| (call(&ctx, &mut m, "RtlAreAllAccessesGranted", &[g, d]) as u8).to_string()).collect();
        assert_eq!(all.join(" "), answer(windows, "str RtlAreAllAccessesGranted"));
        let any: Vec<String> = [(3u64, 4u64), (3, 1), (0, 0), (3, 0)].iter().map(|&(g, d)| (call(&ctx, &mut m, "RtlAreAnyAccessesGranted", &[g, d]) as u8).to_string()).collect();
        assert_eq!(any.join(" "), answer(windows, "str RtlAreAnyAccessesGranted"));
        let errors: Vec<String> = [0xC000_0034u64, 0, 0xC000_0022, 0x8000_0005].iter().map(|&s| status(&ctx, &mut m, "RtlNtStatusToDosErrorNoTeb", &[s]).to_string()).collect();
        assert_eq!(errors.join(" "), answer(windows, "str RtlNtStatusToDosErrorNoTeb"));
        assert_eq!(status(&ctx, &mut m, "RtlGetNtGlobalFlags", &[]), hex(answer(windows, "str RtlGetNtGlobalFlags")));
        let _ = m.write_bytes_at(A, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let _ = m.write_bytes_at(B, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(call(&ctx, &mut m, "RtlEqualLuid", &[A, B]) as u8, 1);
        let _ = m.write_bytes_at(B, &[9]);
        assert_eq!(call(&ctx, &mut m, "RtlEqualLuid", &[A, B]) as u8, 0);
    }
}
