//! A process ends while a thread of it waits in a read of the console
//! (`scripts/windows-oracle/pipe2382.c exits`,
//! `testdata/pipe2382-windows.txt`, #2382): on Windows it ends with its
//! exit code whether its main thread returns, calls ExitProcess or
//! TerminateProcess. Here: the read, made as its process ends, comes back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use otw_win32_core::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use otw_win32_core::win32::nt6::testing::Sparse;

const WINDOWS: &str = include_str!("../../../../otw-win32-core/src/win32/testdata/pipe2382-windows.txt");
const NAME: u32 = 0x1000;
const BUFFER: u32 = 0x2000;
const COUNT: u32 = 0x2800;

/// The memory of a thread whose process ends.
struct Ending(Sparse);

impl GuestMemory for Ending {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.0.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.0.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.0.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.0.ptr_size()
    }
    fn stopping(&self) -> bool {
        true
    }
}

#[test]
fn a_thread_waiting_in_a_console_read_gives_way_when_its_process_ends() {
    for kind in ["conin", "conrc"] {
        for (how, code) in [("return", 41), ("exit", 42), ("terminate", 43)] {
            let line = format!("exits {kind} {how}: ended, exit code {code}");
            assert!(WINDOWS.lines().any(|l| l == line), "{line}");
        }
    }
    let ctx = ApiContext::default();
    let pid = otw_win32_core::win32::kobj::with(|k| k.new_pid(0, false));
    ctx.shared.borrow_mut().pid = pid;
    with(|s| {
        let id = s.create("pipe2382");
        s.attach(pid, id);
    });
    let mut memory = Ending(Sparse::new(4));
    memory.write_bytes(NAME, b"CONIN$\0").unwrap();
    let mut call = |name: &str, args: &[u32]| {
        let args = Args::new(args.iter().map(|&a| u64::from(a)).collect(), false);
        SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}")).value
    };
    // GENERIC_READ | GENERIC_WRITE, shared, OPEN_EXISTING.
    let input = call("CreateFileA", &[NAME, 0xC000_0000, 3, 0, 3, 0, 0]);
    assert_ne!(input, u32::MAX);
    // Nothing is typed: each read would wait for a line.
    for read in ["ReadFile", "ReadConsoleA"] {
        // (It comes back: the test ends.)
        let _ = call(read, &[input, BUFFER, 16, COUNT, 0]);
    }
    process_ended(pid);
}
