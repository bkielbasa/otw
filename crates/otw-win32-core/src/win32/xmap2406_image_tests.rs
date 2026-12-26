//! Views of an image section (#2406) against what Windows printed
//! (`testdata/xmap2406-windows.txt`, the probe
//! `scripts/windows-oracle/xmap2406.c`): where the first view and the
//! later ones go and what NtMapViewOfSection answers, here and in another
//! process, and the views a read-only image section allows.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{asker_of, number, part, Proc, Target, ALL, ME};
use crate::kernel::memory::GuestMemory;
use crate::win32::system_exports::tests::windows;

/// The address the probe's fixed DLL was linked for.
const LINKED: u64 = 0x6A00_0000;
const NOT_AT_BASE: u32 = 0x4000_0003;

/// A DLL of the kind the probe mapped, in a file of the drive: `fixed`,
/// linked for [`LINKED`] and not to be placed elsewhere, or `aslr`,
/// which the system places. An open handle to it.
pub(super) fn dll(p: &mut Proc, kind: &str) -> u64 {
    let mut bytes = crate::win32::system_files::image("probe.dll", 0x8664, &[0; 0x5C], &[], &[]);
    // (No mark: a program's own DLL.)
    bytes[0x40..0x54].fill(0);
    let head = u32::from_le_bytes(bytes[0x3C..0x40].try_into().unwrap()) as usize + 24;
    if kind == "fixed" {
        bytes[head + 24..head + 32].copy_from_slice(&LINKED.to_le_bytes());
        bytes[head + 70] &= !0x40;
    }
    // (Written as a program writes it.)
    let folder = p.text("C:\\probe2406");
    p.k32("CreateDirectoryA", &[folder, 0]);
    let guest = format!("C:\\probe2406\\{kind}.dll");
    let text = p.text(&guest);
    let new = p.k32("CreateFileA", &[text, 0x4000_0000, 0, 0, 2, 0, 0]);
    assert_ne!(new as u32, u32::MAX);
    p.m.write_bytes(0x10_0000, &bytes).unwrap();
    assert_eq!(p.k32("WriteFile", &[new, 0x10_0000, bytes.len() as u64, u64::from(super::OUT), 0]), 1);
    assert_eq!(p.k32("CloseHandle", &[new]), 1);
    let file = p.k32("CreateFileA", &[text, 0x8000_0000, 1, 0, 3, 0, 0]);
    assert_ne!(file as u32, u32::MAX);
    file
}

/// One view against Windows' line `label`: the status, whether it is at
/// the linked base, where the first view was, where it was asked.
fn same(label: &str, got: (u32, u64, u64), first: u64, wanted: u64) {
    let said = windows(label);
    assert_eq!(u64::from(got.0), number(part(said, "status").unwrap()), "{label}: {said}");
    assert_eq!(u64::from(got.1 == LINKED), number(part(said, "at linked base").unwrap()), "{label}: at {:#x}", got.1);
    if let Some(there) = part(said, "where the first was") {
        assert_eq!(u64::from(got.1 == first), number(there), "{label}: at {:#x}, the first at {first:#x}", got.1);
    }
    if let Some(asked) = part(said, "where asked") {
        assert_eq!(u64::from(got.1 == wanted), number(asked), "{label}");
    }
    assert_eq!(got.1 & 0xFFFF, 0, "{label}: on 64 KiB");
}

#[test]
fn an_images_first_view_is_at_its_base_and_the_others_are_not() {
    for kind in ["fixed", "aslr"] {
        let _drive = crate::win32::crt::TestDir::drive(&format!("xmap2406-image-{kind}"));
        let target = Target::new();
        let (mut p, child) = asker_of(&target, ALL);
        let file = dll(&mut p, kind);
        let section = p.k32("CreateFileMappingW", &[file, 0, 0x0100_0002, 0, 0, 0]);
        assert_eq!(u64::from(section != 0), number(part(windows(kind), "section").unwrap()));
        let label = |what: &str| format!("{kind} {what}");
        let first = p.map(section, ME, 0, None, 0, 2);
        same(&label("first here"), first, 0, 0);
        let second = p.map(section, ME, 0, None, 0, 2);
        same(&label("second here"), second, first.1, 0);
        let there = p.map(section, child, 0, None, 0, 2);
        same(&label("first in the child"), there, first.1, 0);
        let there_again = p.map(section, child, 0, None, 0, 2);
        same(&label("second in the child"), there_again, first.1, 0);
        assert_eq!(p.unmap(ME, second.1), 0);
        assert_eq!(p.unmap(ME, first.1), 0);
        let third = p.map(section, ME, 0, None, 0, 2);
        same(&label("here after both were unmapped"), third, first.1, 0);
        assert_eq!(p.unmap(ME, third.1), 0);
        // Another section of the same file.
        let another = p.k32("CreateFileMappingW", &[file, 0, 0x0100_0002, 0, 0, 0]);
        let fourth = p.map(another, ME, 0, None, 0, 2);
        same(&label("another section of the file"), fourth, first.1, 0);
        assert_eq!(p.unmap(ME, fourth.1), 0);
        // The base taken by something else.
        let taken = p.k32("VirtualAlloc", &[first.1, 0x1000, 0x2000, 1]);
        assert_eq!(taken, first.1, "reserved");
        let fifth = p.map(section, ME, 0, None, 0, 2);
        same(&label("with the first view's address reserved (1)"), fifth, first.1, 0);
        assert_eq!(fifth.0, NOT_AT_BASE);
        assert_eq!(p.unmap(ME, fifth.1), 0);
        // (Another address that is free, found while the base is taken.)
        let free = p.k32("VirtualAlloc", &[0, 0x10_0000, 0x2000, 1]);
        assert!(free != 0 && free != first.1);
        assert_eq!(p.k32("VirtualFree", &[free, 0, 0x8000]), 1);
        assert_eq!(p.k32("VirtualFree", &[taken, 0, 0x8000]), 1);
        // An address asked for: the base, and another.
        let sixth = p.map(section, ME, first.1, None, 0, 2);
        same(&label("asked at the first view's address"), sixth, first.1, first.1);
        assert_eq!(p.unmap(ME, sixth.1), 0);
        let seventh = p.map(section, ME, free, None, 0, 2);
        same(&label("asked at another free address"), seventh, first.1, free);
        assert_eq!(p.unmap(ME, seventh.1), 0);
        p.end();
    }
}

#[test]
fn a_read_only_image_section_maps_no_view_that_writes_or_executes() {
    let _drive = crate::win32::crt::TestDir::drive("xmap2406-image-protect");
    let mut p = Proc::new(true);
    let file = dll(&mut p, "fixed");
    for (made, protect) in [("readonly", 0x02u64), ("writecopy", 0x08)] {
        let said = windows(&format!("fixed section {made}"));
        let section = p.k32("CreateFileMappingW", &[file, 0, 0x0100_0000 | protect, 0, 0, 0]);
        assert_eq!(u64::from(section != 0), number(part(said, "made").unwrap()), "{said}");
        let views = said.split("; ").nth(1).unwrap();
        for (label, view) in [("noaccess", 0x01u64), ("readonly", 0x02), ("readwrite", 0x04), ("writecopy", 0x08), ("execute", 0x10), ("execute_read", 0x20), ("execute_readwrite", 0x40), ("execute_writecopy", 0x80)] {
            let mut words = views.split(' ');
            words.by_ref().find(|word| *word == label).unwrap();
            let status = number(words.next().unwrap()) as u32;
            let got = p.map(section, ME, 0, None, 0, view);
            assert_eq!(got.0, status, "a {made} image section's {label} view: {said}");
            if got.0 >> 30 != 3 {
                assert_eq!(p.unmap(ME, got.1), 0);
            }
        }
        // MapViewOfFile's desired access.
        let said = windows(&format!("fixed section {made} MapViewOfFile"));
        for (label, access) in [("FILE_MAP_READ", 0x4u64), ("FILE_MAP_WRITE", 0x2), ("FILE_MAP_COPY", 0x1), ("FILE_MAP_EXECUTE", 0x20), ("FILE_MAP_READ|FILE_MAP_EXECUTE", 0x24), ("FILE_MAP_ALL_ACCESS", 0xF_001F), ("access 0", 0)] {
            let line = said.split("; ").find_map(|part| part.strip_prefix(label)?.strip_prefix(' ')).unwrap_or_else(|| panic!("{label}: {said}"));
            let (view, error) = p.call("kernel32.dll", "MapViewOfFile", &[section, access, 0, 0, 0]);
            assert_eq!(u64::from(view != 0), number(line), "MapViewOfFile {label} of a {made} image section: {line}");
            if view == 0 {
                let mut words = line.split(' ');
                words.by_ref().find(|word| *word == "err").unwrap();
                assert_eq!(u64::from(error), number(words.next().unwrap()), "MapViewOfFile {label}: {line}");
            } else {
                assert_eq!(p.k32("UnmapViewOfFile", &[view]), 1);
            }
        }
        assert_eq!(p.k32("CloseHandle", &[section]), 1);
    }
    p.end();
}
