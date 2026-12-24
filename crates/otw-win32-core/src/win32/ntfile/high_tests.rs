//! A 64-bit program's structures above 4 GiB with no low mirror reach
//! NTDLL's file calls whole (#1960): the 64-bit MSYS2 runtime does nearly
//! all its file I/O through them, with its OBJECT_ATTRIBUTES, names and
//! buffers in its heap at 0x8_0000_0000 and its IO_STATUS_BLOCKs on its
//! stacks at 0x6_0000_0000, whose low halves are 0. What each call gives
//! is at the whole address, and nothing is written at the low halves.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

/// The MSYS2 runtime's heap and a thread's stack: their low halves are 0.
const HEAP: u64 = 0x8_0000_0000;
const STACK: u64 = 0x6_0000_0000;

fn x64() -> (ApiContext, High) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, High::new())
}

fn ntdll(ctx: &ApiContext, m: &mut High, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, "ntdll.dll", &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

/// OBJECT_ATTRIBUTES at `at` naming `path` (its UNICODE_STRING at
/// `at + 0x40`, its text at `at + 0x80`), with `flags` (OBJ_INHERIT 2).
fn attributes(m: &mut High, at: u64, path: &str, flags: u32) -> u64 {
    let units: Vec<u16> = path.encode_utf16().collect();
    unicode::write_wide_at(m, at + 0x80, &units, true);
    let length = (units.len() * 2) as u16;
    let mut name = length.to_le_bytes().to_vec();
    name.extend_from_slice(&(length + 2).to_le_bytes());
    name.extend_from_slice(&[0; 4]);
    name.extend_from_slice(&(at + 0x80).to_le_bytes());
    let _ = m.write_bytes_at(at + 0x40, &name);
    let mut head = vec![0u8; 48];
    head[..4].copy_from_slice(&48u32.to_le_bytes());
    head[16..24].copy_from_slice(&(at + 0x40).to_le_bytes());
    head[24..28].copy_from_slice(&flags.to_le_bytes());
    let _ = m.write_bytes_at(at, &head);
    at
}

/// The IO_STATUS_BLOCK at `at`: (status, information).
fn io_status(m: &mut High, at: u64) -> (u64, u64) {
    (m.read_u64_at(at).unwrap(), m.read_u64_at(at + 8).unwrap())
}

/// Nothing was written in the low 64 KiB, where the high addresses' low
/// halves are.
fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn files_are_made_written_read_described_and_listed_through_structures_above_4_gib() {
    let (ctx, mut m) = x64();
    let root = crate::win32::crt::TestDir::drive("high1960").kept();
    // NtCreateFile(&handle, GENERIC_READ | GENERIC_WRITE | SYNCHRONIZE,
    // attributes, &io status, NULL, normal, share all, FILE_OVERWRITE_IF,
    // FILE_SYNCHRONOUS_IO_NONALERT | FILE_NON_DIRECTORY_FILE, NULL, 0).
    let object = attributes(&mut m, HEAP + 0x100, "\\??\\C:\\high.txt", 2);
    let status = ntdll(&ctx, &mut m, "NtCreateFile", &[STACK + 0x10, 0xC010_0000, object, STACK + 0x20, 0, 0x80, 7, 5, 0x60, 0, 0]);
    assert_eq!(status, 0, "NtCreateFile: error {}", ctx.shared.borrow().last_error);
    let file = m.read_u64_at(STACK + 0x10).unwrap();
    assert_ne!(file, 0);
    assert_eq!(io_status(&mut m, STACK + 0x20), (0, 2)); // FILE_CREATED
    // NtWriteFile(file, NULL, NULL, NULL, &io status, buffer, length,
    // &offset 0, NULL).
    let _ = m.write_bytes_at(HEAP + 0x1000, b"hello native");
    let _ = m.write_u64_at(STACK + 0x30, 0);
    assert_eq!(ntdll(&ctx, &mut m, "NtWriteFile", &[file, 0, 0, 0, STACK + 0x40, HEAP + 0x1000, 12, STACK + 0x30, 0]), 0);
    assert_eq!(io_status(&mut m, STACK + 0x40), (0, 12));
    // NtSetInformationFile(FilePositionInformation 14): back to 6.
    let _ = m.write_u64_at(HEAP + 0x1100, 6);
    assert_eq!(ntdll(&ctx, &mut m, "NtSetInformationFile", &[file, STACK + 0x50, HEAP + 0x1100, 8, 14]), 0);
    // NtReadFile at the file's position: "native".
    assert_eq!(ntdll(&ctx, &mut m, "NtReadFile", &[file, 0, 0, 0, STACK + 0x60, HEAP + 0x2000, 64, 0, 0]), 0);
    assert_eq!(io_status(&mut m, STACK + 0x60), (0, 6));
    assert_eq!(m.read_bytes_at(HEAP + 0x2000, 6).unwrap(), b"native");
    // NtQueryInformationFile(FileStandardInformation 5): EndOfFile at 8.
    assert_eq!(ntdll(&ctx, &mut m, "NtQueryInformationFile", &[file, STACK + 0x70, HEAP + 0x3000, 24, 5]), 0);
    assert_eq!(m.read_u64_at(HEAP + 0x3008), Some(12));
    assert_eq!(io_status(&mut m, STACK + 0x70), (0, 24));
    // NtQueryVolumeInformationFile(FileFsAttributeInformation 5): the
    // file system's name after 12 bytes.
    assert_eq!(ntdll(&ctx, &mut m, "NtQueryVolumeInformationFile", &[file, STACK + 0x80, HEAP + 0x3100, 0x100, 5]), 0);
    assert_ne!(m.read_u32_at(HEAP + 0x3108), Some(0));
    assert_ne!(io_status(&mut m, STACK + 0x80).1, 0);
    // NtDuplicateObject: the new handle written at its whole address.
    assert_eq!(ntdll(&ctx, &mut m, "NtDuplicateObject", &[u64::MAX, file, u64::MAX, STACK + 0x90, 0, 0, 2]), 0);
    assert_ne!(m.read_u64_at(STACK + 0x90), Some(0));
    assert_eq!(ntdll(&ctx, &mut m, "NtClose", &[file]), 0);
    assert_eq!(std::fs::read(root.join("high.txt")).unwrap(), b"hello native");
    // NtQueryAttributesFile: FILE_BASIC_INFORMATION, the attributes at 32;
    // NtQueryFullAttributesFile: FILE_NETWORK_OPEN_INFORMATION, EndOfFile
    // at 40.
    assert_eq!(ntdll(&ctx, &mut m, "NtQueryAttributesFile", &[object, HEAP + 0x4000]), 0);
    assert_eq!(m.read_u32_at(HEAP + 0x4000 + 32).map(|a| a & 0x10), Some(0));
    assert_ne!(m.read_u64_at(HEAP + 0x4000 + 24), Some(0));
    assert_eq!(ntdll(&ctx, &mut m, "NtQueryFullAttributesFile", &[object, HEAP + 0x4100]), 0);
    assert_eq!(m.read_u64_at(HEAP + 0x4100 + 40), Some(12));
    // NtOpenFile of the drive's root (FILE_DIRECTORY_FILE), and
    // NtQueryDirectoryFile(FileNamesInformation 12) with a name above
    // 4 GiB: the file's name at 12.
    let folder = attributes(&mut m, HEAP + 0x5000, "\\??\\C:\\", 0);
    assert_eq!(ntdll(&ctx, &mut m, "NtOpenFile", &[STACK + 0xA0, 0x10_0001, folder, STACK + 0xB0, 7, 0x21]), 0);
    let listing = m.read_u64_at(STACK + 0xA0).unwrap();
    let pattern: Vec<u16> = "high*".encode_utf16().collect();
    unicode::write_wide_at(&mut m, HEAP + 0x5200, &pattern, true);
    let mut name = 10u16.to_le_bytes().to_vec();
    name.extend_from_slice(&12u16.to_le_bytes());
    name.extend_from_slice(&[0; 4]);
    name.extend_from_slice(&(HEAP + 0x5200).to_le_bytes());
    let _ = m.write_bytes_at(HEAP + 0x5180, &name);
    let status = ntdll(&ctx, &mut m, "NtQueryDirectoryFile", &[listing, 0, 0, 0, STACK + 0xC0, HEAP + 0x6000, 0x400, 12, 0, HEAP + 0x5180, 1]);
    assert_eq!(status, 0);
    assert_eq!(m.read_u32_at(HEAP + 0x6008), Some(16));
    let units: Vec<u16> = m.read_bytes_at(HEAP + 0x600C, 16).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert_eq!(String::from_utf16_lossy(&units), "high.txt");
    assert_ne!(io_status(&mut m, STACK + 0xC0).1, 0);
    assert_eq!(ntdll(&ctx, &mut m, "NtClose", &[listing]), 0);
    low_half_untouched(&m);
}
