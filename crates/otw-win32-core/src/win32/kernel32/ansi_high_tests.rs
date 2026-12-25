//! KERNEL32's ANSI file, find, path, time, atom and memory functions take
//! a 64-bit program's pointers whole (#2028): its strings, buffers and
//! outs may be above 4 GiB with no low mirror (the 64-bit MSYS2 runtime's
//! heap at 0x8_0000_0000, whose low half is 0). Each call is made as the
//! program makes it; what it gives is at the whole address, a pointer
//! whose low half is 0 is no NULL, and nothing is written at the low
//! halves.
//!
//! The x64 layouts relied on (the SDK's `minwinbase.h`, `fileapi.h`):
//! - WIN32_FIND_DATAA holds no pointer, 320 bytes as in a 32-bit
//!   program: dwFileAttributes at 0, the three FILETIMEs at 4, 12 and 20,
//!   nFileSizeHigh at 28, nFileSizeLow at 32, dwReserved0 at 36,
//!   cFileName at 44, cAlternateFileName at 304.
//! - SECURITY_ATTRIBUTES: nLength at 0, lpSecurityDescriptor at 8,
//!   bInheritHandle at 16 (24 bytes).
//! - FILETIME: two DWORDs (8 bytes); SYSTEMTIME: eight WORDs (16 bytes),
//!   wYear at 0, wMonth at 2, wDay at 6. Neither holds a pointer.
//! - GetFullPathNameA's and SearchPathA's lpFilePart is an LPSTR*: the
//!   file part's address, 8 bytes in a 64-bit program.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
use crate::win32::{nt6::testing::High, ApiContext, GuestMemory, GuestMemoryAt};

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

fn put(m: &mut High, at: u64, bytes: &[u8]) -> u64 {
    let _ = m.write_bytes_at(at, bytes);
    at
}

/// A NUL-terminated ANSI string at `at`.
fn text(m: &mut High, at: u64, text: &str) -> u64 {
    put(m, at, &[text.as_bytes(), b"\0"].concat())
}

fn read_text(m: &mut High, at: u64) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr_at(m, at)).into_owned()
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
fn memory_interlocked_atoms_and_module_names_reach_pointers_above_4_gib() {
    let (ctx, mut m) = x64();
    // RtlMoveMemory, RtlFillMemory, RtlZeroMemory: both ends whole (the
    // source at the heap's start, whose low half is 0).
    put(&mut m, HEAP, b"abcd");
    call(&ctx, &mut m, "RtlMoveMemory", &[HEAP + 0x100, HEAP, 4]);
    assert_eq!(m.read_bytes_at(HEAP + 0x100, 4).unwrap(), b"abcd");
    call(&ctx, &mut m, "RtlFillMemory", &[HEAP + 0x100, 3, 0x41]);
    assert_eq!(m.read_bytes_at(HEAP + 0x100, 4).unwrap(), b"AAAd");
    call(&ctx, &mut m, "RtlZeroMemory", &[HEAP + 0x101, 2]);
    assert_eq!(m.read_bytes_at(HEAP + 0x100, 4).unwrap(), b"A\0\0d");
    // The Interlocked functions change the value where it is.
    put(&mut m, HEAP + 0x200, &5u32.to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "InterlockedIncrement", &[HEAP + 0x200]), 6);
    assert_eq!(call(&ctx, &mut m, "InterlockedDecrement", &[HEAP + 0x200]), 5);
    assert_eq!(call(&ctx, &mut m, "InterlockedExchange", &[HEAP + 0x200, 9]), 5);
    assert_eq!(call(&ctx, &mut m, "InterlockedCompareExchange", &[HEAP + 0x200, 1, 9]), 9);
    assert_eq!(m.read_u32_at(HEAP + 0x200), Some(1));
    // A pointer whose low half is 0 is no bad pointer.
    assert_eq!(call(&ctx, &mut m, "IsBadReadPtr", &[HEAP, 4]), 0);
    assert_eq!(call(&ctx, &mut m, "IsBadStringPtrA", &[HEAP, 4]), 0);
    // An atom's name at a whole address whose low half (0x10) is below
    // 0x10000: a name, no integer atom.
    let name = text(&mut m, HEAP + 0x10, "OtwAtom2028");
    let atom = call(&ctx, &mut m, "GlobalAddAtomA", &[name]);
    assert!(atom >= 0xC000, "an integer atom: {atom:#x}");
    assert_eq!(call(&ctx, &mut m, "GlobalFindAtomA", &[name]), atom);
    assert_eq!(call(&ctx, &mut m, "GlobalGetAtomNameA", &[atom, HEAP + 0x300, 64]), 11);
    assert_eq!(read_text(&mut m, HEAP + 0x300), "OtwAtom2028");
    // GetModuleFileNameA into a buffer above 4 GiB.
    ctx.shared.borrow_mut().program_path = b"C:\\Git\\usr\\bin\\bash.exe".to_vec();
    assert_eq!(call(&ctx, &mut m, "GetModuleFileNameA", &[0, HEAP + 0x400, 260]), 23);
    assert_eq!(read_text(&mut m, HEAP + 0x400), "C:\\Git\\usr\\bin\\bash.exe");
    // GetModuleHandleA of a name at the heap's start: the name looked
    // for (none such), not NULL's answer, the program's own module.
    text(&mut m, HEAP, "nosuch2028.dll");
    assert_eq!(call(&ctx, &mut m, "GetModuleHandleA", &[HEAP]), 0);
    assert_eq!(last_error(&ctx), 126);
    low_half_untouched(&m);
}

#[test]
fn a_pointer_above_4_gib_names_no_block_of_the_heap_at_its_low_half() {
    let (ctx, mut m) = x64();
    let heap = call(&ctx, &mut m, "GetProcessHeap", &[]);
    let block = call(&ctx, &mut m, "HeapAlloc", &[heap, 0, 16]);
    assert!(block != 0 && block < 1 << 32);
    // Its low half is the block's: still no block of the heap.
    let above = HEAP | block;
    assert_eq!(call(&ctx, &mut m, "HeapSize", &[heap, 0, above]) as u32, u32::MAX);
    call(&ctx, &mut m, "HeapFree", &[heap, 0, above]);
    assert_eq!(call(&ctx, &mut m, "HeapSize", &[heap, 0, block]), 16, "the block at the low half was freed");
    let global = call(&ctx, &mut m, "GlobalAlloc", &[0, 16]);
    assert_eq!(call(&ctx, &mut m, "GlobalReAlloc", &[HEAP | global, 32, 0]), 0);
    assert_eq!(last_error(&ctx), 6);
    assert_eq!(call(&ctx, &mut m, "GlobalSize", &[global]), 16);
}

#[test]
fn ansi_files_are_made_sought_timed_copied_moved_found_and_deleted_through_pointers_above_4_gib() {
    let (ctx, mut m) = x64();
    let root = crate::win32::crt::TestDir::drive("ansi2028").kept();
    let name = text(&mut m, HEAP, "C:\\a2028.txt");
    // SECURITY_ATTRIBUTES { 24, NULL, bInheritHandle TRUE } above 4 GiB.
    let mut attributes = 24u32.to_le_bytes().to_vec();
    attributes.extend_from_slice(&[0; 12]);
    attributes.extend_from_slice(&1u32.to_le_bytes());
    let attributes = put(&mut m, HEAP + 0x40, &attributes);
    let file = call(&ctx, &mut m, "CreateFileA", &[name, 0xC000_0000, 0, attributes, 2, 0x80, 0]);
    assert_ne!(file as u32, u32::MAX, "CreateFileA: error {}", last_error(&ctx));
    assert_eq!(call(&ctx, &mut m, "GetHandleInformation", &[file, LOW]), 1);
    assert_eq!(m.read_u32_at(LOW).map(|flags| flags & 1), Some(1), "inheritable, as its attributes say");
    let data = put(&mut m, HEAP + 0x1000, b"hello");
    assert_eq!(call(&ctx, &mut m, "WriteFile", &[file, data, 5, HEAP + 0x80, 0]), 1);
    // SetFilePointer(-1 from the end): the high half read where it is
    // (0xFFFFFFFF) and written back (0).
    put(&mut m, HEAP + 0x88, &u32::MAX.to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "SetFilePointer", &[file, 0xFFFF_FFFF, HEAP + 0x88, 2]), 4);
    assert_eq!(m.read_u32_at(HEAP + 0x88), Some(0));
    put(&mut m, HEAP + 0x90, &0x1234u32.to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "GetFileSize", &[file, HEAP + 0x90]), 5);
    assert_eq!(m.read_u32_at(HEAP + 0x90), Some(0));
    // The file's times, and CompareFileTime of them.
    assert_eq!(call(&ctx, &mut m, "GetFileTime", &[file, HEAP + 0x100, HEAP + 0x108, HEAP + 0x110]), 1);
    let written = m.read_u64_at(HEAP + 0x110).unwrap();
    assert_ne!(written, 0);
    assert_eq!(call(&ctx, &mut m, "SetFileTime", &[file, 0, 0, HEAP + 0x110]), 1);
    put(&mut m, HEAP + 0x118, &(written + 1).to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "CompareFileTime", &[HEAP + 0x110, HEAP + 0x110]), 0);
    assert_eq!(call(&ctx, &mut m, "CompareFileTime", &[HEAP + 0x110, HEAP + 0x118]) as u32, u32::MAX);
    call(&ctx, &mut m, "CloseHandle", &[file]);
    // 2000-01-01 00:00:00 as a SYSTEMTIME and back.
    let y2k = (946_684_800u64 + 11_644_473_600) * 10_000_000;
    put(&mut m, HEAP + 0x140, &y2k.to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "FileTimeToSystemTime", &[HEAP + 0x140, HEAP + 0x150]), 1);
    let fields = m.read_bytes_at(HEAP + 0x150, 16).unwrap();
    assert_eq!([fields[0], fields[1], fields[2], fields[6]], [0xD0, 0x07, 1, 1], "2000, January, the 1st");
    assert_eq!(call(&ctx, &mut m, "SystemTimeToFileTime", &[HEAP + 0x150, HEAP + 0x160]), 1);
    assert_eq!(m.read_u64_at(HEAP + 0x160), Some(y2k));
    // Attributes, a copy, moves and a deletion by names above 4 GiB.
    assert_ne!(call(&ctx, &mut m, "GetFileAttributesA", &[name]) as u32, u32::MAX);
    assert_eq!(call(&ctx, &mut m, "SetFileAttributesA", &[name, 0x80]), 1);
    let copy = text(&mut m, HEAP + 0x200, "C:\\b2028.txt");
    assert_eq!(call(&ctx, &mut m, "CopyFileA", &[name, copy, 0]), 1);
    assert_eq!(std::fs::read(root.join("b2028.txt")).unwrap(), b"hello");
    // FindFirstFileA and FindNextFileA: both files, into WIN32_FIND_DATAAs
    // above 4 GiB (the name at 44, the size's low half at 32).
    let pattern = text(&mut m, HEAP + 0x240, "C:\\?2028.txt");
    let find = call(&ctx, &mut m, "FindFirstFileA", &[pattern, HEAP + 0x2000]);
    assert_ne!(find as u32, u32::MAX, "FindFirstFileA: error {}", last_error(&ctx));
    assert_eq!(call(&ctx, &mut m, "FindNextFileA", &[find, HEAP + 0x2200]), 1);
    let mut found = [read_text(&mut m, HEAP + 0x2000 + 44), read_text(&mut m, HEAP + 0x2200 + 44)];
    found.sort();
    assert_eq!(found, ["a2028.txt", "b2028.txt"]);
    assert_eq!(m.read_u32_at(HEAP + 0x2000 + 32), Some(5));
    assert_eq!(call(&ctx, &mut m, "FindNextFileA", &[find, HEAP + 0x2400]), 0);
    assert_eq!(last_error(&ctx), 18);
    call(&ctx, &mut m, "FindClose", &[find]);
    let moved = text(&mut m, HEAP + 0x280, "C:\\c2028.txt");
    assert_eq!(call(&ctx, &mut m, "MoveFileA", &[copy, moved]), 1);
    let again = text(&mut m, HEAP + 0x2C0, "C:\\d2028.txt");
    assert_eq!(call(&ctx, &mut m, "MoveFileExA", &[moved, again, 1]), 1);
    assert!(root.join("d2028.txt").exists() && !root.join("b2028.txt").exists() && !root.join("c2028.txt").exists());
    assert_eq!(call(&ctx, &mut m, "DeleteFileA", &[again]), 1);
    assert!(!root.join("d2028.txt").exists());
    let folder = text(&mut m, HEAP + 0x300, "C:\\dir2028");
    assert_eq!(call(&ctx, &mut m, "CreateDirectoryA", &[folder, 0]), 1);
    assert!(root.join("dir2028").is_dir());
    assert_eq!(call(&ctx, &mut m, "RemoveDirectoryA", &[folder]), 1);
    assert!(!root.join("dir2028").exists());
    // _lopen of a name above 4 GiB.
    let opened = call(&ctx, &mut m, "_lopen", &[name, 0]);
    assert_ne!(opened as u32, u32::MAX);
    call(&ctx, &mut m, "_lclose", &[opened]);
    low_half_untouched(&m);
}

#[test]
fn paths_temporary_names_and_disk_space_reach_buffers_above_4_gib() {
    let (ctx, mut m) = x64();
    let root = crate::win32::crt::TestDir::drive("paths2028").kept();
    std::fs::write(root.join("a2028.txt"), b"x").unwrap();
    // GetFullPathNameA: the path, and lpFilePart a whole pointer, all 8
    // bytes, into the buffer.
    let path = text(&mut m, HEAP, "C:\\dir\\file.txt");
    put(&mut m, HEAP + 0x300, &u64::MAX.to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "GetFullPathNameA", &[path, 260, HEAP + 0x100, HEAP + 0x300]), 15);
    assert_eq!(read_text(&mut m, HEAP + 0x100), "C:\\dir\\file.txt");
    assert_eq!(m.read_u64_at(HEAP + 0x300), Some(HEAP + 0x100 + 7));
    // The current directory, set and read; the temporary folder, as a
    // buffer below 4 GiB gets it.
    let folder = text(&mut m, HEAP + 0x400, "C:\\");
    assert_eq!(call(&ctx, &mut m, "SetCurrentDirectoryA", &[folder]), 1);
    assert_eq!(call(&ctx, &mut m, "GetCurrentDirectoryA", &[260, HEAP + 0x500]), 3);
    assert_eq!(read_text(&mut m, HEAP + 0x500), "C:\\");
    let length = call(&ctx, &mut m, "GetTempPathA", &[260, LOW]);
    assert!(length > 0);
    assert_eq!(call(&ctx, &mut m, "GetTempPathA", &[260, HEAP + 0x600]), length);
    assert_eq!(read_text(&mut m, HEAP + 0x600), read_text(&mut m, LOW));
    // GetTempFileNameA with a number of its own (no file made).
    let prefix = text(&mut m, HEAP + 0x700, "otw");
    assert_eq!(call(&ctx, &mut m, "GetTempFileNameA", &[folder, prefix, 0x2028, HEAP + 0x800]), 0x2028);
    assert_eq!(read_text(&mut m, HEAP + 0x800), "C:\\otw2028.TMP");
    // SearchPathA: the file and its extension read whole, the path and
    // lpFilePart (8 bytes) written whole.
    let (file, extension) = (text(&mut m, HEAP + 0x900, "a2028"), text(&mut m, HEAP + 0x940, ".txt"));
    put(&mut m, HEAP + 0xB00, &u64::MAX.to_le_bytes());
    assert_eq!(call(&ctx, &mut m, "SearchPathA", &[0, file, extension, 260, HEAP + 0xA00, HEAP + 0xB00]), 12);
    assert_eq!(read_text(&mut m, HEAP + 0xA00), "C:\\a2028.txt");
    assert_eq!(m.read_u64_at(HEAP + 0xB00), Some(HEAP + 0xA00 + 3));
    // GetDiskFreeSpaceA: the root read whole, the four DWORDs written
    // where they are (bytes per sector 512).
    let drive = text(&mut m, HEAP + 0xC00, "C:\\");
    assert_eq!(call(&ctx, &mut m, "GetDiskFreeSpaceA", &[drive, HEAP + 0xD00, HEAP + 0xD04, HEAP + 0xD08, HEAP + 0xD0C]), 1);
    assert_eq!(m.read_u32_at(HEAP + 0xD04), Some(512));
    assert_ne!(m.read_u32_at(HEAP + 0xD0C), Some(0));
    low_half_untouched(&m);
}
