//! SystemParametersInfo's DWORD GETs of 0x1000 and up against Windows
//! (#1969): `testdata/spi1969-windows.txt` is what
//! scripts/windows-oracle/spi1969.c printed on Windows Server 2025
//! (run 51701628455, the 64-bit build; its 32-bit build and Server
//! 2022's printed the same but for SPI_GETFOREGROUNDLOCKTIMEOUT, 200000
//! on Server 2022). Each line: the form, the action, the return value,
//! the last error, how many bytes of a buffer of 0xCD it wrote, and the
//! DWORD.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::framemetrics_tests::{call, context, DATA};
#[allow(unused_imports)]
use super::*;

const ORACLE: &str = include_str!("../testdata/spi1969-windows.txt");

/// A line's `key=value` field.
fn field<'a>(line: &'a str, key: &str) -> &'a str {
    line.split_whitespace().find_map(|w| w.strip_prefix(key).and_then(|w| w.strip_prefix('='))).unwrap_or_else(|| panic!("{key} in {line}"))
}

fn number(text: &str) -> u32 {
    text.strip_prefix("0x").map_or_else(|| text.parse().unwrap(), |hex| u32::from_str_radix(hex, 16).unwrap())
}

/// Every DWORD GET writes Windows' four bytes and returns TRUE, in a
/// 32-bit and a 64-bit process, W and A alike; Qt 6's text cursor width
/// (SPI_GETCARETWIDTH) is 1 pixel, not the program's own garbage.
#[test]
fn dword_gets_write_what_windows_writes() {
    for x64 in [false, true] {
        let (ctx, mut memory) = context();
        ctx.shared.borrow_mut().x64 = x64;
        let mut seen = 0;
        for line in ORACLE.lines().filter(|l| l.starts_with("W ") || l.starts_with("A ")) {
            let name = if line.starts_with('W') { "SystemParametersInfoW" } else { "SystemParametersInfoA" };
            let action = number(line.split_whitespace().nth(1).unwrap());
            assert_eq!(field(line, "written"), "4", "{line}");
            memory.write_bytes(DATA, &[0xCD; 8]).unwrap();
            assert_eq!(call(&ctx, &mut memory, name, &[action, 0, DATA, 0]), number(field(line, "r")), "{x64} {line}");
            // (The effects a client has on, which a Server keeps off, #2961.)
            let windows = if CLIENT_EFFECTS.contains(&action) { 1 } else { number(field(line, "dword")) };
            assert_eq!(memory.read_u32(DATA).unwrap(), windows, "{x64} {line}");
            assert_eq!(memory.read_u32(DATA + 4).unwrap(), 0xCDCD_CDCD, "{x64} {line}: four bytes alone");
            seen += 1;
        }
        assert_eq!(seen, 55);
        memory.write_bytes(DATA, &[0xCD; 4]).unwrap();
        assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[0x2006, 0, DATA, 0]), 1);
        assert_eq!(memory.read_u32(DATA).unwrap(), 1, "the caret is a pixel wide");
    }
}

/// With no pvParam a DWORD GET fails with ERROR_NOACCESS.
#[test]
fn a_dword_get_without_a_buffer_fails_with_error_noaccess() {
    let (ctx, mut memory) = context();
    for line in ORACLE.lines().filter(|l| l.starts_with("null ")) {
        let action = number(line.split_whitespace().nth(1).unwrap());
        ctx.shared.borrow_mut().last_error = 0;
        assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[action, 0, 0, 0]), number(field(line, "r")), "{line}");
        assert_eq!(ctx.shared.borrow().last_error, number(field(line, "err")), "{line}");
    }
}
