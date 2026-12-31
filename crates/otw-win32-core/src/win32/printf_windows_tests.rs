//! wsprintfA and wvsprintfA replayed line for line against what Windows
//! printed for the same calls (wsp2063, #2075): %p, the `I`, `I32`, `I64`
//! and `ll` prefixes, `h`, widths and flags, in a 32-bit and a 64-bit
//! process.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{ApiContext, GuestMemory};

const X86: &str = include_str!("testdata/wsp2063-x86-windows.txt");
const X64: &str = include_str!("testdata/wsp2063-x64-windows.txt");

/// One argument as wsp2063.c passes it.
#[derive(Clone, Copy)]
enum Arg {
    /// An int (a 64-bit program's slot has other bits above it).
    Int(i32),
    /// A LONGLONG: two slots of a 32-bit program, low half first.
    Big(i64),
    /// A pointer or INT_PTR.
    Ptr(i64),
    /// "abc".
    Text,
    /// L"wide".
    Wide,
}

use Arg::*;

const BIG: i64 = 0x12_3456_789A;

/// The arguments of each BOTH call in wsp2063.c, in its order (777, the
/// last one of every call, left out).
const CALLS: &[&[Arg]] = &[
    &[Int(42)],
    &[Big(BIG)],
    &[Int(-1)],
    &[Int(0xBEEF)],
    &[Int(42)],
    &[Int(0xBEEF)],
    &[Int(0x12345)],
    &[Int(0x12345)],
    &[Ptr(0x1234_5678)],
    &[Ptr(0x1234)],
    &[Ptr(-2)],
    &[Ptr(-2)],
    &[Ptr(-2)],
    &[Ptr(-2)],
    &[Int(42)],
    &[Int(0xBEEF)],
    &[Big(BIG)],
    &[Big(BIG)],
    &[Big(BIG)],
    &[Big(BIG)],
    &[Big(BIG)],
    &[Big(BIG)],
    &[Text],
    &[Text],
    &[Wide],
    &[Wide],
    &[Int(b'q' as i32)],
    &[Int(b'w' as i32)],
    &[Text],
    &[Int(5)],
    &[Int(255)],
    &[Int(0xABCD)],
    &[Text, Text],
];

/// A line `FN FORMAT -> ret=R out="TEXT"`: (FN, FORMAT, R, TEXT).
fn parse(line: &str) -> (&str, &str, u64, String) {
    let (function, rest) = line.split_once(' ').unwrap();
    let (format, rest) = rest.split_once(" -> ret=").unwrap();
    let (ret, out) = rest.split_once(" out=\"").unwrap();
    let out = out.strip_suffix('"').unwrap();
    assert!(!out.contains('\\'), "an escaped byte in {line}");
    (function, format, ret.parse().unwrap(), out.to_string())
}

fn replay(expected: &str, x64: bool) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    let mut high = crate::win32::nt6::testing::High::new();
    let mut low = crate::win32::nt6::testing::Sparse::new(4);
    let memory: &mut dyn GuestMemory = if x64 { &mut high } else { &mut low };
    // (A 64-bit program's strings above 4 GiB.)
    let base: u64 = if x64 { 0x8_0000_0000 } else { 0x2_0000 };
    let text = base + 0x100;
    memory.write_bytes_at(text, b"abc\0").unwrap();
    let wide = base + 0x140;
    memory.write_bytes_at(wide, &[b'w', 0, b'i', 0, b'd', 0, b'e', 0, 0, 0]).unwrap();
    let mut lines = expected.lines().filter(|line| !line.starts_with('#'));
    assert_eq!(lines.next(), Some(if x64 { "sizeof(void*)=8" } else { "sizeof(void*)=4" }));
    let lines: Vec<&str> = lines.collect();
    assert_eq!(lines.len(), 2 * CALLS.len());
    for (pair, arguments) in lines.chunks(2).zip(CALLS) {
        let mut slots: Vec<u64> = Vec::new();
        for &argument in arguments.iter() {
            match argument {
                Int(value) if x64 => slots.push(0xA5A5_A5A5_0000_0000 | u64::from(value as u32)),
                Int(value) => slots.push(u64::from(value as u32)),
                Big(value) if x64 => slots.push(value as u64),
                Big(value) => {
                    slots.push(value as u64 & 0xFFFF_FFFF);
                    slots.push(value as u64 >> 32);
                }
                Ptr(value) if x64 => slots.push(value as u64),
                Ptr(value) => slots.push(u64::from(value as u32)),
                Text => slots.push(text),
                Wide => slots.push(wide),
            }
        }
        slots.push(777);
        for line in pair {
            let (function, format, ret, out) = parse(line);
            let at = base + 0x1000;
            memory.write_bytes_at(at, format.as_bytes()).unwrap();
            memory.write_bytes_at(at + format.len() as u64, &[0]).unwrap();
            let buffer = base + 0x2000;
            memory.write_bytes_at(buffer, &[0x55; 64]).unwrap();
            let args: Vec<u64> = match function {
                "wsprintfA" => {
                    let mut args = vec![buffer, at];
                    args.extend_from_slice(&slots);
                    args.resize(18, 0);
                    args
                }
                "wvsprintfA" => {
                    let list = base + 0x3000;
                    let size = if x64 { 8 } else { 4 };
                    for (index, &slot) in slots.iter().enumerate() {
                        let bytes = slot.to_le_bytes();
                        memory.write_bytes_at(list + size * index as u64, &bytes[..size as usize]).unwrap();
                    }
                    vec![buffer, at, list]
                }
                other => panic!("{other}"),
            };
            let outcome = SystemCalls::call(&ctx, &mut *memory,"USER32.dll", &ImportName::ByName(function.into()), &Args::new(args, x64), 0)
                .unwrap_or_else(|| panic!("{function} not handled"));
            let got = crate::win32::read_cstr_at(memory, buffer);
            assert_eq!(String::from_utf8_lossy(&got), out, "{line} (x64 {x64})");
            assert_eq!(u64::from(outcome.value), ret, "{line} (x64 {x64})");
        }
    }
}

#[test]
fn wsprintf_formats_as_windows_does_in_a_32_bit_program() {
    replay(X86, false);
}

#[test]
fn wsprintf_formats_as_windows_does_in_a_64_bit_program() {
    replay(X64, true);
}

/// wsprintfW shares the numbers' formatting (not measured on its own):
/// the lines without a string or a character, with a UTF-16 format.
#[test]
fn wsprintfw_formats_numbers_as_wsprintfa_does() {
    for (expected, x64) in [(X86, false), (X64, true)] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut high = crate::win32::nt6::testing::High::new();
        let mut low = crate::win32::nt6::testing::Sparse::new(4);
        let memory: &mut dyn GuestMemory = if x64 { &mut high } else { &mut low };
        let base: u64 = if x64 { 0x8_0000_0000 } else { 0x2_0000 };
        let lines: Vec<&str> = expected.lines().filter(|line| line.starts_with("wsprintfA ")).collect();
        for (line, arguments) in lines.iter().zip(CALLS) {
            if arguments.iter().any(|a| matches!(a, Text | Wide)) || line.contains("%c") || line.contains("%lc") {
                continue;
            }
            let (_, format, ret, out) = parse(line);
            let mut slots: Vec<u64> = Vec::new();
            for &argument in arguments.iter() {
                match argument {
                    Big(value) if !x64 => {
                        slots.push(value as u64 & 0xFFFF_FFFF);
                        slots.push(value as u64 >> 32);
                    }
                    Int(value) => slots.push(u64::from(value as u32)),
                    Big(value) | Ptr(value) if x64 => slots.push(value as u64),
                    Ptr(value) => slots.push(u64::from(value as u32)),
                    _ => unreachable!(),
                }
            }
            slots.push(777);
            let at = base + 0x1000;
            let units: Vec<u8> = format.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            memory.write_bytes_at(at, &units).unwrap();
            let buffer = base + 0x2000;
            let mut args = vec![buffer, at];
            args.extend_from_slice(&slots);
            args.resize(18, 0);
            let outcome = SystemCalls::call(&ctx, &mut *memory,"USER32.dll", &ImportName::ByName("wsprintfW".into()), &Args::new(args, x64), 0)
                .unwrap_or_else(|| panic!("wsprintfW not handled"));
            let got = crate::win32::unicode::read_wstr_at(memory, buffer);
            assert_eq!(String::from_utf16_lossy(&got), out, "{line} (x64 {x64})");
            assert_eq!(u64::from(outcome.value), ret, "{line} (x64 {x64})");
        }
    }
}
