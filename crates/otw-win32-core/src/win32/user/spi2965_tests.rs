//! SystemParametersInfo's actions after 0x103E and after 0x2026
//! (including 0x2028, MOZ_SPI_CURSORSIZE, and its SET 0x2029), plus
//! unknown actions, against Windows (#2965):
//! `testdata/spi1969-2965-windows.txt` is what
//! `scripts/windows-oracle/spi1969.c` (`spi1969.exe 2965`) printed on
//! Windows Server 2025 (run 53276959460).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::{
    pe::ImportName,
    syscall::{Args, SystemCalls},
};
use crate::win32::{nt6::testing::High, access, ApiContext, GuestMemory, GuestMemoryAt};

use super::super::framemetrics_tests::{call, context, DATA};
#[allow(unused_imports)]
use super::*;

const ORACLE: &str = include_str!("../testdata/spi1969-2965-windows.txt");
const HEAP: u64 = 0x8_0000_0000;

fn field<'a>(line: &'a str, key: &str) -> &'a str {
    line.split_whitespace().find_map(|w| w.strip_prefix(key)?.strip_prefix('=')).unwrap_or_else(|| panic!("{key} in {line}"))
}

fn number(text: &str) -> u32 {
    text.strip_prefix("0x").map_or_else(|| text.parse().unwrap(), |hex| u32::from_str_radix(hex, 16).unwrap())
}

/// Every GET action after 0x103E (0x1040..=0x1054) and after 0x2026
/// (0x2028..=0x2036) writes Windows' four bytes and returns TRUE (32 for
/// Firefox's 0x2028, MOZ_SPI_CURSORSIZE), while the even numbers past
/// them (0x1056..=0x105E, 0x2038..=0x203E) return FALSE with
/// ERROR_INVALID_PARAMETER and leave the caller's buffer untouched.
#[test]
fn actions_after_0x103e_and_0x2026_match_windows() {
    for x64 in [false, true] {
        let (ctx, mut memory) = context();
        ctx.shared.borrow_mut().x64 = x64;
        access::set(access::Settings { animation: false, ..access::current() });
        let mut seen = 0;
        for line in ORACLE.lines().filter(|l| l.starts_with("W ") || l.starts_with("A ")) {
            let name = if line.starts_with('W') { "SystemParametersInfoW" } else { "SystemParametersInfoA" };
            let action = number(line.split_whitespace().nth(1).unwrap());
            let want_r = number(field(line, "r"));
            let want_written = number(field(line, "written"));
            let want_dword = number(field(line, "dword"));
            memory.write_bytes(DATA, &[0xCD; 8]).unwrap();
            ctx.shared.borrow_mut().last_error = 0xDEAD;
            assert_eq!(call(&ctx, &mut memory, name, &[action, 0, DATA, 0]), want_r, "{x64} {line}");
            assert_eq!(memory.read_u32(DATA).unwrap(), want_dword, "{x64} {line}");
            assert_eq!(memory.read_u32(DATA + 4).unwrap(), 0xCDCD_CDCD, "{x64} {line}: four bytes at most");
            if want_r == 0 {
                assert_eq!(want_written, 0, "{line}");
                assert_eq!(ctx.shared.borrow().last_error, number(field(line, "err")), "{x64} {line}");
            } else {
                assert_eq!(want_written, 4, "{line}");
            }
            seen += 1;
        }
        assert_eq!(seen, 56);
        access::set(access::Settings { animation: true, ..access::current() });
        memory.write_bytes(DATA, &[0xCD; 8]).unwrap();
        assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[0x2028, 0, DATA, 0]), 1);
        assert_eq!(memory.read_u32(DATA).unwrap(), 32, "MOZ_SPI_CURSORSIZE is 32");
    }
}

/// With a NULL pvParam the DWORD GETs fail with ERROR_NOACCESS (998), and
/// with a nonzero uiParam those in `sysparams` fail with
/// ERROR_INVALID_PARAMETER (87) and write nothing.
#[test]
fn dword_gets_reject_null_pvparam_and_nonzero_uiparam() {
    let (ctx, mut memory) = context();
    let mut nulls = 0;
    for line in ORACLE.lines().filter(|l| l.starts_with("null_W ") || l.starts_with("null_A ")) {
        let name = if line.starts_with("null_W ") { "SystemParametersInfoW" } else { "SystemParametersInfoA" };
        let action = number(line.split_whitespace().nth(1).unwrap());
        ctx.shared.borrow_mut().last_error = 0xDEAD;
        assert_eq!(call(&ctx, &mut memory, name, &[action, 0, 0, 0]), number(field(line, "r")), "{line}");
        assert_eq!(ctx.shared.borrow().last_error, number(field(line, "err")), "{line}");
        nulls += 1;
    }
    assert_eq!(nulls, 24);

    let mut ui4 = 0;
    for line in ORACLE.lines().filter(|l| l.starts_with("ui4_W ")) {
        let action = number(line.split_whitespace().nth(1).unwrap());
        if action == 0x1042 {
            continue;
        }
        memory.write_bytes(DATA, &[0xCD; 8]).unwrap();
        ctx.shared.borrow_mut().last_error = 0xDEAD;
        assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[action, 4, DATA, 0]), number(field(line, "r")), "{line}");
        assert_eq!(ctx.shared.borrow().last_error, number(field(line, "err")), "{line}");
        assert_eq!(memory.read_u32(DATA).unwrap(), 0xCDCD_CDCD, "{line}");
        ui4 += 1;
    }
    assert_eq!(ui4, 11);
}

/// Action 0x2029 sets the cursor size in pvParam when uiParam is 0, and
/// rejects a nonzero uiParam with ERROR_INVALID_PARAMETER.
#[test]
fn cursor_size_set_0x2029_updates_0x2028_and_checks_uiparam() {
    let (ctx, mut memory) = context();
    let mut seen = 0;
    for line in ORACLE.lines().filter(|l| l.starts_with("set_0x2029 ")) {
        let ui = number(field(line, "ui"));
        let pv = number(field(line, "pv"));
        ctx.shared.borrow_mut().last_error = 0xDEAD;
        assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[0x2029, ui, pv, 0]), number(field(line, "r")), "{line}");
        assert_eq!(ctx.shared.borrow().last_error, number(field(line, "err")), "{line}");
        memory.write_u32(DATA, 0xCDCD_CDCD).unwrap();
        assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[0x2028, 0, DATA, 0]), 1, "{line}");
        assert_eq!(memory.read_u32(DATA).unwrap(), number(field(line, "get_0x2028")), "{line}");
        seen += 1;
    }
    assert_eq!(seen, 8);
}

/// Unknown and out-of-range actions return FALSE without writing anything
/// (ERROR_INVALID_SPI_VALUE for 0, ERROR_INVALID_PARAMETER for the rest),
/// so callers fall back to their defaults instead of reading garbage.
#[test]
fn unknown_actions_return_false_without_writing() {
    for x64 in [false, true] {
        let (ctx, mut memory) = context();
        ctx.shared.borrow_mut().x64 = x64;
        let mut seen = 0;
        for line in ORACLE.lines().filter(|l| l.starts_with("unk_W ") || l.starts_with("unk_A ")) {
            let name = if line.starts_with("unk_W ") { "SystemParametersInfoW" } else { "SystemParametersInfoA" };
            let action = number(line.split_whitespace().nth(1).unwrap());
            memory.write_bytes(DATA, &[0xCD; 8]).unwrap();
            ctx.shared.borrow_mut().last_error = 0xDEAD;
            assert_eq!(call(&ctx, &mut memory, name, &[action, 0, DATA, 0]), number(field(line, "r")), "{x64} {line}");
            assert_eq!(ctx.shared.borrow().last_error, number(field(line, "err")), "{x64} {line}");
            assert_eq!(memory.read_u32(DATA).unwrap(), 0xCDCD_CDCD, "{x64} {line}");
            seen += 1;
        }
        assert_eq!(seen, 30);

        let mut nulls = 0;
        for line in ORACLE.lines().filter(|l| l.starts_with("unk_null_W ")) {
            let action = number(line.split_whitespace().nth(1).unwrap());
            ctx.shared.borrow_mut().last_error = 0xDEAD;
            assert_eq!(call(&ctx, &mut memory, "SystemParametersInfoW", &[action, 0, 0, 0]), number(field(line, "r")), "{x64} {line}");
            assert_eq!(ctx.shared.borrow().last_error, number(field(line, "err")), "{x64} {line}");
            nulls += 1;
        }
        assert_eq!(nulls, 15);
    }
}

/// A 64-bit program's pvParam above 4 GiB (including one whose low 32
/// bits are 0) receives the DWORD for 0x2028 and its siblings, and stays
/// untouched on an unknown action.
#[test]
fn actions_after_0x2026_read_and_write_above_4_gib() {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    let mut m = High::new();
    let spi = |m: &mut High, name: &str, args: &[u64]| -> u64 {
        let outcome = SystemCalls::call(&ctx, m, "USER32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0).unwrap();
        outcome.wide.unwrap_or(u64::from(outcome.value))
    };

    for name in ["SystemParametersInfoA", "SystemParametersInfoW"] {
        for (action, expected) in [
            (0x1040u64, 0u32),
            (0x1048, 1),
            (0x1054, 0),
            (0x2028, 32),
            (0x202A, 0),
            (0x2030, 1),
            (0x2032, 1),
            (0x2036, 0),
        ] {
            m.write_bytes_at(HEAP, &[0xCD; 8]).unwrap();
            assert_eq!(spi(&mut m, name, &[action, 0, HEAP, 0]), 1, "{name} {action:#x}");
            assert_eq!(m.read_u32_at(HEAP), Some(expected), "{name} {action:#x}");
            assert_eq!(m.read_u32_at(HEAP + 4), Some(0xCDCD_CDCD), "{name} {action:#x}");
        }
        m.write_u32_at(HEAP, 0xCDCD_CDCD).unwrap();
        assert_eq!(spi(&mut m, name, &[0x2038, 0, HEAP, 0]), 0, "{name} unknown 0x2038");
        assert_eq!(m.read_u32_at(HEAP), Some(0xCDCD_CDCD), "{name} unknown 0x2038 untouched");
    }
    assert_eq!(spi(&mut m, "SystemParametersInfoW", &[0x2029, 0, 48, 0]), 1);
    m.write_u32_at(HEAP, 0xCDCD_CDCD).unwrap();
    assert_eq!(spi(&mut m, "SystemParametersInfoW", &[0x2028, 0, HEAP, 0]), 1);
    assert_eq!(m.read_u32_at(HEAP), Some(48));

    let low_written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(low_written.is_empty(), "low halves touched: {low_written:x?}");
}
