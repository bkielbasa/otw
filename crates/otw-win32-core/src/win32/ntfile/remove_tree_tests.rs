//! Rust's `std::fs::remove_dir_all` on Windows, call by call (#1819): the
//! folder opened with FILE_LIST_DIRECTORY and FILE_FLAG_BACKUP_SEMANTICS,
//! its entries listed with GetFileInformationByHandleEx
//! (FileIdBothDirectoryRestartInfo, then FileIdBothDirectoryInfo until
//! ERROR_NO_MORE_FILES), each entry opened with NtOpenFile relative to
//! its folder's handle (a folder with SYNCHRONIZE | FILE_LIST_DIRECTORY,
//! a file with DELETE), deleted with SetFileInformationByHandle's
//! FileDispositionInfoEx (DELETE | POSIX_SEMANTICS |
//! IGNORE_READONLY_ATTRIBUTE), and each folder, emptied, deleting itself
//! through NtOpenFile relative to its own handle with an empty name
//! (library/std/src/sys/fs/windows/remove_dir_all.rs).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use crate::win32::nt6::testing::Sparse as Memory;
use crate::win32::{ApiContext, GuestMemory};

/// A 64-bit process and its memory.
fn process() -> (ApiContext, Memory) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    (ctx, Memory::new(8))
}

// (Above the first 64 KiB, which no pointer of a program's is in.)
const IO_STATUS: u32 = 0x1_0100;
const HANDLE: u32 = 0x1_0200;
const ATTRIBUTES: u32 = 0x1_0300;
const NAME: u32 = 0x1_0380;
const NAME_TEXT: u32 = 0x1_0400;
const PATH: u32 = 0x1_0800;
const DATA: u32 = 0x1_1000;
const LISTING: u32 = 0x1_2000;
const LISTING_LENGTH: u32 = 0x1000;

const FILE_LIST_DIRECTORY: u32 = 1;
const DELETE: u32 = 0x1_0000;
const SYNCHRONIZE: u32 = 0x10_0000;
const SHARE_ALL: u32 = 7;
const FILE_SYNCHRONOUS_IO_NONALERT: u32 = 0x20;
const FILE_OPEN_REPARSE_POINT: u32 = 0x20_0000;
const OBJ_DONT_REPARSE: u32 = 0x1000;
const STATUS_SHARING_VIOLATION: u32 = 0xC000_0043;
const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;

fn wide(memory: &mut Memory, at: u32, text: &str) -> u32 {
    let mut bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let length = bytes.len() as u32;
    bytes.extend_from_slice(&[0, 0]);
    memory.write_bytes(at, &bytes).unwrap();
    length
}

/// KERNEL32's `name`, as the program calls it.
fn kernel32(ctx: &ApiContext, memory: &mut Memory, name: &str, args: &[u32]) -> u32 {
    use crate::kernel::syscall::{Args, SystemCalls};
    let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
    let import = crate::kernel::pe::ImportName::ByName(name.into());
    SystemCalls::call(ctx, memory, "KERNEL32.dll", &import, &Args::from_wide(&wide, true), 0).unwrap_or_else(|| panic!("{name}")).value
}

fn nt(ctx: &ApiContext, memory: &mut Memory, name: &str, args: &[u64]) -> u32 {
    crate::win32::nt::call(ctx, memory, name, args).unwrap().value
}

fn last_error(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().last_error
}

/// NtOpenFile of `name` relative to the folder handle `root`, as std's
/// `open_link_no_reparse` (OBJ_DONT_REPARSE, retried without it on
/// STATUS_INVALID_PARAMETER): the status and the handle.
fn open_relative(ctx: &ApiContext, memory: &mut Memory, root: u32, name: &str, access: u32) -> (u32, u32) {
    for attributes in [OBJ_DONT_REPARSE, 0] {
        let length = wide(memory, NAME_TEXT, name) as u16;
        memory.write_bytes(NAME, &length.to_le_bytes()).unwrap();
        memory.write_bytes(NAME + 2, &length.to_le_bytes()).unwrap();
        memory.write_bytes(NAME + 8, &u64::from(NAME_TEXT).to_le_bytes()).unwrap();
        memory.write_bytes(ATTRIBUTES, &[0; 48]).unwrap();
        memory.write_u32(ATTRIBUTES, 48).unwrap();
        memory.write_bytes(ATTRIBUTES + 8, &u64::from(root).to_le_bytes()).unwrap();
        memory.write_bytes(ATTRIBUTES + 16, &u64::from(NAME).to_le_bytes()).unwrap();
        memory.write_u32(ATTRIBUTES + 24, attributes).unwrap();
        let options = FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT;
        let outcome = super::call(ctx, memory, "NtOpenFile", &[u64::from(HANDLE), u64::from(access | SYNCHRONIZE), u64::from(ATTRIBUTES), u64::from(IO_STATUS), u64::from(SHARE_ALL), u64::from(options)]).unwrap();
        let status = outcome.wide.unwrap() as u32;
        if status == 0xC000_000D && attributes != 0 {
            continue;
        }
        return (status, memory.read_u32(HANDLE).unwrap());
    }
    unreachable!()
}

/// FileDispositionInfoEx as std sets it; FileDispositionInfo when that
/// class is refused as not there.
fn delete(ctx: &ApiContext, memory: &mut Memory, handle: u32) -> Result<(), u32> {
    memory.write_u32(DATA, 0x1 | 0x2 | 0x10).unwrap();
    if nt(ctx, memory, "SetFileInformationByHandle", &[u64::from(handle), 21, u64::from(DATA), 4]) == 1 {
        return Ok(());
    }
    let error = last_error(ctx);
    assert!(![87, 50, 1].contains(&error), "FileDispositionInfoEx is there: {error}");
    Err(error)
}

/// A folder's entries other than "." and "..", each (name, is a folder),
/// as std reads FILE_ID_BOTH_DIR_INFO; `restart` from the start.
fn entries(ctx: &ApiContext, memory: &mut Memory, folder: u32, restart: bool) -> Result<Vec<(String, bool)>, u32> {
    let class = if restart { 11 } else { 10 };
    if nt(ctx, memory, "GetFileInformationByHandleEx", &[u64::from(folder), class, u64::from(LISTING), u64::from(LISTING_LENGTH)]) == 0 {
        return Err(last_error(ctx));
    }
    let mut found = Vec::new();
    let mut at = LISTING;
    loop {
        let next = memory.read_u32(at).unwrap();
        let attributes = memory.read_u32(at + 56).unwrap();
        let length = memory.read_u32(at + 60).unwrap() as usize;
        let units: Vec<u16> = memory.read_bytes(at + 104, length).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let name = String::from_utf16_lossy(&units);
        if name != "." && name != ".." {
            found.push((name, attributes & 0x10 != 0 && attributes & 0x400 == 0));
        }
        if next == 0 {
            return Ok(found);
        }
        at += next;
    }
}

/// std's remove_dir_all_iterative: the error that stopped it, if any.
fn remove_dir_all(ctx: &ApiContext, memory: &mut Memory, path: &str) -> Result<(), u32> {
    wide(memory, PATH, path);
    let root = kernel32(ctx, memory, "CreateFileW", &[PATH, FILE_LIST_DIRECTORY, SHARE_ALL, 0, 3, 0x0200_0000 | 0x0020_0000, 0]);
    if root == u32::MAX {
        return Err(last_error(ctx));
    }
    nt(ctx, memory, "GetFileInformationByHandleEx", &[u64::from(root), 0, u64::from(DATA), 40]);
    assert_ne!(memory.read_u32(DATA + 32).unwrap() & 0x10, 0, "a folder");
    let mut folders = vec![(root, true)];
    while let Some((folder, restart)) = folders.pop() {
        let mut restart = restart;
        let mut deeper = None;
        'listing: loop {
            let listed = match entries(ctx, memory, folder, restart) {
                Ok(listed) => listed,
                Err(18) => break,
                Err(code) => return Err(code),
            };
            restart = false;
            for (name, is_folder) in listed {
                if is_folder {
                    let (status, child) = open_relative(ctx, memory, folder, &name, FILE_LIST_DIRECTORY);
                    if status == STATUS_OBJECT_NAME_NOT_FOUND {
                        continue;
                    }
                    assert_eq!(status, 0, "{name} opened");
                    deeper = Some(child);
                    break 'listing;
                }
                let (status, file) = open_relative(ctx, memory, folder, &name, DELETE);
                match status {
                    0 => {}
                    STATUS_OBJECT_NAME_NOT_FOUND => continue,
                    status => return Err(nt(ctx, memory, "RtlNtStatusToDosError", &[u64::from(status)])),
                }
                let deleted = delete(ctx, memory, file);
                kernel32(ctx, memory, "CloseHandle", &[file]);
                deleted?;
            }
        }
        if let Some(child) = deeper {
            // Back to this folder from the start once the child is gone.
            folders.push((folder, true));
            folders.push((child, true));
            continue;
        }
        // Empty: it deletes itself.
        let (status, itself) = open_relative(ctx, memory, folder, "", DELETE);
        assert_eq!(status, 0, "a folder opens itself by an empty name");
        let deleted = delete(ctx, memory, itself);
        kernel32(ctx, memory, "CloseHandle", &[itself]);
        kernel32(ctx, memory, "CloseHandle", &[folder]);
        deleted?;
    }
    Ok(())
}

#[test]
fn std_s_remove_dir_all_deletes_a_tree_with_a_read_only_file_and_one_another_handle_reads_on() {
    let drive = crate::win32::crt::TestDir::drive("remove-dir-all");
    std::fs::create_dir_all(drive.join("Tree/Sub/Deep")).unwrap();
    std::fs::create_dir_all(drive.join("Tree/Empty")).unwrap();
    std::fs::write(drive.join("Tree/a.txt"), b"a").unwrap();
    std::fs::write(drive.join("Tree/Sub/b.txt"), b"b").unwrap();
    std::fs::write(drive.join("Tree/Sub/Deep/c.txt"), b"c").unwrap();
    std::fs::write(drive.join("Tree/locked.txt"), b"read only").unwrap();
    std::fs::write(drive.join("Tree/Sub/open.txt"), b"still read").unwrap();
    let (ctx, mut memory) = process();
    wide(&mut memory, PATH, "C:\\Tree\\locked.txt");
    assert_eq!(kernel32(&ctx, &mut memory, "SetFileAttributesW", &[PATH, 1]), 1);
    // Another handle, letting others delete it.
    wide(&mut memory, PATH, "C:\\Tree\\Sub\\open.txt");
    let other = kernel32(&ctx, &mut memory, "CreateFileW", &[PATH, 0x8000_0000, SHARE_ALL, 0, 3, 0x80, 0]);
    assert_ne!(other, u32::MAX);
    assert_eq!(remove_dir_all(&ctx, &mut memory, "C:\\Tree"), Ok(()));
    assert!(!drive.join("Tree").exists(), "all of it gone");
    // The handle open on a file deleted the POSIX way reads it on.
    assert_eq!(kernel32(&ctx, &mut memory, "ReadFile", &[other, DATA, 10, DATA + 0x10, 0]), 1);
    assert_eq!(memory.read_bytes(DATA, 10).unwrap(), b"still read");
    kernel32(&ctx, &mut memory, "CloseHandle", &[other]);
}

#[test]
fn a_file_open_without_sharing_its_deletion_stops_remove_dir_all_and_leaves_it() {
    let drive = crate::win32::crt::TestDir::drive("remove-dir-all-busy");
    std::fs::create_dir_all(drive.join("Tree")).unwrap();
    std::fs::write(drive.join("Tree/busy.txt"), b"busy").unwrap();
    let (ctx, mut memory) = process();
    wide(&mut memory, PATH, "C:\\Tree\\busy.txt");
    let other = kernel32(&ctx, &mut memory, "CreateFileW", &[PATH, 0x8000_0000, 1, 0, 3, 0x80, 0]);
    assert_ne!(other, u32::MAX);
    let (status, _) = {
        wide(&mut memory, PATH, "C:\\Tree");
        let folder = kernel32(&ctx, &mut memory, "CreateFileW", &[PATH, FILE_LIST_DIRECTORY, SHARE_ALL, 0, 3, 0x0200_0000, 0]);
        let opened = open_relative(&ctx, &mut memory, folder, "busy.txt", DELETE);
        kernel32(&ctx, &mut memory, "CloseHandle", &[folder]);
        opened
    };
    assert_eq!(status, STATUS_SHARING_VIOLATION);
    assert_eq!(nt(&ctx, &mut memory, "RtlNtStatusToDosError", &[u64::from(status)]), 32);
    assert_eq!(remove_dir_all(&ctx, &mut memory, "C:\\Tree"), Err(32));
    assert!(drive.join("Tree/busy.txt").exists());
    kernel32(&ctx, &mut memory, "CloseHandle", &[other]);
    assert_eq!(remove_dir_all(&ctx, &mut memory, "C:\\Tree"), Ok(()));
    assert!(!drive.join("Tree").exists());
}

#[test]
fn a_folder_with_something_in_it_is_not_marked_for_deletion_nor_a_read_only_file_without_being_told() {
    // FileDispositionInfo(Ex) refuses at the call: ERROR_DIR_NOT_EMPTY,
    // and a read-only file without IGNORE_READONLY_ATTRIBUTE
    // STATUS_CANNOT_DELETE (ERROR_ACCESS_DENIED).
    let drive = crate::win32::crt::TestDir::drive("disposition-refused");
    std::fs::create_dir_all(drive.join("Full")).unwrap();
    std::fs::write(drive.join("Full/x.txt"), b"x").unwrap();
    let (ctx, mut memory) = process();
    wide(&mut memory, PATH, "C:\\Full");
    let folder = kernel32(&ctx, &mut memory, "CreateFileW", &[PATH, DELETE | FILE_LIST_DIRECTORY, SHARE_ALL, 0, 3, 0x0200_0000, 0]);
    assert_ne!(folder, u32::MAX);
    memory.write_u32(DATA, 0x3).unwrap();
    assert_eq!(nt(&ctx, &mut memory, "SetFileInformationByHandle", &[u64::from(folder), 21, u64::from(DATA), 4]), 0);
    assert_eq!(last_error(&ctx), 145);
    memory.write_bytes(DATA, &[1]).unwrap();
    assert_eq!(nt(&ctx, &mut memory, "SetFileInformationByHandle", &[u64::from(folder), 4, u64::from(DATA), 1]), 0);
    assert_eq!(last_error(&ctx), 145);
    kernel32(&ctx, &mut memory, "CloseHandle", &[folder]);
    assert!(drive.join("Full/x.txt").exists());
    wide(&mut memory, PATH, "C:\\Full\\x.txt");
    assert_eq!(kernel32(&ctx, &mut memory, "SetFileAttributesW", &[PATH, 1]), 1);
    let file = kernel32(&ctx, &mut memory, "CreateFileW", &[PATH, DELETE, SHARE_ALL, 0, 3, 0x80, 0]);
    assert_ne!(file, u32::MAX);
    memory.write_u32(DATA, 0x3).unwrap();
    assert_eq!(nt(&ctx, &mut memory, "SetFileInformationByHandle", &[u64::from(file), 21, u64::from(DATA), 4]), 0);
    assert_eq!(last_error(&ctx), 5);
    kernel32(&ctx, &mut memory, "CloseHandle", &[file]);
    assert!(drive.join("Full/x.txt").exists());
}
