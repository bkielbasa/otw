//! Event tracing's provider functions (`win32::etw`, #2198) replayed
//! against Windows' answers to windows-oracle `nat2198.c`'s `etw` and
//! `etwbad` sections (testdata/nat2198-windows.txt; x86 and x64 the same),
//! by ADVAPI32's and NTDLL's names, for 64- and 32-bit programs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::{nt6::testing::Sparse, ApiContext, GuestMemory};

const ORACLE: &str = include_str!("testdata/nat2198-windows.txt");
const GUID: u64 = 0x100;
const HANDLE: u64 = 0x200;
const SECOND: u64 = 0x208;
const DESCRIPTOR: u64 = 0x300;
const TRAITS: u64 = 0x400;

/// The first number after `etw CASE:` in the oracle.
fn windows(case: &str) -> u64 {
    let prefix = format!("etw {case}: ");
    let line = ORACLE.lines().find(|l| l.starts_with(&prefix)).unwrap_or_else(|| panic!("no {prefix:?} line"));
    line[prefix.len()..].split_whitespace().next().unwrap().parse().unwrap()
}

struct Caller {
    ctx: ApiContext,
    m: Sparse,
    x64: bool,
    /// NTDLL's EtwEvent* names, else ADVAPI32's Event*.
    ntdll: bool,
}

impl Caller {
    fn new(x64: bool, ntdll: bool) -> Self {
        let mut m = Sparse::new(if x64 { 8 } else { 4 });
        m.write_bytes(GUID as u32, &[0x5a; 16]).unwrap();
        m.write_bytes(DESCRIPTOR as u32, &[1, 0, 0, 0, 4, 0, 0, 0]).unwrap();
        m.write_bytes(TRAITS as u32, &[3, 0, 0]).unwrap();
        Self { ctx: ApiContext::default(), m, x64, ntdll }
    }

    /// `name` (ADVAPI32's) called with `args`, `handle_first` when the
    /// first is a REGHANDLE (two slots for a 32-bit caller).
    fn call(&mut self, name: &str, args: &[u64], handle_first: bool) -> u64 {
        let (dll, name) = if self.ntdll { ("ntdll.dll", format!("Etw{name}")) } else { ("ADVAPI32.dll", name.to_string()) };
        let import = ImportName::ByName(name.clone());
        let args = if self.x64 {
            Args::new(args.to_vec(), true)
        } else {
            let mut slots = Vec::new();
            for (i, &a) in args.iter().enumerate() {
                slots.push(a as u32);
                if i == 0 && handle_first {
                    slots.push((a >> 32) as u32);
                }
            }
            let count = SystemCalls::arg_count(&self.ctx, dll, &import).unwrap_or_else(|| panic!("{dll}!{name} is missing for 32-bit callers"));
            assert_eq!(count, slots.len(), "{name}'s slots");
            Args::narrow(&slots)
        };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &args, 0).unwrap_or_else(|| panic!("{dll}!{name} not handled"));
        outcome.wide.unwrap_or(u64::from(outcome.value)) & 0xFFFF_FFFF
    }

    /// KERNEL32's SetLastError or GetLastError, as the program calls it.
    fn last_error(&mut self, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let args = if self.x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, "KERNEL32.dll", &import, &args, 0).expect("handled");
        u64::from(outcome.value)
    }

    fn handle_at(&mut self, at: u64) -> u64 {
        self.m.read_u64(at as u32).unwrap()
    }
}

fn replay(x64: bool, ntdll: bool) {
    let mut c = Caller::new(x64, ntdll);
    let w = &mut c;
    w.last_error("SetLastError", &[0xabcd]);
    assert_eq!(w.call("EventRegister", &[GUID, 0, 0, HANDLE], false), windows("register"));
    let handle = w.handle_at(HANDLE);
    assert_ne!(handle, 0, "register: the handle set");
    assert_eq!(w.last_error("GetLastError", &[]), 0xabcd, "register: the last error left");
    assert_eq!(w.call("EventRegister", &[GUID, 0, 0, SECOND], false), windows("register-again"));
    let second = w.handle_at(SECOND);
    assert!(second != 0 && second != handle, "register-again: another handle");
    assert_eq!(w.call("EventRegister", &[0, 0, 0, SECOND], false), windows("register-null-guid"));
    assert_eq!(w.call("EventRegister", &[GUID, 0, 0, 0], false), windows("register-null-handle"));
    assert_eq!(w.call("EventEnabled", &[handle, DESCRIPTOR], true), windows("enabled"));
    assert_eq!(w.call("EventEnabled", &[0, DESCRIPTOR], true), windows("enabled-zero-handle"));
    assert_eq!(w.call("EventWriteTransfer", &[handle, DESCRIPTOR, 0, 0, 0, 0], true), windows("write-transfer"));
    assert_eq!(w.call("EventWriteTransfer", &[0, DESCRIPTOR, 0, 0, 0, 0], true), windows("write-transfer-zero-handle"));
    assert_eq!(w.call("EventSetInformation", &[handle, 2, TRAITS, 3], true), windows("set-information-traits"));
    assert_eq!(w.call("EventSetInformation", &[handle, 0, 0, 0], true), windows("set-information-class-0"));
    assert_eq!(w.call("EventSetInformation", &[handle, 99, TRAITS, 3], true), windows("set-information-class-99"));
    assert_eq!(w.call("EventSetInformation", &[0, 2, TRAITS, 3], true), windows("set-information-zero-handle"));
    assert_eq!(w.call("EventUnregister", &[handle], true), windows("unregister"));
    assert_eq!(w.call("EventUnregister", &[handle], true), windows("unregister-again"));
    assert_eq!(w.call("EventUnregister", &[second], true), windows("unregister-second"));
    assert_eq!(w.call("EventUnregister", &[0], true), windows("unregister-zero"));
    assert_eq!(w.call("EventUnregister", &[0x1234], true), windows("unregister-bogus"));
    assert_eq!(w.call("EventWriteTransfer", &[handle, DESCRIPTOR, 0, 0, 0, 0], true), windows("write-transfer-after-unregister"));
    assert_eq!(w.call("EventWriteTransfer", &[0x1234, DESCRIPTOR, 0, 0, 0, 0], true), windows("write-transfer-bogus-handle"));
}

#[test]
fn a_64_bit_programs_providers_answer_as_on_windows_by_advapi32s_names() {
    replay(true, false);
}

#[test]
fn a_64_bit_programs_providers_answer_as_on_windows_by_ntdlls_names() {
    replay(true, true);
}

#[test]
fn a_32_bit_programs_providers_answer_as_on_windows_by_advapi32s_names() {
    replay(false, false);
}

#[test]
fn a_32_bit_programs_providers_answer_as_on_windows_by_ntdlls_names() {
    replay(false, true);
}

#[test]
fn event_write_answers_as_event_write_transfer() {
    // (EventWrite: EventWriteTransfer without the activity ids.)
    let mut c = Caller::new(true, false);
    c.call("EventRegister", &[GUID, 0, 0, HANDLE], false);
    let handle = c.handle_at(HANDLE);
    assert_eq!(c.call("EventWrite", &[handle, DESCRIPTOR, 0, 0], true), windows("write-transfer"));
    assert_eq!(c.call("EventWrite", &[0, DESCRIPTOR, 0, 0], true), windows("write-transfer-zero-handle"));
}

#[test]
fn ntdlls_names_and_advapi32s_are_the_same_functions() {
    // (`etw export` lines: the same address.)
    for line in ORACLE.lines().filter(|l| l.starts_with("etw export ")) {
        assert!(line.ends_with("same address"), "{line}");
    }
    for name in ["EventRegister", "EventUnregister", "EventSetInformation", "EventWriteTransfer", "EventEnabled", "EventWrite"] {
        assert_eq!(super::etw::arg_count(name), super::etw::arg_count(&format!("Etw{name}")), "{name}");
        assert!(super::has_implementation("ntdll.dll", &ImportName::ByName(format!("Etw{name}"))), "{name}");
    }
}
