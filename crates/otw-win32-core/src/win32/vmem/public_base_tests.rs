//! A 64-bit program linked above 4 GiB without relocations (MinGW's
//! vlc-cache-gen.exe at 0x1_4000_0000), mapped there and at that base cut
//! to 32 bits, where the subsystem knows it (#129): wherever Windows
//! hands a module's base (or an address in its image) to the program, it
//! is told where it runs, the high view, and may give either view back
//! (#1470). An ordinary image's answers are as before.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::GuestMemory as _;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::testing::{read_wide, Sparse};

pub(crate) const LOW: u32 = 0x4000_0000;
pub(crate) const HIGH: u64 = 0x1_4000_0000;
/// An image at its own base below 4 GiB.
const ORDINARY: u32 = 0x40_0000;
/// The RVA of the function the program exports.
pub(crate) const FUNCTION: u32 = 0x1100;
/// The RVA of its one string table's data.
const STRINGS: u32 = 0x5000;
const PATH: &str = "C:\\VLC\\vlc-cache-gen.exe";
const TEXT: u32 = 0x10_0000;
const OUT: u32 = 0x10_1000;
const BUFFER: u32 = 0x10_2000;

/// Lay out at `base` a 64-bit program whose header says it was linked
/// at `linked` (relocations stripped): code at 0x1000, one function
/// (0x1000..0x1200, reserving 0x28 bytes) with a language handler at
/// 0x1800 in its exception table (0x3000), and a string table (block 1:
/// "high" at id 1) in its resources (0x4000). SizeOfImage 0x6000.
pub(crate) fn lay_out_program(memory: &mut dyn GuestMemory, base: u32, linked: u64) {
    memory.write_bytes(base, b"MZ").unwrap();
    memory.write_u32(base + 0x3C, 0x80).unwrap();
    let pe = base + 0x80;
    memory.write_bytes(pe, b"PE\0\0").unwrap();
    memory.write_bytes(pe + 4, &0x8664u16.to_le_bytes()).unwrap();
    // SizeOfOptionalHeader; Characteristics 0x23 (relocations stripped,
    // executable, large address aware): a program.
    memory.write_bytes(pe + 20, &[0xF0, 0, 0x23, 0]).unwrap();
    let optional = pe + 24;
    memory.write_bytes(optional, &0x20Bu16.to_le_bytes()).unwrap();
    memory.write_u32(optional + 16, 0x1000).unwrap();
    memory.write_u64(optional + 24, linked).unwrap();
    memory.write_u32(optional + 56, 0x6000).unwrap();
    memory.write_u32(optional + 108, 16).unwrap();
    // Data directories: resources (2), exceptions (3).
    memory.write_u32(optional + 112 + 2 * 8, 0x4000).unwrap();
    memory.write_u32(optional + 112 + 2 * 8 + 4, 0x100).unwrap();
    memory.write_u32(optional + 112 + 3 * 8, 0x3000).unwrap();
    memory.write_u32(optional + 112 + 3 * 8 + 4, 12).unwrap();
    for (i, value) in [0x1000u32, 0x1200, 0x2000].into_iter().enumerate() {
        memory.write_u32(base + 0x3000 + 4 * i as u32, value).unwrap();
    }
    // UNWIND_INFO: version 1, UNW_FLAG_EHANDLER, a prologue of 4 bytes,
    // one slot (sub rsp, 0x28), padded to two; the handler's RVA.
    memory.write_bytes(base + 0x2000, &[0x09, 0x04, 0x01, 0x00, 0x04, 0x42, 0x00, 0x00]).unwrap();
    memory.write_u32(base + 0x2008, 0x1800).unwrap();
    // Resources: type RT_STRING, name 1, language 0x409, one entry each.
    let root = base + 0x4000;
    for (at, id, value) in [(0, 6, 0x8000_0018u32), (0x18, 1, 0x8000_0030), (0x30, 0x409, 0x48)] {
        memory.write_bytes(root + at + 12, &[0, 0, 1, 0]).unwrap();
        memory.write_u32(root + at + 16, id).unwrap();
        memory.write_u32(root + at + 20, value).unwrap();
    }
    let mut data = Vec::new();
    for index in 0..16 {
        let units: Vec<u16> = if index == 1 { "high".encode_utf16().collect() } else { Vec::new() };
        data.extend((units.len() as u16).to_le_bytes());
        data.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    }
    memory.write_u32(root + 0x48, STRINGS).unwrap();
    memory.write_u32(root + 0x4C, data.len() as u32).unwrap();
    memory.write_bytes(base + STRINGS, &data).unwrap();
}

/// A 64-bit process whose program is laid out at `base`, linked at
/// `linked`, exporting `Exported` (`FUNCTION`).
fn process(base: u32, linked: u64) -> (ApiContext, Sparse) {
    let (mut ctx, mut memory) = crate::win32::nt6::testing::x64();
    ctx.image_base = base;
    ctx.shared.borrow_mut().program_path = PATH.as_bytes().to_vec();
    lay_out_program(&mut memory, base, linked);
    let mut module = crate::win32::LoadedModule { name: "vlc-cache-gen.exe".into(), image_base: base, size: 0x6000, ..Default::default() };
    module.exports_by_name.insert("Exported".into(), base + FUNCTION);
    ctx.modules.borrow_mut().push(module);
    (ctx, memory)
}

/// A 64-bit program's call, as its import makes it.
fn call(ctx: &ApiContext, memory: &mut Sparse, dll: &str, name: &str, args: &[u64]) -> u64 {
    let args = crate::kernel::syscall::Args::new(args.to_vec(), true);
    let outcome = crate::win32::x64::call(ctx, memory, dll, &ImportName::ByName(name.into()), &args, 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

/// `text` written at TEXT for a call of `function` (UTF-16 for a W one).
fn text(memory: &mut Sparse, function: &str, text: &str) -> u64 {
    memory.write_bytes(TEXT, &crate::win32::nt6::testing::guest_string(function, text)).unwrap();
    u64::from(TEXT)
}

/// What the module APIs tell a program laid out at `base` (linked at
/// `linked`), each answer a base or an address in its image, given back
/// relative to `told` (the base the program is told): the same list for
/// every image, so an ordinary one is seen to get what it got before.
fn told(base: u32, linked: u64, told: u64) {
    let (ctx, mut memory) = process(base, linked);
    let k32 = "KERNEL32.dll";
    let views = [u64::from(base), told];
    // GetModuleHandle(NULL), by its name, and GetModuleHandleEx.
    assert_eq!(call(&ctx, &mut memory, k32, "GetModuleHandleW", &[0]), told, "GetModuleHandleW(NULL)");
    assert_eq!(call(&ctx, &mut memory, k32, "GetModuleHandleA", &[0]), told, "GetModuleHandleA(NULL)");
    let name = text(&mut memory, "GetModuleHandleW", "vlc-cache-gen.exe");
    assert_eq!(call(&ctx, &mut memory, k32, "GetModuleHandleW", &[name]), told, "GetModuleHandleW(its name)");
    let name = text(&mut memory, "GetModuleHandleExW", "vlc-cache-gen.exe");
    assert_eq!(call(&ctx, &mut memory, k32, "GetModuleHandleExW", &[0, name, u64::from(OUT)]), 1);
    assert_eq!(memory.read_u64(OUT), Some(told), "GetModuleHandleExW(its name)");
    for view in views {
        // GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | UNCHANGED_REFCOUNT, an
        // address in its code at either view.
        memory.write_u64(OUT, 0).unwrap();
        assert_eq!(call(&ctx, &mut memory, k32, "GetModuleHandleExW", &[6, view + 0x1050, u64::from(OUT)]), 1);
        assert_eq!(memory.read_u64(OUT), Some(told), "GetModuleHandleExW(FROM_ADDRESS {view:#x})");
        assert_eq!(call(&ctx, &mut memory, "ntdll.dll", "RtlPcToFileHeader", &[view + 0x1050, u64::from(OUT)]), told);
        assert_eq!(memory.read_u64(OUT), Some(told), "RtlPcToFileHeader at {view:#x}");
    }
    // A function pointer less GetModuleHandle(NULL) is its RVA; looked up
    // by either view of its HMODULE.
    let module = call(&ctx, &mut memory, k32, "GetModuleHandleW", &[0]);
    for view in views {
        let name = text(&mut memory, "GetProcAddress", "Exported");
        let function = call(&ctx, &mut memory, k32, "GetProcAddress", &[view, name]);
        assert_eq!(function, told + u64::from(FUNCTION), "GetProcAddress({view:#x})");
        assert_eq!(function - module, u64::from(FUNCTION), "an RVA");
        // Its file, by either view.
        let length = call(&ctx, &mut memory, k32, "GetModuleFileNameW", &[view, u64::from(BUFFER), 260]);
        assert_eq!((length, read_wide(&mut memory, BUFFER)), (PATH.len() as u64, PATH.to_string()), "GetModuleFileNameW({view:#x})");
        // Its resources, by either view: the string table's data in the
        // view it runs at.
        assert_eq!(call(&ctx, &mut memory, "USER32.dll", "LoadStringW", &[view, 1, u64::from(BUFFER), 100]), 4, "LoadStringW({view:#x})");
        assert_eq!(read_wide(&mut memory, BUFFER), "high");
        let found = call(&ctx, &mut memory, k32, "FindResourceW", &[view, 1, 6]);
        assert_ne!(found, 0, "FindResourceW({view:#x})");
        let loaded = call(&ctx, &mut memory, k32, "LoadResource", &[view, found]);
        assert_eq!(call(&ctx, &mut memory, k32, "LockResource", &[loaded]), told + u64::from(STRINGS), "LockResource");
        assert_eq!(call(&ctx, &mut memory, k32, "SizeofResource", &[view, found]), 16 * 2 + 8);
    }
    // EnumProcessModules, GetModuleFileNameEx by either view, toolhelp.
    let me = u64::MAX;
    assert_eq!(call(&ctx, &mut memory, k32, "K32EnumProcessModules", &[me, u64::from(BUFFER), 64, u64::from(OUT)]), 1);
    assert_eq!(memory.read_u64(BUFFER), Some(told), "EnumProcessModules");
    for view in views {
        assert_eq!(call(&ctx, &mut memory, k32, "K32GetModuleBaseNameW", &[me, view, u64::from(BUFFER), 260]), 17, "GetModuleBaseNameW({view:#x})");
    }
    let snapshot = call(&ctx, &mut memory, k32, "CreateToolhelp32Snapshot", &[0x8, 0]);
    assert_eq!(call(&ctx, &mut memory, k32, "Module32FirstW", &[snapshot, u64::from(BUFFER)]), 1);
    // MODULEENTRY32W: modBaseAddr at 24, hModule at 40.
    assert_eq!((memory.read_u64(BUFFER + 24), memory.read_u64(BUFFER + 40)), (Some(told), Some(told)), "Module32FirstW");
    // The PEB's ImageBaseAddress, and the first thread's start (its
    // entry point) read through it.
    const PEB: u32 = 0x7FFD_0000;
    let teb = memory.current_tib();
    memory.write_u64(teb + 0x60, u64::from(PEB)).unwrap();
    name_in_peb(&ctx, &mut memory);
    assert_eq!(memory.read_u64(PEB + 0x10), Some(told), "ImageBaseAddress");
    let thread = memory.current_thread();
    assert_eq!(crate::win32::sync::thread_facts(&ctx, &mut memory, thread).1, told + 0x1000, "the start address");
    // ImageNtHeader of either view: its headers in the view it runs at.
    for view in views {
        assert_eq!(call(&ctx, &mut memory, "DBGHELP.dll", "ImageNtHeader", &[view]), told + 0x80, "ImageNtHeader({view:#x})");
        // MODULEINFO: base, size, entry point.
        assert_eq!(call(&ctx, &mut memory, k32, "K32GetModuleInformation", &[me, view, u64::from(BUFFER), 24]), 1);
        assert_eq!((memory.read_u64(BUFFER), memory.read_u64(BUFFER + 16)), (Some(told), Some(told + 0x1000)), "GetModuleInformation({view:#x})");
    }
}

#[test]
fn a_program_mapped_twice_is_told_its_high_base_and_gives_either_back() {
    assert_eq!(high_base(&mut process(LOW, HIGH).1, LOW), Some(HIGH));
    told(LOW, HIGH, HIGH);
}

/// Where the high base's low half is no place for a view (Free Pascal's
/// 0x1_0000_0000 is 0 there), the low view is elsewhere: the program is
/// told the same (#2652).
#[test]
fn a_program_whose_views_differ_in_their_low_halves_is_told_its_high_base() {
    const VIEW: u32 = crate::kernel::memory::SEPARATE_BASE;
    for high in [0x1_0000_0000, 0x1_0040_0000, 0x1_5000_0000, 0x7FF6_0000_0000] {
        assert_eq!(high_base(&mut process(VIEW, high).1, VIEW), Some(high));
        told(VIEW, high, high);
        let (ctx, mut memory) = process(VIEW, high);
        assert_eq!(low_base(&mut memory, high), Some(VIEW));
        assert_eq!(internal_address(&ctx, &mut memory, high + 0x5FFF), VIEW + 0x5FFF);
        // Past the image: no address of it.
        assert_eq!(image_at(&ctx, &mut memory, high + 0x6000), None);
        assert_eq!(image_at(&ctx, &mut memory, high - 1), None);
    }
    // A header that says so at another address: mapped once.
    assert_eq!(high_base(&mut process(LOW, 0x1_0000_0000).1, LOW), None);
    assert_eq!(low_base(&mut process(LOW, 0x1_0000_0000).1, 0x1_0000_0000), None);
}

#[test]
fn an_ordinary_image_is_told_its_base_as_before() {
    // At its own base; and one linked above 4 GiB but relocated (laid
    // out elsewhere): mapped once, low.
    assert_eq!(high_base(&mut process(ORDINARY, u64::from(ORDINARY)).1, ORDINARY), None);
    told(ORDINARY, u64::from(ORDINARY), u64::from(ORDINARY));
    told(0x50_0000, HIGH, 0x50_0000);
}

#[test]
fn the_helpers_give_the_high_view_out_and_take_either_in() {
    let (ctx, mut memory) = process(LOW, HIGH);
    assert_eq!(public_base(&mut memory, LOW), HIGH);
    assert_eq!(public_address(&ctx, &mut memory, LOW + FUNCTION), HIGH + u64::from(FUNCTION));
    // Past the image, and outside every module: as it is.
    assert_eq!(public_address(&ctx, &mut memory, LOW + 0x6000), u64::from(LOW + 0x6000));
    assert_eq!(public_address(&ctx, &mut memory, 0x7000), 0x7000);
    for view in [u64::from(LOW), HIGH] {
        assert_eq!(internal_address(&ctx, &mut memory, view + u64::from(FUNCTION)), LOW + FUNCTION);
    }
    let (ctx, mut memory) = process(ORDINARY, u64::from(ORDINARY));
    assert_eq!(public_base(&mut memory, ORDINARY), u64::from(ORDINARY));
    assert_eq!(public_address(&ctx, &mut memory, ORDINARY + FUNCTION), u64::from(ORDINARY + FUNCTION));
}
