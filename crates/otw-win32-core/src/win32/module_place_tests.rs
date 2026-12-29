//! Where LoadLibrary puts a DLL in a process whose memory has other
//! things in it (#2739, `kernel::dll_base`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{load_library, proc_address};
use crate::kernel::dll_base::DLL_WINDOW;
use crate::kernel::memory::{first_free, user_end, NTDLL_HANDLE, POOL_BASE, SEPARATE_BASE};
use crate::kernel::pe::testing::pe;
use crate::win32::nt6::testing::Sparse;
use crate::win32::{unload, vmem, ApiContext, GuestMemory};

const OPTIONAL: usize = 0x58;
/// The size in memory `pe` gives its images, on 64 KiB.
const APART: u32 = 0x1_0000;

/// A process's memory that knows what is where: [start, end).
struct Laid {
    bytes: Sparse,
    ranges: Vec<(u64, u64)>,
}

impl Laid {
    fn new(ptr_size: u32) -> Self {
        // (A 64-bit process's system images.)
        let system = if ptr_size == 8 { vec![(u64::from(NTDLL_HANDLE), u64::from(NTDLL_HANDLE) + 0x5_0000)] } else { Vec::new() };
        Self { bytes: Sparse::new(ptr_size), ranges: system }
    }
}

impl GuestMemory for Laid {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.bytes.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.bytes.ptr_size()
    }
    fn map_exact(&mut self, va: u32, size: u32) -> bool {
        let (start, end) = (u64::from(va), u64::from(va) + u64::from(size));
        if end > user_end(self.ptr_size() == 8, false) || self.ranges.iter().any(|&(s, e)| start < e && s < end) {
            return false;
        }
        self.ranges.push((start, end));
        true
    }
    fn map_region(&mut self, preferred: u32, size: u32) -> Option<u32> {
        let limit = if self.ptr_size() == 8 { u64::from(NTDLL_HANDLE) } else { 0x7000_0000 };
        let at = first_free(&self.ranges, preferred.into(), size.into(), limit).or_else(|| first_free(&self.ranges, SEPARATE_BASE.into(), size.into(), limit))?;
        self.ranges.push((at, at + u64::from(size)));
        Some(at as u32)
    }
    fn unmap(&mut self, va: u32, _size: u32) -> bool {
        let before = self.ranges.len();
        self.ranges.retain(|&(start, _)| start != u64::from(va));
        self.ranges.len() < before
    }
    fn mapped(&mut self) -> Vec<(u64, u64)> {
        self.ranges.iter().map(|&(start, end)| (start, end - 1)).collect()
    }
}

/// A DLL exporting `f`, linked at `base`, with a relocation directory (of
/// nothing) or without.
fn dll(is64: bool, base: u64, relocations: bool) -> Vec<u8> {
    let mut file = pe(is64, true, &[], &["f"]);
    let directories = if is64 {
        file[OPTIONAL + 24..OPTIONAL + 32].copy_from_slice(&base.to_le_bytes());
        OPTIONAL + 112
    } else {
        file[OPTIONAL + 28..OPTIONAL + 32].copy_from_slice(&(base as u32).to_le_bytes());
        OPTIONAL + 96
    };
    let (rva, length) = if relocations { (0x40u32, 8u32) } else { (0, 0) };
    file[directories + 40..directories + 44].copy_from_slice(&rva.to_le_bytes());
    file[directories + 44..directories + 48].copy_from_slice(&length.to_le_bytes());
    file
}

/// A process with these DLLs in its folder.
fn process(x64: bool, dlls: &[(&str, Vec<u8>)]) -> (crate::win32::crt::TestDir, ApiContext, Laid) {
    let drive = crate::win32::crt::TestDir::drive("module-place");
    std::fs::create_dir_all(drive.join("APP")).unwrap();
    for (name, bytes) in dlls {
        std::fs::write(drive.join("APP").join(name), bytes).unwrap();
    }
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = x64;
    ctx.shared.borrow_mut().program_path = b"C:\\APP\\APP.EXE".to_vec();
    (drive, ctx, Laid::new(if x64 { 8 } else { 4 }))
}

fn load(ctx: &ApiContext, memory: &mut Laid, name: &str) -> u32 {
    load_library(ctx, memory, &format!("C:\\APP\\{name}"), 0).unwrap_or_else(|error| panic!("{name}: {error}"))
}

#[test]
fn a_64_bit_programs_dlls_are_loaded_into_the_window_and_say_so() {
    let high = dll(true, 0x1_8000_0000, true);
    let (_drive, ctx, mut memory) = process(true, &[("one.dll", high.clone()), ("two.dll", high)]);
    let (one, two) = (load(&ctx, &mut memory, "one.dll"), load(&ctx, &mut memory, "two.dll"));
    assert_eq!((one, two), (DLL_WINDOW, DLL_WINDOW + APART));
    for base in [one, two] {
        assert_eq!(memory.read_u64(base + OPTIONAL as u32 + 24), Some(base.into()), "its header says where it is");
        let f = proc_address(&ctx, &mut memory, base, &crate::kernel::pe::ImportName::named("f"), 0).unwrap();
        assert!(f > base && f < base + APART, "{f:#x}");
        assert_eq!(vmem::images::public_base(&mut memory, base), base.into(), "the program is told the same, no negative number");
    }
}

#[test]
fn other_dlls_are_loaded_where_they_were_before() {
    let (_drive, ctx, mut memory) = process(
        true,
        &[("low.dll", dll(true, 0x6200_0000, true)), ("top.dll", dll(true, 0xF800_0000, true)), ("fixed.dll", dll(true, 0xF900_0000, false)), ("words.dll", dll(true, 0x1_8000_0000, false))],
    );
    let bases = ["low.dll", "top.dll", "fixed.dll", "words.dll"].map(|name| load(&ctx, &mut memory, name));
    assert_eq!(bases, [0x6200_0000, 0xF800_0000, 0xF900_0000, 0x1000_0000]);
    let (_drive, ctx, mut memory) = process(false, &[("a.dll", dll(false, 0x1000_0000, true)), ("b.dll", dll(false, 0x1000_0000, true))]);
    assert_eq!(["a.dll", "b.dll"].map(|name| load(&ctx, &mut memory, name)), [0x1000_0000, 0x1000_0000 + APART], "a 32-bit program's");
}

#[test]
fn a_dll_loaded_and_unloaded_again_and_again_stays_in_the_window() {
    let high = dll(true, 0x1_8000_0000, true);
    let (_drive, ctx, mut memory) = process(true, &[("stays.dll", high.clone()), ("goes.dll", high)]);
    assert_eq!(load(&ctx, &mut memory, "stays.dll"), DLL_WINDOW);
    let before = memory.ranges.len();
    for turn in 0..50 {
        let base = load(&ctx, &mut memory, "goes.dll");
        assert_eq!(base, DLL_WINDOW + APART, "turn {turn}");
        assert!(unload::free(&ctx, &mut memory, base, false));
        unload::settle(&ctx, &mut memory);
        assert_eq!(memory.ranges.len(), before, "its place is given back, turn {turn}");
    }
}

#[test]
fn with_the_window_full_a_dll_still_loads() {
    let high = dll(true, 0x1_8000_0000, true);
    let (_drive, ctx, mut memory) = process(true, &[("one.dll", high.clone()), ("two.dll", high)]);
    // A program that took the window for itself: right below it.
    assert!(memory.map_exact(DLL_WINDOW, NTDLL_HANDLE - DLL_WINDOW));
    assert_eq!(load(&ctx, &mut memory, "one.dll"), 0xE000_0000);
    // And one that took everything from 2 GiB up: low, as before.
    let (_drive, ctx, mut memory) = process(true, &[("one.dll", dll(true, 0x1_8000_0000, true))]);
    assert!(memory.map_exact(0x8000_0000, NTDLL_HANDLE - 0x8000_0000));
    assert_eq!(load(&ctx, &mut memory, "one.dll"), 0x1000_0000);
}

#[test]
fn allocations_keep_out_of_the_window_and_low() {
    let (_drive, ctx, mut memory) = process(true, &[("one.dll", dll(true, 0x1_8000_0000, true))]);
    let base = load(&ctx, &mut memory, "one.dll");
    // At no address: from 1 GiB up, what a runtime wants 32-bit
    // addresses of; large ones from 2 GiB up, as much as 1.5 GiB.
    assert_eq!(vmem::alloc(&ctx, &mut memory, 0, 0x1_0000, 0x3000, 4), Ok(POOL_BASE));
    assert_eq!(vmem::alloc(&ctx, &mut memory, 0, 0x6000_0000, 0x2000, 4), Ok(0x8000_0000));
    // Right behind the DLL, where the .NET runtime puts its code.
    assert_eq!(vmem::alloc(&ctx, &mut memory, base + APART, 0x4_0000, 0x2000, 0x40), Ok(base + APART));
}
