//! KERNEL32's small functions take a 64-bit program's pointers whole
//! (#2028): its strings, buffers and outs may be above 4 GiB with no low
//! mirror (the 64-bit MSYS2 runtime's heap at 0x8_0000_0000, whose low
//! half is 0). What each gives is at the whole address, a pointer whose
//! low half is 0 is no NULL, a name whose low half is below 0x10000 no
//! atom, the A forms hand the program's other pointers on to their W
//! functions whole, and nothing is written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

/// The MSYS2 runtime's heap: its low half is 0.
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

fn text(m: &mut High, at: u64, text: &str) -> u64 {
    put(m, at, &[text.as_bytes(), b"\0"].concat())
}

fn wide(m: &mut High, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    put(m, at, &units)
}

fn read_wide(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(m, at))
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// Nothing was written in the low 64 KiB, where the high addresses' low
/// halves are.
fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn the_queries_write_their_outs_above_4_gib() {
    let (ctx, mut m) = x64();
    // AppPolicy (GetCurrentThreadEffectiveToken, &policy): the policy at
    // the heap's start, whose low half is 0.
    put(&mut m, HEAP, &77u32.to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "AppPolicyGetWindowingModel", &[0xFFFF_FFFF_FFFF_FFFA, HEAP]), 0);
    assert_eq!(m.read_u32_at(HEAP), Some(2));
    // A pointer whose low half is 0 is no NULL.
    assert_eq!(call(&ctx, &mut m, "GetPhysicallyInstalledSystemMemory", &[HEAP + 0x100_0000_0000]), 1);
    assert_ne!(m.read_u64_at(HEAP + 0x100_0000_0000), Some(0));
    assert_eq!(call(&ctx, &mut m, "GetFirmwareType", &[HEAP + 0x200_0000_0000]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x200_0000_0000), Some(2));
    put(&mut m, HEAP + 0x10, &[0xFF, 0xFF]);
    assert_eq!(call(&ctx, &mut m, "GetNumaProximityNodeEx", &[0, HEAP + 0x10]), 1);
    assert_eq!(m.read_u16_at(HEAP + 0x10), Some(0));
    assert_eq!(call(&ctx, &mut m, "GetNumaAvailableMemoryNodeEx", &[0, HEAP + 0x20]), 1);
    assert_ne!(m.read_u64_at(HEAP + 0x20), Some(0));
    // GROUP_AFFINITY { KAFFINITY Mask; WORD Group; WORD Reserved[3] }.
    put(&mut m, HEAP + 0x40, &[0xEE; 16]);
    assert_eq!(call(&ctx, &mut m, "GetNumaNodeProcessorMaskEx", &[0, HEAP + 0x40]), 1);
    assert_ne!(m.read_u64_at(HEAP + 0x40), Some(0));
    assert_eq!(m.read_bytes_at(HEAP + 0x48, 8).unwrap(), [0; 8]);
    put(&mut m, HEAP + 0x60, &1u32.to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "IsProcessCritical", &[u64::MAX, HEAP + 0x60]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x60), Some(0));
    // The system's pointer encoding is the pointer, given back whole.
    assert_eq!(call(&ctx, &mut m, "EncodeSystemPointer", &[HEAP + 0x1234]), HEAP + 0x1234);
    assert_eq!(call(&ctx, &mut m, "DecodeSystemPointer", &[HEAP + 0x1234]), HEAP + 0x1234);
    low_half_untouched(&m);
}

#[test]
fn the_wide_atoms_and_the_locale_names_number_format_read_and_write_above_4_gib() {
    let (ctx, mut m) = x64();
    // A name whose low half (0x10) is below 0x10000: a name, no atom.
    let name = wide(&mut m, HEAP + 0x10, "OtwAtomW2028");
    let atom = call(&ctx, &mut m, "AddAtomW", &[name]);
    assert!(atom >= 0xC000, "an integer atom: {atom:#x}");
    assert_eq!(call(&ctx, &mut m, "FindAtomW", &[name]), atom);
    assert_eq!(call(&ctx, &mut m, "GetAtomNameW", &[atom, HEAP + 0x100, 64]), 12);
    assert_eq!(read_wide(&mut m, HEAP + 0x100), "OtwAtomW2028");
    // (locale name, flags, value, NUMBERFMTW or NULL, buffer, size)
    let locale = wide(&mut m, HEAP + 0x200, "en-US");
    let value = wide(&mut m, HEAP + 0x300, "1234.5");
    let length = call(&ctx, &mut m, "GetNumberFormatEx", &[locale, 0, value, 0, HEAP + 0x400, 64]);
    let written = read_wide(&mut m, HEAP + 0x400);
    assert!(written.starts_with('1') && (written.ends_with('5') || written.ends_with('0')), "{written:?}");
    assert_eq!(length as usize, written.len() + 1, "error {}", last_error(&ctx));
    low_half_untouched(&m);
}

#[test]
fn the_ansi_file_forms_hand_their_pointers_above_4_gib_on_whole() {
    let (ctx, mut m) = x64();
    let _root = crate::win32::crt::TestDir::drive("small2028").kept();
    // CreateDirectoryExA (template, new, security), the new one's name at
    // the heap's start; CreateDirectoryExW's above 4 GiB too.
    let folder = text(&mut m, HEAP, "C:\\d2028");
    assert_eq!(call(&ctx, &mut m, "CreateDirectoryExA", &[0, folder, 0]), 1, "error {}", last_error(&ctx));
    let folder_w = wide(&mut m, HEAP + 0x100, "C:\\e2028");
    assert_eq!(call(&ctx, &mut m, "CreateDirectoryExW", &[0, folder_w, 0]), 1, "error {}", last_error(&ctx));
    // A file to look at: CreateSemaphoreExA's name above 4 GiB names it.
    let semaphore = text(&mut m, HEAP + 0x200, "otw-sem-2028");
    let handle = call(&ctx, &mut m, "CreateSemaphoreExA", &[0, 1, 2, semaphore, 0, 0x1F_0003]);
    assert_ne!(handle, 0, "error {}", last_error(&ctx));
    assert_eq!(last_error(&ctx), 0);
    let again = call(&ctx, &mut m, "CreateSemaphoreExA", &[0, 1, 2, semaphore, 0, 0x1F_0003]);
    assert_eq!(last_error(&ctx), 183, "the second is the same named semaphore");
    assert_ne!(again, 0);
    // GetFileAttributesExA (path, GetFileExInfoStandard, &data): the
    // directory's attributes at the out above 4 GiB.
    assert_eq!(call(&ctx, &mut m, "GetFileAttributesExA", &[folder, 0, HEAP + 0x300]), 1, "error {}", last_error(&ctx));
    assert_eq!(m.read_u32_at(HEAP + 0x300).unwrap() & 0x10, 0x10, "FILE_ATTRIBUTE_DIRECTORY");
    // CopyFileExA (from, to, progress, data, &cancel, flags) with the
    // cancel flag above 4 GiB (FALSE).
    let from = text(&mut m, HEAP + 0x400, "C:\\d2028\\a.txt");
    let created = SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &ImportName::ByName("CreateFileA".into()),
        &Args::new(vec![from, 0x4000_0000, 0, 0, 2, 0x80, 0], true), 0).unwrap();
    call(&ctx, &mut m, "CloseHandle", &[u64::from(created.value)]);
    let to = text(&mut m, HEAP + 0x500, "C:\\d2028\\b.txt");
    put(&mut m, HEAP + 0x600, &0u32.to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "CopyFileExA", &[from, to, 0, 0, HEAP + 0x600, 0]), 1, "error {}", last_error(&ctx));
    // GetCompressedFileSizeA (path, &high): the high half at the out.
    put(&mut m, HEAP + 0x700, &[0xEE; 4]);
    assert_eq!(call(&ctx, &mut m, "GetCompressedFileSizeA", &[to, HEAP + 0x700]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x700), Some(0));
    // GetFinalPathNameByHandleA (file, buffer, size, flags) into a
    // buffer at an address whose low half is 0.
    let file = SystemCalls::call(&ctx, &mut m, "KERNEL32.dll", &ImportName::ByName("CreateFileA".into()),
        &Args::new(vec![to, 0x8000_0000, 1, 0, 3, 0x80, 0], true), 0).unwrap().value;
    let length = call(&ctx, &mut m, "GetFinalPathNameByHandleA", &[u64::from(file), HEAP + 0x1_0000_0000, 260, 0]);
    assert!(length > 0 && length < 260, "length {length}, error {}", last_error(&ctx));
    let path = crate::win32::read_cstr_at(&mut m, HEAP + 0x1_0000_0000);
    assert!(String::from_utf8_lossy(&path).to_ascii_lowercase().ends_with("b.txt"), "{path:?}");
    low_half_untouched(&m);
}
