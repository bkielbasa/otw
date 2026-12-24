#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{x64, x86, Sparse};
use crate::win32::{ApiContext, GuestMemory};

/// What Windows answered (`scripts/windows-oracle/wow1874.c`, built for
/// x86; the x64 build printed the same).
const WINDOWS: &str = include_str!("testdata/wow1874-windows.txt");

const TEXT: u32 = 0x1000;
const OUT: u32 = 0x2000;

/// A SHLWAPI function as a 32-bit or a 64-bit program calls it.
fn api(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u64 {
    if memory.1 == 8 {
        let args = crate::kernel::syscall::Args::new(args.iter().map(|&a| u64::from(a)).collect(), true);
        let outcome = crate::win32::x64::call(ctx, memory, "SHLWAPI.dll", &ImportName::ByName(name.into()), &args, 0);
        let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value))
    } else {
        crate::win32::nt6::testing::call32(ctx, memory, "SHLWAPI.dll", name, args)
    }
}

/// The probe's text: `\uXXXX` for each unit outside printable ASCII.
fn units(text: &str) -> Vec<u16> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some(hex) = rest.strip_prefix("\\u") {
            out.push(u16::from_str_radix(&hex[..4], 16).unwrap());
            rest = &hex[4..];
        } else {
            out.push(c as u16);
            rest = &rest[1..];
        }
    }
    out
}

fn put(memory: &mut Sparse, name: &str, text: &[u16]) {
    let mut bytes: Vec<u8> = if name.ends_with('W') { text.iter().flat_map(|u| u.to_le_bytes()).collect() } else { text.iter().map(|&u| u as u8).collect() };
    bytes.extend_from_slice(if name.ends_with('W') { &[0, 0] } else { &[0] });
    let _ = memory.write_bytes(TEXT, &bytes);
}

/// Each `int` line of the probe, called as it was and answered as it
/// printed it. How many lines.
fn replays_windows(ctx: &ApiContext, memory: &mut Sparse) -> usize {
    let mut lines = 0;
    for line in WINDOWS.lines().filter_map(|line| line.strip_prefix("int ")) {
        let (call, answer) = line.split_once(" -> ").unwrap();
        let name = call.split(' ').next().unwrap();
        let text = call.split_once("in=\"").map(|(_, text)| units(text.strip_suffix('"').unwrap()));
        let got = if call.ends_with("NULL") {
            let _ = memory.write_u32(OUT, 0x5555_5555);
            let ret = api(ctx, memory, name, &[0, 0, OUT]);
            format!("ret={} value={:08X} err=57005", ret as u32, memory.read_u32(OUT).unwrap())
        } else if let Some(flags) = call.split("flags=").nth(1) {
            let flags = u32::from_str_radix(flags.split(' ').next().unwrap(), 16).unwrap();
            put(memory, name, &text.unwrap());
            let _ = memory.write_bytes(OUT, &[0x55; 8]);
            let ret = api(ctx, memory, name, &[TEXT, flags, OUT]) as u32;
            let value: [u8; 8] = memory.read_bytes(OUT, 8).unwrap().try_into().unwrap();
            if name.starts_with("StrToInt64") {
                format!("ret={ret} value={:016X} err=57005", u64::from_le_bytes(value))
            } else {
                assert_eq!(&value[4..], &[0x55; 4], "{line}: StrToIntEx writes 4 bytes");
                format!("ret={ret} value={:08X} err=57005", u32::from_le_bytes([value[0], value[1], value[2], value[3]]))
            }
        } else {
            put(memory, name, &text.unwrap());
            format!("{:08X}", api(ctx, memory, name, &[TEXT]) as u32)
        };
        assert_eq!(got, answer, "{line}");
        lines += 1;
    }
    lines
}

#[test]
fn str_to_int_of_a_32_bit_program_is_as_on_windows() {
    let (ctx, mut memory) = x86();
    assert_eq!(replays_windows(&ctx, &mut memory), 1406);
}

#[test]
fn str_to_int_of_a_64_bit_program_is_as_on_windows() {
    let (ctx, mut memory) = x64();
    assert_eq!(replays_windows(&ctx, &mut memory), 1406);
}

#[test]
fn the_python_installers_bootstrapper_finds_them() {
    // PythonBA.dll imports StrToIntExW; Burn's bundle is 32-bit.
    for name in ["StrToIntExW", "StrToIntExA", "StrToInt64ExW", "StrToInt64ExA"] {
        assert_eq!(crate::win32::arg_count("SHLWAPI.dll", &ImportName::ByName(name.into())), Some(3), "{name}");
    }
    for name in ["StrToIntW", "StrToIntA"] {
        assert_eq!(crate::win32::arg_count("SHLWAPI.dll", &ImportName::ByName(name.into())), Some(1), "{name}");
    }
}

#[test]
fn hex_takes_no_sign_and_needs_a_digit() {
    let w = |s: &str| s.encode_utf16().collect::<Vec<_>>();
    assert_eq!(super::str_to_int_ex(&w("-0x1A"), 1), Some(0x1A));
    assert_eq!(super::str_to_int_ex(&w("0x"), 1), None);
    assert_eq!(super::str_to_int_ex(&w("0x"), 0), Some(0), "the 0 before the x");
    assert_eq!(super::str_to_int_ex(&w("\r1"), 0), None, "only space, tab and line feed are skipped");
    assert_eq!(super::str_to_int(&w("+7")), 0, "StrToInt takes no plus");
}
