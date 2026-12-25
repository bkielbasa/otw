//! A user APC a DllMain queues to the first thread runs before the
//! program's entry point, as Windows' loader makes it; one queued by a
//! LoadLibrary'd DLL's waits for an alertable wait (#1999; `apc1999.c`,
//! the same on Windows Server 2025 and 2022, 32- and 64-bit).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::syscall::SystemCalls;
use crate::win32::{ApiContext, GuestMemory};

const WINDOWS: &str = include_str!("testdata/apc1999-windows.txt");
const ROUTINE: u32 = 0x1000_5E40;

/// The number after `what: ` in the measurement.
fn measured(what: &str) -> u32 {
    WINDOWS.lines().find_map(|line| line.strip_prefix(&format!("{what}: "))).unwrap().parse().unwrap()
}

/// A thread's memory that records the guest calls made.
#[derive(Default)]
struct Recording {
    bytes: std::collections::BTreeMap<u32, u8>,
    calls: Vec<u32>,
    x64: bool,
}

impl GuestMemory for Recording {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u32, b);
        }
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    fn call_guest(&mut self, func: u32, _args: &[u32]) -> Option<u32> {
        self.calls.push(func);
        Some(0)
    }
    fn call_guest_at(&mut self, func: u64, _args: &[u64]) -> Option<u64> {
        self.calls.push(func as u32);
        Some(0)
    }
    fn current_thread(&self) -> u32 {
        1
    }
}

fn queue(ctx: &ApiContext, memory: &mut Recording) {
    // QueueUserAPC(routine, GetCurrentThread(), 0), as in a DllMain.
    let outcome = crate::win32::workers::call(ctx, memory, "QueueUserAPC", &[u64::from(ROUTINE), 0xFFFF_FFFE, 0]).expect("QueueUserAPC");
    assert_eq!(outcome.wide.unwrap_or(u64::from(outcome.value)), u64::from(measured("imported: queued")));
}

#[test]
fn an_apc_a_dllmain_queued_runs_before_the_entry_point() {
    for x64 in [false, true] {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut memory = Recording { x64, ..Recording::default() };
        queue(&ctx, &mut memory);
        assert!(memory.calls.is_empty(), "not from QueueUserAPC itself");
        ctx.dlls_initialised(&mut memory);
        assert_eq!(memory.calls.len() as u32, measured("imported: ran at the entry point"), "x64 {x64}");
        assert_eq!(memory.calls[0], ROUTINE);
        // Once: nothing more is due.
        ctx.dlls_initialised(&mut memory);
        assert_eq!(memory.calls.len(), 1);
    }
}

#[test]
fn a_later_dlls_apc_waits_for_an_alertable_wait() {
    let ctx = ApiContext::default();
    let mut memory = Recording::default();
    queue(&ctx, &mut memory);
    // Sleep(0) and a wait that is not alertable make no calls.
    for (name, args) in [("Sleep", &[0u32][..]), ("WaitForSingleObject", &[0xFFFF_FFFF, 0][..])] {
        let _ = crate::win32::sync::dispatch(&ctx, &mut memory, name, args);
        assert_eq!(memory.calls.len() as u32, measured(&format!("loaded: ran after {name}(0)")), "{name}");
    }
    let woke = crate::win32::sync::dispatch(&ctx, &mut memory, "SleepEx", &[0, 1]).unwrap().value;
    assert_eq!(woke, measured("SleepEx(0, TRUE)"), "WAIT_IO_COMPLETION");
    assert_eq!(memory.calls.len() as u32, measured("loaded: ran after SleepEx(0, TRUE)"));
}
