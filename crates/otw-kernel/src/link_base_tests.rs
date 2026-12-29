//! Where programs without relocations go (#2652), against what Windows
//! answered (`testdata/base2652-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::loader::{load, LoadError};
use crate::memory::{HEAP_BASE, HEAP_SIZE};
use crate::pe::testing::pe;
use crate::pe::IMAGE_FILE_MACHINE_ARM64;
use crate::syscall::GenuineFirst;

const WINDOWS: &str = include_str!("testdata/base2652-windows.txt");
const X64: u16 = IMAGE_FILE_MACHINE_AMD64;
const SMALL: u32 = 0x1_0000;
const BIG: u32 = (300 << 20) + 0x1_0000;

/// A program with code, linked at `base` with no relocations.
fn fixed(is64: bool, base: u64, size: u32) -> Vec<u8> {
    let mut file = pe(is64, false, &[], &[]);
    let optional = 0x58;
    if !is64 {
        // Characteristics: not large address aware, as the linker has it.
        file[0x56] &= !0x20;
    }
    file[optional + 16..optional + 20].copy_from_slice(&0x1000u32.to_le_bytes());
    if is64 {
        file[optional + 24..optional + 32].copy_from_slice(&base.to_le_bytes());
    } else {
        file[optional + 28..optional + 32].copy_from_slice(&(base as u32).to_le_bytes());
    }
    file[optional + 56..optional + 60].copy_from_slice(&size.to_le_bytes());
    file
}

/// What becomes of the program, in the words of the kept lines.
fn ours(is64: bool, base: u64, size: u32) -> String {
    let image = PeImage::parse(fixed(is64, base, size));
    if let Some(error) = refused(&image) {
        return format!("refused error={error}");
    }
    match image {
        Ok(image) if !conflicts(&image) => {
            assert_eq!(image.start_va(), base + 0x1000, "it starts where it was linked");
            "started at_base=1 exit=2a".into()
        }
        Ok(_) | Err(PeError::NoPlaceAtBase(_)) => format!("started at_base=0 exit={STATUS_CONFLICTING_ADDRESSES:x}"),
        Err(error) => panic!("{base:#x}: {error}"),
    }
}

#[test]
fn a_program_without_relocations_runs_at_its_base_or_ends_as_on_windows() {
    // Below 4 GiB OTW has things of its own where Windows has nothing.
    let not_yet = [("x64", "small.exe", 0x5000_0000), ("x64", "small.exe", 0x7000_0000), ("x64", "small.exe", 0x7FFD_0000), ("x64", "small.exe", 0xFFF0_0000), ("x86", "small.exe", 0x7000_0000)];
    let mut seen = 0;
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#')) {
        let (asked, told) = line.split_once(": ").unwrap();
        let [arch, program, base] = asked.split(' ').collect::<Vec<_>>()[..] else { panic!("{line}") };
        let base = u64::from_str_radix(base, 16).unwrap();
        let ours = ours(arch == "x64", base, if program == "small.exe" { SMALL } else { BIG });
        if not_yet.contains(&(arch, program, base)) {
            assert_eq!(ours, "started at_base=0 exit=c0000018", "{line}");
        } else {
            assert!(told.starts_with(&ours), "{line}: {ours}");
        }
        seen += 1;
    }
    assert!(seen > 40, "{seen} lines");
}

#[test]
fn the_low_view_is_the_cut_base_where_there_is_room_and_else_the_separate_views_window() {
    // As before (#129).
    assert_eq!(low_view(X64, false, 0x1_4000_0000, 0x5_C000), Some(0x4000_0000));
    assert_eq!(low_view(X64, false, 0x1_2000_0000, 0x1000), Some(0x2000_0000));
    // Low half 0 (Free Pascal), on the stack and heap, the larger heap,
    // the sentinel, NTDLL; a cut base with too little room behind it.
    for base in [0x1_0000_0000, 0x4_0000_0000, 0x1_0040_0000, 0x1_5000_0000, 0x1_6FFF_0000, 0x1_8000_0000, 0x1_FFF0_0000, 0x7FF6_0000_0000] {
        assert_eq!(low_view(X64, false, base, 0x1000), Some(SEPARATE_BASE), "{base:#x}");
    }
    assert_eq!(low_view(X64, false, 0x1_4000_0000, 0x1000_0001), Some(SEPARATE_BASE));
    // Not on a 64 KiB boundary; a DLL; ARM64; below 4 GiB; no size; more
    // than the window holds; past the end.
    assert_eq!(low_view(X64, false, 0x1_4000_1000, 0x1000), None);
    assert_eq!(low_view(X64, true, 0x1_4000_0000, 0x1000), None);
    assert_eq!(low_view(IMAGE_FILE_MACHINE_ARM64, false, 0x1_4000_0000, 0x1000), None);
    assert_eq!(low_view(X64, false, 0x4000_0000, 0x1000), None);
    assert_eq!(low_view(X64, false, 0x1_0000_0000, 0), None);
    assert_eq!(low_view(X64, false, 0x1_0000_0000, 0x2000_0000), None);
    assert_eq!(low_view(X64, false, 0x7FFF_FFFE_0000, 0x1_0001), None);
    assert_eq!(low_view(X64, false, 0xFFFF_FFFF_FFFF_0000, 0x1_0000), None);
}

#[test]
fn a_low_view_is_clear_of_what_a_64_bit_process_has_from_the_start() {
    for (base, size) in [(0x1_0000_0000, BIG), (0x1_0040_0000, 0x1FE0_0000), (0x1_4000_0000, BIG), (0x1_6000_0000, 0x0FFF_0000)] {
        let low = u64::from(low_view(X64, false, base, size).unwrap());
        assert!(low_views(base).contains(&(low as u32)));
        let end = low + whole(size);
        assert!(low >= u64::from(HEAP_BASE) + u64::from(HEAP_SIZE), "{base:#x}");
        assert!(taken(true, true).iter().all(|&(start, stop)| end <= start || low >= stop), "{base:#x}: {low:#x}..{end:#x}");
    }
}

/// The loader leaves such a program alone, and puts no DLL on it.
#[test]
fn no_dll_goes_on_the_program() {
    for (is64, base, size) in [(true, 0x1_0000_0000, 0x3000), (true, 0x40_0000, BIG), (true, 0x1000_0000, 0x3000), (false, 0x40_0000, 0x3000)] {
        let program = PeImage::parse(fixed(is64, base, size)).unwrap();
        let low = program.image_base;
        let dll = PeImage::parse(pe(is64, true, &[], &["f"])).unwrap();
        let modules = load(vec![("APP.EXE".into(), program), ("A.dll".into(), dll)], &GenuineFirst).unwrap().modules;
        assert_eq!((modules[0].image.image_base, modules[0].image.start_va()), (low, base + 0x1000), "{base:#x}");
        let [a, b] = [0, 1].map(|i| (u64::from(modules[i].image.image_base), u64::from(modules[i].image.image_base) + modules[i].memory.len() as u64));
        assert!(a.1 <= b.0 || b.1 <= a.0, "{base:#x}: {a:x?} {b:x?}");
    }
}

#[test]
fn a_program_without_its_place_is_not_loaded_elsewhere() {
    let image = PeImage::parse(fixed(false, 0x7FFE_0000, SMALL)).unwrap();
    let error = load(vec![("APP.EXE".into(), image)], &GenuineFirst).map(|_| ()).unwrap_err();
    assert!(matches!(&error, LoadError::ConflictingAddresses(name, 0x7FFE_0000, SMALL) if name == "APP.EXE"), "{error}");
    // One with relocations goes elsewhere, as does a DLL.
    assert!(!conflicts(&PeImage::parse(pe(true, true, &[], &["f"])).unwrap()));
}
