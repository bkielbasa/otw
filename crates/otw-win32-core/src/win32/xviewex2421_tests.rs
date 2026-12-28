//! The extended parameters of NtMapViewOfSectionEx and MapViewOfFile3
//! other than the address requirements, an alignment, and
//! NtUnmapViewOfSectionEx (#2421), against what Windows printed
//! (`testdata/xviewex2421-windows.txt`, the probe
//! `scripts/windows-oracle/datafile2420.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{after, asker_of, number, part, Proc, Target, ALL, BASE, ME, SIZE};
use crate::kernel::memory::GuestMemory;

const WINDOWS: &str = include_str!("testdata/xviewex2421-windows.txt");

/// Where the tests keep the extended parameters (two) and the address
/// requirements the first may point to.
const PARAMETERS: u32 = 0x3400;
const REQUIREMENTS: u32 = 0x3440;

/// What Windows printed for `label`: the 32-bit build's line (`x86 …`)
/// for a 32-bit process where there is one.
fn windows(wide: bool, label: &str) -> &'static str {
    let line = |label: &str| WINDOWS.lines().find_map(|line| line.strip_prefix(label).and_then(|rest| rest.strip_prefix(": ")));
    let narrow = if wide { None } else { line(&format!("x86 {label}")) };
    narrow.or_else(|| line(label)).unwrap_or_else(|| panic!("no line {label:?} in xviewex2421-windows.txt"))
}

/// The extended parameters `entries` (type, value) in the process's
/// memory, and the requirements (lowest, highest, alignment) one may
/// point to: (their address, their count).
fn parameters(p: &mut Proc, entries: &[(u64, u64)], requirements: [u64; 3]) -> (u64, u64) {
    let width = if p.wide { 8 } else { 4 };
    for (index, value) in requirements.into_iter().enumerate() {
        p.m.write_bytes(REQUIREMENTS + index as u32 * width, &value.to_le_bytes()[..width as usize]).unwrap();
    }
    for (index, (kind, value)) in entries.iter().enumerate() {
        p.m.write_bytes(PARAMETERS + index as u32 * 16, &kind.to_le_bytes()).unwrap();
        p.m.write_bytes(PARAMETERS + index as u32 * 16 + 8, &value.to_le_bytes()).unwrap();
    }
    if entries.is_empty() { (0, 0) } else { (u64::from(PARAMETERS), entries.len() as u64) }
}

/// A view of `size` bytes (0: all) of `section` in `process` with the
/// parameters `entries`, against Windows' line `ex LABEL`:
/// NtMapViewOfSectionEx's status and the view, MapViewOfFile3's answer.
fn same(p: &mut Proc, label: &str, section: u64, process: u64, (size, protect): (u64, u64), entries: &[(u64, u64)], requirements: [u64; 3]) {
    let said = windows(p.wide, &format!("ex {label}"));
    let (at, count) = parameters(p, entries, requirements);
    p.m.write_bytes(BASE, &[0; 8]).unwrap();
    p.m.write_bytes(SIZE, &size.to_le_bytes()).unwrap();
    let status = p.nt("NtMapViewOfSectionEx", &[section, process, u64::from(BASE), 0, u64::from(SIZE), 0, protect, at, count]);
    assert_eq!(u64::from(status), number(part(said, "status").unwrap()), "{label}: {said}");
    if status >> 31 == 0 {
        let base = p.word(BASE);
        assert_eq!(u64::from(base != 0 && base & 0xFFFF == 0), number(part(said, "on64k").unwrap()), "{label}: at {base:#x}");
        if p.wide {
            let (_, state, protection, kind) = p.query(process, base);
            let line = part(said, "state").unwrap();
            assert_eq!((u64::from(state), u64::from(protection)), (number(line), after(line, "prot")), "{label}: {said}");
            // (OTW says so of an image's view only.)
            if after(line, "type") == 0x100_0000 {
                assert_eq!(kind, 0x100_0000, "{label}");
            }
        }
        assert_eq!(p.unmap(process, base), 0, "{label}");
    }
    // (A 32-bit caller's offset is two of its stack dwords, #2452.)
    let line = part(said, "MapViewOfFile3").unwrap();
    let narrow = [section, process, 0, 0, 0, size, 0, protect, at, count];
    let wide = [section, process, 0, 0, size, 0, protect, at, count];
    let slots: &[u64] = if p.wide { &wide } else { &narrow };
    let (view, error) = p.call("kernelbase.dll", "MapViewOfFile3", slots);
    assert_eq!(u64::from(view != 0), number(line), "{label}: MapViewOfFile3 {line}");
    assert_eq!(u64::from(error), after(line, "err"), "{label}: MapViewOfFile3's last error, {line}");
    if view != 0 {
        assert_eq!(p.unmap(process, view), 0, "{label}");
    }
}

#[test]
fn a_views_extended_parameters_other_than_requirements_are_taken_or_refused_as_on_windows() {
    let _drive = crate::win32::crt::TestDir::drive("xviewex2421-parameters");
    let target = Target::new();
    let (mut p, child) = asker_of(&target, ALL);
    let section = p.k32("CreateFileMappingW", &[ME, 0, 4, 0, 0x23000, 0]);
    let event = p.k32("CreateEventW", &[0, 1, 0, 0]);
    let page = (0x1000, 4);
    let none = [0; 3];
    let cases: [(&str, &[(u64, u64)]); 28] = [
        ("no parameters", &[]),
        // MemExtendedParameterNumaNode: the one node there is.
        ("node 0", &[(2, 0)]),
        ("node 1", &[(2, 1)]),
        ("node 200", &[(2, 200)]),
        ("node 0xFFFFFFFF", &[(2, 0xFFFF_FFFF)]),
        ("node 0 with the high half set", &[(2, 0x1_0000_0000)]),
        // MemExtendedParameterPartitionHandle, …UserPhysicalHandle.
        ("partition handle 0", &[(3, 0)]),
        ("partition handle 0x12344", &[(3, 0x12344)]),
        ("partition handle an event", &[(3, event)]),
        ("user physical handle 0", &[(4, 0)]),
        ("user physical handle 0x12344", &[(4, 0x12344)]),
        // MemExtendedParameterAttributeFlags.
        ("attribute flags 0x0", &[(5, 0)]),
        ("attribute flags 0x1", &[(5, 1)]),
        ("attribute flags 0x2", &[(5, 2)]),
        ("attribute flags 0x10", &[(5, 0x10)]),
        ("attribute flags 0x100", &[(5, 0x100)]),
        ("attribute flags 0x8000000000000000", &[(5, 1 << 63)]),
        // MemExtendedParameterImageMachine, of a section that is no image.
        ("image machine 0x0 of a data section", &[(6, 0)]),
        ("image machine 0x8664 of a data section", &[(6, 0x8664)]),
        ("image machine 0x14C of a data section", &[(6, 0x14C)]),
        ("image machine 0x1234 of a data section", &[(6, 0x1234)]),
        // Types there are none of, the type's reserved bits, a type twice.
        ("type 7", &[(7, 0)]),
        ("type 255", &[(255, 0)]),
        ("node 0 with a reserved bit (0x102)", &[(0x102, 0)]),
        ("node 0 with the top reserved bit", &[(0x8000_0000_0000_0002, 0)]),
        ("node 0 twice", &[(2, 0), (2, 0)]),
        ("node 0 and attribute flags 0", &[(2, 0), (5, 0)]),
        ("type 9", &[(9, 0)]),
    ];
    for (label, entries) in cases {
        same(&mut p, label, section, ME, page, entries, none);
    }
    // An alignment, 64 KiB too.
    let requirements = [(1, u64::from(REQUIREMENTS))];
    for alignment in [0x1_0000u64, 0x1000, 0x1, 0x2_0000, 0x10_0000, 0x40_0000, 0x1_0001, 0x4000_0000] {
        same(&mut p, &format!("alignment {alignment:#X}"), section, ME, page, &requirements, [0, 0, alignment]);
    }
    same(&mut p, "alignment 0x10000 below 0x3FFFFFFF", section, ME, page, &requirements, [0, 0x3FFF_FFFF, 0x1_0000]);
    same(&mut p, "alignment 0x100000 below 0x3FFFFFFF", section, ME, page, &requirements, [0, 0x3FFF_FFFF, 0x10_0000]);
    same(&mut p, "alignment 0x10000 in the child", section, child, page, &requirements, [0, 0, 0x1_0000]);
    p.end();
}

/// An image section of a DLL of `machine` in the file `name` of the
/// drive (OTW's own image of a DLL, without its mark).
fn image_section(p: &mut Proc, name: &str, machine: u16) -> u64 {
    let mut bytes = crate::win32::system_files::image(name, machine, &[0; 0x5C], &[], &[]);
    bytes[0x40..0x54].fill(0);
    ::std::fs::write(crate::win32::crt::drive_root().join(name), bytes).unwrap();
    let text = p.text(&format!("C:\\{name}"));
    let file = p.k32("CreateFileA", &[text, 0x8000_0000, 1, 0, 3, 0, 0]);
    assert_ne!(file as u32, u32::MAX, "{name}");
    // PAGE_READONLY | SEC_IMAGE.
    let section = p.k32("CreateFileMappingA", &[file, 0, 0x0100_0002, 0, 0, 0]);
    assert_ne!(section, 0, "{name}");
    section
}

#[test]
fn an_image_machine_is_the_images_own_or_not_supported() {
    for wide in [true, false] {
        let _drive = crate::win32::crt::TestDir::drive(&format!("xviewex2421-machine-{}", if wide { 64 } else { 32 }));
        let mut p = Proc::new(wide);
        let (own, other) = if wide { (0x8664, 0x014C) } else { (0x014C, 0x8664) };
        for (which, machine) in [("the process's width's image", own), ("the other width's image", other)] {
            let section = image_section(&mut p, &format!("m{machine:x}.dll"), machine);
            same(&mut p, &format!("{which}, no parameters"), section, ME, (0, 2), &[], [0; 3]);
            for asked in [0u64, 0x8664, 0x14C, 0xAA64, 0x1C4, 0x1234] {
                same(&mut p, &format!("{which}, machine {asked:#X}"), section, ME, (0, 2), &[(6, asked)], [0; 3]);
            }
        }
        p.end();
    }
}

#[test]
fn a_system_dlls_file_is_of_the_asking_processs_machine() {
    let _drive = crate::win32::crt::TestDir::drive("xviewex2421-file");
    let mut p = Proc::new(true);
    let machine = |p: &mut Proc, arm64: bool| {
        p.ctx.shared.borrow_mut().arm64 = arm64;
        let text = p.text("C:\\Windows\\System32\\version.dll");
        let file = p.k32("CreateFileA", &[text, 0x8000_0000, 7, 0, 3, 0, 0]);
        assert_ne!(file as u32, u32::MAX);
        assert_eq!(p.k32("ReadFile", &[file, u64::from(super::BUFFER), 0x100, u64::from(super::OUT), 0]), 1);
        assert_eq!(p.k32("CloseHandle", &[file]), 1);
        let bytes = p.m.read_bytes(super::BUFFER, 0x100).unwrap();
        assert!(crate::win32::system_files::is_own(&bytes));
        u16::from_le_bytes([bytes[0x84], bytes[0x85]])
    };
    // An x86-64 process, an ARM64 one on the same drive, the first again.
    assert_eq!(machine(&mut p, false), 0x8664);
    assert_eq!(machine(&mut p, true), 0xAA64);
    assert_eq!(machine(&mut p, true), 0xAA64);
    assert_eq!(machine(&mut p, false), 0x8664);
    p.end();
}

/// A view of 0x3000 bytes of `section` in `process`.
fn view(p: &mut Proc, section: u64, process: u64) -> u64 {
    p.m.write_bytes(BASE, &[0; 8]).unwrap();
    p.m.write_bytes(SIZE, &0x3000u64.to_le_bytes()).unwrap();
    assert_eq!(p.nt("NtMapViewOfSectionEx", &[section, process, u64::from(BASE), 0, u64::from(SIZE), 0, 4, 0, 0]), 0);
    p.word(BASE)
}

/// The probe's `unmap_line`: a view in `process` unmapped `through` a
/// handle by the address `offset` into it with `flags`
/// (NtUnmapViewOfSection: `plain`), against Windows' line.
fn unmapped(p: &mut Proc, label: &str, section: u64, through: u64, process: u64, offset: u64, flags: u64, plain: bool) {
    let said = windows(true, &format!("unmap {label}{}", if plain { " (NtUnmapViewOfSection)" } else { "" }));
    let base = view(p, section, process);
    let unmap = |p: &mut Proc| if plain { p.nt("NtUnmapViewOfSection", &[through, base + offset]) } else { p.nt("NtUnmapViewOfSectionEx", &[through, base + offset, flags]) };
    assert_eq!(u64::from(unmap(p)), number(part(said, "status").unwrap()), "{label}: {said}");
    let state = p.query(process, base).1;
    assert_eq!(u64::from(state), number(part(said, "state after").unwrap()), "{label}: {said}");
    match part(said, "again") {
        Some(again) => assert_eq!(u64::from(unmap(p)), number(again), "{label}: {said}"),
        None => assert_eq!(p.unmap(process, base), 0, "{label}: the view was left"),
    }
}

#[test]
fn nt_unmap_view_of_section_ex_unmaps_and_refuses_as_on_windows() {
    let said = windows(true, "exported");
    for name in ["NtUnmapViewOfSectionEx", "ZwUnmapViewOfSectionEx"] {
        assert_eq!(after(said, name), 1, "{said}");
        assert!(crate::win32::nt::NTDLL_EXPORTS.contains(&name), "{name}");
        assert_eq!(crate::win32::nt::arg_count(name), Some(3), "{name}");
    }
    let _drive = crate::win32::crt::TestDir::drive("xviewex2421-unmap");
    let target = Target::new();
    let (mut p, child) = asker_of(&target, ALL);
    let section = p.k32("CreateFileMappingW", &[ME, 0, 4, 0, 0x23000, 0]);
    let event = p.k32("CreateEventW", &[0, 1, 0, 0]);
    let duplicate = |p: &mut Proc, source: u64, access: u64| {
        assert_eq!(p.k32("DuplicateHandle", &[ME, source, ME, u64::from(super::OUT), access, 0, 0]), 1);
        p.word(super::OUT)
    };
    // PROCESS_QUERY_INFORMATION; PROCESS_VM_OPERATION; the first with
    // PROCESS_VM_READ and PROCESS_VM_WRITE.
    let query = duplicate(&mut p, ME, 0x400);
    let operate = duplicate(&mut p, ME, 0x8);
    let child_query = duplicate(&mut p, child, 0x400 | 0x10 | 0x20);
    for flags in [0u64, 1, 2, 3, 4, 8, 0x10, 0x8000, 0x8000_0000] {
        unmapped(&mut p, &format!("flags {flags:#X}"), section, ME, ME, 0, flags, false);
    }
    unmapped(&mut p, "flags 0", section, ME, ME, 0, 0, true);
    unmapped(&mut p, "an address inside the view", section, ME, ME, 0x1800, 0, false);
    unmapped(&mut p, "an address inside the view", section, ME, ME, 0x1800, 0, true);
    unmapped(&mut p, "the view's last byte", section, ME, ME, 0x2FFF, 0, false);
    unmapped(&mut p, "the byte after the view", section, ME, ME, 0x3000, 0, false);
    unmapped(&mut p, "the byte after the view", section, ME, ME, 0x3000, 0, true);
    unmapped(&mut p, "in the child", section, child, child, 0, 0, false);
    unmapped(&mut p, "in the child, flags 1", section, child, child, 0, 1, false);
    unmapped(&mut p, "a process handle of PROCESS_QUERY_INFORMATION", section, query, ME, 0, 0, false);
    unmapped(&mut p, "a process handle of PROCESS_VM_OPERATION", section, operate, ME, 0, 0, false);
    unmapped(&mut p, "the child without PROCESS_VM_OPERATION", section, child_query, child, 0, 0, false);
    unmapped(&mut p, "process handle 0x12344", section, 0x12344, ME, 0, 0, false);
    unmapped(&mut p, "process handle 0", section, 0, ME, 0, 0, false);
    unmapped(&mut p, "process handle an event", section, event, ME, 0, 0, false);
    unmapped(&mut p, "process handle 0x12344, flags 4", section, 0x12344, ME, 0, 4, false);
    // Memory that is no view.
    let status = |text: &str| number(part(text, "status").unwrap());
    let memory = p.k32("VirtualAlloc", &[0, 0x1_0000, 0x3000, 4]);
    assert_ne!(memory, 0);
    let said = windows(true, "unmap ex of committed memory");
    assert_eq!(u64::from(p.nt("NtUnmapViewOfSectionEx", &[ME, memory, 0])), status(said), "{said}");
    assert_eq!(u64::from(p.query(ME, memory).1), number(part(said, "state after").unwrap()), "{said}");
    assert_eq!(u64::from(p.unmap(ME, memory)), status(windows(true, "unmap of committed memory (NtUnmapViewOfSection)")));
    assert_eq!(p.k32("VirtualFree", &[memory, 0, 0x8000]), 1);
    assert_eq!(u64::from(p.nt("NtUnmapViewOfSectionEx", &[ME, memory, 0])), status(windows(true, "unmap ex of a free address")));
    assert_eq!(u64::from(p.nt("NtUnmapViewOfSectionEx", &[ME, 0, 0])), status(windows(true, "unmap ex of address 0")));
    assert_eq!(u64::from(p.nt("NtUnmapViewOfSectionEx", &[ME, 0, 4])), status(windows(true, "unmap ex of address 0, flags 4")));
    // An image's view, by an address inside it.
    let said = windows(true, "unmap ex of an image's view");
    let image = image_section(&mut p, "unmapped.dll", 0x8664);
    p.m.write_bytes(BASE, &[0; 8]).unwrap();
    p.m.write_bytes(SIZE, &[0; 8]).unwrap();
    assert_eq!(u64::from(p.nt("NtMapViewOfSectionEx", &[image, ME, u64::from(BASE), 0, u64::from(SIZE), 0, 2, 0, 0])), after(said, "mapped"), "{said}");
    let base = p.word(BASE);
    let line = part(said, "by an address inside").unwrap();
    assert_eq!(u64::from(p.nt("NtUnmapViewOfSectionEx", &[ME, base + 0x1010, 0])), number(line), "{said}");
    assert_eq!(u64::from(p.query(ME, base).1), after(line, "after"), "{said}");
    p.end();
}
