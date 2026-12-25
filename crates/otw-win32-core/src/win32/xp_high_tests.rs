//! The NT 4 / 2000 / XP KERNEL32 functions take a 64-bit program's
//! pointers whole (#2028): the counters, code-page infos, FILETIMEs, disk
//! sizes, affinity masks, paths and number buffers at addresses above
//! 4 GiB (the 64-bit MSYS2 runtime's heap at 0x8_0000_0000, whose low
//! half is 0) are read and written there, EncodePointer gives the pointer
//! back whole, and nothing is written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

const HEAP: u64 = 0x8_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn call(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    let _ = m.write_bytes_at(at, bytes);
    at
}

fn wide(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    put(m, at, &units)
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn counters_code_pages_times_masks_and_pointers_are_written_above_4_gib() {
    let (ctx, mut m) = x64();
    assert_eq!(call(&ctx, &mut m, "QueryPerformanceFrequency", &[HEAP]), 1);
    assert_eq!(m.read_u64_at(HEAP), Some(1_000_000));
    put(&mut m, HEAP + 0x10, &[0xEE; 8]);
    assert_eq!(call(&ctx, &mut m, "QueryPerformanceCounter", &[HEAP + 0x10]), 1);
    assert_ne!(m.read_u64_at(HEAP + 0x10), Some(0xEEEE_EEEE_EEEE_EEEE));
    // CPINFO { MaxCharSize, DefaultChar[2], LeadByte[12] }.
    assert_eq!(call(&ctx, &mut m, "GetCPInfo", &[1252, HEAP + 0x20]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x20), Some(1));
    assert_eq!(m.read_bytes_at(HEAP + 0x24, 1).unwrap(), b"?");
    // 1980-01-01 00:00:00 (date 0x21, time 0): FILETIME 0x01A8_E79F_E1D5_8000.
    assert_eq!(call(&ctx, &mut m, "DosDateTimeToFileTime", &[0x21, 0, HEAP + 0x40]), 1);
    assert_eq!(m.read_u64_at(HEAP + 0x40), Some(0x01A8_E79F_E1D5_8000));
    // (process, &process mask, &system mask): DWORD_PTRs.
    put(&mut m, HEAP + 0x50, &[0; 16]);
    assert_eq!(call(&ctx, &mut m, "GetProcessAffinityMask", &[u64::MAX, HEAP + 0x50, HEAP + 0x58]), 1);
    assert_ne!(m.read_u64_at(HEAP + 0x50), Some(0));
    assert_eq!(m.read_u64_at(HEAP + 0x50), m.read_u64_at(HEAP + 0x58));
    // OTW's encoding is the pointer itself: given back whole.
    assert_eq!(call(&ctx, &mut m, "EncodePointer", &[HEAP + 0x1234]), HEAP + 0x1234);
    assert_eq!(call(&ctx, &mut m, "DecodePointer", &[HEAP + 0x1234]), HEAP + 0x1234);
    low_half_untouched(&m);
}

#[test]
fn disk_space_number_formats_and_the_dll_directory_take_their_pointers_above_4_gib() {
    let (ctx, mut m) = x64();
    // (root, &available, &total, &free), the root at the heap's start.
    let root = wide(&mut m, HEAP, "C:\\");
    put(&mut m, HEAP + 0x100, &[0; 24]);
    assert_eq!(call(&ctx, &mut m, "GetDiskFreeSpaceExW", &[root, HEAP + 0x100, HEAP + 0x108, HEAP + 0x110]), 1);
    for at in [HEAP + 0x100, HEAP + 0x108, HEAP + 0x110] {
        assert_ne!(m.read_u64_at(at), Some(0), "{at:#x}");
    }
    // (locale, flags, value, format, buffer, size): the value as given.
    let value = put(&mut m, HEAP + 0x200, b"1234\0");
    assert_eq!(call(&ctx, &mut m, "GetNumberFormatA", &[0x409, 0, value, 0, HEAP + 0x300, 16]), 5);
    assert_eq!(crate::win32::read_cstr_at(&mut m, HEAP + 0x300), b"1234");
    let value = wide(&mut m, HEAP + 0x400, "42");
    assert_eq!(call(&ctx, &mut m, "GetNumberFormatW", &[0x409, 0, value, 0, HEAP + 0x500, 16]), 3);
    assert_eq!(crate::win32::unicode::read_wstr_at(&mut m, HEAP + 0x500), "42".encode_utf16().collect::<Vec<_>>());
    // SetDllDirectoryW of a path at an address whose low half is 0: the
    // directory kept, not cleared as NULL would.
    let folder = wide(&mut m, HEAP + 0x1_0000_0000, "C:\\plugins");
    assert_eq!(call(&ctx, &mut m, "SetDllDirectoryW", &[folder]), 1);
    // (GetDllDirectoryW's buffer below 4 GiB: only the setter here.)
    assert_eq!(call(&ctx, &mut m, "GetDllDirectoryW", &[64, 0x5000_0000]), 10);
    assert_eq!(crate::win32::unicode::read_wstr_at(&mut m, 0x5000_0000), "C:\\plugins".encode_utf16().collect::<Vec<_>>());
    low_half_untouched(&m);
}

#[test]
fn a_view_asked_for_above_4_gib_is_refused_not_placed_at_its_low_half() {
    let (ctx, mut m) = x64();
    let _root = crate::win32::crt::TestDir::drive("view2028").kept();
    // A file's mapping (the paging file's are `ipc`'s sections).
    const NAME: u64 = 0x5000_0000;
    put(&mut m, NAME, b"C:\\view2028.bin\0");
    let file = call(&ctx, &mut m, "CreateFileA", &[NAME, 0xC000_0000, 0, 0, 2, 0x80, 0]);
    assert_ne!(file as u32, u32::MAX);
    // (file, attributes, PAGE_READWRITE, size high, size low, name)
    let mapping = call(&ctx, &mut m, "CreateFileMappingA", &[file, 0, 4, 0, 0x1000, 0]);
    assert_ne!(mapping, 0, "error {}", ctx.shared.borrow().last_error);
    // (mapping, FILE_MAP_WRITE, offset, bytes, the address): 0x8_0001_0000's
    // low half is on 64 KiB and free.
    assert_eq!(call(&ctx, &mut m, "MapViewOfFileEx", &[mapping, 2, 0, 0, 0x1000, HEAP + 0x1_0000]), 0);
    assert_eq!(ctx.shared.borrow().last_error, crate::win32::mapped_file::ERROR_INVALID_ADDRESS);
}

#[test]
fn freeing_an_environment_block_above_4_gib_leaves_the_block_at_its_low_half() {
    let (ctx, mut m) = x64();
    let block = call(&ctx, &mut m, "GetEnvironmentStringsA", &[]) as u32;
    assert_ne!(block, 0);
    assert_eq!(call(&ctx, &mut m, "FreeEnvironmentStringsA", &[HEAP | u64::from(block)]), 1);
    assert!(ctx.shared.borrow().heap.size_of(block).is_some(), "the block at the low half was freed");
    assert_eq!(call(&ctx, &mut m, "FreeEnvironmentStringsA", &[u64::from(block)]), 1);
    assert!(ctx.shared.borrow().heap.size_of(block).is_none());
}
