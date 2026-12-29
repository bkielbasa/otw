//! Memory whose writes are watched, through the program's calls: what the
//! probes `kern2260 watch` and `watch2571` did on Windows done again, and
//! each answer looked up among Windows' (#2571).

use super::*;
use crate::kernel::{
    memory::PageAccess,
    pe::ImportName,
    syscall::{Args, SystemCalls},
    write_watch::WriteWatch,
};
use crate::win32::gdi::dib_view_tests::Views;

const WINDOWS: &str = include_str!("../testdata/watch2571-windows.txt");
const ADDRESSES: u64 = 0x3000;
const COUNT: u64 = 0x3800;
const GRANULARITY: u64 = 0x3810;
const OLD: u64 = 0x3820;
const SIZE: u64 = 0x10000;
const RESERVE: u64 = 0x2000;
const COMMIT: u64 = 0x1000;
const WATCH: u64 = 0x20_0000;

/// A process's memory that watches writes as a CPU back end does.
struct Watching {
    memory: Views,
    watch: WriteWatch,
}

impl GuestMemory for Watching {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.write_bytes_at(va.into(), bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes_at(va.into(), &value.to_le_bytes())
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va as u32, bytes)?;
        self.watch.note(va, bytes.len() as u64);
        Some(())
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        self.memory.map_region(preferred, size)
    }
    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        self.memory.map_exact(va, size)
    }
    fn unmap(&mut self, va: u32, size: u32) -> bool {
        self.memory.unmap(va, size)
    }
    fn mapped(&mut self) -> Vec<(u64, u64)> {
        self.memory.mapped()
    }
    fn map_shared(&mut self, va: u64, size: u64, alias: Option<u32>) -> bool {
        if let Some(low) = alias {
            self.watch.alias(low.into(), size, va);
        }
        true
    }
    fn unmap_shared(&mut self, _va: u64) -> bool {
        true
    }
    fn discard_at(&mut self, va: u64, len: usize) -> bool {
        self.watch.lose(va, len as u64);
        true
    }
    fn protection_changed(&mut self, va: u64, size: u64) {
        self.watch.keep(va, size);
    }
    fn set_page_access(&mut self, va: u64, size: u64, access: PageAccess) -> bool {
        self.watch.refuse(va, size, access != PageAccess::ReadWrite);
        self.memory.set_page_access(va, size, access)
    }
    fn watch_writes(&mut self, va: u64, size: u64) -> bool {
        self.watch.watch(va, size)
    }
    fn end_watch(&mut self, va: u64) {
        self.watch.forget(va);
    }
    fn written_pages(&mut self, va: u64, size: u64, most: usize, reset: bool) -> Vec<u64> {
        self.watch.pages(va, size, most, reset)
    }
}

fn call(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> (u64, u32) {
    let x64 = m.ptr_size() == 8;
    let args = if x64 { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&a| a as u32).collect::<Vec<_>>()) };
    ctx.set_thread_error(m, x64, 0xBEEF);
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap_or_else(|| panic!("{name}"));
    let error = ctx.shared.borrow().last_error;
    // (A UINT's upper half says nothing.)
    let value = if name.ends_with("Watch") { u64::from(outcome.value) } else { outcome.wide.unwrap_or(u64::from(outcome.value)) };
    (value, error)
}

/// The probe, in OTW: its process, and Windows' lines it is held to.
struct Probe {
    ctx: ApiContext,
    m: Watching,
}

impl Probe {
    fn new(x64: bool) -> Probe {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        Probe { ctx, m: Watching { memory: Views::new(if x64 { 8 } else { 4 }), watch: WriteWatch::default() } }
    }

    fn said(&self, line: String) {
        assert!(WINDOWS.lines().any(|windows| windows.trim_end() == line.trim_end()), "x64 {}: {line}", self.m.ptr_size() == 8);
    }

    fn call(&mut self, name: &str, args: &[u64]) -> (u64, u32) {
        call(&self.ctx, &mut self.m, name, args)
    }

    fn alloc(&mut self, at: u64, size: u64, kind: u64) -> u64 {
        self.call("VirtualAlloc", &[at, size, kind, 4]).0
    }

    fn result(&mut self, name: &str, function: &str, args: &[u64]) {
        let (value, error) = self.call(function, args);
        let value = if function.ends_with("Watch") { format!("{value:X}") } else { u32::from(value != 0).to_string() };
        self.said(format!("{name}: {value} error {error}"));
    }

    /// GetWriteWatch as the probes' `watched` and `ask` print it: the
    /// first with the granularity.
    fn ask(&mut self, name: &str, base: u64, at: u64, size: u64, flags: u64, count: u64) {
        self.m.write_ptr_at(COUNT, count).unwrap();
        self.m.write_u32_at(GRANULARITY, 0xBEEF).unwrap();
        let (value, error) = self.call("GetWriteWatch", &[flags, at, size, ADDRESSES, COUNT, GRANULARITY]);
        let found = self.m.read_ptr_at(COUNT).unwrap();
        let mut line = format!("{name}: {value:X} error {error} count {found}");
        if name.starts_with("watch ") {
            line += &format!(" granularity {:X}", self.m.read_u32(GRANULARITY as u32).unwrap());
        }
        line += " pages";
        if value == 0 {
            let width = u64::from(self.m.ptr_size());
            for i in 0..found {
                line += &format!(" {}", (self.m.read_ptr_at(ADDRESSES + i * width).unwrap() - base) / 0x1000);
            }
        }
        self.said(line);
    }

    /// The program's own accesses.
    fn store(&mut self, at: u64) {
        self.m.watch.store(at);
    }

    fn load(&mut self, at: u64) {
        self.m.watch.load(at);
    }
}

const WIDTHS: [bool; 2] = [true, false];

#[test]
fn the_kinds_of_an_allocation_to_be_watched() {
    for x64 in WIDTHS {
        let mut t = Probe::new(x64);
        for kind in [0x20_3000, 0x20_2000, 0x20_1000, 0x20_0000, 0x30_3000] {
            if kind == 0x20_1000 && !x64 {
                // "watch alloc 201000: 1 error 48879" in a 32-bit process.
                assert!(matches!(t.call("VirtualAlloc", &[0, 0x4000, kind, 4]), (1.., 0xBEEF)));
                continue;
            }
            t.result(&format!("watch alloc {kind:X}"), "VirtualAlloc", &[0, 0x4000, kind, 4]);
        }
        let plain = t.alloc(0, SIZE, RESERVE);
        t.result("commit with watch in a plain reservation", "VirtualAlloc", &[plain, 0x1000, COMMIT | WATCH, 4]);
        t.ask("after it", plain, plain, 0x1000, 0, 64);
        let q = t.alloc(0, SIZE, RESERVE | WATCH);
        t.result("commit with watch in a watched reservation", "VirtualAlloc", &[q, 0x1000, COMMIT | WATCH, 4]);
        t.result("commit without watch in a watched reservation", "VirtualAlloc", &[q + 0x1000, 0x1000, COMMIT, 4]);
        t.store(q + 0x1000);
        t.ask("after both", q, q, SIZE, 0, 64);
        t.result("reserve with watch inside", "VirtualAlloc", &[q, 0x1000, RESERVE | WATCH, 4]);
        t.result("watch, no size", "VirtualAlloc", &[0, 0, RESERVE | WATCH, 4]);
        t.result("watch alone, no size", "VirtualAlloc", &[0, 0, WATCH, 4]);
    }
}

#[test]
fn the_pages_written_and_reset() {
    for x64 in WIDTHS {
        let mut t = Probe::new(x64);
        let p = t.alloc(0, SIZE, RESERVE | COMMIT | WATCH);
        t.ask("watch fresh", p, p, SIZE, 0, 64);
        t.store(p + 0x1005);
        t.store(p + 0x3FFF);
        t.load(p + 0x4000);
        t.store(p + 0x4000);
        t.ask("watch written", p, p, SIZE, 0, 64);
        t.load(p + 0x6000);
        t.ask("watch two", p, p, SIZE, 0, 2);
        t.ask("watch two reset", p, p, SIZE, 1, 2);
        t.ask("watch reset", p, p, SIZE, 1, 64);
        t.ask("watch after reset", p, p, SIZE, 0, 64);
        t.store(p + 0x2000);
        t.store(p + 0x9000);
        t.result("watch ResetWriteWatch", "ResetWriteWatch", &[p, 0x5000]);
        t.ask("watch after ResetWriteWatch", p, p, SIZE, 0, 64);
        t.store(p + 0x1000);
        t.ask("watch inside a page", p + 0x1000, p + 0x1234, 0x10, 0, 64);
        t.ask("watch across pages", p + 0x1000, p + 0xFFF, 2, 0, 64);
        t.result("ResetWriteWatch inside a page", "ResetWriteWatch", &[p + 0x1800, 1]);
        t.result("watch ResetWriteWatch", "ResetWriteWatch", &[p, SIZE]);
        t.ask("after it", p, p, SIZE, 1, 64);
        t.store(p + 0x1000);
        t.call("ResetWriteWatch", &[p, SIZE]);
        t.store(p + 0x1000);
        t.ask("written again after ResetWriteWatch", p, p, SIZE, 1, 64);
    }
}

#[test]
fn the_systems_writes_count_and_so_does_the_array_it_answers_in() {
    for x64 in WIDTHS {
        let mut t = Probe::new(x64);
        let p = t.alloc(0, SIZE, RESERVE | COMMIT | WATCH);
        t.m.write_bytes_at(p + 0x7000, b"0123456789").unwrap();
        t.call("GetSystemTimeAsFileTime", &[p + 0x8000]);
        t.m.write_bytes_at(p + 0xA000, b"ab").unwrap();
        t.ask("watch system writes", p, p, SIZE, 1, 64);
        t.store(p + 0x1000);
        t.store(p + 0x2000);
        t.m.write_ptr_at(COUNT, 4).unwrap();
        let (value, _) = t.call("GetWriteWatch", &[1, p, SIZE, p + 0x8000, COUNT, GRANULARITY]);
        let count = t.m.read_ptr_at(COUNT).unwrap();
        t.said(format!("own array: {value:X} count {count}"));
        assert_eq!(t.m.read_ptr_at(p + 0x8000), Some(p + 0x1000));
        t.ask("after own array", p, p, SIZE, 1, 64);
    }
}

#[test]
fn contents_given_up_and_protections_changed() {
    for x64 in WIDTHS {
        let mut t = Probe::new(x64);
        let p = t.alloc(0, SIZE, RESERVE | COMMIT | WATCH);
        let all = |t: &mut Probe, name: &str| t.ask(name, p, p, SIZE, 1, 64);
        let touch = |t: &mut Probe| (1..4).for_each(|page| t.store(p + page * 0x1000));
        touch(&mut t);
        t.call("VirtualAlloc", &[p + 0x1000, 0x1000, 0x8_0000, 4]);
        all(&mut t, "after reset");
        touch(&mut t);
        t.call("DiscardVirtualMemory", &[p + 0x2000, 0x1000]);
        all(&mut t, "after discard");
        t.call("DiscardVirtualMemory", &[p + 0x5000, 0x1000]);
        all(&mut t, "after discard clean");
        t.store(p + 0x1000);
        t.call("VirtualFree", &[p + 0x1000, 0x2000, 0x4000]);
        all(&mut t, "after decommit");
        t.alloc(p + 0x1000, 0x2000, COMMIT);
        all(&mut t, "after commit");
        t.load(p + 0x1000);
        all(&mut t, "after read");
        // Its protection changed, a page written stays so.
        t.store(p + 0x1000);
        t.call("VirtualProtect", &[p + 0x1000, 0x1000, 2, OLD]);
        t.call("VirtualProtect", &[p + 0x1000, 0x1000, 4, OLD]);
        t.ask("watch after protect", p, p, SIZE, 0, 64);
        t.call("VirtualFree", &[p + 0x1000, 0x1000, 0x4000]);
        t.ask("watch decommitted", p, p, SIZE, 0, 64);
        t.alloc(p + 0x1000, 0x1000, COMMIT);
        t.ask("watch committed again", p, p, SIZE, 0, 64);
        t.store(p + 0x2000);
        t.call("DiscardVirtualMemory", &[p + 0x2000, 0x1000]);
        t.ask("watch discarded", p, p, SIZE, 0, 64);
    }
}

#[test]
fn wrong_arguments_in_the_order_windows_looks_at_them() {
    for x64 in WIDTHS {
        let mut t = Probe::new(x64);
        let p = t.alloc(0, SIZE, RESERVE | COMMIT | WATCH);
        let plain = t.alloc(0, 0x4000, RESERVE | COMMIT);
        t.ask("watch past the end", p, p, 0x11000, 0, 64);
        t.ask("watch no size", p, p, 0, 0, 64);
        t.ask("watch flags 2", p, p, SIZE, 2, 64);
        t.ask("watch flags 3", p, p, SIZE, 3, 64);
        t.ask("watch count 0", p, p, SIZE, 0, 0);
        t.ask("watch not watched", plain, plain, 0x4000, 0, 64);
        t.result("watch reset not watched", "ResetWriteWatch", &[plain, 0x4000]);
        t.result("watch nulls", "GetWriteWatch", &[0, p, 0x1000, 0, 0, 0]);
        let mut wrong = |name: &str, count: u64, args: [u64; 6]| {
            t.m.write_ptr_at(COUNT, count).unwrap();
            t.result(name, "GetWriteWatch", &args);
        };
        wrong("watch no granularity", 4, [0, p, SIZE, ADDRESSES, COUNT, 0]);
        wrong("flags and null array", 4, [2, p, SIZE, 0, COUNT, GRANULARITY]);
        wrong("count 0 and null array", 0, [0, p, SIZE, 0, COUNT, GRANULARITY]);
        wrong("not watched and null array", 4, [0, plain, SIZE, 0, COUNT, GRANULARITY]);
        wrong("null array", 4, [0, p, SIZE, 0, COUNT, GRANULARITY]);
        wrong("null count", 4, [0, p, SIZE, ADDRESSES, 0, GRANULARITY]);
        wrong("null granularity and flags", 4, [2, p, 0, ADDRESSES, COUNT, 0]);
        t.result("ResetWriteWatch no size", "ResetWriteWatch", &[p, 0]);
        t.result("watch reset past the end", "ResetWriteWatch", &[p, 0x11000]);
        t.ask("huge size", p, p, 0u64.wrapping_sub(0x1000), 0, 64);
        t.ask("wrapping size", p, p, u64::MAX, 0, 64);
        t.ask("null address", p, 0, 0x1000, 0, 64);
        t.ask("last page to its end", p, p + SIZE - 1, 1, 0, 64);
        t.ask("last page and one", p, p + SIZE - 1, 2, 0, 64);
        t.call("VirtualFree", &[p, 0, 0x8000]);
        t.ask("released", p, p, SIZE, 0, 64);
        assert!(t.m.watch.is_empty(), "not watched once released");
    }
}

#[test]
fn a_range_lies_in_one_reservation() {
    for x64 in WIDTHS {
        let mut t = Probe::new(x64);
        let q = t.alloc(0, 0x4_0000, RESERVE);
        t.call("VirtualFree", &[q, 0, 0x8000]);
        assert_eq!(t.alloc(q, SIZE, RESERVE | COMMIT | WATCH), q);
        assert_eq!(t.alloc(q + SIZE, SIZE, RESERVE | COMMIT | WATCH), q + SIZE);
        t.store(q + 0xF000);
        t.store(q + 0x1_0000);
        t.ask("two reservations", q, q, 2 * SIZE, 0, 64);
        t.ask("the second", q, q + SIZE, SIZE, 0, 64);
        t.ask("the first", q, q, SIZE, 0, 64);
        let r = t.alloc(0, 0x4000, RESERVE | WATCH);
        t.ask("watch reserved", r, r, 0x4000, 0, 64);
        t.alloc(r + 0x1000, 0x1000, COMMIT);
        t.store(r + 0x1000);
        t.ask("watch one committed", r, r, 0x4000, 0, 64);
    }
}

#[test]
fn a_heap_above_4_gib_is_watched_at_both_its_addresses() {
    let mut t = Probe::new(true);
    let q = t.alloc(0, 0x2_0000_0000, RESERVE | WATCH);
    assert!(q > u64::from(u32::MAX));
    assert_eq!(t.alloc(q, SIZE, COMMIT), q);
    assert_eq!(t.alloc(q + 0x1_0000_0000, SIZE, COMMIT), q + 0x1_0000_0000);
    // One write through the window below 4 GiB, one by the program.
    t.m.write_bytes(q as u32 + 0x2000, &[1]).unwrap();
    t.store(q + 0x1_0000_3000);
    t.ask("8 GiB written", q, q, 0x2_0000_0000, 1, 64);
    t.ask("8 GiB after reset", q, q, 0x2_0000_0000, 0, 64);
    assert_ne!(t.call("VirtualFree", &[q, 0, 0x8000]).0, 0);
    assert!(t.m.watch.is_empty());
}

/// Memory that cannot watch (the bare-metal kernel's): the .NET runtimes'
/// probe is refused as ERROR_NOT_SUPPORTED, and nothing stays reserved.
#[test]
fn memory_that_does_not_watch_refuses_the_allocation() {
    for x64 in WIDTHS {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = Views::new(if x64 { 8 } else { 4 });
        let mut asked = vec![(0x1_0000, 0x20_2000, 50), (0x1000, 0x20_3000, 50), (0x1000, 0x20_0000, 87)];
        if x64 {
            asked.push((0x1_0000_0000, 0x20_2000, 50));
        }
        let before = m.mapped.clone();
        for (size, kind, error) in asked {
            assert_eq!(call(&ctx, &mut m, "VirtualAlloc", &[0, size, kind, 4]), (0, error), "{kind:#x}");
        }
        assert_eq!(m.mapped, before);
        let (at, error) = call(&ctx, &mut m, "VirtualAlloc", &[0, 0x4000, 0x3000, 4]);
        assert!(at != 0 && error == 0xBEEF, "without it as ever");
        assert_eq!(call(&ctx, &mut m, "ResetWriteWatch", &[at, 0x4000]), (0xFFFF_FFFF, 87));
    }
}
