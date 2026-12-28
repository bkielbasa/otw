//! MapViewOfFile3, MapViewOfFile3FromApp, MapViewOfFileNuma2 and
//! MapViewOfFile2 called by a 32-bit program (#2452): the offset is a
//! ULONG64, two of the caller's stack dwords (low half first), so the
//! functions remove ten, ten, nine and eight dwords, and what follows the
//! offset is read one dword later than its place in the argument list.
//!
//! Against what Windows printed: `testdata/xmap2349-windows.txt` and
//! `testdata/xmap2406-windows.txt` (the 32-bit builds printed the same
//! lines), and `testdata/xview32-2452-windows.txt` for an offset of
//! 4 GiB and more (the probe `scripts/windows-oracle/resenum2450.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{after, number, part, Proc, BUFFER, UNTOUCHED};
use crate::kernel::memory::GuestMemory;
use crate::kernel::pe::ImportName;
use crate::kernel::syscall::{Args, SystemCalls};

const WINDOWS_2349: &str = include_str!("testdata/xmap2349-windows.txt");
const WINDOWS_2406: &str = include_str!("testdata/xmap2406-windows.txt");
const WINDOWS_2452: &str = include_str!("testdata/xview32-2452-windows.txt");

/// A 32-bit process's handle of itself.
const ME: u32 = u32::MAX;

fn line(of: &'static str, label: &str) -> &'static str {
    of.lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| line.strip_prefix(label).and_then(|rest| rest.strip_prefix(": ")))
        .unwrap_or_else(|| panic!("no line {label:?}"))
}

/// What a 32-bit call of KERNELBASE's `name` with the stack dwords
/// `slots` did: its value, the last error ([`UNTOUCHED`] before) and the
/// dwords it removed. The count the CPU hook reads is `slots`' length.
fn call32(p: &mut Proc, name: &str, slots: &[u32]) -> (u32, u32, usize) {
    assert!(!p.wide);
    let import = ImportName::ByName(name.into());
    let counted = SystemCalls::arg_count(&p.ctx, "kernelbase.dll", &import).unwrap_or_else(|| panic!("{name} has no count"));
    assert_eq!(counted, slots.len(), "{name}'s stack dwords");
    p.ctx.set_thread_error(&mut p.m, false, UNTOUCHED);
    let outcome = SystemCalls::call(&p.ctx, &mut p.m, "kernelbase.dll", &import, &Args::narrow(slots), 0).unwrap_or_else(|| panic!("{name}"));
    (outcome.value, p.ctx.shared.borrow().last_error, outcome.arg_count)
}

/// The two dwords of a ULONG64 as they lie on the stack.
fn halves(value: u64) -> [u32; 2] {
    [value as u32, (value >> 32) as u32]
}

/// MapViewOfFile3 (section, process, base, offset, size, allocation
/// type, protection, parameters, count) as ten dwords.
fn map3(p: &mut Proc, name: &str, section: u32, base: u32, offset: u64, size: u32, protect: u32) -> (u32, u32) {
    let [low, high] = halves(offset);
    let (view, error, removed) = call32(p, name, &[section, ME, base, low, high, size, 0, protect, 0, 0]);
    assert_eq!(removed, 10, "{name}");
    (view, error)
}

/// MapViewOfFileNuma2 (section, process, offset, base, size, allocation
/// type, protection, preferred node) as nine dwords.
fn numa2(p: &mut Proc, section: u32, base: u32, offset: u64, size: u32, protect: u32) -> (u32, u32) {
    let [low, high] = halves(offset);
    let (view, error, removed) = call32(p, "MapViewOfFileNuma2", &[section, ME, low, high, base, size, 0, protect, u32::MAX]);
    assert_eq!(removed, 9);
    (view, error)
}

/// MapViewOfFile2 (the header's inline call of MapViewOfFileNuma2
/// without the node, which OTW answers by name too) as eight dwords.
fn map2(p: &mut Proc, section: u32, base: u32, offset: u64, size: u32, protect: u32) -> (u32, u32) {
    let [low, high] = halves(offset);
    let (view, error, removed) = call32(p, "MapViewOfFile2", &[section, ME, low, high, base, size, 0, protect]);
    assert_eq!(removed, 8);
    (view, error)
}

/// A section of 0x23000 bytes of the paging file, its page at 0x10000
/// marked through a view of the whole.
fn section(p: &mut Proc) -> u32 {
    let section = p.k32("CreateFileMappingW", &[u64::from(ME), 0, 4, 0, 0x23000, 0]) as u32;
    assert_ne!(section, 0);
    let whole = p.k32("MapViewOfFile", &[u64::from(section), 6, 0, 0, 0]) as u32;
    assert_ne!(whole, 0);
    p.m.write_bytes(whole + 0x1_0000, b"second part").unwrap();
    p.m.write_bytes(whole, b"first part").unwrap();
    assert_eq!(p.k32("UnmapViewOfFile", &[u64::from(whole)]), 1);
    section
}

/// VirtualQuery of `at` in the process: the region's size, its state and
/// its protection (a 32-bit MEMORY_BASIC_INFORMATION, 28 bytes).
fn query(p: &mut Proc, at: u32) -> (u64, u32, u32) {
    p.m.write_bytes(BUFFER, &[0; 28]).unwrap();
    assert_eq!(p.k32("VirtualQuery", &[u64::from(at), u64::from(BUFFER), 28]), 28);
    (u64::from(p.m.read_u32(BUFFER + 12).unwrap()), p.m.read_u32(BUFFER + 16).unwrap(), p.m.read_u32(BUFFER + 20).unwrap())
}

fn unmap(p: &mut Proc, view: u32) {
    let (done, _, removed) = call32(p, "UnmapViewOfFile2", &[ME, view, 0]);
    assert_eq!((done, removed), (1, 3), "the view at {view:#x}");
}

#[test]
fn a_32_bit_callers_offset_is_two_stack_dwords_and_the_rest_is_read_after_it() {
    let mut p = Proc::new(false);
    let section = section(&mut p);
    // The offset in the low dword, 0x800 bytes, read-only: what follows
    // the offset is the size, the allocation type and the protection.
    let said = line(WINDOWS_2349, "map3 offset 0x10000 0x800 bytes ro");
    for name in ["MapViewOfFile3", "MapViewOfFile3FromApp"] {
        let (view, error) = map3(&mut p, name, section, 0, 0x1_0000, 0x800, 2);
        assert_eq!((u64::from(view != 0), u64::from(error)), (number(said), after(said, "err")), "{name}: {said}");
        assert_eq!(u64::from(view & 0xFFFF == 0), after(said, "on64k"), "{name}: at {view:#x}");
        let (region, state, protect) = query(&mut p, view);
        let query = part(said, "query").unwrap();
        assert_eq!((region, u64::from(state), u64::from(protect)), (after(query, "size"), after(query, "state"), after(query, "prot")), "{name}: {said}");
        assert_eq!(p.m.read_bytes(view, 11).unwrap(), b"second part", "{name}: the view starts at the offset");
        unmap(&mut p, view);
    }
    for (name, view) in [("MapViewOfFileNuma2", numa2(&mut p, section, 0, 0x1_0000, 0x800, 2)), ("MapViewOfFile2", map2(&mut p, section, 0, 0x1_0000, 0x800, 2))] {
        assert_eq!((u64::from(view.0 != 0), u64::from(view.1)), (number(said), after(said, "err")), "{name}: {said}");
        assert_eq!(query(&mut p, view.0).0, 0x1000, "{name}");
        assert_eq!(p.m.read_bytes(view.0, 11).unwrap(), b"second part", "{name}");
        unmap(&mut p, view.0);
    }
    // No offset: the whole section, its first bytes.
    let said = line(WINDOWS_2349, "numa2 whole");
    let whole = numa2(&mut p, section, 0, 0, 0, 4);
    assert_eq!((u64::from(whole.0 != 0), u64::from(whole.1)), (number(said), after(said, "err")), "{said}");
    assert_eq!(query(&mut p, whole.0).0, 0x23000);
    assert_eq!(p.m.read_bytes(whole.0, 10).unwrap(), b"first part");
    // The base is the dword before the offset for MapViewOfFile3 and the
    // one after it for MapViewOfFileNuma2: a view where another is.
    let said = line(WINDOWS_2349, "numa2 at a view");
    let taken = numa2(&mut p, section, whole.0, 0, 0x1000, 4);
    assert_eq!((u64::from(taken.0 != 0), u64::from(taken.1)), (number(said), after(said, "err")), "{said}");
    let third = part(said, "map3").unwrap();
    let taken = map3(&mut p, "MapViewOfFile3", section, whole.0, 0, 0x1000, 4);
    assert_eq!((u64::from(taken.0 != 0), u64::from(taken.1)), (number(third), after(third, "err")), "map3 {third}");
    unmap(&mut p, whole.0);
    p.end();
}

#[test]
fn a_32_bit_callers_refused_views_have_windows_errors_and_a_balanced_stack() {
    let mut p = Proc::new(false);
    let section = section(&mut p);
    // (label, offset, size, protection)
    for (label, offset, size, protect) in [("numa2 offset 0x1000", 0x1000u64, 0x1000, 4), ("numa2 size past the end", 0, 0x2_4000, 4), ("numa2 execute of rw", 0, 0, 0x20)] {
        let said = line(WINDOWS_2349, label);
        let (view, error) = numa2(&mut p, section, 0, offset, size, protect);
        assert_eq!((u64::from(view != 0), u64::from(error)), (number(said), after(said, "err")), "{label}: {said}");
        let (view, error) = map2(&mut p, section, 0, offset, size, protect);
        assert_eq!((u64::from(view != 0), u64::from(error)), (number(said), after(said, "err")), "{label}: MapViewOfFile2, {said}");
        let third = part(said, "map3").unwrap();
        let (view, error) = map3(&mut p, "MapViewOfFile3", section, 0, offset, size, protect);
        assert_eq!((u64::from(view != 0), u64::from(error)), (number(third), after(third, "err")), "{label}: map3 {third}");
    }
    // (The probe's "offset past the end" is 0x30000 of the 0x23000 bytes.)
    let said = part(line(WINDOWS_2406, "ex offset past the end"), "MapViewOfFile3").unwrap();
    let (view, error) = map3(&mut p, "MapViewOfFile3", section, 0, 0x3_0000, 0, 4);
    assert_eq!((u64::from(view != 0), u64::from(error)), (number(said), after(said, "err")), "{said}");
    p.end();
}

#[test]
fn a_32_bit_callers_offset_of_4_gib_and_more_is_not_cut_to_its_low_half() {
    let mut p = Proc::new(false);
    let section = section(&mut p);
    // The low half alone would be the section's start, or its page at
    // 0x10000: Windows reads both halves, and the offset is past the end.
    for (label, offset) in [("0x100000000", 0x1_0000_0000u64), ("0x100010000", 0x1_0001_0000), ("0x8000000000000000", 0x8000_0000_0000_0000), ("0xFFFFFFFF00000000", 0xFFFF_FFFF_0000_0000)] {
        let said = line(WINDOWS_2452, &format!("x86 small section offset {label}"));
        let third = part(said, "map3").unwrap();
        let (view, error) = map3(&mut p, "MapViewOfFile3", section, 0, offset, 0x1000, 4);
        assert_eq!((u64::from(view != 0), u64::from(error)), (number(third), after(third, "err")), "{label}: map3 {third}");
        let second = part(said, "numa2").unwrap();
        let (view, error) = numa2(&mut p, section, 0, offset, 0x1000, 4);
        assert_eq!((u64::from(view != 0), u64::from(error)), (number(second), after(second, "err")), "{label}: numa2 {second}");
        let (view, error) = map2(&mut p, section, 0, offset, 0x1000, 4);
        assert_eq!((u64::from(view != 0), u64::from(error)), (number(second), after(second, "err")), "{label}: MapViewOfFile2 {second}");
    }
    p.end();
}

#[test]
fn a_32_bit_caller_maps_a_section_of_more_than_4_gib_at_an_offset_past_4_gib() {
    let mut p = Proc::new(false);
    // 4 GiB and 0x20000 bytes, SEC_RESERVE: a page committed and marked
    // through a view at 4 GiB + 0x10000.
    let said = line(WINDOWS_2452, "x86 big section");
    let section = p.k32("CreateFileMappingW", &[u64::from(ME), 0, 4 | 0x400_0000, 1, 0x2_0000, 0]) as u32;
    assert_eq!(u64::from(section != 0), after(said, "created"), "{said}");
    let said = line(WINDOWS_2452, "x86 big section marked at 0x100010000");
    let (view, _) = map3(&mut p, "MapViewOfFile3", section, 0, 0x1_0001_0000, 0x1000, 4);
    assert_eq!(u64::from(view != 0), after(said, "view"), "{said}");
    let committed = p.k32("VirtualAlloc", &[u64::from(view), 0x1000, 0x1000, 4]);
    assert_eq!(u64::from(committed != 0), after(said, "committed"), "{said}");
    p.m.write_bytes(view, b"marked\0").unwrap();
    unmap(&mut p, view);
    for (label, offset) in [
        ("0x0", 0u64),
        ("0x10000", 0x1_0000),
        ("0x100000000", 0x1_0000_0000),
        ("0x100010000", 0x1_0001_0000),
        ("0x100020000", 0x1_0002_0000),
        ("0x200000000", 0x2_0000_0000),
        ("0x8000000000000000", 0x8000_0000_0000_0000),
    ] {
        let said = line(WINDOWS_2452, &format!("x86 big section offset {label}"));
        let marked = |p: &mut Proc, view: u32| u64::from(view != 0 && query(p, view).1 == 0x1000 && p.m.read_bytes(view, 7).is_some_and(|bytes| bytes == b"marked\0"));
        let third = part(said, "map3").unwrap();
        let (view, error) = map3(&mut p, "MapViewOfFile3", section, 0, offset, 0x1000, 4);
        assert_eq!((u64::from(view != 0), u64::from(error)), (number(third), after(third, "err")), "{label}: map3 {third}");
        if view != 0 {
            let state = part(said, "state").unwrap();
            let (region, is, _) = query(&mut p, view);
            assert_eq!((u64::from(is), region), (number(state), after(state, "size")), "{label}: {said}");
            assert_eq!(marked(&mut p, view), after(state, "marked"), "{label}: {said}");
            unmap(&mut p, view);
        }
        let second = part(said, "numa2").unwrap();
        let (view, error) = numa2(&mut p, section, 0, offset, 0x1000, 4);
        assert_eq!((u64::from(view != 0), u64::from(error)), (number(second), after(second, "err")), "{label}: numa2 {second}");
        if view != 0 {
            assert_eq!(marked(&mut p, view), after(second, "marked"), "{label}: numa2 {said}");
            unmap(&mut p, view);
        }
    }
    p.end();
}
