//! A 64-bit program's strings and buffers above 4 GiB with no low mirror
//! reach KERNEL32 whole (#1919): the 64-bit MSYS2 runtime keeps its heap
//! at 0x8_0000_0000 and its thread stacks at 0x6_0000_0000, whose low
//! halves are 0, and bash gave up ("Can't initialize MSYS2 installation
//! root dir") when GetModuleFileNameW wrote its buffer's low half, 0x120.
//! Each call is made as the program makes it; what it gives is at the
//! whole address, and nothing is written at the low half.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, unicode, ApiContext, GuestMemory, GuestMemoryAt};

/// The MSYS2 runtime's heap: its low half is 0.
const HEAP: u64 = 0x8_0000_0000;
/// A buffer below 4 GiB, to compare with.
const LOW: u64 = 0x5000_0000;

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

fn put_wide(m: &mut High, at: u64, text: &str) -> u64 {
    unicode::write_wide_at(m, at, &text.encode_utf16().collect::<Vec<_>>(), true);
    at
}

fn put_bytes(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    let _ = m.write_bytes_at(at, bytes);
    at
}

fn wide(m: &mut High, at: u64) -> String {
    String::from_utf16_lossy(&unicode::read_wstr_at(m, at))
}

/// Nothing was written in the low 64 KiB, where the high addresses' low
/// halves are.
fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

#[test]
fn module_names_environment_paths_and_conversions_reach_buffers_above_4_gib() {
    let (ctx, mut m) = x64();
    ctx.shared.borrow_mut().program_path = b"C:\\Git\\usr\\bin\\bash.exe".to_vec();
    // GetModuleFileNameW(module, cygheap->installation_root_buf, 4096).
    assert_eq!(call(&ctx, &mut m, "GetModuleFileNameW", &[0, HEAP + 0x120, 0x1000]), 23);
    assert_eq!(wide(&mut m, HEAP + 0x120), "C:\\Git\\usr\\bin\\bash.exe");
    // Cut to the buffer, NUL included.
    assert_eq!(call(&ctx, &mut m, "GetModuleFileNameW", &[0, HEAP + 0x2000, 5]), 5);
    assert_eq!(wide(&mut m, HEAP + 0x2000), "C:\\G");
    // The environment: names and values at whole addresses, W and A.
    let (name, value) = (put_wide(&mut m, HEAP + 0x400, "OTW1919"), put_wide(&mut m, HEAP + 0x440, "high"));
    assert_eq!(call(&ctx, &mut m, "SetEnvironmentVariableW", &[name, value]), 1);
    assert_eq!(call(&ctx, &mut m, "GetEnvironmentVariableW", &[name, HEAP + 0x480, 64]), 4);
    assert_eq!(wide(&mut m, HEAP + 0x480), "high");
    let ansi = put_bytes(&mut m, HEAP + 0x500, b"OTW1919\0");
    assert_eq!(call(&ctx, &mut m, "GetEnvironmentVariableA", &[ansi, HEAP + 0x540, 64]), 4);
    assert_eq!(m.read_bytes_at(HEAP + 0x540, 5).unwrap(), b"high\0");
    // GetCurrentDirectoryW gives what it gives a buffer below 4 GiB.
    let length = call(&ctx, &mut m, "GetCurrentDirectoryW", &[260, LOW]);
    assert!(length > 0);
    assert_eq!(call(&ctx, &mut m, "GetCurrentDirectoryW", &[260, HEAP + 0x600]), length);
    assert_eq!(wide(&mut m, HEAP + 0x600), wide(&mut m, LOW));
    // GetModuleHandleExW(FROM_ADDRESS, address, &module): the handle,
    // all 8 bytes, as a low out pointer gets it.
    let image = u64::from(ctx.image_base);
    assert_eq!(call(&ctx, &mut m, "GetModuleHandleExW", &[4, image, LOW + 0x100]), call(&ctx, &mut m, "GetModuleHandleExW", &[4, image, HEAP + 0x700]));
    assert_eq!(m.read_u64_at(HEAP + 0x700), m.read_u64_at(LOW + 0x100));
    // GetFullPathNameW: the path, and lpFilePart a whole pointer into it.
    let path = put_wide(&mut m, HEAP + 0x800, "C:\\dir\\file.txt");
    assert_eq!(call(&ctx, &mut m, "GetFullPathNameW", &[path, 260, HEAP + 0x900, HEAP + 0xB00]), 15);
    assert_eq!(wide(&mut m, HEAP + 0x900), "C:\\dir\\file.txt");
    assert_eq!(m.read_u64_at(HEAP + 0xB00), Some(HEAP + 0x900 + 7 * 2));
    // MultiByteToWideChar and WideCharToMultiByte: source and
    // destination above 4 GiB (a source at the heap's very start, whose
    // low half is 0, is no NULL).
    let utf8 = put_bytes(&mut m, HEAP, "żółw\0".as_bytes());
    assert_eq!(call(&ctx, &mut m, "MultiByteToWideChar", &[65001, 0, utf8, u64::MAX, HEAP + 0xD00, 32]), 5);
    assert_eq!(wide(&mut m, HEAP + 0xD00), "żółw");
    assert_eq!(call(&ctx, &mut m, "WideCharToMultiByte", &[65001, 0, HEAP + 0xD00, u64::MAX, HEAP + 0xE00, 32, 0, 0]), 8);
    assert_eq!(m.read_bytes_at(HEAP + 0xE00, 8).unwrap(), "żółw\0".as_bytes());
    low_half_untouched(&m);
}

#[test]
fn files_are_named_written_read_found_and_described_through_buffers_above_4_gib() {
    let (ctx, mut m) = x64();
    let root = crate::win32::crt::TestDir::drive("high1919").kept();
    let name = put_wide(&mut m, HEAP + 0x100, "C:\\high.txt");
    let file = call(&ctx, &mut m, "CreateFileW", &[name, 0x4000_0000, 0, 0, 2, 0x80, 0]);
    assert_ne!(file as u32, u32::MAX, "CreateFileW: error {}", ctx.shared.borrow().last_error);
    let text = put_bytes(&mut m, HEAP + 0x1000, b"hello high");
    assert_eq!(call(&ctx, &mut m, "WriteFile", &[file, text, 10, HEAP + 0x200, 0]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x200), Some(10));
    assert_eq!(call(&ctx, &mut m, "CloseHandle", &[file]), 1);
    assert_eq!(std::fs::read(root.join("high.txt")).unwrap(), b"hello high");
    // WIN32_FILE_ATTRIBUTE_DATA: the size's low half at 32.
    assert_eq!(call(&ctx, &mut m, "GetFileAttributesExW", &[name, 0, HEAP + 0x300]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x300 + 32), Some(10));
    // WIN32_FIND_DATAW: the name at 44.
    let find = call(&ctx, &mut m, "FindFirstFileW", &[name, HEAP + 0x400]);
    assert_ne!(find as u32, u32::MAX);
    assert_eq!(wide(&mut m, HEAP + 0x400 + 44), "high.txt");
    call(&ctx, &mut m, "FindClose", &[find]);
    let file = call(&ctx, &mut m, "CreateFileW", &[name, 0x8000_0000, 1, 0, 3, 0x80, 0]);
    assert_ne!(file as u32, u32::MAX);
    assert_eq!(call(&ctx, &mut m, "ReadFile", &[file, HEAP + 0x2000, 64, HEAP + 0x208, 0]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x208), Some(10));
    assert_eq!(m.read_bytes_at(HEAP + 0x2000, 10).unwrap(), b"hello high");
    // BY_HANDLE_FILE_INFORMATION: the size's low half at 36;
    // FILE_STANDARD_INFO: EndOfFile at 8.
    assert_eq!(call(&ctx, &mut m, "GetFileInformationByHandle", &[file, HEAP + 0x500]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x500 + 36), Some(10));
    assert_eq!(call(&ctx, &mut m, "GetFileInformationByHandleEx", &[file, 1, HEAP + 0x600, 24]), 1);
    assert_eq!(m.read_u64_at(HEAP + 0x600 + 8), Some(10));
    call(&ctx, &mut m, "CloseHandle", &[file]);
    // VirtualQuery's MEMORY_BASIC_INFORMATION as a low buffer gets it.
    assert_eq!(call(&ctx, &mut m, "VirtualQuery", &[0x0080_0000, LOW + 0x200, 48]), 48);
    assert_eq!(call(&ctx, &mut m, "VirtualQuery", &[0x0080_0000, HEAP + 0x700, 48]), 48);
    assert_eq!(m.read_bytes_at(HEAP + 0x700, 48), m.read_bytes_at(LOW + 0x200, 48));
    low_half_untouched(&m);
}

#[test]
fn a_pipe_is_made_written_and_read_through_structures_above_4_gib() {
    let (ctx, mut m) = x64();
    // SECURITY_ATTRIBUTES { 24, NULL, bInheritHandle TRUE } above 4 GiB.
    let mut attributes = 24u32.to_le_bytes().to_vec();
    attributes.extend_from_slice(&[0; 12]);
    attributes.extend_from_slice(&1u32.to_le_bytes());
    put_bytes(&mut m, HEAP + 0x100, &attributes);
    assert_eq!(call(&ctx, &mut m, "CreatePipe", &[HEAP + 0x200, HEAP + 0x208, HEAP + 0x100, 0]), 1);
    let (read, write) = (m.read_u64_at(HEAP + 0x200).unwrap(), m.read_u64_at(HEAP + 0x208).unwrap());
    assert!(read != 0 && write != 0 && read != write);
    // HANDLE_FLAG_INHERIT: read from the attributes' whole address.
    assert_eq!(call(&ctx, &mut m, "GetHandleInformation", &[read, LOW]), 1);
    assert_eq!(m.read_u32_at(LOW).map(|flags| flags & 1), Some(1));
    let text = put_bytes(&mut m, HEAP + 0x1000, b"through a pipe");
    assert_eq!(call(&ctx, &mut m, "WriteFile", &[write, text, 14, HEAP + 0x300, 0]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x300), Some(14));
    assert_eq!(call(&ctx, &mut m, "ReadFile", &[read, HEAP + 0x2000, 64, HEAP + 0x308, 0]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0x308), Some(14));
    assert_eq!(m.read_bytes_at(HEAP + 0x2000, 14).unwrap(), b"through a pipe");
    call(&ctx, &mut m, "CloseHandle", &[read]);
    call(&ctx, &mut m, "CloseHandle", &[write]);
    low_half_untouched(&m);
}

/// GlobalHandle and LocalHandle of a pointer above 4 GiB whose low half
/// is in one of the heap's blocks (Round 18 of #2028): in none of them,
/// not that block's handle.
#[test]
fn a_pointer_above_4_gib_has_no_heap_blocks_handle() {
    let (ctx, mut m) = x64();
    let block = call(&ctx, &mut m, "GlobalAlloc", &[0, 32]); // GMEM_FIXED
    assert!(block != 0 && block < 1 << 32);
    for name in ["GlobalHandle", "LocalHandle"] {
        assert_eq!(call(&ctx, &mut m, name, &[block + 4]), block, "{name}: its own block's");
        assert_eq!(call(&ctx, &mut m, name, &[(1 << 32) | (block + 4)]), 0, "{name}: none");
        assert_eq!(ctx.shared.borrow().last_error, 6, "ERROR_INVALID_HANDLE");
    }
}
