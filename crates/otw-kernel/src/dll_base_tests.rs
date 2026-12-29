//! Where an x64 process's DLLs go (#2739).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::layout::SENTINEL_BASE;
use crate::loader::{load, LoadResult};
use crate::memory::{HEAP64_EXTRA_BASE, HEAP64_EXTRA_SIZE, POOL_BASE};
use crate::pe::testing::{pe, pe_for_machine};
use crate::pe::IMAGE_FILE_MACHINE_ARM64;
use crate::syscall::{widen, GenuineFirst};

const OPTIONAL: usize = 0x58;
const MIB: u32 = 1 << 20;

/// A DLL linked at `base`, of `size` bytes in memory, with a relocation
/// directory or without.
fn dll(machine: u16, is64: bool, base: u64, size: u32, relocations: bool) -> PeImage {
    let mut file = pe_for_machine(machine, is64, true, &[], &["f"]);
    let directories = if is64 {
        file[OPTIONAL + 24..OPTIONAL + 32].copy_from_slice(&base.to_le_bytes());
        OPTIONAL + 112
    } else {
        file[OPTIONAL + 28..OPTIONAL + 32].copy_from_slice(&(base as u32).to_le_bytes());
        OPTIONAL + 96
    };
    file[OPTIONAL + 56..OPTIONAL + 60].copy_from_slice(&size.to_le_bytes());
    // (An empty table: a block header of no length ends it.)
    let (rva, length) = if relocations { (0x40u32, 8u32) } else { (0, 0) };
    file[directories + 40..directories + 44].copy_from_slice(&rva.to_le_bytes());
    file[directories + 44..directories + 48].copy_from_slice(&length.to_le_bytes());
    PeImage::parse(file).unwrap()
}

fn x64(base: u64) -> PeImage {
    dll(IMAGE_FILE_MACHINE_AMD64, true, base, 0x3000, true)
}

fn start(is64: bool, dlls: Vec<PeImage>) -> LoadResult {
    let mut inputs = vec![("app.exe".to_owned(), PeImage::parse(pe(is64, false, &[], &[])).unwrap())];
    inputs.extend(dlls.into_iter().enumerate().map(|(n, image)| (format!("dll{n}.dll"), image)));
    load(inputs, &GenuineFirst).unwrap()
}

fn bases(loaded: &LoadResult) -> Vec<u32> {
    loaded.modules.iter().map(|m| m.image.image_base).collect()
}

fn fits_i32(address: u64) -> bool {
    i32::try_from(address as i64).is_ok()
}

#[test]
fn only_x64_dlls_linked_above_4_gib_that_can_move_go_up() {
    assert!(wanted(&x64(0x1_8000_0000)));
    assert!(!wanted(&x64(0x1000_0000)), "linked below 4 GiB");
    assert!(!wanted(&x64(0xF100_0000)), "linked in the window: it asks for that place itself");
    assert!(!wanted(&dll(IMAGE_FILE_MACHINE_AMD64, true, 0x1_8000_0000, 0x3000, false)), "nothing to relocate");
    assert!(!wanted(&dll(IMAGE_FILE_MACHINE_ARM64, true, 0x1_8000_0000, 0x3000, true)));
    assert!(!wanted(&dll(0x14C, false, 0x1000_0000, 0x3000, true)), "a 32-bit DLL");
    // Programs, linked where Visual C++ links them.
    let mut program = pe(true, false, &[], &[]);
    program[OPTIONAL + 24..OPTIONAL + 32].copy_from_slice(&0x1_4000_0000u64.to_le_bytes());
    assert!(!wanted(&PeImage::parse(program).unwrap()));
}

#[test]
fn a_dll_and_what_is_near_it_never_fit_a_signed_32_bit_number() {
    // coreclr.dll, some 5 MB, the first and the last to fit the window.
    let size = 5 * MIB;
    let first = place(size, &[]).unwrap();
    assert_eq!(first, DLL_WINDOW);
    let last = place(size, &[(DLL_WINDOW.into(), u64::from(NTDLL_HANDLE - size))]).unwrap();
    assert_eq!(last, NTDLL_HANDLE - size);
    for base in [first, last] {
        let end = u64::from(base) + u64::from(size);
        assert!(!fits_i32(base.into()));
        // The runtime takes what is within reach of it as near: of the
        // memory allocations come from, nothing below 2 GiB.
        let near = end - REACH;
        for (from, to) in [(POOL_BASE, HEAP64_EXTRA_BASE), (HEAP64_EXTRA_BASE + HEAP64_EXTRA_SIZE, SENTINEL_BASE)] {
            assert!(u64::from(from) < near && u64::from(to) < near, "{base:#x} is near {from:#x}..{to:#x}");
        }
        // What is put right behind it is above 2 GiB as well.
        assert!(!fits_i32(end));
        // A call's result there is the address, not a negative number.
        assert_eq!(widen(base), u64::from(base));
    }
}

#[test]
fn many_dlls_go_one_after_the_other_and_past_what_is_there() {
    let mut taken = vec![(0x40_0000u64, 0x50_0000u64), (u64::from(DLL_WINDOW) + 0x2_0000, u64::from(DLL_WINDOW) + 0x2_1000)];
    let mut seen: Vec<(u64, u64)> = Vec::new();
    for n in 0..200u32 {
        let size = 0x1000 * (1 + n % 40);
        let base = place(size, &taken).unwrap();
        assert_eq!(base % 0x1_0000, 0);
        let range = (u64::from(base), u64::from(base) + u64::from(size));
        assert!(range.0 >= DLL_WINDOW.into() && range.1 <= NTDLL_HANDLE.into());
        assert!(taken.iter().all(|&(s, e)| range.1 <= s || e <= range.0), "{range:x?} is taken");
        taken.push(range);
        seen.push(range);
    }
    assert!(seen.windows(2).all(|pair| pair[0].0 < pair[1].0), "each behind the last");
}

#[test]
fn an_unloaded_dlls_place_is_used_again() {
    let keep = (u64::from(DLL_WINDOW), u64::from(DLL_WINDOW) + 0x1_0000);
    for _ in 0..1000 {
        let mut taken = vec![keep];
        let one = place(0x3000, &taken).unwrap();
        taken.push((one.into(), u64::from(one) + 0x3000));
        let two = place(0x3000, &taken).unwrap();
        assert_eq!((one, two), (DLL_WINDOW + 0x1_0000, DLL_WINDOW + 0x2_0000));
    }
}

#[test]
fn a_full_window_sends_a_dll_right_below_it_and_never_among_the_system_handles() {
    let top = u64::from(NTDLL_HANDLE);
    let window = (u64::from(DLL_WINDOW), top);
    assert_eq!(place(0x3000, &[window]), Some(0xE000_0000));
    assert_eq!(place(0x3000, &[(0xE000_0000, top)]), Some(0xD000_0000));
    assert_eq!(place(0x3000, &[(0xD000_0000, top)]), Some(0xC000_0000));
    assert_eq!(place(0x3000, &[(0xC000_0000, top)]), None, "the loader finds it a place of the old kind");
    // One larger than the window (Chromium's is).
    assert_eq!(place(300 * MIB, &[]), Some(0xE000_0000));
    assert_eq!(place(300 * MIB, &[(0xE000_0000, 0xE001_0000)]), Some(0xE001_0000));
    assert_eq!(place(u32::MAX, &[]), None);
}

#[test]
fn a_starting_programs_dlls_are_in_the_window() {
    let loaded = start(true, vec![x64(0x1_8000_0000), x64(0x1_8000_0000), x64(0x7FFB_0000_0000)]);
    assert_eq!(bases(&loaded), [0x40_0000, DLL_WINDOW, DLL_WINDOW + 0x1_0000, DLL_WINDOW + 0x2_0000]);
    for module in &loaded.modules[1..] {
        // Its header says where it is, as Windows' loader leaves it.
        let written = u64::from_le_bytes(module.memory[OPTIONAL + 24..OPTIONAL + 32].try_into().unwrap());
        assert_eq!(written, u64::from(module.image.image_base));
    }
}

#[test]
fn a_starting_programs_other_dlls_keep_their_places() {
    // Linked below 4 GiB, in the window or not, with relocations or not.
    let stay = [x64(0x6200_0000), x64(DLL_WINDOW.into()), dll(IMAGE_FILE_MACHINE_AMD64, true, u64::from(DLL_WINDOW) + 0x2_0000, 0x3000, false)];
    let mut dlls = vec![x64(0x1_8000_0000), x64(0x1_8000_0000)];
    dlls.extend(stay);
    assert_eq!(
        bases(&start(true, dlls)),
        [0x40_0000, DLL_WINDOW + 0x1_0000, DLL_WINDOW + 0x3_0000, 0x6200_0000, DLL_WINDOW, DLL_WINDOW + 0x2_0000],
        "the ones that move go around them"
    );
    // One of resources only, and ARM64's, from 256 MiB up as before.
    let resources = dll(IMAGE_FILE_MACHINE_AMD64, true, 0x1_8000_0000, 0x3000, false);
    let arm64 = dll(IMAGE_FILE_MACHINE_ARM64, true, 0x1_8000_0000, 0x3000, true);
    assert_eq!(bases(&start(true, vec![resources, arm64])), [0x40_0000, 0x1000_0000, 0x1001_0000]);
    // A 32-bit program's.
    let x86 = dll(0x14C, false, 0x1000_0000, 0x3000, true);
    assert_eq!(bases(&start(false, vec![x86.clone(), x86])), [0x40_0000, 0x1000_0000, 0x1001_0000]);
}

#[test]
fn a_program_that_runs_above_4_gib_has_its_dlls_in_the_window() {
    // #2652: linked at 0x1_0000_0000 without relocations.
    let mut file = pe(true, false, &[], &[]);
    file[OPTIONAL + 16..OPTIONAL + 20].copy_from_slice(&0x1000u32.to_le_bytes());
    file[OPTIONAL + 24..OPTIONAL + 32].copy_from_slice(&0x1_0000_0000u64.to_le_bytes());
    let program = PeImage::parse(file).unwrap();
    let low = program.image_base;
    let loaded = load(vec![("peazip.exe".to_owned(), program), ("a.dll".to_owned(), x64(0x1_8000_0000))], &GenuineFirst).unwrap();
    assert_eq!(bases(&loaded), [low, DLL_WINDOW]);
    assert_eq!(loaded.modules[0].image.high_base(), Some(0x1_0000_0000));
}
