//! Where a view goes (#1409), replayed against what Windows printed for
//! `scripts/windows-oracle/view1409.c` (`testdata/view1409-windows-x64.txt`
//! and `-x86.txt`): every view, in a 32-bit program too, is an allocation
//! of its own on 64 KiB, given back whole by UnmapViewOfFile at any
//! address in it; an offset or an address not on 64 KiB is
//! ERROR_MAPPED_ALIGNMENT, an address taken ERROR_INVALID_ADDRESS. A
//! file's mapping, the paging file's and a named one of the paging file
//! (#1482: the sections processes share, `ipc`) alike.
//!
//! Left out, on both sides: the `next granule` part (whether the granule
//! after a view is free depends on what else the process mapped there:
//! Windows printed both answers).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const X64: &str = include_str!("../testdata/view1409-windows-x64.txt");
const X86: &str = include_str!("../testdata/view1409-windows-x86.txt");

const FILE_SIZE: u32 = 0x3_0000;
const MEM_COMMIT: u64 = 0x1000;
const MEM_RESERVE: u64 = 0x2000;
const MEM_RELEASE: u64 = 0x8000;

impl Probe<'_> {
    /// The probe's `query`: VirtualQuery at `at`, offsets from `base`.
    fn place_q(&mut self, label: &str, base: u64, at: u64) {
        self.m.write_bytes(MBI, &[0; 48]).unwrap();
        let size = self.mbi_size();
        let (got, error) = self.k32("VirtualQuery", &[at, u64::from(MBI), size]);
        if got == 0 {
            self.push(&format!("; {label} err {error}"));
            return;
        }
        let m = self.read_mbi();
        self.push(&format!("; {label} b+0x{:X}", m[0] - base));
        if m[4] == 0x1_0000 {
            self.push(" free");
            return;
        }
        self.push(&format!(" a=b+0x{:X} ap 0x{:X} size 0x{:X} state 0x{:X} prot 0x{:X} type 0x{:X}", m[1] - base, m[2], m[3], m[4], m[5], m[6]));
    }

    fn free_address(&mut self, size: u64) -> u64 {
        let at = self.k32("VirtualAlloc", &[0, size, MEM_RESERVE, 1]).0;
        assert_ne!(at, 0);
        self.k32("VirtualFree", &[at, 0, MEM_RELEASE]);
        at
    }

    fn map_ex(&mut self, h: u64, offset: u32, length: u32, at: u64) -> (u64, u32) {
        self.k32("MapViewOfFileEx", &[h, u64::from(FILE_MAP_READ), 0, u64::from(offset), u64::from(length), at])
    }

    fn offsets(&mut self, out: &mut Vec<String>, kind: &str, h: u64) {
        self.push(&format!("offsets {kind}:"));
        for offset in [0, 0x10, 0x1000, 0x8000, 0x1_0000, 0x1_1000, 0x2_0000] {
            match self.map(h, FILE_MAP_READ, offset, 0x100) {
                (0, error) => self.push(&format!("; 0x{offset:X} err {error}")),
                (v, _) => {
                    self.push(&format!("; 0x{offset:X} ok on64k {}", u8::from(v & 0xFFFF == 0)));
                    self.unmap(v);
                }
            }
        }
        self.end(out);
    }

    fn addresses(&mut self, out: &mut Vec<String>, kind: &str, h: u64) {
        self.push(&format!("addresses {kind}:"));
        for offset in [0u64, 0x10, 0x1000, 0x8000, 0x1_0000] {
            let r = self.free_address(0x4_0000);
            match self.map_ex(h, 0, 0x100, r + offset) {
                (0, error) => self.push(&format!("; r+0x{offset:X} err {error}")),
                (v, _) => {
                    self.push(&format!("; r+0x{offset:X} ok at r+0x{:X}", v - r));
                    self.unmap(v);
                }
            }
        }
        let r = self.free_address(0x4_0000);
        let taken = self.k32("VirtualAlloc", &[r, 0x1000, MEM_RESERVE | MEM_COMMIT, 4]).0;
        self.push(&format!("; on a VirtualAlloc {}", if taken == r { "" } else { "(not placed) " }));
        match self.map_ex(h, 0, 0x100, r) {
            (0, error) => self.push(&format!("err {error}")),
            (v, _) => {
                self.push(&format!("ok at r+0x{:X}", v - r));
                self.unmap(v);
            }
        }
        self.k32("VirtualFree", &[taken, 0, MEM_RELEASE]);
        let first = self.map(h, FILE_MAP_READ, 0, 0x100).0;
        match self.map_ex(h, 0, 0x100, first + 0x1_0000) {
            (0, error) => self.push(&format!("; next granule err {error}")),
            (v, _) => {
                self.push(if v == first + 0x1_0000 { "; next granule ok at b+0x10000" } else { "; next granule ok elsewhere" });
                self.unmap(v);
            }
        }
        self.push("; on another view ");
        match self.map_ex(h, 0, 0x100, first) {
            (0, error) => self.push(&format!("err {error}")),
            (v, _) => {
                self.push(&format!("ok at b+0x{:X}", v - first));
                self.unmap(v);
            }
        }
        self.unmap(first);
        self.end(out);
    }

    fn small(&mut self, out: &mut Vec<String>, kind: &str, h: u64) {
        let b = self.map(h, FILE_MAP_READ, 0, 0x100).0;
        self.push(&format!("small {kind}: on64k {}", u8::from(b & 0xFFFF == 0)));
        self.place_q("base", b, b);
        self.place_q("inner", b, b + 0x80);
        self.place_q("after", b, b + 0x1000);
        self.place_q("granule end", b, b + 0xF000);
        match self.k32("VirtualAlloc", &[b + 0x2000, 0x1000, MEM_RESERVE | MEM_COMMIT, 4]) {
            (0, error) => self.push(&format!("; alloc in granule err {error}")),
            (at, _) => {
                self.push(&format!("; alloc in granule ok at b+0x{:X}", at - b));
                self.k32("VirtualFree", &[at, 0, MEM_RELEASE]);
            }
        }
        self.unmap(b);
        self.place_q("unmapped", b, b);
        self.end(out);
    }

    fn unmaps(&mut self, out: &mut Vec<String>, kind: &str, h: u64) {
        self.push(&format!("unmap {kind}:"));
        for offset in [0x10u64, 0x1000, 0x8000] {
            let b = self.map(h, FILE_MAP_READ, 0, 0x1_0000).0;
            let (done, error) = self.k32("UnmapViewOfFile", &[b + offset]);
            self.push(&format!("; b+0x{offset:X} {}", if done != 0 { "ok".to_string() } else { format!("err {error}") }));
            self.place_q("then", b, b);
            if done == 0 {
                self.unmap(b);
            }
        }
        let b = self.map(h, FILE_MAP_READ, 0, 0x1_0000).0;
        let told = |(done, error): (u64, u32)| format!("{} {error}", if done != 0 { "ok" } else { "err" });
        let past = told(self.k32("UnmapViewOfFile", &[b + 0x1_0000]));
        self.push(&format!("; past end {past}"));
        self.unmap(b);
        let null = told(self.k32("UnmapViewOfFile", &[0]));
        self.push(&format!("; null {null}"));
        let heap = told(self.k32("UnmapViewOfFile", &[u64::from(HEAP)]));
        self.push(&format!("; heap block {heap}"));
        let private = self.k32("VirtualAlloc", &[0, 0x1000, MEM_RESERVE | MEM_COMMIT, 4]).0;
        let virtual_alloc = told(self.k32("UnmapViewOfFile", &[private]));
        self.push(&format!("; virtualalloc {virtual_alloc}"));
        self.k32("VirtualFree", &[private, 0, MEM_RELEASE]);
        self.end(out);
    }

    /// 1,000 small views: each in a 64 KiB granule of its own, and all the
    /// address space they took given back.
    fn many(&mut self, out: &mut Vec<String>, kind: &str, h: u64) {
        let before = self.m.mapped();
        let views: Vec<u64> = (0..1000).map(|_| self.map(h, FILE_MAP_READ, 0, 0x40).0).collect();
        let mapped = views.iter().filter(|&&v| v != 0).count();
        let aligned = views.iter().filter(|&&v| v != 0 && v & 0xFFFF == 0).count();
        let mut granules: Vec<u64> = views.iter().filter(|&&v| v != 0).map(|v| v >> 16).collect();
        granules.sort_unstable();
        let same = granules.windows(2).filter(|pair| pair[0] == pair[1]).count();
        let unmapped = views.iter().filter(|&&v| v != 0 && self.k32("UnmapViewOfFile", &[v]).0 != 0).count();
        self.push(&format!("many {kind}: mapped {mapped} on64k {aligned} same-granule {same} unmapped {unmapped}"));
        self.end(out);
        assert_eq!(self.m.mapped(), before, "{kind}: address space taken by views not given back");
    }

    /// A section name of this process alone (sections with a name are
    /// every test's), written at NAME_AT for CreateFileMappingW.
    fn section_name(&mut self, what: &str) -> String {
        let pid = self.ctx.shared.borrow().pid;
        format!("Local\\{what}-{pid}-{}", self.wide)
    }

    fn put_name(&mut self, name: &str) {
        let wide: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        self.m.write_bytes(NAME_AT, &wide).unwrap();
    }

    /// CreateFileMappingW of the paging file with a name.
    fn make_named(&mut self, protect: u32, size: u32, name: &str) -> u64 {
        self.put_name(name);
        let me = self.me();
        self.k32("CreateFileMappingW", &[me, 0, u64::from(protect), 0, u64::from(size), u64::from(NAME_AT)]).0
    }

    /// The probe's `twice named`: the section mapped through its handle
    /// and through OpenFileMapping's: two views on 64 KiB, the same memory.
    fn twice(&mut self, out: &mut Vec<String>, h: u64, name: &str) {
        self.put_name(name);
        let opened = self.k32("OpenFileMappingW", &[u64::from(0xF_001Fu32), 0, u64::from(NAME_AT)]).0;
        let one = self.map(h, FILE_MAP_WRITE, 0, 0x100).0;
        let two = self.map(opened, FILE_MAP_WRITE, 0, 0x100).0;
        let mut shared = false;
        if one != 0 && two != 0 {
            self.m.write_bytes(one as u32 + 0x10, b"Q").unwrap();
            shared = self.m.read_bytes(two as u32 + 0x10, 1).unwrap() == b"Q";
        }
        let on64k = |v: u64| u8::from(v != 0 && v & 0xFFFF == 0);
        self.push(&format!("twice named: one on64k {} two on64k {} apart {} shared {}", on64k(one), on64k(two), u8::from(one != 0 && two != 0 && one != two), u8::from(shared)));
        self.end(out);
        for view in [one, two] {
            if view != 0 {
                self.unmap(view);
            }
        }
        self.close(opened);
    }
}

/// Where the probe's section names go.
const NAME_AT: u32 = 0x3000;

/// The probe's lines of OTW's answers for a 64-bit or a 32-bit program.
fn placement_lines(wide: bool) -> Vec<String> {
    let (ctx, mut memory, _dir) = process(wide, FILE_SIZE as usize);
    let mut p = Probe { ctx: &ctx, m: &mut memory, wide, line: String::new() };
    let file = p.make(u64::from(FILE), PAGE_READWRITE, 0);
    let paging = p.make(p.me(), PAGE_READWRITE, FILE_SIZE);
    // (#1482) A named section of the paging file, as processes share.
    let name = p.section_name("view1482");
    let named = p.make_named(PAGE_READWRITE, FILE_SIZE, &name);
    assert!(file != 0 && paging != 0 && named != 0);
    let mut out = vec!["system: page 0x1000 granularity 0x10000".to_string()];
    for (kind, h) in [("file", file), ("paging", paging), ("named", named)] {
        p.offsets(&mut out, kind, h);
        p.addresses(&mut out, kind, h);
        p.small(&mut out, kind, h);
        p.unmaps(&mut out, kind, h);
        p.many(&mut out, kind, h);
    }
    p.twice(&mut out, named, &name);
    p.close(named);
    p.close(paging);
    p.close(file);
    out
}

/// A line as compared: without its `next granule` part.
fn placement_compared(line: &str) -> String {
    line.split("; ").filter(|part| !part.starts_with("next granule")).collect::<Vec<_>>().join("; ")
}

fn placement_replay(wide: bool, windows: &str) {
    let ours = placement_lines(wide);
    let windows: Vec<&str> = windows.lines().collect();
    let differ: Vec<String> = ours
        .iter()
        .zip(&windows)
        .map(|(o, w)| (placement_compared(o), placement_compared(w)))
        .filter(|(o, w)| o != w)
        .map(|(o, w)| format!("\n ours: {o}\n Windows: {w}"))
        .collect();
    assert!(differ.is_empty(), "{} lines differ:{}", differ.len(), differ.concat());
    assert_eq!(ours.len(), windows.len());
}

#[test]
fn a_64_bit_programs_views_are_placed_as_on_windows() {
    placement_replay(true, X64);
}

#[test]
fn a_32_bit_programs_views_are_placed_as_on_windows() {
    placement_replay(false, X86);
}

/// The bug of #1409: a 32-bit program's view of a file was a block of its
/// heap, sharing pages with the blocks around it, so VirtualProtect on the
/// view changed their rights, and a read-only view smaller than a page was
/// never read-only. Now the view is memory of its own: protected, it
/// faults on a write, the heap blocks mapped before and after it do not.
#[test]
fn protecting_a_view_leaves_the_heap_around_it_alone() {
    for wide in [false, true] {
        let (ctx, mut memory, _dir) = process(wide, 0x1_0000);
        let mut p = Probe { ctx: &ctx, m: &mut memory, wide, line: String::new() };
        let h = p.make(u64::from(FILE), PAGE_READWRITE, 0);
        let before = p.ctx.shared.borrow_mut().heap.alloc(0x40).unwrap();
        let read = p.map(h, FILE_MAP_READ, 0, 0x100).0 as u32;
        let write = p.map(h, FILE_MAP_WRITE, 0, 0x100).0 as u32;
        let after = p.ctx.shared.borrow_mut().heap.alloc(0x40).unwrap();
        let heap = crate::kernel::memory::HEAP_BASE..crate::kernel::memory::HEAP_BASE + crate::kernel::memory::HEAP_SIZE;
        for view in [read, write] {
            assert_eq!(view % 0x1_0000, 0, "{wide}: on 64 KiB");
            assert!(!heap.contains(&view), "{wide}: {view:#x} is no heap block");
        }
        assert!(!p.m.program_write(read + 0x10, &[1]), "{wide}: a read-only view smaller than a page faults on a write");
        assert_eq!(p.virtual_protect(u64::from(write), 0x100, PAGE_READONLY), Ok(PAGE_READWRITE));
        assert!(!p.m.program_write(write + 0x10, &[1]), "{wide}: protected read-only");
        for block in [before, after] {
            assert_eq!(p.m.access_at(block), crate::kernel::memory::PageAccess::ReadWrite, "{wide}: {block:#x}");
            assert!(p.m.program_write(block, &[1; 0x40]), "{wide}: the heap block is written");
        }
        p.unmap(u64::from(read));
        p.unmap(u64::from(write));
        p.close(h);
    }
}

/// NtMapViewOfSection with a base address asked for (a file's section):
/// the view is there, as MapViewOfFileEx's is.
#[test]
fn a_view_is_mapped_where_the_program_asks() {
    for wide in [false, true] {
        let (ctx, mut memory, _dir) = process(wide, 0x1_0000);
        let mut p = Probe { ctx: &ctx, m: &mut memory, wide, line: String::new() };
        let h = p.make(u64::from(FILE), PAGE_READWRITE, 0);
        let r = p.free_address(0x2_0000);
        p.put_ptr(BASE_AT, r + 0x1_0000);
        for at in [SIZE_AT, OFFSET_AT] {
            p.m.write_bytes(at, &[0; 8]).unwrap();
        }
        let me = p.me();
        let args = [h, me, u64::from(BASE_AT), 0, 0, u64::from(OFFSET_AT), u64::from(SIZE_AT), 2, 0, u64::from(PAGE_READONLY)];
        assert_eq!(p.call("ntdll.dll", "NtMapViewOfSection", &args).0, 0, "{wide}");
        assert_eq!(p.ptr(BASE_AT), r + 0x1_0000, "{wide}");
        assert_eq!(p.m.read_bytes((r + 0x1_0000) as u32, 1).unwrap(), vec![0x5A], "{wide}: the file's bytes");
        p.unmap(r + 0x1_0000);
        p.close(h);
    }
}

/// #1482: a named section's views mapped and unmapped 1,000 times, one at
/// a time, each on 64 KiB, and all the address space given back, in 32-
/// and 64-bit programs (and a SEC_RESERVE section's too).
#[test]
fn a_thousand_views_of_a_shared_section_give_their_address_space_back() {
    const SEC_RESERVE: u32 = 0x400_0000;
    for wide in [false, true] {
        let (ctx, mut memory, _dir) = process(wide, 0x1_0000);
        let mut p = Probe { ctx: &ctx, m: &mut memory, wide, line: String::new() };
        for protect in [PAGE_READWRITE, PAGE_READWRITE | SEC_RESERVE] {
            let name = p.section_name(&format!("cycles1482-{protect:x}"));
            let h = p.make_named(protect, 0x2_0000, &name);
            assert_ne!(h, 0, "{wide} {protect:#x}");
            let before = p.m.mapped();
            for cycle in 0..1000 {
                let (view, error) = p.map(h, FILE_MAP_WRITE, 0, 0x1_8000);
                assert!(view != 0 && view & 0xFFFF == 0, "{wide} {protect:#x} cycle {cycle}: {view:#x} error {error}");
                assert_eq!(p.k32("UnmapViewOfFile", &[view + 0x1_0000]).0, 1, "{wide} {protect:#x} cycle {cycle}: unmapped at an address inside");
            }
            assert_eq!(p.m.mapped(), before, "{wide} {protect:#x}: address space not given back");
            p.close(h);
        }
    }
}

/// #1482: two processes map a named section of the paging file: each
/// view an allocation of its own on 64 KiB (VirtualQuery: MEM_MAPPED, its
/// own allocation base), the same memory both ways.
#[test]
fn two_processes_share_a_named_sections_views_on_64_kib() {
    for wide in [false, true] {
        let (first, mut fm, _d1) = process(wide, 0x1000);
        let (second, mut sm, _d2) = process(wide, 0x1000);
        let mut a = Probe { ctx: &first, m: &mut fm, wide, line: String::new() };
        let name = a.section_name("share1482");
        let mine = a.make_named(PAGE_READWRITE, 0x1_0000, &name);
        // Something below where views go, so the next free page is not on 64 KiB.
        a.k32("VirtualAlloc", &[0, 0x1000, MEM_RESERVE | MEM_COMMIT, 4]);
        let here = a.map(mine, FILE_MAP_WRITE, 0, 0x2000).0;
        assert!(here != 0 && here & 0xFFFF == 0, "{wide}: {here:#x}");
        assert!(a.m.program_write(here as u32 + 0x10, b"first"));
        let mut b = Probe { ctx: &second, m: &mut sm, wide, line: String::new() };
        let theirs = b.make_named(PAGE_READWRITE, 0x1_0000, &name);
        assert_eq!(second.shared.borrow().last_error, 183, "{wide}: ERROR_ALREADY_EXISTS");
        let there = b.map(theirs, FILE_MAP_WRITE, 0, 0).0;
        assert!(there != 0 && there & 0xFFFF == 0, "{wide}: {there:#x}");
        assert_eq!(b.m.read_bytes(there as u32 + 0x10, 5).unwrap(), b"first", "{wide}");
        assert!(b.m.program_write(there as u32 + 0x20, b"second"));
        b.unmap(there);
        b.close(theirs);
        let mut a = Probe { ctx: &first, m: &mut fm, wide, line: String::new() };
        assert_eq!(a.m.read_bytes(here as u32 + 0x20, 6).unwrap(), b"second", "{wide}: the same memory both ways");
        let mut out = Vec::new();
        a.place_q("view", here, here + 0x1800);
        a.end(&mut out);
        assert_eq!(out[0], "; view b+0x1000 a=b+0x0 ap 0x4 size 0x1000 state 0x1000 prot 0x4 type 0x40000", "{wide}");
        a.unmap(here);
        a.close(mine);
    }
}
