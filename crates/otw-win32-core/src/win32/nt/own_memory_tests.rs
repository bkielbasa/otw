//! ReadProcessMemory, WriteProcessMemory and their native forms on the
//! process's own memory against what Windows answered
//! scripts/windows-oracle/rpm2299.c (testdata/rpm2299-windows.txt, #2299):
//! the probe's regions are made again in a 32-bit and a 64-bit process and
//! its calls asked through the system call interface, OTW's answer printed
//! as the probe printed Windows'.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};
use crate::win32::nt::va_tests::{self, Space};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// `va_tests`' address space (what is mapped where), a 32-bit process's
/// or a 64-bit one's.
struct Memory {
    space: Space,
    pointer: u32,
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.space.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.space.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.space.write_u32(va, value)
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.space.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.space.write_bytes_at(va, bytes)
    }
    fn ptr_size(&self) -> u32 {
        self.pointer
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        self.space.map_region(preferred, size)
    }
    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        self.space.map_exact(va, size)
    }
    fn unmap(&mut self, va: u32, size: u32) -> bool {
        self.space.unmap(va, size)
    }
    fn map_shared(&mut self, va: u64, size: u64, alias: Option<u32>) -> bool {
        self.space.map_shared(va, size, alias)
    }
    fn unmap_shared(&mut self, va: u64) -> bool {
        self.space.unmap_shared(va)
    }
    fn mapped(&mut self) -> Vec<(u64, u64)> {
        self.space.mapped()
    }
}

const WINDOWS: &str = include_str!("../testdata/rpm2299-windows.txt");
const PAGE: u64 = 0x1000;
const MEM_COMMIT: u64 = 0x1000;
const MEM_RESERVE: u64 = 0x2000;
const READWRITE: u64 = 0x04;
const NOACCESS: u64 = 0x01;
const GUARD: u64 = 0x100;
const K32: &str = "KERNEL32.dll";
const NTDLL: &str = "ntdll.dll";

/// What Windows answered for a case (the line after `rpm CASE: `).
fn windows(case: &str) -> &'static str {
    let start = format!("rpm {case}: ");
    WINDOWS.lines().find_map(|line| line.strip_prefix(start.as_str())).unwrap_or_else(|| panic!("no line for {case}"))
}

struct Process {
    ctx: ApiContext,
    m: Memory,
    wide: bool,
    /// The caller's buffer and the slot for the count.
    buffer: u64,
    count: u64,
}

impl Process {
    fn new(wide: bool) -> Self {
        let (ctx, space) = va_tests::x64();
        ctx.shared.borrow_mut().x64 = wide;
        let m = Memory { space, pointer: if wide { 8 } else { 4 } };
        let mut process = Process { ctx, m, wide, buffer: 0, count: 0 };
        process.buffer = process.alloc(0, 0x20000, MEM_COMMIT | MEM_RESERVE, READWRITE);
        process.count = process.alloc(0, PAGE, MEM_COMMIT | MEM_RESERVE, READWRITE);
        process
    }

    fn sys(&mut self, dll: &str, name: &str, args: &[u64]) -> u64 {
        let import = ImportName::ByName(name.into());
        let outcome = SystemCalls::call(&self.ctx, &mut self.m, dll, &import, &Args::from_wide(args, self.wide), 0).unwrap_or_else(|| panic!("{name} not handled"));
        let value = outcome.wide.unwrap_or(u64::from(outcome.value));
        if self.wide { value } else { value & 0xFFFF_FFFF }
    }

    fn alloc(&mut self, at: u64, size: u64, kind: u64, protect: u64) -> u64 {
        let base = self.sys(K32, "VirtualAlloc", &[at, size, kind, protect]);
        assert_ne!(base, 0, "VirtualAlloc({at:#x}, {size:#x}, {kind:#x})");
        base
    }

    fn protect(&mut self, at: u64, size: u64, protect: u64) {
        let old = self.count + 0x100;
        assert_eq!(self.sys(K32, "VirtualProtect", &[at, size, protect, old]), 1);
    }

    fn protection(&mut self, at: u64) -> u32 {
        let info = self.count + 0x200;
        assert_ne!(self.sys(K32, "VirtualQuery", &[at, info, 48]), 0);
        self.m.read_u32_at(info + if self.wide { 36 } else { 20 }).unwrap()
    }

    /// The probe's pattern.
    fn fill(&mut self, at: u64, size: u64) {
        let bytes: Vec<u8> = (0..size).map(|i| (1 + i % 199) as u8).collect();
        self.m.write_bytes_at(at, &bytes).unwrap();
    }

    fn me(&self) -> u64 {
        if self.wide { u64::MAX } else { 0xFFFF_FFFF }
    }

    fn set_count(&mut self) {
        let _ = self.m.write_ptr_at(self.count, 0xDEAD);
    }

    /// `changed=N same=N` of the caller's buffer, as the probe counts them.
    fn buffer_told(&mut self, size: u64, source: u64) -> String {
        let got = self.m.read_bytes_at(self.buffer, size as usize).unwrap();
        let changed = got.iter().rposition(|&b| b != 0xEE).map_or(0, |at| at + 1);
        let from = self.m.read_bytes_at(source, changed).unwrap_or_default();
        let same = (0..changed.min(from.len())).filter(|&i| got[i] == from[i]).count();
        format!("changed={changed:x} same={same:x}")
    }

    /// One read case, both functions: OTW's lines against Windows'.
    fn read(&mut self, case: &str, from: u64, size: u64, with_count: bool) {
        for (name, dll) in [("ReadProcessMemory", K32), ("NtReadVirtualMemory", NTDLL)] {
            let _ = self.m.write_bytes_at(self.buffer, &vec![0xEE; size as usize]);
            self.set_count();
            self.sys(K32, "SetLastError", &[0xDEAD]);
            let (me, buffer, count_at) = (self.me(), self.buffer, if with_count { self.count } else { 0 });
            let result = self.sys(dll, name, &[me, from, buffer, size, count_at]);
            let error = self.sys(K32, "GetLastError", &[]);
            let count = self.m.read_ptr_at(self.count).unwrap();
            let told = self.buffer_told(size, from);
            let ours = if dll == K32 {
                format!("{result} error {error} count {count:x} {told}")
            } else {
                format!("{result:08X} count {count:x} {told}")
            };
            assert_eq!(ours, windows(&format!("{name} {case}")), "{name} {case}, x64={}", self.wide);
        }
    }

    /// One write case, both functions: the result and the count (and not
    /// the protection the probe prints after WriteProcessMemory's).
    fn write(&mut self, case: &str, to: u64, size: u64, native_too: bool) {
        for (name, dll) in [("WriteProcessMemory", K32), ("NtWriteVirtualMemory", NTDLL)] {
            if dll == NTDLL && !native_too {
                continue;
            }
            self.fill(self.buffer, size);
            self.set_count();
            self.sys(K32, "SetLastError", &[0xDEAD]);
            let (me, buffer, count_at) = (self.me(), self.buffer, self.count);
            let result = self.sys(dll, name, &[me, to, buffer, size, count_at]);
            let error = self.sys(K32, "GetLastError", &[]);
            let count = self.m.read_ptr_at(self.count).unwrap();
            let ours = if dll == K32 {
                format!("{result} error {error} count {count:x}")
            } else {
                format!("{result:08X} count {count:x}")
            };
            let theirs = windows(&format!("{name} {case}"));
            assert_eq!(ours, theirs.split(" protect-after").next().unwrap(), "{name} {case}, x64={}", self.wide);
        }
    }
}

fn replay(wide: bool) {
    let mut p = Process::new(wide);

    // A whole committed range: more than 64 KiB, as the issue's was.
    let big = p.alloc(0, 0x11000, MEM_COMMIT | MEM_RESERVE, READWRITE);
    p.fill(big, 0x11000);
    p.read("whole 11000", big, 0x11000, true);
    p.read("whole 11000 no count", big, 0x11000, false);
    p.read("inside 10 at 7", big + 7, 0x10, true);
    p.read("no bytes", big, 0, true);
    p.read("no bytes at null", 0, 0, true);

    // Two committed pages, then a reserved one.
    let region = p.alloc(0, 4 * PAGE, MEM_RESERVE, NOACCESS);
    assert_eq!(p.alloc(region, 2 * PAGE, MEM_COMMIT, READWRITE), region);
    p.fill(region, 2 * PAGE);
    p.read("into reserved 3000", region, 3 * PAGE, true);
    p.read("into reserved 2000 at 800", region + 0x800, 2 * PAGE, true);
    p.read("up to reserved 2000", region, 2 * PAGE, true);
    p.read("starts reserved", region + 2 * PAGE, 0x10, true);
    p.read("one byte over", region + 2 * PAGE - 0x10, 0x11, true);
    let _ = p.m.write_bytes_at(region, &[0]);
    p.write("into reserved 3000", region, 3 * PAGE, true);
    assert_eq!(format!("{:02X}", p.m.read_bytes_at(region, 1).unwrap()[0]), windows("first byte after the short write"));

    // Two committed pages, then a no-access one.
    let region = p.alloc(0, 3 * PAGE, MEM_COMMIT | MEM_RESERVE, READWRITE);
    p.fill(region, 3 * PAGE);
    p.protect(region + 2 * PAGE, PAGE, NOACCESS);
    p.read("into noaccess 3000", region, 3 * PAGE, true);
    p.read("starts noaccess", region + 2 * PAGE, 0x10, true);
    p.write("into noaccess 3000", region, 3 * PAGE, true);
    p.write("starts noaccess", region + 2 * PAGE, 0x10, true);

    // Two committed pages, then a guard page: it stays one.
    let region = p.alloc(0, 3 * PAGE, MEM_COMMIT | MEM_RESERVE, READWRITE);
    p.fill(region, 3 * PAGE);
    p.protect(region + 2 * PAGE, PAGE, READWRITE | GUARD);
    p.read("into guard 3000", region, 3 * PAGE, true);
    assert_eq!(format!("{:X}", p.protection(region + 2 * PAGE)), windows("guard after the reads"));
    p.read("starts guard", region + 2 * PAGE, 0x10, true);
    assert_eq!(format!("{:X}", p.protection(region + 2 * PAGE)), windows("guard after reads of it"));
    // (The first write takes the guard off, the native one after it is
    // done, #2350.)
    p.write("starts guard", region + 2 * PAGE, 0x10, true);
    assert_eq!(format!("{:X}", p.protection(region + 2 * PAGE)), windows("guard after writes to it"));

    // A read-only page is read, and not written.
    let readonly = p.alloc(0, 2 * PAGE, MEM_COMMIT | MEM_RESERVE, READWRITE);
    p.fill(readonly, 2 * PAGE);
    p.protect(readonly, 2 * PAGE, 0x02);
    p.read("readonly source", readonly, 0x10, true);
    p.m.write_bytes_at(readonly, &[0xCC]).unwrap();
    p.write("readonly", readonly, 0x10, true);
    assert_eq!(p.m.read_bytes_at(readonly, 1).unwrap(), [0xCC], "nothing of it");
    assert_eq!(p.protection(readonly), 0x02);

    // An execute-read page is written by WriteProcessMemory alone, and
    // stays one.
    let code = p.alloc(0, 2 * PAGE, MEM_COMMIT | MEM_RESERVE, READWRITE);
    p.m.write_bytes_at(code, &[0xCC]).unwrap();
    p.protect(code, 2 * PAGE, 0x20);
    p.write("execute-read", code, 0x10, true);
    assert_eq!(format!("{:02X}", p.m.read_bytes_at(code, 1).unwrap()[0]), windows("execute-read first byte after"));
    assert_eq!(p.protection(code), 0x20);
}

/// #2300: what a console read looks at before it waits.
#[test]
fn committed_memory_is_told_from_reserved_free_and_guarded_memory() {
    for wide in [true, false] {
        let mut p = Process::new(wide);
        let large = p.alloc(0, 0x20_0000, MEM_COMMIT | MEM_RESERVE, READWRITE);
        assert!(super::committed(&p.ctx, &mut p.m, large, 0x20_0000), "two megabytes, committed");
        assert!(super::committed(&p.ctx, &mut p.m, large + 0x800, 0x1000));
        // Half of it reserved only.
        let region = p.alloc(0, 0x20_0000, MEM_RESERVE, NOACCESS);
        assert_eq!(p.alloc(region, 0x10_0000, MEM_COMMIT, READWRITE), region);
        assert!(super::committed(&p.ctx, &mut p.m, region, 0x10_0000));
        assert!(!super::committed(&p.ctx, &mut p.m, region, 0x10_0001));
        // A guard page in it, and a range past the address space.
        p.protect(large + 0x10_0000, PAGE, READWRITE | GUARD);
        assert!(!super::committed(&p.ctx, &mut p.m, large, 0x20_0000));
        assert!(!super::committed(&p.ctx, &mut p.m, large, 0xFFFF_FFFF_FFFF_0000));
        assert_eq!(super::committed(&p.ctx, &mut p.m, large, 0xFFFF_FF80), false, "more than is there");
    }
}

#[test]
fn a_64_bit_process_reads_and_writes_its_own_memory_as_windows_does() {
    replay(true);
}

#[test]
fn a_32_bit_process_reads_and_writes_its_own_memory_as_windows_does() {
    replay(false);
}
