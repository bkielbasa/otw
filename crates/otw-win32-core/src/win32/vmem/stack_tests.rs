//! HotSpot-style stack guard pages committed, protected, queried and
//! decommitted on a thread's stack (#2935), replaying
//! `testdata/stack2935-windows.txt` (measured by
//! `scripts/windows-oracle/stack2935.c`, Windows Server 2025 and 2022,
//! x86 and x64).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::kernel::memory::{GuestMemoryAt, PageAccess};
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};

const WINDOWS: &str = include_str!("../testdata/stack2935-windows.txt");
const TIB_MAIN: u32 = 0x7000;
const OUT: u64 = 0x9000;

/// A guest address space with real byte storage, mapped ranges, guard-page
/// access tracking, `CreateThread` stack + TEB allocation, and >4 GiB
/// pieces.
struct Env {
    ctx: ApiContext,
    mem: Mem,
}

#[derive(Default)]
struct Mem {
    x64: bool,
    tib: u32,
    next_tid: u32,
    next_va: u32,
    low: BTreeMap<u32, u32>,
    high: BTreeMap<u64, u64>,
    aliases: BTreeMap<u32, (u64, u64)>,
    bytes: BTreeMap<u64, u8>,
    no_access: BTreeSet<u64>,
    tebs: BTreeMap<u32, u32>,
}

impl Mem {
    fn mirrored(&self, va: u64) -> u64 {
        let Ok(low) = u32::try_from(va) else { return va };
        match self.aliases.range(..=low).next_back() {
            Some((&start, &(len, high))) if u64::from(low - start) < len => high + u64::from(low - start),
            _ => va,
        }
    }

    fn free_at(&self, start: u32, size: u32) -> bool {
        let end = u64::from(start) + u64::from(size);
        start >= 0x1_0000 && end <= 0x7FFF_0000 && self.low.iter().all(|(&s, &e)| end <= u64::from(s) || start >= e)
    }
}

impl GuestMemory for Mem {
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
        Some((0..len as u64).map(|i| self.bytes.get(&self.mirrored(va + i)).copied().unwrap_or(0)).collect())
    }

    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            let at = self.mirrored(va + i as u64);
            if b == 0 {
                self.bytes.remove(&at);
            } else {
                self.bytes.insert(at, b);
            }
        }
        Some(())
    }

    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }

    fn current_tib(&self) -> u32 {
        self.tib
    }

    fn thread_teb(&self, id: u32) -> Option<u64> {
        self.tebs.get(&id).map(|&t| u64::from(t))
    }

    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let size = size.checked_next_multiple_of(PAGE)?;
        let mut at = self.next_va.max(preferred).next_multiple_of(GRANULARITY);
        while !self.free_at(at, size) {
            at = at.checked_add(GRANULARITY)?;
        }
        self.low.insert(at, at + size);
        self.next_va = (at + size).next_multiple_of(GRANULARITY);
        Some(at)
    }

    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        if !self.free_at(va, size) {
            return false;
        }
        self.low.insert(va, va + size);
        true
    }

    fn unmap(&mut self, va: u32, _size: u32) -> bool {
        let Some(end) = self.low.remove(&va) else { return false };
        self.bytes.retain(|&at, _| at < u64::from(va) || at >= u64::from(end));
        true
    }

    fn map_shared(&mut self, va: u64, size: u64, alias: Option<u32>) -> bool {
        self.high.insert(va, va + size);
        if let Some(low) = alias {
            self.aliases.insert(low, (size, va));
        }
        true
    }

    fn unmap_shared(&mut self, va: u64) -> bool {
        if let Some((&low, _)) = self.aliases.iter().find(|(_, &(_, high))| high == va) {
            self.aliases.remove(&low);
            self.low.remove(&low);
        }
        let Some(end) = self.high.remove(&va) else { return false };
        self.bytes.retain(|&at, _| at < va || at >= end);
        true
    }

    fn discard_at(&mut self, va: u64, len: usize) -> bool {
        let end = va + len as u64;
        self.bytes.retain(|&at, _| at < va || at >= end);
        true
    }

    fn set_page_access(&mut self, va: u64, size: u64, access: PageAccess) -> bool {
        for page in (va & !0xFFF..va + size).step_by(PAGE as usize) {
            match access {
                PageAccess::NoAccess => self.no_access.insert(page),
                _ => self.no_access.remove(&page),
            };
        }
        true
    }

    fn mapped(&mut self) -> Vec<(u64, u64)> {
        let low = self.low.iter().map(|(&s, &e)| (u64::from(s), u64::from(e) - 1));
        low.chain(self.high.iter().map(|(&s, &e)| (s, e - 1))).collect()
    }

    fn create_thread(&mut self, _entry: u32, _param: u32, stack_size: u32) -> Option<u32> {
        let size = stack_size.max(GRANULARITY).next_multiple_of(PAGE);
        let stack = self.map_region(0x2000_0000, size)?;
        let teb_size = if self.x64 { 0x3000 } else { 0x1000 };
        let teb = self.map_region(0x2000_0000, teb_size)?;
        let id = self.next_tid;
        self.next_tid += 1;
        write_teb(self, teb, u64::from(stack + size), u64::from(stack), u64::from(stack));
        self.tebs.insert(id, teb);
        Some(id)
    }
}

fn write_teb(mem: &mut Mem, teb: u32, base: u64, limit: u64, dealloc: u64) {
    let fields = if mem.x64 { guard::TEB64_FIELDS } else { guard::TEB32_FIELDS };
    let width = if mem.x64 { 8 } else { 4 };
    for (&off, val) in fields[..3].iter().zip([base, limit, dealloc]) {
        let _ = mem.write_bytes(teb + off, &val.to_le_bytes()[..width]);
    }
}

impl Env {
    fn new(x64: bool, stack_low: u32, stack_size: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = x64;
        let mut mem = Mem { x64, tib: TIB_MAIN, next_tid: 2, next_va: 0x3000_0000, ..Mem::default() };
        mem.low.insert(TIB_MAIN, TIB_MAIN + 0x4000);
        assert!(mem.map_exact(stack_low, stack_size));
        write_teb(&mut mem, TIB_MAIN, u64::from(stack_low + stack_size), u64::from(stack_low), u64::from(stack_low));
        mem.tebs.insert(1, TIB_MAIN);
        Self { ctx, mem }
    }

    fn k32(&mut self, name: &str, args: &[u64]) -> u64 {
        let wide = self.mem.x64;
        let a = if wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&v| v as u32).collect::<Vec<_>>()) };
        let out = SystemCalls::call(&self.ctx, &mut self.mem, "KERNEL32.dll", &ImportName::ByName(name.into()), &a, 0)
            .unwrap_or_else(|| panic!("{name} not handled"));
        if wide { out.wide.unwrap_or(u64::from(out.value)) } else { u64::from(out.value) }
    }

    fn ntdll(&mut self, name: &str, args: &[u64]) -> u32 {
        let wide = self.mem.x64;
        let a = if wide { Args::new(args.to_vec(), true) } else { Args::narrow(&args.iter().map(|&v| v as u32).collect::<Vec<_>>()) };
        SystemCalls::call(&self.ctx, &mut self.mem, "ntdll.dll", &ImportName::ByName(name.into()), &a, 0)
            .unwrap_or_else(|| panic!("{name} not handled"))
            .value
    }

    fn last_error(&self) -> u32 {
        self.ctx.shared.borrow().last_error
    }

    fn set_error(&mut self, err: u32) {
        self.ctx.shared.borrow_mut().last_error = err;
    }

    /// VirtualQuery at `va`: (base, alloc_base, alloc_protect, size, state, protect, kind).
    fn vq(&mut self, va: u64) -> [u64; 7] {
        let size_of = if self.mem.x64 { 48u64 } else { 28 };
        assert_eq!(self.k32("VirtualQuery", &[va, OUT, size_of]), size_of);
        let b = self.mem.read_bytes_at(OUT, size_of as usize).unwrap();
        let word = |o: usize| u64::from(u32::from_le_bytes(b[o..o + 4].try_into().unwrap()));
        if self.mem.x64 {
            let wide = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
            [wide(0), wide(8), word(16), wide(24), word(32), word(36), word(40)]
        } else {
            [word(0), word(4), word(8), word(12), word(16), word(20), word(24)]
        }
    }

    /// Walk `[from, window_end)` formatted identically to `stack2935.c`'s `walk_window`.
    fn walk_lines(&mut self, name: &str, origin: u64, dealloc: u64, from: u64, window_end: u64, clip_end: bool) -> Vec<String> {
        let rel_to = |label: &str, val: u64, orig: u64| -> String {
            if val == 0 {
                "0".into()
            } else if val == orig {
                label.into()
            } else if val > orig && val - orig <= 0x40_0000 {
                format!("{label}+0x{:x}", val - orig)
            } else if val < orig && orig - val <= 0x40_0000 {
                format!("{label}-0x{:x}", orig - val)
            } else {
                "other".into()
            }
        };
        let mut out = Vec::new();
        let mut p = from;
        while p < window_end {
            let [rbase, alloc, alloc_prot, rsize, state, prot, kind] = self.vq(p);
            let rend = rbase + rsize;
            let b0 = rel_to(name, rbase, origin);
            let b1 = if clip_end && rend > window_end {
                format!(">{}", rel_to(name, window_end, origin))
            } else {
                rel_to(name, rend, origin)
            };
            let ba = rel_to("dealloc", alloc, dealloc);
            let st = match state as u32 {
                MEM_COMMIT => "commit",
                MEM_RESERVE => "reserve",
                MEM_FREE => "free",
                _ => "?",
            };
            let ty = match kind as u32 {
                MEM_PRIVATE => "private",
                views::MEM_MAPPED => "mapped",
                MEM_IMAGE => "image",
                0 => "0",
                _ => "?",
            };
            out.push(format!("  [{b0}, {b1}) {st} protect=0x{prot:x} alloc={ba} allocprotect=0x{alloc_prot:x} type={ty}"));
            assert!(rend > p, "stuck at {p:#x}");
            p = rend;
        }
        out
    }

    /// Replay `hotspot_cycle(sec, dealloc)` and assert every step matches `stack2935-windows.txt`.
    fn assert_hotspot_cycle(&mut self, sec: &str, dealloc: u64) {
        assert_eq!(self.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x8000, true), win_walk(sec, "initial"), "{sec} initial");

        // VirtualProtect on uncommitted stack pages fails (487) when not a >4 GiB SpiderMonkey region.
        if dealloc <= u64::from(u32::MAX) {
            self.set_error(0);
            let ok = self.k32("VirtualProtect", &[dealloc, 0x4000, 0x104, OUT]);
            let err = if ok != 0 { 0 } else { self.last_error() };
            assert_eq!(format!("ok={ok} err={err}"), win_line(sec, "protect-reserved"), "{sec} protect-reserved");
        }

        // HotSpot commit: VirtualAlloc(dealloc, 0x4000, MEM_COMMIT, PAGE_READWRITE).
        self.set_error(0);
        let got = self.k32("VirtualAlloc", &[dealloc, 0x4000, u64::from(MEM_COMMIT), 0x04]);
        assert_eq!(got, dealloc, "{sec} commit");
        assert_eq!(win_line(sec, "commit"), "ret=dealloc err=0");
        assert_eq!(self.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x8000, true), win_walk(sec, "after-commit"), "{sec} after-commit");

        let _ = self.mem.write_bytes_at(dealloc, &[0x5A; 0x4000]);

        // HotSpot guard: VirtualProtect(dealloc, 0x4000, PAGE_READWRITE | PAGE_GUARD, &old).
        self.set_error(0);
        let _ = self.mem.write_u32_at(OUT, 0xdead);
        let ok = self.k32("VirtualProtect", &[dealloc, 0x4000, 0x104, OUT]);
        let old = self.mem.read_u32_at(OUT).unwrap();
        assert_eq!(format!("ok={ok} old=0x{old:x} err=0"), win_line(sec, "guard"), "{sec} guard");
        for p in (dealloc..dealloc + 0x4000).step_by(PAGE as usize) {
            assert!(self.mem.no_access.contains(&p), "{sec}: guard page {p:#x} protected");
        }
        assert_eq!(self.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x8000, true), win_walk(sec, "after-guard"), "{sec} after-guard");

        // HotSpot teardown: VirtualFree(dealloc, 0x4000, MEM_DECOMMIT).
        self.set_error(0);
        let ok = self.k32("VirtualFree", &[dealloc, 0x4000, u64::from(MEM_DECOMMIT)]);
        let err = if ok != 0 { 0 } else { self.last_error() };
        assert_eq!(format!("ok={ok} err={err}"), win_line(sec, "decommit"), "{sec} decommit");
        assert_eq!(self.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x8000, true), win_walk(sec, "after-decommit"), "{sec} after-decommit");

        // No longer a guard page after MEM_DECOMMIT.
        for p in (dealloc..dealloc + 0x4000).step_by(PAGE as usize) {
            assert!(!self.mem.no_access.contains(&p), "{sec}: guard cleared at {p:#x}");
        }
        assert_eq!(guard::fault(&self.ctx, &mut self.mem, dealloc + 0x10), None, "{sec}: not a guard fault");
        assert_eq!(win_line(sec, "read-decommitted"), "exc=0xc0000005");

        if dealloc <= u64::from(u32::MAX) {
            self.set_error(0);
            let ok = self.k32("VirtualProtect", &[dealloc, 0x4000, 0x04, OUT]);
            let err = if ok != 0 { 0 } else { self.last_error() };
            assert_eq!(format!("ok={ok} err={err}"), win_line(sec, "protect-decommitted"), "{sec} protect-decommitted");
        }

        // Recommit reads as zeros.
        let got = self.k32("VirtualAlloc", &[dealloc, 0x4000, u64::from(MEM_COMMIT), 0x04]);
        assert_eq!(got, dealloc, "{sec} recommit");
        assert_eq!(win_line(sec, "after-recommit"), "pages zero zero zero zero");
        assert!(self.mem.read_bytes_at(dealloc, 0x4000).unwrap().iter().all(|&b| b == 0), "{sec} zeroed");

        let ok = self.k32("VirtualFree", &[dealloc, 0x4000, u64::from(MEM_DECOMMIT)]);
        assert_eq!(format!("ok={ok} err=0"), win_line(sec, "decommit-again"), "{sec} decommit-again");
    }
}

fn win_line(sec: &str, key: &str) -> &'static str {
    let prefix = format!("{sec} {key}: ");
    WINDOWS.lines().find_map(|l| l.strip_prefix(&prefix)).unwrap_or_else(|| panic!("missing {prefix:?}"))
}

fn win_walk(sec: &str, key: &str) -> Vec<&'static str> {
    let header = format!("{sec} {key}:");
    let lines: Vec<&str> = WINDOWS.lines().collect();
    let idx = lines.iter().position(|&l| l == header).unwrap_or_else(|| panic!("missing {header:?}"));
    lines[idx + 1..].iter().copied().take_while(|l| l.starts_with("  [")).collect()
}

#[test]
fn hotspot_stack_guard_lifecycle_matches_windows_on_32_and_64_bit_stacks() {
    for x64 in [false, true] {
        let mut env = Env::new(x64, 0x1000_0000, 0x10_0000);
        env.assert_hotspot_cycle("FIRST", 0x1000_0000);

        // CreateThread worker with 0x40000 reservation.
        let handle = env.k32("CreateThread", &[0, 0x4_0000, 0x40_1000, 0, 0x1_0000, OUT]);
        assert_ne!(handle, 0);
        let tid = env.mem.read_u32_at(OUT).unwrap();
        let worker_teb = env.mem.thread_teb(tid).unwrap() as u32;
        env.mem.tib = worker_teb;
        let dealloc = guard::stack_fields(&mut env.mem).unwrap().deallocation;
        env.assert_hotspot_cycle("WORKER", dealloc);
    }
}

#[test]
fn split_protections_partial_decommits_and_stack_growth_match_windows() {
    for x64 in [false, true] {
        let dealloc = 0x1000_0000u64;
        let mut env = Env::new(x64, dealloc as u32, 0x4_0000);

        assert_eq!(env.k32("VirtualAlloc", &[dealloc, 0x4000, u64::from(MEM_COMMIT), 0x104]), dealloc);
        let ok = env.k32("VirtualProtect", &[dealloc + 0x1000, 0x2000, 0x02, OUT]);
        let old = env.mem.read_u32_at(OUT).unwrap();
        assert_eq!(format!("ok={ok} old=0x{old:x}"), win_line("WORKER", "split-protect"));
        assert_eq!(env.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x5000, true), win_walk("WORKER", "after-split-protect"));

        let ok = env.k32("VirtualFree", &[dealloc + 0x1000, 0x2000, u64::from(MEM_DECOMMIT)]);
        assert_eq!(format!("ok={ok}"), win_line("WORKER", "partial-decommit"));
        assert_eq!(env.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x5000, true), win_walk("WORKER", "after-partial-decommit"));

        let ok = env.k32("VirtualFree", &[dealloc, 0x6000, u64::from(MEM_DECOMMIT)]);
        assert_eq!(format!("ok={ok} err=0"), win_line("WORKER", "mixed-decommit"));
        assert_eq!(env.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x8000, true), win_walk("WORKER", "after-mixed-decommit"));

        let ok = env.k32("VirtualFree", &[dealloc, 0x4000, u64::from(MEM_DECOMMIT)]);
        assert_eq!(format!("ok={ok} err=0"), win_line("WORKER", "reserved-decommit"));

        // Guard page at dealloc+0x7000 touched -> StackLimit moves to dealloc+0x7000;
        // decommitting [dealloc+0x1000, dealloc+0x8000) still finds the stack via DeallocationStack.
        assert_eq!(env.k32("VirtualAlloc", &[dealloc + 0x4000, 0x4000, u64::from(MEM_COMMIT), 0x104]), dealloc + 0x4000);
        assert_eq!(guard::fault(&env.ctx, &mut env.mem, dealloc + 0x7008), Some(0));
        assert_eq!(guard::stack_fields(&mut env.mem).unwrap().limit, dealloc + 0x7000);
        let ok = env.k32("VirtualFree", &[dealloc + 0x1000, 0x7000, u64::from(MEM_DECOMMIT)]);
        assert_eq!(ok, 1, "x64={x64}: decommit after stack growth");
        assert_eq!(env.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x9000, true), win_walk("WORKER", "after-growth-decommit"));
    }
}

#[test]
fn decommitting_and_recommitting_inside_committed_stack_pages_matches_windows() {
    for x64 in [false, true] {
        let dealloc = 0x1000_0000u64;
        let base = dealloc + 0x10_0000;
        let limit = base - 0x2_0000;
        let slice = limit + 0x2000;
        let mut env = Env::new(x64, dealloc as u32, 0x10_0000);
        write_teb(&mut env.mem, TIB_MAIN, base, limit, dealloc);

        assert_eq!(env.walk_lines("limit", limit, dealloc, limit, limit + 0x8000, true), win_walk("COMMITTED", "initial"));
        let _ = env.mem.write_bytes_at(slice, &[0x77; 0x4000]);

        let ok = env.k32("VirtualProtect", &[slice, 0x4000, 0x104, OUT]);
        let old = env.mem.read_u32_at(OUT).unwrap();
        assert_eq!(format!("ok={ok} old=0x{old:x}"), win_line("COMMITTED", "guard"));
        assert_eq!(env.walk_lines("limit", limit, dealloc, limit, limit + 0x8000, true), win_walk("COMMITTED", "after-guard"));

        let ok = env.k32("VirtualFree", &[slice, 0x4000, u64::from(MEM_DECOMMIT)]);
        assert_eq!(ok, 1);
        assert_eq!(env.walk_lines("limit", limit, dealloc, limit, limit + 0x8000, true), win_walk("COMMITTED", "after-decommit"));

        let got = env.k32("VirtualAlloc", &[slice, 0x4000, u64::from(MEM_COMMIT), 0x04]);
        assert_eq!(got, slice);
        assert!(env.mem.read_bytes_at(slice, 0x4000).unwrap().iter().all(|&b| b == 0));
        assert_eq!(env.walk_lines("limit", limit, dealloc, limit, limit + 0x8000, true), win_walk("COMMITTED", "after-recommit-walk"));
    }
}

#[test]
fn unaligned_ranges_and_nt_virtual_memory_calls_on_stack_match_windows() {
    for x64 in [false, true] {
        let dealloc = 0x1000_0000u64;
        let mut env = Env::new(x64, dealloc as u32, 0x4_0000);

        assert_eq!(env.k32("VirtualAlloc", &[dealloc + 0x800, 0x1000, u64::from(MEM_COMMIT), 0x04]), dealloc);
        assert_eq!(env.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x4000, true), win_walk("UNALIGNED", "after-commit"));

        let ok = env.k32("VirtualProtect", &[dealloc + 0x800, 0x1000, 0x02, OUT]);
        let old = env.mem.read_u32_at(OUT).unwrap();
        assert_eq!(format!("ok={ok} old=0x{old:x}"), win_line("UNALIGNED", "protect"));
        assert_eq!(env.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x4000, true), win_walk("UNALIGNED", "after-protect"));

        assert_eq!(env.k32("VirtualFree", &[dealloc + 0x800, 0x1000, u64::from(MEM_DECOMMIT)]), 1);
        assert_eq!(env.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x4000, true), win_walk("UNALIGNED", "after-decommit"));

        // NtAllocateVirtualMemory / NtProtectVirtualMemory / NtFreeVirtualMemory out parameters.
        let p_base = OUT + 0x100;
        let p_size = OUT + 0x110;
        let p_old = OUT + 0x120;

        let _ = env.mem.write_ptr_at(p_base, dealloc + 0x800);
        let _ = env.mem.write_ptr_at(p_size, 0x1000);
        let st = env.ntdll("NtAllocateVirtualMemory", &[u64::MAX, p_base, 0, p_size, u64::from(MEM_COMMIT), 0x04]);
        assert_eq!(st, 0);
        assert_eq!((env.mem.read_ptr_at(p_base).unwrap(), env.mem.read_ptr_at(p_size).unwrap()), (dealloc, 0x2000));
        assert_eq!(win_line("NT", "alloc"), "status=0x00000000 base=dealloc size=0x2000");

        let _ = env.mem.write_ptr_at(p_base, dealloc + 0x800);
        let _ = env.mem.write_ptr_at(p_size, 0x1000);
        let _ = env.mem.write_u32_at(p_old, 0);
        let st = env.ntdll("NtProtectVirtualMemory", &[u64::MAX, p_base, p_size, 0x104, p_old]);
        assert_eq!(st, 0);
        assert_eq!((env.mem.read_ptr_at(p_base).unwrap(), env.mem.read_ptr_at(p_size).unwrap(), env.mem.read_u32_at(p_old).unwrap()), (dealloc, 0x2000, 0x04));
        assert_eq!(win_line("NT", "protect"), "status=0x00000000 base=dealloc size=0x2000 old=0x4");

        let _ = env.mem.write_ptr_at(p_base, dealloc + 0x800);
        let _ = env.mem.write_ptr_at(p_size, 0x1000);
        let st = env.ntdll("NtFreeVirtualMemory", &[u64::MAX, p_base, p_size, u64::from(MEM_DECOMMIT)]);
        assert_eq!(st, 0);
        assert_eq!((env.mem.read_ptr_at(p_base).unwrap(), env.mem.read_ptr_at(p_size).unwrap()), (dealloc, 0x2000));
        assert_eq!(win_line("NT", "decommit"), "status=0x00000000 base=dealloc size=0x2000");
        assert_eq!(env.walk_lines("dealloc", dealloc, dealloc, dealloc, dealloc + 0x4000, true), win_walk("NT", "after-decommit"));
    }
}

#[test]
fn secondary_thread_cross_thread_decommit_size_zero_and_refusals_match_windows() {
    for x64 in [false, true] {
        let mut env = Env::new(x64, 0x1000_0000, 0x10_0000);
        let handle = env.k32("CreateThread", &[0, 0x4_0000, 0x40_1000, 0, 0x1_0000, OUT]);
        assert_ne!(handle, 0);
        let tid = env.mem.read_u32_at(OUT).unwrap();
        let worker_teb = env.mem.thread_teb(tid).unwrap() as u32;
        let w_dealloc = if x64 {
            env.mem.read_u64(worker_teb + guard::TEB64_FIELDS[2]).unwrap()
        } else {
            u64::from(env.mem.read_u32(worker_teb + guard::TEB32_FIELDS[2]).unwrap())
        };

        // Main thread (tib = TIB_MAIN) operates on the worker's stack before the worker runs.
        env.assert_hotspot_cycle("CROSS", w_dealloc);

        let check_refuse = |env: &mut Env, label: &str, addr: u64, size: u64, kind: u32| {
            env.set_error(0xdead);
            let ok = env.k32("VirtualFree", &[addr, size, u64::from(kind)]);
            let err = if ok != 0 { 0 } else { env.last_error() };
            let want = win_line("REFUSE", label);
            let want_vf = want.split(" nt=").next().unwrap();
            assert_eq!(format!("vf_ok={ok} vf_err={err}"), want_vf, "x64={x64} {label}");
        };

        check_refuse(&mut env, "decommit-size0-interior", w_dealloc + 0x1000, 0, MEM_DECOMMIT);
        check_refuse(&mut env, "release-size0-interior", w_dealloc + 0x1000, 0, MEM_RELEASE);
        check_refuse(&mut env, "release-sized-base", w_dealloc, 0x4000, MEM_RELEASE);
        check_refuse(&mut env, "release-sized-interior", w_dealloc + 0x1000, 0x1000, MEM_RELEASE);
        check_refuse(&mut env, "both-flags", w_dealloc, 0x1000, MEM_DECOMMIT | MEM_RELEASE);
        check_refuse(&mut env, "zero-flags", w_dealloc, 0x1000, 0);
        check_refuse(&mut env, "zero-flags-size0", w_dealloc, 0, 0);
        check_refuse(&mut env, "null-decommit", 0, 0x1000, MEM_DECOMMIT);
        check_refuse(&mut env, "null-release", 0, 0, MEM_RELEASE);

        // Past StackBase into free memory, and into an adjacent reservation.
        let r1 = 0x5000_0000u32;
        let r2 = 0x5002_0000u32;
        assert!(env.mem.map_exact(r1, 0x1_0000));
        assert!(env.mem.map_exact(r2, 0x1_0000));
        assert_eq!(env.k32("VirtualAlloc", &[u64::from(r2 + 0x1_0000), 0x1_0000, u64::from(MEM_RESERVE | MEM_COMMIT), 0x04]), u64::from(r2 + 0x1_0000));
        write_teb(&mut env.mem, TIB_MAIN, u64::from(r1 + 0x1_0000), u64::from(r1 + 0xC000), u64::from(r1));
        check_refuse(&mut env, "decommit-into-free", u64::from(r1 + 0xF000), 0x2000, MEM_DECOMMIT);

        write_teb(&mut env.mem, TIB_MAIN, u64::from(r2 + 0x1_0000), u64::from(r2), u64::from(r2));
        check_refuse(&mut env, "decommit-across-two", u64::from(r2 + 0xF000), 0x2000, MEM_DECOMMIT);

        // VirtualFree(dealloc, 0, MEM_DECOMMIT) at AllocationBase decommits the whole stack.
        write_teb(&mut env.mem, TIB_MAIN, u64::from(r1 + 0x1_0000), u64::from(r1 + 0xC000), u64::from(r1));
        assert_eq!(env.k32("VirtualAlloc", &[u64::from(r1), 0x4000, u64::from(MEM_COMMIT), 0x04]), u64::from(r1));
        let ok = env.k32("VirtualFree", &[u64::from(r1), 0, u64::from(MEM_DECOMMIT)]);
        assert_eq!(format!("ok={ok} err=0"), win_line("WHOLE", "decommit-size0-at-base"));
        assert_eq!(env.walk_lines("dealloc", u64::from(r1), u64::from(r1), u64::from(r1), u64::from(r1 + 0x1_0000), false), win_walk("WHOLE", "after-size0-decommit"));
    }
}

#[test]
fn high_stack_above_4_gib_guard_lifecycle_and_refusals_match_windows() {
    let mut env = Env::new(true, 0x1000_0000, 0x10_0000);
    let high = 0x6_0000_0000u64;
    assert_eq!(env.k32("VirtualAlloc", &[high, 0x10_0000, u64::from(MEM_RESERVE), 0x04]), high);
    assert_eq!(env.k32("VirtualAlloc", &[high + 0xF_0000, 0x1_0000, u64::from(MEM_COMMIT), 0x04]), high + 0xF_0000);
    assert_eq!(env.k32("VirtualAlloc", &[high + 0xED000, 0x3000, u64::from(MEM_COMMIT), 0x104]), high + 0xED000);
    write_teb(&mut env.mem, TIB_MAIN, high + 0x10_0000, high + 0xF_0000, high);

    env.assert_hotspot_cycle("HIGH64", high);

    for (label, addr, size, kind) in [
        ("decommit-size0-interior", high + 0x1000, 0, MEM_DECOMMIT),
        ("release-size0-interior", high + 0x1000, 0, MEM_RELEASE),
        ("release-sized-base", high, 0x4000, MEM_RELEASE),
        ("both-flags", high, 0x1000, MEM_DECOMMIT | MEM_RELEASE),
        ("zero-flags", high, 0x1000, 0),
    ] {
        env.set_error(0xdead);
        let ok = env.k32("VirtualFree", &[addr, size, u64::from(kind)]);
        let err = if ok != 0 { 0 } else { env.last_error() };
        let want_vf = win_line("HIGH64_REFUSE", label).split(" nt=").next().unwrap();
        assert_eq!(format!("vf_ok={ok} vf_err={err}"), want_vf, "{label}");
    }
}

#[test]
fn virtual_protect_on_a_stack_page_updates_dep_executability_and_decommit_clears_it() {
    let dealloc = 0x1000_0000u64;
    let thunk_page = dealloc + 0x2_0000;
    let mut env = Env::new(true, dealloc as u32, 0x4_0000);

    // PAGE_EXECUTE_READWRITE on a committed stack page allows execution;
    // PAGE_READWRITE and MEM_DECOMMIT disallow it.
    assert_eq!(env.k32("VirtualProtect", &[thunk_page, 0x1000, 0x40, OUT]), 1);
    assert_eq!(executable(&env.ctx, &mut env.mem, thunk_page + 0x20), Some(true));

    assert_eq!(env.k32("VirtualProtect", &[thunk_page, 0x1000, 0x04, OUT]), 1);
    assert_eq!(executable(&env.ctx, &mut env.mem, thunk_page + 0x20), Some(false));

    assert_eq!(env.k32("VirtualProtect", &[thunk_page, 0x1000, 0x20, OUT]), 1);
    assert_eq!(executable(&env.ctx, &mut env.mem, thunk_page + 0x20), Some(true));

    assert_eq!(env.k32("VirtualFree", &[thunk_page, 0x1000, u64::from(MEM_DECOMMIT)]), 1);
    assert_eq!(executable(&env.ctx, &mut env.mem, thunk_page + 0x20), Some(false));
}
