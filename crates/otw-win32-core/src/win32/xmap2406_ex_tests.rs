//! NtMapViewOfSectionEx and MapViewOfFile3's allocation type and
//! extended parameters, NtUnmapViewOfSection's process handle, the last
//! error after a call that did what it was asked, and reads and writes
//! of no bytes (#2406), against what Windows printed
//! (`testdata/xmap2406-windows.txt`, the probe
//! `scripts/windows-oracle/xmap2406.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{after, asker_of, number, part, Proc, Target, ALL, BASE, BUFFER, ME, OFFSET, OUT, SIZE, UNTOUCHED};
use crate::kernel::memory::GuestMemory;
use crate::win32::system_exports::tests::windows;

/// Where the tests keep the extended parameters (two) and the address
/// requirements they point to.
const PARAMETERS: u32 = 0x3400;
const REQUIREMENTS: u32 = 0x3440;
const MEM_TOP_DOWN: u64 = 0x10_0000;

/// One call as the probe's `ex_line` made it.
#[derive(Clone, Copy)]
struct Asked {
    section: u64,
    process: u64,
    wanted: u64,
    offset: Option<u64>,
    size: u64,
    kind: u64,
    protect: u64,
    parameters: u64,
    count: u64,
}

/// NtMapViewOfSectionEx: the status, the base and the size out.
fn ex(p: &mut Proc, a: Asked) -> (u32, u64, u64) {
    p.m.write_bytes(BASE, &a.wanted.to_le_bytes()).unwrap();
    p.m.write_bytes(OFFSET, &a.offset.unwrap_or(0).to_le_bytes()).unwrap();
    p.m.write_bytes(SIZE, &a.size.to_le_bytes()).unwrap();
    let at = a.offset.map_or(0, |_| u64::from(OFFSET));
    let status = p.nt("NtMapViewOfSectionEx", &[a.section, a.process, u64::from(BASE), at, u64::from(SIZE), a.kind, a.protect, a.parameters, a.count]);
    (status, p.word(BASE), p.word(SIZE))
}

/// The extended parameters `entries` (type, value) in the process's
/// memory, and the requirements the first kind points to.
fn parameters(p: &mut Proc, entries: &[(u64, u64)], [lowest, highest, alignment]: [u64; 3]) {
    let width = if p.wide { 8 } else { 4 };
    for (index, value) in [lowest, highest, alignment].into_iter().enumerate() {
        p.m.write_bytes(REQUIREMENTS + index as u32 * width, &value.to_le_bytes()[..width as usize]).unwrap();
    }
    for (index, (kind, value)) in entries.iter().enumerate() {
        p.m.write_bytes(PARAMETERS + index as u32 * 16, &kind.to_le_bytes()).unwrap();
        p.m.write_bytes(PARAMETERS + index as u32 * 16 + 8, &value.to_le_bytes()).unwrap();
    }
}

/// The call `a` against Windows' line `label`: NtMapViewOfSectionEx's
/// status, the view's size and place, and MapViewOfFile3's answer.
/// `process`: the handle the view is looked at through (the caller's
/// own for a NULL one). Where the view was.
fn same(p: &mut Proc, label: &str, a: Asked, within: Option<(u64, u64)>) -> u64 {
    let said = windows(&format!("ex {label}"));
    let (status, base, size) = ex(p, a);
    assert_eq!(u64::from(status), number(part(said, "status").unwrap()), "{label}: {said}");
    if status >> 31 != 0 {
        assert_eq!(base, a.wanted, "{label}: the base is left");
    } else {
        assert_eq!(size, number(part(said, "size").unwrap()), "{label}: {said}");
        assert_eq!(u64::from(base & 0xFFFF == 0), number(part(said, "on64k").unwrap()), "{label}: at {base:#x}");
        assert_eq!(u64::from(a.wanted != 0 && base == a.wanted), number(part(said, "where asked").unwrap()), "{label}: at {base:#x}");
        let (region, state, protect, kind) = p.query(a.process, base);
        let line = part(said, "state").unwrap();
        assert_eq!((region, u64::from(state), u64::from(protect)), (size, number(line), after(line, "prot")), "{label}: {said}");
        // (OTW says so of an image's view only; `xview`'s tests have a
        // paging file's.)
        if after(line, "type") == 0x100_0000 {
            assert_eq!(kind, 0x100_0000, "{label}");
        }
        if let Some((lowest, highest)) = within {
            assert!(base >= lowest && base + size - 1 <= highest, "{label}: at {base:#x}");
        }
        assert_eq!(p.unmap(a.process, base), 0, "{label}");
    }
    let line = part(said, "MapViewOfFile3").unwrap();
    let args = [a.section, a.process, a.wanted, a.offset.unwrap_or(0), a.size, a.kind, a.protect, a.parameters, a.count];
    let (view, error) = p.call("kernelbase.dll", "MapViewOfFile3", &args);
    assert_eq!(u64::from(view != 0), number(line), "{label}: MapViewOfFile3 {line}");
    assert_eq!(u64::from(error), after(line, "err"), "{label}: MapViewOfFile3's last error, {line}");
    if view != 0 {
        if let Some((lowest, highest)) = within {
            assert!(view >= lowest && view <= highest, "{label}: MapViewOfFile3 at {view:#x}");
        }
        let process = if a.process == 0 { ME } else { a.process };
        assert_eq!(p.unmap(process, view), 0, "{label}");
    }
    base
}

#[test]
fn nt_map_view_of_section_ex_is_exported_and_maps_as_nt_map_view_of_section_does() {
    let said = windows("exported");
    for name in ["NtMapViewOfSectionEx", "ZwMapViewOfSectionEx"] {
        assert_eq!(after(said, name), 1, "{said}");
        assert!(crate::win32::nt::NTDLL_EXPORTS.contains(&name), "{name}");
        assert_eq!(crate::win32::nt::arg_count(name), Some(9), "{name}");
    }
    let _drive = crate::win32::crt::TestDir::drive("xmap2406-ex");
    let target = Target::new();
    let (mut p, child) = asker_of(&target, ALL);
    let section = p.k32("CreateFileMappingW", &[ME, 0, 4, 0, 0x23000, 0]);
    let event = p.k32("CreateEventW", &[0, 1, 0, 0]);
    let plain = Asked { section, process: ME, wanted: 0, offset: None, size: 0, kind: 0, protect: 4, parameters: 0, count: 0 };
    same(&mut p, "whole", plain, None);
    same(&mut p, "in the child", Asked { process: child, ..plain }, None);
    same(&mut p, "0x800 bytes read-only", Asked { offset: Some(0), size: 0x800, protect: 2, ..plain }, None);
    same(&mut p, "offset 0x10000 rest", Asked { offset: Some(0x1_0000), ..plain }, None);
    same(&mut p, "offset 0x1000", Asked { offset: Some(0x1000), size: 0x1000, ..plain }, None);
    same(&mut p, "offset past the end", Asked { offset: Some(0x3_0000), ..plain }, None);
    same(&mut p, "size past the end", Asked { offset: Some(0), size: 0x2_4000, ..plain }, None);
    same(&mut p, "protection 0", Asked { size: 0x1000, protect: 0, ..plain }, None);
    same(&mut p, "execute of rw", Asked { protect: 0x20, ..plain }, None);
    same(&mut p, "section handle 0x12344", Asked { section: 0x12344, ..plain }, None);
    same(&mut p, "section an event", Asked { section: event, ..plain }, None);
    same(&mut p, "process handle 0x12344", Asked { process: 0x12344, ..plain }, None);
    same(&mut p, "process null", Asked { process: 0, ..plain }, None);
    // An address of the caller's.
    let page = Asked { size: 0x1000, ..plain };
    let place = p.k32("VirtualAlloc", &[0, 0x10_0000, 0x2000, 1]);
    assert_ne!(place, 0);
    same(&mut p, "at reserved memory", Asked { wanted: place, ..page }, None);
    assert_eq!(p.k32("VirtualFree", &[place, 0, 0x8000]), 1);
    same(&mut p, "at a free address", Asked { wanted: place, ..page }, None);
    same(&mut p, "at a free address + 0x1000", Asked { wanted: place + 0x1000, ..page }, None);
    // The allocation type.
    for (label, kind) in [
        ("MEM_TOP_DOWN", MEM_TOP_DOWN),
        ("MEM_RESERVE", 0x2000),
        ("MEM_COMMIT", 0x1000),
        ("MEM_LARGE_PAGES", 0x2000_0000),
        ("MEM_REPLACE_PLACEHOLDER without one", 0x4000),
        ("type 0x1", 1),
    ] {
        same(&mut p, label, Asked { kind, ..page }, None);
    }
    // The extended parameters.
    let (at, wants) = (u64::from(PARAMETERS), u64::from(REQUIREMENTS));
    let one = Asked { parameters: at, count: 1, ..page };
    parameters(&mut p, &[(0, 0), (0, 0)], [0, 0, 0]);
    same(&mut p, "count 1 without parameters", Asked { parameters: 0, ..one }, None);
    same(&mut p, "parameters with count 0", Asked { count: 0, ..one }, None);
    same(&mut p, "parameter type 0", one, None);
    parameters(&mut p, &[(63, 0)], [0, 0, 0]);
    same(&mut p, "parameter type 63", one, None);
    // (label, lowest, highest, alignment, the base asked for)
    for (label, lowest, highest, alignment, wanted) in [
        ("requirements all 0", 0u64, 0u64, 0u64, 0u64),
        ("highest 0x7FFFFFFF", 0, 0x7FFF_FFFF, 0, 0),
        ("highest 0x7FFFFFFF with a base", 0, 0x7FFF_FFFF, 0, place),
        ("highest 0x7FFF0000 (not a page's end)", 0, 0x7FFF_0000, 0, 0),
        ("0x30000000 to 0x3FFFFFFF", 0x3000_0000, 0x3FFF_FFFF, 0, 0),
        ("lowest 0x30001000 (not on 64 KiB)", 0x3000_1000, 0x3FFF_FFFF, 0, 0),
        ("lowest above highest", 0x4000_0000, 0x3FFF_FFFF, 0, 0),
        ("alignment 0x200000", 0, 0, 0x20_0000, 0),
        ("alignment 0x8000", 0, 0, 0x8000, 0),
        ("alignment 0x30000", 0, 0, 0x3_0000, 0),
    ] {
        parameters(&mut p, &[(1, wants)], [lowest, highest, alignment]);
        let within = (highest != 0).then_some((lowest, highest));
        same(&mut p, label, Asked { wanted, ..one }, within);
    }
    parameters(&mut p, &[(1, wants)], [0, 0x7FFF_FFFF, 0]);
    same(&mut p, "highest 0x7FFFFFFF in the child", Asked { process: child, ..one }, Some((0, 0x7FFF_FFFF)));
    let two = Asked { count: 2, ..one };
    parameters(&mut p, &[(1, wants), (1, wants)], [0, 0x7FFF_FFFF, 0]);
    same(&mut p, "the requirements twice", two, None);
    // (MemExtendedParameterNumaNode.)
    parameters(&mut p, &[(1, wants), (2, 0)], [0, 0x7FFF_FFFF, 0]);
    same(&mut p, "requirements and node 0", two, None);
    parameters(&mut p, &[(1, wants), (2, 200)], [0, 0x7FFF_FFFF, 0]);
    same(&mut p, "requirements and node 200", two, None);
    // An image.
    let file = super::images::dll(&mut p, "fixed");
    let image = p.k32("CreateFileMappingW", &[file, 0, 0x0100_0002, 0, 0, 0]);
    let of_image = Asked { section: image, protect: 2, ..plain };
    // (The image the probe mapped was 0x1E000 bytes; this one's size.)
    let said = windows("ex image first");
    let first = ex(&mut p, of_image);
    assert_eq!(u64::from(first.0), number(part(said, "status").unwrap()), "{said}");
    assert_eq!(p.unmap(ME, first.1), 0);
    let held = p.map(image, ME, 0, None, 0, 2);
    assert_eq!(held.0, 0);
    let said = windows("ex image second");
    let second = ex(&mut p, of_image);
    assert_eq!(u64::from(second.0), number(part(said, "status").unwrap()), "{said}");
    assert_eq!(p.query(ME, second.1).3, 0x100_0000);
    assert_eq!(p.unmap(ME, second.1), 0);
    same(&mut p, "image readwrite", Asked { protect: 4, ..of_image }, None);
    p.end();
}

#[test]
fn a_32_bit_process_has_no_view_asked_up_to_its_last_address() {
    let mut p = Proc::new(false);
    let section = p.k32("CreateFileMappingW", &[u64::from(u32::MAX), 0, 4, 0, 0x23000, 0]);
    let me = u64::from(u32::MAX);
    let one = Asked { section, process: me, wanted: 0, offset: None, size: 0x1000, kind: 0, protect: 4, parameters: u64::from(PARAMETERS), count: 1 };
    parameters(&mut p, &[(1, u64::from(REQUIREMENTS))], [0, 0x7FFF_FFFF, 0]);
    let said = windows("x86 ex highest 0x7FFFFFFF");
    assert_eq!(u64::from(ex(&mut p, one).0), number(part(said, "status").unwrap()), "{said}");
    // (Up to the last page a 32-bit process has is asked as elsewhere.)
    parameters(&mut p, &[(1, u64::from(REQUIREMENTS))], [0x3000_0000, 0x3FFF_FFFF, 0]);
    let (status, base, _) = ex(&mut p, one);
    assert_eq!(status, 0);
    assert!((0x3000_0000..0x4000_0000).contains(&base), "{base:#x}");
    p.end();
}

#[test]
fn a_view_is_unmapped_through_a_process_handle_that_may_operate_on_its_memory() {
    let target = Target::new();
    let (mut p, child) = asker_of(&target, ALL);
    let section = p.k32("CreateFileMappingW", &[ME, 0, 4, 0, 0x2_0000, 0]);
    // A view at an address that is free there.
    let place = p.k32("VirtualAllocEx", &[child, 0, 0x10_0000, 0x2000, 1]);
    assert_eq!(p.k32("VirtualFreeEx", &[child, place, 0, 0x8000]), 1);
    let said = windows("paging at a free address in the child");
    let got = p.map(section, child, place, None, 0x1000, 4);
    assert_eq!((u64::from(got.0), u64::from(got.1 == place), got.2), (number(part(said, "status").unwrap()), number(part(said, "where asked").unwrap()), number(part(said, "size").unwrap())), "{said}");
    assert_eq!(p.unmap(child, got.1), 0);
    for (label, access) in [("PROCESS_VM_OPERATION", 0x8u64), ("PROCESS_QUERY_INFORMATION", 0x400), ("PROCESS_VM_READ|PROCESS_VM_WRITE", 0x30), ("SYNCHRONIZE", 0x10_0000)] {
        let said = windows(&format!("unmap through {label}"));
        let weak = p.k32("OpenProcess", &[access, 0, u64::from(target.pid)]);
        assert_ne!(weak, 0, "{label}");
        let view = p.map(section, child, 0, None, 0x1000, 4);
        assert_eq!(view.0, 0, "{label}");
        assert_eq!(u64::from(p.unmap(weak, view.1)), number(part(said, "status").unwrap()), "{label}: {said}");
        // (Still there where it was refused.)
        let left = p.unmap(child, view.1);
        assert_eq!(left == 0, p_refused(said), "{label}: {said}");
    }
    p.end();
}

/// Whether Windows' line says the call was refused.
fn p_refused(said: &str) -> bool {
    number(part(said, "status").unwrap()) >> 31 != 0
}

#[test]
fn a_call_that_did_what_it_was_asked_leaves_the_last_error_as_windows_does() {
    let said = windows("last error after");
    let target = Target::new();
    let (mut p, child) = asker_of(&target, ALL);
    // One call: not failed, and the last error Windows had after it
    // (it was 57005 before).
    let did = |p: &mut Proc, label: &str, dll: &str, name: &str, args: &[u64]| {
        let (value, error) = p.call(dll, name, args);
        assert_ne!(value, 0, "{label}");
        assert_eq!(u64::from(error), number(part(said, label).unwrap()), "{label}: the last error after it");
        value
    };
    let k32 = "kernel32.dll";
    let name = p.text("otw-test-2406-section");
    let section = did(&mut p, "CreateFileMapping (no name)", k32, "CreateFileMappingA", &[ME, 0, 4, 0, 0x2_0000, 0]);
    did(&mut p, "CreateFileMapping (a new name)", k32, "CreateFileMappingA", &[ME, 0, 4, 0, 0x2_0000, name]);
    let opened = did(&mut p, "OpenFileMapping", k32, "OpenFileMappingA", &[4, 0, name]);
    let view = did(&mut p, "MapViewOfFile", k32, "MapViewOfFile", &[section, 2, 0, 0, 0]);
    let view_ex = did(&mut p, "MapViewOfFileEx", k32, "MapViewOfFileEx", &[section, 4, 0, 0, 0x1000, 0]);
    did(&mut p, "MapViewOfFile3", "kernelbase.dll", "MapViewOfFile3", &[section, ME, 0, 0, 0x1000, 0, 4, 0, 0]);
    let view_child = did(&mut p, "MapViewOfFile3 in the child", "kernelbase.dll", "MapViewOfFile3", &[section, child, 0, 0, 0x1000, 0, 4, 0, 0]);
    did(&mut p, "MapViewOfFileNuma2", "kernelbase.dll", "MapViewOfFileNuma2", &[section, ME, 0, 0, 0x1000, 0, 4, u64::from(u32::MAX)]);
    did(&mut p, "FlushViewOfFile", k32, "FlushViewOfFile", &[view, 0]);
    did(&mut p, "VirtualQuery", k32, "VirtualQuery", &[view, u64::from(BUFFER), 48]);
    did(&mut p, "VirtualQueryEx", k32, "VirtualQueryEx", &[child, view_child, u64::from(BUFFER), 48]);
    did(&mut p, "VirtualProtect", k32, "VirtualProtect", &[view, 0x1000, 2, u64::from(OUT)]);
    let memory = did(&mut p, "VirtualAlloc", k32, "VirtualAlloc", &[0, 0x1000, 0x3000, 4]);
    let there = did(&mut p, "VirtualAllocEx", k32, "VirtualAllocEx", &[child, 0, 0x2000, 0x2000, 4]);
    assert_eq!(p.k32("VirtualAllocEx", &[child, there, 0x1000, 0x1000, 4]), there);
    did(&mut p, "ReadProcessMemory (1)", k32, "ReadProcessMemory", &[child, there, u64::from(BUFFER), 16, u64::from(OUT)]);
    did(&mut p, "WriteProcessMemory (1)", k32, "WriteProcessMemory", &[child, there, u64::from(BUFFER), 16, u64::from(OUT)]);
    did(&mut p, "ReadProcessMemory of itself (1)", k32, "ReadProcessMemory", &[ME, memory, u64::from(BUFFER), 16, u64::from(OUT)]);
    did(&mut p, "UnmapViewOfFile", k32, "UnmapViewOfFile", &[view_ex]);
    did(&mut p, "VirtualFree", k32, "VirtualFree", &[memory, 0, 0x8000]);
    did(&mut p, "CloseHandle", k32, "CloseHandle", &[opened]);
    p.end();
}

#[test]
fn no_bytes_are_written_where_none_could_be_and_read_anywhere() {
    let target = Target::new();
    let (mut p, child) = asker_of(&target, ALL);
    let section = p.k32("CreateFileMappingW", &[ME, 0, 4, 0, 0x2_0000, 0]);
    let there = p.k32("VirtualAllocEx", &[child, 0, 0x2000, 0x2000, 4]);
    assert_eq!(p.k32("VirtualAllocEx", &[child, there, 0x1000, 0x1000, 4]), there);
    let read_only = p.k32("VirtualAllocEx", &[child, 0, 0x1000, 0x3000, 2]);
    let no_access = p.k32("VirtualAllocEx", &[child, 0, 0x1000, 0x3000, 1]);
    let view = p.map(section, child, 0, None, 0x1000, 4);
    assert!(there != 0 && read_only != 0 && no_access != 0 && view.0 == 0);
    // One call with the count 0xDEAD before: (its value, the last error,
    // the count).
    let asked = |p: &mut Proc, name: &str, process: u64, at: u64| {
        p.m.write_bytes(OUT, &0xDEADu64.to_le_bytes()).unwrap();
        let (value, error) = p.call("kernel32.dll", name, &[process, at, u64::from(BUFFER), 0, u64::from(OUT)]);
        (value, u64::from(error), p.m.read_u64(OUT).unwrap())
    };
    let said_so = |line: &str, key: &str| (after(line, key), after(line, "err"), after(line, "count"));
    for (label, process, at) in [
        ("committed", child, there),
        ("reserved", child, there + 0x1000),
        ("read-only", child, read_only),
        ("no access", child, no_access),
        ("null", child, 0),
        ("a view", child, view.1),
    ] {
        let said = windows(&format!("no bytes to {label}"));
        let parts: Vec<&str> = said.split("; ").collect();
        assert_eq!(asked(&mut p, "WriteProcessMemory", process, at), said_so(parts[0], "write"), "{label}: {}", parts[0]);
        assert_eq!(asked(&mut p, "ReadProcessMemory", process, at), said_so(parts[1], "read"), "{label}: {}", parts[1]);
    }
    // The caller's own process.
    let mine = p.k32("VirtualAlloc", &[0, 0x2000, 0x2000, 4]);
    assert_eq!(p.k32("VirtualAlloc", &[mine, 0x1000, 0x1000, 4]), mine);
    for (label, at) in [("its own committed", mine), ("its own reserved", mine + 0x1000)] {
        let said = windows(&format!("no bytes to {label}"));
        let parts: Vec<&str> = said.split("; ").collect();
        assert_eq!(asked(&mut p, "WriteProcessMemory", ME, at), said_so(parts[0], "write"), "{label}: {}", parts[0]);
        assert_eq!(asked(&mut p, "ReadProcessMemory", ME, at), said_so(parts[1], "read"), "{label}: {}", parts[1]);
    }
    assert_eq!(UNTOUCHED, 57005);
    p.end();
}
