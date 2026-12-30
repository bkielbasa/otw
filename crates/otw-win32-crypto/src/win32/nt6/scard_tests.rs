//! The calls `scripts/windows-oracle/scard2954.c` made, made again by a
//! 32- and a 64-bit program as their imports make them, and each line
//! compared with what Windows printed (`testdata/scard2954-windows.txt`,
//! run 52650584457; x86 and x64 alike there).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::testing::{call32, x64, x86, Sparse};
use super::*;
use crate::kernel::{pe::ImportName, syscall::Args};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const WINDOWS: &str = include_str!("testdata/scard2954-windows.txt");
const DLL: &str = "WinSCard.dll";

/// Where the probe's variables are.
const LENGTH: u32 = 0x7000_0000;
const BUFFER: u32 = 0x7000_1000;
const POINTER: u32 = 0x7000_2000;
const PROTOCOL: u32 = 0x7000_2010;
const STATE: u32 = 0x7000_2020;
const SECOND_LENGTH: u32 = 0x7000_2030;
const NAME: u32 = 0x7000_3000;

struct Program {
    ctx: ApiContext,
    m: Sparse,
    wide: bool,
}

impl Program {
    fn new(wide: bool) -> Self {
        let (ctx, m) = if wide { x64() } else { x86() };
        Self { ctx, m, wide }
    }

    /// The function's value, called as the program's import calls it.
    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        if self.wide {
            let import = ImportName::ByName(name.into());
            assert_eq!(crate::win32::x64::arg_count(&self.ctx, DLL, &import), Some(args.len()), "{name}");
            let done = crate::win32::x64::call(&self.ctx, &mut self.m, DLL, &import, &Args::from_wide(args, true), 0).expect("served");
            done.wide.unwrap_or(done.value.into()) as u32
        } else {
            let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
            call32(&self.ctx, &mut self.m, DLL, name, &narrow) as u32
        }
    }

    fn set(&mut self, va: u32, value: u32) {
        self.m.write_ptr_at(va.into(), value.into()).unwrap();
    }

    fn dword(&mut self, va: u32) -> u32 {
        self.m.read_u32(va).unwrap()
    }

    fn handle(&mut self, va: u32) -> &'static str {
        match self.m.read_ptr_at(va.into()).unwrap() {
            0xdead => "untouched",
            0 => "zero",
            _ => "nonzero",
        }
    }
}

/// The context or card a line's call is given: its first argument.
fn first(arguments: &str) -> u64 {
    let text = arguments.split(',').next().unwrap().trim();
    text.strip_prefix("0x").map_or_else(|| text.parse().unwrap(), |hex| u64::from_str_radix(hex, 16).unwrap())
}

/// What OTW answers the call `line` names, written as the probe writes
/// it; None for a line that is no call.
fn replay(p: &mut Program, line: &str) -> Option<String> {
    let (call, _) = line.split_once(" = ")?;
    let (name, arguments) = call.split_once('(')?;
    let arguments = arguments.strip_suffix(')')?;
    let outs = match name {
        "SCardIsValidContext" | "SCardReleaseContext" | "SCardBeginTransaction" => {
            let code = p.call(name, &[first(arguments)]);
            format!("0x{code:08X}")
        }
        "SCardEndTransaction" | "SCardDisconnect" => {
            let code = p.call(name, &[first(arguments), 0]);
            format!("0x{code:08X}")
        }
        "SCardListReadersA" => {
            let context = first(arguments);
            let (_, rest) = arguments.split_once(", ").unwrap();
            match rest {
                "NULL, NULL, &len=0xdead" => {
                    p.set(LENGTH, 0xdead);
                    let code = p.call(name, &[context, 0, 0, LENGTH.into()]);
                    format!("0x{code:08X} len=0x{:x}", p.dword(LENGTH))
                }
                "NULL, buffer, &len=512" => {
                    p.m.write_bytes(BUFFER, &[b'x'; 512]).unwrap();
                    p.set(LENGTH, 512);
                    let code = p.call(name, &[context, 0, BUFFER.into(), LENGTH.into()]);
                    let bytes = p.m.read_bytes(BUFFER, 2).unwrap();
                    format!("0x{code:08X} len=0x{:x} buffer[0]=0x{:02x} buffer[1]=0x{:02x}", p.dword(LENGTH), bytes[0], bytes[1])
                }
                "NULL, &pointer, &len=AUTOALLOCATE" => {
                    p.set(POINTER, 0);
                    p.set(LENGTH, 0xFFFF_FFFF);
                    let code = p.call(name, &[context, 0, POINTER.into(), LENGTH.into()]);
                    let list = p.m.read_ptr_at(POINTER.into()).unwrap();
                    if list != 0 {
                        assert_eq!(p.m.read_bytes_at(list, 1), Some(vec![0]), "the list is its end");
                    }
                    format!("0x{code:08X} len=0x{:x} pointer={}", p.dword(LENGTH), if list == 0 { "NULL" } else { "set" })
                }
                "NULL, NULL, NULL" => {
                    let code = p.call(name, &[context, 0, 0, 0]);
                    format!("0x{code:08X}")
                }
                other => panic!("an unknown call: {other}"),
            }
        }
        "SCardConnectA" => {
            let reader = arguments.split('"').nth(1).unwrap();
            p.m.write_bytes(NAME, &[reader.as_bytes(), &[0]].concat()).unwrap();
            p.set(POINTER, 0xdead);
            p.set(PROTOCOL, 0xdead);
            // (SCARD_SHARE_SHARED, SCARD_PROTOCOL_T0 | SCARD_PROTOCOL_T1.)
            let code = p.call(name, &[first(arguments), NAME.into(), 2, 3, POINTER.into(), PROTOCOL.into()]);
            format!("0x{code:08X} card={} protocol=0x{:x}", p.handle(POINTER), p.dword(PROTOCOL))
        }
        "SCardStatusA" => {
            for (va, value) in [(LENGTH, 0x40), (STATE, 0xdead), (PROTOCOL, 0xdead), (SECOND_LENGTH, 0x40)] {
                p.set(va, value);
            }
            let code = p.call(name, &[first(arguments), NAME.into(), LENGTH.into(), STATE.into(), PROTOCOL.into(), BUFFER.into(), SECOND_LENGTH.into()]);
            format!("0x{code:08X} name_len=0x{:x} state=0x{:x} protocol=0x{:x} atr_len=0x{:x}", p.dword(LENGTH), p.dword(STATE), p.dword(PROTOCOL), p.dword(SECOND_LENGTH))
        }
        "SCardTransmit" => {
            p.set(LENGTH, 0x40);
            // (No PCI of the DLL's to give: the card is refused first.)
            let code = p.call(name, &[first(arguments), 0, NAME.into(), 5, 0, BUFFER.into(), LENGTH.into()]);
            format!("0x{code:08X} received=0x{:x}", p.dword(LENGTH))
        }
        "SCardReconnect" => {
            p.set(PROTOCOL, 0xdead);
            // (SCARD_SHARE_SHARED, T0 | T1, SCARD_RESET_CARD.)
            let code = p.call(name, &[first(arguments), 2, 3, 1, PROTOCOL.into()]);
            format!("0x{code:08X} protocol=0x{:x}", p.dword(PROTOCOL))
        }
        "SCardEstablishContext" => {
            let (scope, out) = match arguments {
                "SYSTEM, out NULL" => (2, false),
                "scope 7, out NULL" => (7, false),
                "USER" => (0, true),
                "SYSTEM" => (2, true),
                other => panic!("an unknown call: {other}"),
            };
            p.set(POINTER, 0xdead);
            let code = p.call(name, &[scope, 0, 0, if out { POINTER.into() } else { 0 }]);
            if out {
                format!("0x{code:08X} context={}", p.handle(POINTER))
            } else {
                format!("0x{code:08X}")
            }
        }
        other => panic!("an unknown function: {other}"),
    };
    Some(format!("{call} = {outs}"))
}

#[test]
fn a_program_that_imports_winscard_starts() {
    assert!(crate::win32::dlls::builtin_dll("winscard.dll"));
}

#[test]
fn every_call_of_the_probe_answers_as_windows_did() {
    for wide in [false, true] {
        let mut p = Program::new(wide);
        p.ctx.shared.borrow_mut().last_error = 1234;
        let mut calls = 0;
        for line in WINDOWS.lines().filter(|line| line.starts_with("SCard")) {
            let ours = replay(&mut p, line).unwrap_or_else(|| panic!("no call in {line}"));
            assert_eq!(ours, line, "64-bit: {wide}");
            calls += 1;
        }
        assert_eq!(calls, 32, "the probe's calls");
        assert_eq!(p.ctx.shared.borrow().last_error, 1234, "the codes are the functions' values");
    }
}

#[test]
fn keepassxc_s_imports_are_all_served_but_the_two_structures() {
    // KeePassXC 2.8.0's imports from WinSCard.dll (#2651).
    for name in [
        "SCardEstablishContext",
        "SCardReleaseContext",
        "SCardIsValidContext",
        "SCardListReadersA",
        "SCardConnectA",
        "SCardReconnect",
        "SCardDisconnect",
        "SCardStatusA",
        "SCardBeginTransaction",
        "SCardEndTransaction",
        "SCardTransmit",
    ] {
        assert!(FUNCTIONS.contains(&name), "{name}");
        assert!(arg_count(name).is_some(), "{name}");
        assert!(crate::win32::dlls::registry::nt6_for_32_bit(name), "{name}");
    }
    assert_eq!(arg_count("SCardListReadersW"), None, "not measured, not served");
}

#[test]
fn a_context_cannot_be_made_so_none_is_valid() {
    let mut p = Program::new(true);
    p.set(POINTER, 0xdead);
    assert_eq!(p.call("SCardEstablishContext", &[2, 0, 0, POINTER.into()]), SCARD_E_NO_SERVICE);
    let context = p.m.read_ptr_at(POINTER.into()).unwrap();
    assert_eq!(context, 0);
    assert_eq!(p.call("SCardIsValidContext", &[context]), ERROR_INVALID_HANDLE);
    assert_eq!(p.call("SCardReleaseContext", &[context]), ERROR_INVALID_HANDLE);
}
