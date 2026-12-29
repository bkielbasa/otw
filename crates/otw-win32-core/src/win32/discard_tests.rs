//! DiscardVirtualMemory, OfferVirtualMemory and ReclaimVirtualMemory
//! (#2132), replayed against Windows' answers to `vsc2132.c`'s memory
//! section (testdata/vsc2132-windows.txt, the same for x86 and x64) for
//! 32- and 64-bit programs, and a 64-bit program's memory above 4 GiB.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use crate::kernel::memory::PageAccess;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

/// A process's address space: bytes anywhere, regions mapped where asked.
#[derive(Default)]
struct Space {
    bytes: BTreeMap<u64, u8>,
    x64: bool,
    next: u32,
}

impl GuestMemory for Space {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read_bytes_at(u64::from(va), len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.write_bytes_at(u64::from(va), bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u64).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u64, b);
        }
        Some(())
    }
    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let at = self.next.max(preferred);
        self.next = at + size.div_ceil(0x1_0000) * 0x1_0000;
        Some(at)
    }
    fn map_exact(&mut self, _va: u32, _size: u32) -> bool {
        true
    }
    fn map_shared(&mut self, _va: u64, _size: u64, _alias: Option<u32>) -> bool {
        true
    }
    fn unmap(&mut self, _va: u32, _size: u32) -> bool {
        true
    }
    fn set_page_access(&mut self, _va: u64, _size: u64, _access: PageAccess) -> bool {
        true
    }
    fn mapped(&mut self) -> Vec<(u64, u64)> {
        use crate::kernel::memory::{HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE, HEAP_BASE, HEAP_SIZE};
        let mut ranges = vec![(u64::from(HEAP_BASE), u64::from(HEAP_BASE + HEAP_SIZE) - 1)];
        if self.x64 {
            ranges.push((u64::from(HEAP64_EXTRA_BASE), u64::from(HEAP64_EXTRA_BASE + HEAP64_EXTRA_SIZE) - 1));
        }
        ranges
    }
}

fn space(x64: bool) -> (ApiContext, Space) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    (ctx, Space { x64, next: 0x0100_0000, ..Space::default() })
}

fn x86() -> (ApiContext, Space) {
    space(false)
}

fn x64() -> (ApiContext, Space) {
    space(true)
}

const WINDOWS: &str = include_str!("testdata/vsc2132-windows.txt");
const MEM_COMMIT: u32 = 0x1000;
const MEM_RESERVE: u32 = 0x2000;
const MEM_DECOMMIT: u32 = 0x4000;
const MEM_RELEASE: u32 = 0x8000;
const SIZE: u32 = 0x1_0000;

fn api(ctx: &ApiContext, m: &mut dyn GuestMemory, name: &str, args: &[u64]) -> u64 {
    let wide = m.ptr_size() == 8;
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), wide), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn last_error(ctx: &ApiContext, m: &mut dyn GuestMemory) -> u64 {
    api(ctx, m, "GetLastError", &[])
}

fn clear_error(ctx: &ApiContext, m: &mut dyn GuestMemory) {
    api(ctx, m, "SetLastError", &[0]);
}

/// The probe's lines for the memory section, as this process answers.
struct Probe<'a> {
    ctx: &'a ApiContext,
    out: Vec<String>,
}

impl Probe<'_> {
    fn discard(&mut self, m: &mut dyn GuestMemory, what: &str, at: u64, size: u64) {
        clear_error(self.ctx, m);
        let ret = api(self.ctx, m, "DiscardVirtualMemory", &[at, size]);
        self.out.push(format!("discard {what}: ret {ret} err {}", last_error(self.ctx, m)));
    }

    fn query(&mut self, m: &mut dyn GuestMemory, what: &str, at: u64) {
        let info = 0x7000_0000u64;
        api(self.ctx, m, "VirtualQuery", &[at, info, 48]);
        let wide = m.ptr_size() == 8;
        let (state, protect, kind) = if wide { (32, 36, 40) } else { (16, 20, 24) };
        let field = |m: &mut dyn GuestMemory, off: u64| m.read_u32_at(info + off).unwrap();
        let line = format!("memory {what}: state {:x} protect {:x} type {:x}", field(m, state), field(m, protect), field(m, kind));
        self.out.push(line);
    }
}

fn contents(m: &mut dyn GuestMemory, at: u64, n: usize) -> &'static str {
    let bytes = m.read_bytes_at(at, n).unwrap();
    if bytes.iter().all(|&b| b == 0) {
        "zero"
    } else if bytes.iter().all(|&b| b == 0xAB) {
        "kept"
    } else {
        "mixed"
    }
}

fn fill(m: &mut dyn GuestMemory, at: u64, n: usize) {
    m.fill_bytes_at(at, 0xAB, n).unwrap();
}

/// The probe's memory section; a mapped view's cases aside.
fn run(ctx: &ApiContext, m: &mut dyn GuestMemory) -> Vec<String> {
    let mut probe = Probe { ctx, out: Vec::new() };
    let alloc = |m: &mut dyn GuestMemory, size: u32, kind: u32| api(ctx, m, "VirtualAlloc", &[0, u64::from(size), u64::from(kind), 4]);
    let protect = |m: &mut dyn GuestMemory, at: u64, protection: u32| {
        api(ctx, m, "VirtualProtect", &[at, 0x1000, u64::from(protection), 0x7100_0000]);
    };
    let p = alloc(m, SIZE, MEM_COMMIT | MEM_RESERVE);
    let size = u64::from(SIZE);
    fill(m, p, SIZE as usize);
    probe.discard(m, "committed 64 KiB", p, size);
    probe.out.push(format!("discard committed 64 KiB: then {}", contents(m, p, SIZE as usize)));
    probe.query(m, "after discard", p);
    fill(m, p, SIZE as usize);
    probe.discard(m, "one page", p + 0x1000, 0x1000);
    probe.out.push(format!("discard one page: it {}, the page before {}", contents(m, p + 0x1000, 0x1000), contents(m, p, 0x1000)));
    fill(m, p, SIZE as usize);
    probe.discard(m, "unaligned address", p + 1, 0x1000);
    probe.out.push(format!("discard unaligned address: then {}", contents(m, p, 0x2000)));
    fill(m, p, SIZE as usize);
    probe.discard(m, "unaligned size", p, 100);
    probe.out.push(format!("discard unaligned size: first page {}", contents(m, p, 0x1000)));
    fill(m, p, SIZE as usize);
    probe.discard(m, "size 0", p, 0);
    probe.discard(m, "null", 0, 0x1000);
    probe.discard(m, "past the region", p, size + 0x1000);
    protect(m, p, 2);
    probe.discard(m, "read-only page", p, 0x1000);
    probe.out.push(format!("discard read-only page: then {}", contents(m, p, 0x1000)));
    protect(m, p, 1);
    probe.discard(m, "no-access page", p, 0x1000);
    protect(m, p, 0x40);
    probe.discard(m, "execute-read-write page", p, 0x1000);
    protect(m, p, 0x104);
    probe.discard(m, "guard page", p, 0x1000);
    protect(m, p, 4);
    api(ctx, m, "VirtualFree", &[p + 0x2000, 0x1000, u64::from(MEM_DECOMMIT)]);
    probe.discard(m, "range with a decommitted page", p, 0x4000);
    probe.discard(m, "decommitted page alone", p + 0x2000, 0x1000);
    api(ctx, m, "VirtualFree", &[p, 0, u64::from(MEM_RELEASE)]);
    probe.discard(m, "freed", p, 0x1000);
    let r = alloc(m, SIZE, MEM_RESERVE);
    probe.discard(m, "reserved only", r, 0x1000);
    api(ctx, m, "VirtualFree", &[r, 0, u64::from(MEM_RELEASE)]);
    let heap = api(ctx, m, "GetProcessHeap", &[]);
    let hblock = api(ctx, m, "HeapAlloc", &[heap, 0, 0x1_0000]);
    probe.discard(m, "heap", (hblock + 0xFFF) & !0xFFF, 0x1000);
    let big = alloc(m, 0x20_0000, MEM_COMMIT | MEM_RESERVE);
    fill(m, big, 0x20_0000);
    probe.discard(m, "2 MiB", big, 0x20_0000);
    probe.out.push(format!("discard 2 MiB: then {}", contents(m, big, 0x20_0000)));
    api(ctx, m, "VirtualFree", &[big, 0, u64::from(MEM_RELEASE)]);
    let u = alloc(m, SIZE, MEM_COMMIT | MEM_RESERVE);
    probe.discard(m, "never touched", u, size);
    probe.out.push(format!("discard never touched: then {}", contents(m, u, SIZE as usize)));
    api(ctx, m, "VirtualFree", &[u, 0, u64::from(MEM_RELEASE)]);

    let offer = |m: &mut dyn GuestMemory, at: u64, size: u64, priority: u64| api(ctx, m, "OfferVirtualMemory", &[at, size, priority]);
    let reclaim = |m: &mut dyn GuestMemory, at: u64, size: u64| api(ctx, m, "ReclaimVirtualMemory", &[at, size]);
    let p = alloc(m, SIZE, MEM_COMMIT | MEM_RESERVE);
    fill(m, p, SIZE as usize);
    for priority in 0..=6 {
        clear_error(ctx, m);
        let ret = offer(m, p, size, priority);
        let error = last_error(ctx, m);
        probe.out.push(format!("offer priority {priority}: ret {ret} err {error}"));
        if ret == 0 {
            probe.query(m, "offered", p);
            let ret = reclaim(m, p, size);
            let error = last_error(ctx, m);
            probe.out.push(format!("reclaim: ret {ret} err {error}; then {}", contents(m, p, SIZE as usize)));
            probe.query(m, "reclaimed", p);
            fill(m, p, SIZE as usize);
        }
    }
    let ret = reclaim(m, p, size);
    let error = last_error(ctx, m);
    probe.out.push(format!("reclaim not offered: ret {ret} err {error}"));
    for (what, at, size) in [("unaligned address", p + 1, 0x1000), ("unaligned size", p, 100), ("size 0", p, 0), ("null", 0, 0x1000)] {
        let ret = offer(m, at, size, 4);
        probe.out.push(format!("offer {what}: ret {ret}"));
    }
    let (first, second) = (offer(m, p, 0x1000, 4), offer(m, p, 0x1000, 4));
    probe.out.push(format!("offer twice: ret {first} {second}"));
    let ret = reclaim(m, p, 0x1000);
    probe.out.push(format!("reclaim once: ret {ret}"));
    let ret = reclaim(m, p + 1, 0x1000);
    probe.out.push(format!("reclaim unaligned address: ret {ret}"));
    protect(m, p, 2);
    let ret = offer(m, p, 0x1000, 4);
    probe.out.push(format!("offer read-only: ret {ret}"));
    protect(m, p, 4);
    let rs = alloc(m, SIZE, MEM_RESERVE);
    let ret = offer(m, rs, 0x1000, 4);
    probe.out.push(format!("offer reserved only: ret {ret}"));
    let ret = reclaim(m, rs, 0x1000);
    probe.out.push(format!("reclaim reserved only: ret {ret}"));
    api(ctx, m, "VirtualFree", &[rs, 0, u64::from(MEM_RELEASE)]);
    let ret = offer(m, p, size + 0x1000, 4);
    probe.out.push(format!("offer past the region: ret {ret}"));
    api(ctx, m, "VirtualFree", &[p, 0, u64::from(MEM_RELEASE)]);
    let ret = offer(m, p, 0x1000, 4);
    probe.out.push(format!("offer freed: ret {ret}"));
    let ret = reclaim(m, p, 0x1000);
    probe.out.push(format!("reclaim freed: ret {ret}"));
    probe.out
}

/// Windows' lines for what `run` does, in its order.
fn windows() -> Vec<String> {
    WINDOWS
        .lines()
        .filter(|l| ["discard ", "offer ", "reclaim", "memory "].iter().any(|p| l.starts_with(p)))
        .filter(|l| !l.contains("the image") && !l.contains("mapped view") && !l.contains("offered memory"))
        .map(str::to_string)
        .collect()
}

#[test]
fn discard_offer_and_reclaim_answer_as_on_windows() {
    for (ctx, mut m) in [x86(), x64()] {
        let ours = run(&ctx, &mut m);
        let theirs = windows();
        for (ours, theirs) in ours.iter().zip(&theirs) {
            assert_eq!(ours, theirs, "{} bit", m.ptr_size() * 8);
        }
        assert_eq!(ours.len(), theirs.len());
    }
}

#[test]
fn an_image_is_not_memory_to_discard() {
    for (ctx, mut m) in [x86(), x64()] {
        let r = api(&ctx, &mut m, "DiscardVirtualMemory", &[0x40_0000, 0x1000]);
        assert_eq!(format!("discard the image: ret {r} err 0"), WINDOWS.lines().find(|l| l.starts_with("discard the image")).unwrap());
    }
}

/// A 64-bit program's reservation above 4 GiB: discarded as zeros there,
/// offered (its pages keep no protection of their own, #522: still
/// read-write to VirtualQuery) and reclaimed, the low memory untouched.
#[test]
fn memory_above_4_gib_is_discarded_and_offered_whole() {
    let (ctx, mut m) = x64();
    let at = 0x2_0000_0000u64;
    let got = api(&ctx, &mut m, "VirtualAlloc", &[at, u64::from(SIZE), u64::from(MEM_COMMIT | MEM_RESERVE), 4]);
    assert_eq!(got, at);
    fill(&mut m, at, SIZE as usize);
    clear_error(&ctx, &mut m);
    assert_eq!(api(&ctx, &mut m, "DiscardVirtualMemory", &[at + 0x1000, 0x2000]), 0);
    assert_eq!(last_error(&ctx, &mut m), 158);
    assert_eq!(contents(&mut m, at + 0x1000, 0x2000), "zero");
    assert_eq!(contents(&mut m, at, 0x1000), "kept");
    assert_eq!(contents(&mut m, at + 0x3000, 0x1000), "kept");
    // Not page-aligned, or past the reservation: refused.
    assert_eq!(api(&ctx, &mut m, "DiscardVirtualMemory", &[at + 1, 0x1000]), 87);
    assert_eq!(api(&ctx, &mut m, "DiscardVirtualMemory", &[at, u64::from(SIZE) + 0x1000]), 87);
    // Offered once, reclaimed once.
    assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[at, 0x1000, 4]), 0);
    assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[at, 0x1000, 4]), 87);
    assert_eq!(api(&ctx, &mut m, "ReclaimVirtualMemory", &[at, 0x2000]), 87);
    assert_eq!(api(&ctx, &mut m, "ReclaimVirtualMemory", &[at, 0x1000]), 0);
    assert_eq!(api(&ctx, &mut m, "ReclaimVirtualMemory", &[at, 0x1000]), 87);
    assert_eq!(contents(&mut m, at, 0x1000), "kept");
    let low: Vec<u64> = m.bytes.range(0x1000..0x1_0000_0000).map(|(&a, _)| a).filter(|a| a & 0xFFFF_FFFF == at & 0xFFFF_FFFF).take(4).collect();
    assert!(low.is_empty(), "written at the low halves: {low:x?}");
}

#[test]
fn heap_pages_are_discarded_offered_reclaimed_and_undone_unless_executable() {
    const MEM_RESET_UNDO: u64 = 0x100_0000;
    for (ctx, mut m) in [x86(), x64()] {
        if m.x64 {
            let (base, size) = (crate::kernel::memory::HEAP64_EXTRA_BASE, crate::kernel::memory::HEAP64_EXTRA_SIZE);
            ctx.shared.borrow_mut().heap.add_range(base, size);
        }
        let heap = api(&ctx, &mut m, "GetProcessHeap", &[]);
        let block = api(&ctx, &mut m, "HeapAlloc", &[heap, 0, 0x1_0000]);
        let at = (block + 0xFFF) & !0xFFF;
        fill(&mut m, at, 0x4000);

        // Discard whole pages of the heap block: zeroes them, undo succeeds.
        clear_error(&ctx, &mut m);
        assert_eq!(api(&ctx, &mut m, "DiscardVirtualMemory", &[at, 0x2000]), 0);
        assert_eq!(last_error(&ctx, &mut m), 158);
        assert_eq!(contents(&mut m, at, 0x2000), "zero");
        assert_eq!(contents(&mut m, at + 0x2000, 0x2000), "kept");
        assert_eq!(api(&ctx, &mut m, "VirtualAlloc", &[at, 0x2000, MEM_RESET_UNDO, 4]), at);

        // Offer and reclaim whole pages of the heap block.
        fill(&mut m, at, 0x4000);
        assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[at, 0x2000, 4]), 0);
        let mut probe = Probe { ctx: &ctx, out: Vec::new() };
        probe.query(&mut m, "offered", at);
        assert_eq!(probe.out.pop().unwrap(), "memory offered: state 1000 protect 1 type 20000");
        assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[at, 0x2000, 4]), 87);
        assert_eq!(api(&ctx, &mut m, "ReclaimVirtualMemory", &[at, 0x2000]), 0);
        probe.query(&mut m, "reclaimed", at);
        assert_eq!(probe.out.pop().unwrap(), "memory reclaimed: state 1000 protect 4 type 20000");
        assert_eq!(contents(&mut m, at, 0x2000), "kept");

        // Offered, undone, then reclaimed: ERROR_BUSY (170), contents kept.
        assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[at, 0x2000, 1]), 0);
        assert_eq!(api(&ctx, &mut m, "VirtualAlloc", &[at, 0x2000, MEM_RESET_UNDO, 4]), at);
        assert_eq!(api(&ctx, &mut m, "ReclaimVirtualMemory", &[at, 0x2000]), 170);
        assert_eq!(contents(&mut m, at, 0x2000), "kept");

        // Once a heap is created with HEAP_CREATE_ENABLE_EXECUTE, untouched
        // heap pages are PAGE_EXECUTE_READWRITE and refused (87), contents kept.
        let untouched = at + 0x2000;
        assert_ne!(api(&ctx, &mut m, "HeapCreate", &[0x4_0000, 0, 0]), 0);
        assert_eq!(api(&ctx, &mut m, "DiscardVirtualMemory", &[untouched, 0x1000]), 87);
        assert_eq!(api(&ctx, &mut m, "OfferVirtualMemory", &[untouched, 0x1000, 4]), 87);
        assert_eq!(contents(&mut m, untouched, 0x1000), "kept");
    }
}
