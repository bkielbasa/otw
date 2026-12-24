#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{x64, x86, Sparse};

/// What Windows answered (`scripts/windows-oracle/str1850.c`, built for
/// x86; the x64 build printed the same).
const WINDOWS: &str = include_str!("testdata/str1850-windows.txt");

const TEXT: u32 = 0x1000;
const BUFFER: u32 = 0x4000;
const SIZE: u32 = 0x100;
const SKIP: u32 = 0x104;
const FORMAT: u32 = 0x108;

/// A function of `dll` as a 32-bit or a 64-bit program calls it.
fn api(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u32]) -> u64 {
    if memory.1 == 8 {
        let args = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        let outcome = crate::win32::x64::call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    } else {
        crate::win32::nt6::testing::call32(ctx, memory, dll, name, args)
    }
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('r') => out.push('\r'),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// One line of the probe: (wide, flags, length, text, buffer size).
fn parse(line: &str) -> Option<(bool, u32, u32, String, Option<u32>, &str)> {
    let (call, answer) = line.split_once(" -> ")?;
    let wide = match &call[..2] {
        "W " => true,
        "A " => false,
        _ => return None,
    };
    let flags = u32::from_str_radix(call.split("flags=").nth(1)?.split(' ').next()?, 16).ok()?;
    let length = call.split(" len=").nth(1)?.split(' ').next()?.parse().ok()?;
    let text = call.split_once(" in=\"")?.1.rsplit_once("\" buf=")?;
    let buffer = if text.1 == "NULL" { None } else { Some(text.1.parse().ok()?) };
    Some((wide, flags, length, unescape(text.0), buffer, answer))
}

/// The formats served (the others are left out of the replay).
fn served(flags: u32) -> bool {
    matches!(flags & 0xFFFF, 0 | 1 | 2 | 3 | 4 | 6 | 7 | 9 | 0xC)
}

/// The call of one line, and its answer printed as the probe prints it.
fn replay(ctx: &ApiContext, memory: &mut Sparse, wide: bool, flags: u32, length: u32, text: &str, buffer: Option<u32>) -> String {
    let mut bytes: Vec<u8> = if wide { text.encode_utf16().flat_map(u16::to_le_bytes).collect() } else { text.bytes().collect() };
    bytes.extend_from_slice(if wide { &[0, 0] } else { &[0] });
    let _ = memory.write_bytes(TEXT, &bytes);
    let _ = memory.write_u32(SIZE, buffer.unwrap_or(0x5555));
    let _ = memory.write_u32(SKIP, 0x7777);
    let _ = memory.write_u32(FORMAT, 0x7777);
    if let Some(size) = buffer {
        let _ = memory.write_bytes(BUFFER, &vec![0xCC; size as usize + 1]);
    }
    api(ctx, memory, "KERNEL32.dll", "SetLastError", &[0]);
    let name = if wide { "CryptStringToBinaryW" } else { "CryptStringToBinaryA" };
    let ret = api(ctx, memory, "CRYPT32.dll", name, &[TEXT, length, flags, buffer.map_or(0, |_| BUFFER), SIZE, SKIP, FORMAT]);
    let err = api(ctx, memory, "KERNEL32.dll", "GetLastError", &[]);
    let read = |memory: &mut Sparse, at: u32| memory.read_u32(at).unwrap_or(0);
    let shown = buffer.map_or(String::new(), |size| memory.read_bytes(BUFFER, size as usize + 1).unwrap().iter().map(|b| format!("{b:02x}")).collect());
    format!("ret={ret} err={err} size={} skip={} fmt={} bytes={shown}", read(memory, SIZE), read(memory, SKIP), read(memory, FORMAT))
}

fn replays_windows(ctx: &ApiContext, memory: &mut Sparse) {
    let mut checked = 0;
    for line in WINDOWS.lines() {
        let Some((wide, flags, length, text, buffer, answer)) = parse(line) else { continue };
        if !served(flags) {
            continue;
        }
        assert_eq!(replay(ctx, memory, wide, flags, length, &text, buffer), answer, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 1042, "every line of the served formats");
}

#[test]
fn string_to_binary_of_a_32_bit_program_is_as_on_windows() {
    let (ctx, mut memory) = x86();
    replays_windows(&ctx, &mut memory);
}

#[test]
fn string_to_binary_of_a_64_bit_program_is_as_on_windows() {
    let (ctx, mut memory) = x64();
    replays_windows(&ctx, &mut memory);
}

#[test]
fn a_null_size_or_text_and_no_skip_or_format() {
    for (ctx, mut memory) in [x86(), x64()] {
        let m = &mut memory;
        let wide: Vec<u8> = "SGVsbG8=\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = m.write_bytes(TEXT, &wide);
        let call = |ctx: &ApiContext, m: &mut Sparse, args: &[u32]| {
            api(ctx, m, "KERNEL32.dll", "SetLastError", &[0]);
            let ret = api(ctx, m, "CRYPT32.dll", "CryptStringToBinaryW", args);
            (ret, api(ctx, m, "KERNEL32.dll", "GetLastError", &[]))
        };
        let answer = |line: &str| WINDOWS.lines().find(|l| l.starts_with(line)).unwrap().to_string();
        assert_eq!(answer("null size"), "null size -> ret=0 err=87");
        assert_eq!(call(&ctx, m, &[TEXT, 0, 1, BUFFER, 0, 0, 0]), (0, 87));
        let _ = m.write_u32(SIZE, 16);
        assert_eq!(answer("null text"), "null text -> ret=0 err=87 size=16");
        assert_eq!(call(&ctx, m, &[0, 0, 1, BUFFER, SIZE, 0, 0]), (0, 87));
        assert_eq!(m.read_u32(SIZE), Some(16));
        assert_eq!(answer("no skip"), "no skip and flags -> ret=1 err=0 size=5");
        assert_eq!(call(&ctx, m, &[TEXT, 0, 1, BUFFER, SIZE, 0, 0]), (1, 0));
        assert_eq!(m.read_u32(SIZE), Some(5));
        assert_eq!(m.read_bytes(BUFFER, 5).unwrap(), b"Hello");
        assert_eq!(answer("flags 40000001"), "flags 40000001 -> ret=0 err=13 size=16 skip=0 fmt=0");
        let _ = m.write_u32(SIZE, 16);
        let _ = m.write_u32(SKIP, 0x7777);
        let _ = m.write_u32(FORMAT, 0x7777);
        assert_eq!(call(&ctx, m, &[TEXT, 0, 0x4000_0001, BUFFER, SIZE, SKIP, FORMAT]), (0, 13));
        assert_eq!((m.read_u32(SIZE), m.read_u32(SKIP), m.read_u32(FORMAT)), (Some(16), Some(0), Some(0)));
    }
}

#[test]
fn the_formats_not_served_are_invalid_data() {
    let text = Text { wide: true, units: "48 65".encode_utf16().collect(), bytes: Vec::new(), length: 0 };
    for flags in [5, 8, 0xA, 0xB, 0xD] {
        let answer = string_to_binary(&text, flags, None);
        assert_eq!((answer.ok, answer.error, answer.size), (false, Some(ERROR_INVALID_DATA), Some(0)), "{flags:x}");
    }
}

#[test]
fn get_proc_address_finds_both() {
    // Inno Setup's setup stops when CRYPT32 has no CryptStringToBinaryW.
    for name in ["CryptStringToBinaryW", "CryptStringToBinaryA"] {
        assert_eq!(crate::win32::arg_count("crypt32.dll", &ImportName::ByName(name.into())), Some(7));
    }
}
