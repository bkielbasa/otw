//! Tests of file calls: _lwrite, seeking, access rights, appending, overlapped offsets and each process's own shares and locks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::common_tests::Small;

/// _lwrite of 0 bytes cuts the file at its pointer: what Windows 95
/// Notepad's Save As over a longer file relies on (#740).
#[test]
fn lwrite_of_nothing_ends_the_file_there() {
    let root = crate::win32::crt::TestDir::drive("kernel32-lwrite");
    std::fs::write(root.join("old.txt"), b"hello\r\n").unwrap();
    let ctx = ApiContext::default();
    let mut memory = Small(Default::default());
    let _ = memory.write_bytes(0x100, b"C:\\old.txt\0");
    let _ = memory.write_bytes(0x200, b"x");
    // (Notepad's OpenFile without OF_CREATE:) the file as it is.
    let handle = dispatch(&ctx, &mut memory, "CreateFileA", &[0x100, 0xC000_0000, 3, 0, 3, 0x80, 0]).unwrap().value;
    assert_ne!(handle, INVALID);
    assert_eq!(dispatch(&ctx, &mut memory, "_lwrite", &[handle, 0x200, 1]).unwrap().value, 1);
    assert_eq!(dispatch(&ctx, &mut memory, "_lwrite", &[handle, 0x200, 0]).unwrap().value, 0);
    dispatch(&ctx, &mut memory, "_lclose", &[handle]);
    assert_eq!(std::fs::read(root.join("old.txt")).unwrap(), b"x");
}

/// Seeking before a file's start fails with ERROR_NEGATIVE_SEEK, and a
/// seek that works sets NO_ERROR. The CRT opens a file for text
/// read/write by seeking to its end less one (a Ctrl+Z check) and goes
/// on only when an empty file answers ERROR_NEGATIVE_SEEK: Mozilla's
/// maintenance service lost its whole log to error 6.
#[test]
fn seeking_before_the_start_is_error_negative_seek() {
    let root = crate::win32::crt::TestDir::drive("kernel32-seek").kept();
    std::fs::create_dir_all(&root).unwrap();
    let ctx = ApiContext::default();
    let mut memory = Small(Default::default());
    let _ = memory.write_bytes(0x100, b"C:\\log.txt\0");
    // CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL).
    let file = dispatch(&ctx, &mut memory, "CreateFileA", &[0x100, 0xC000_0000, 0, 0, 2, 0, 0]).unwrap().value;
    assert_ne!(file, u32::MAX);
    // SetFilePointer(file, -1, &high = -1, FILE_END) on the empty file.
    let _ = memory.write_u32(0x200, u32::MAX);
    assert_eq!(dispatch(&ctx, &mut memory, "SetFilePointer", &[file, u32::MAX, 0x200, 2]).unwrap().value, u32::MAX);
    assert_eq!(ctx.shared.borrow().last_error, 131, "ERROR_NEGATIVE_SEEK");
    assert_eq!(dispatch(&ctx, &mut memory, "SetFilePointer", &[file, u32::MAX, 0, 0]).unwrap().value, u32::MAX, "-1 from the start");
    assert_eq!(ctx.shared.borrow().last_error, 131);
    // A good seek: NO_ERROR.
    assert_eq!(dispatch(&ctx, &mut memory, "SetFilePointer", &[file, 0, 0, 2]).unwrap().value, 0);
    assert_eq!(ctx.shared.borrow().last_error, 0);
    // Not a file at all: ERROR_INVALID_HANDLE.
    assert_eq!(dispatch(&ctx, &mut memory, "SetFilePointer", &[0x7777, 0, 0, 0]).unwrap().value, u32::MAX);
    assert_eq!(ctx.shared.borrow().last_error, 6);
    let _ = dispatch(&ctx, &mut memory, "CloseHandle", &[file]);
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn file_access_reads_generic_and_specific_rights() {
    // (read, write, append)
    assert_eq!(file_access(0x8000_0000), (true, false, false), "GENERIC_READ");
    assert_eq!(file_access(0x4000_0000), (false, true, false), "GENERIC_WRITE");
    assert_eq!(file_access(0xC000_0000), (true, true, false));
    assert_eq!(file_access(0), (true, false, false), "no data rights: reads");
    assert_eq!(file_access(0x12_0114), (false, true, true), "Rust's append: FILE_GENERIC_WRITE less FILE_WRITE_DATA");
    assert_eq!(file_access(0x12_0114 | 0x8000_0000), (true, true, true), "and GENERIC_READ");
    assert_eq!(file_access(4), (false, true, true), "FILE_APPEND_DATA alone");
    assert_eq!(file_access(0x12_0116), (false, true, false), "FILE_GENERIC_WRITE: writes where the position is");
    assert_eq!(file_access(4 | 0x4000_0000), (false, true, false), "GENERIC_WRITE has FILE_WRITE_DATA");
    assert_eq!(file_access(0x1F_01FF), (true, true, false), "FILE_ALL_ACCESS");
    assert_eq!(file_access(0x1000_0000), (true, true, false), "GENERIC_ALL");
    assert_eq!(file_access(3), (true, true, false), "FILE_READ_DATA | FILE_WRITE_DATA");
}

#[test]
fn an_overlapped_offset_of_all_ones_is_the_end_of_the_file() {
    use std::io::SeekFrom;
    assert_eq!(overlapped_seek(u64::MAX), SeekFrom::End(0), "FILE_WRITE_TO_END_OF_FILE");
    assert_eq!(overlapped_seek(0), SeekFrom::Start(0));
    assert_eq!(overlapped_seek(0xFFFF_FFFF), SeekFrom::Start(0xFFFF_FFFF));
}

/// A file on a test drive and calls on it.
struct Appending {
    root: std::path::PathBuf,
    ctx: ApiContext,
    memory: Small,
}

impl Appending {
    fn new(name: &str) -> Self {
        let root = crate::win32::crt::TestDir::drive(name).kept();
        std::fs::create_dir_all(&root).unwrap();
        let mut memory = Small(Default::default());
        let _ = memory.write_bytes(0x100, b"C:\\log.txt\0");
        Self { root, ctx: ApiContext::default(), memory }
    }
    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        dispatch(&self.ctx, &mut self.memory, name, args).unwrap().value
    }
    /// CreateFileA("C:\\log.txt", access, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, disposition, 0, NULL).
    fn open(&mut self, access: u32, disposition: u32) -> u32 {
        let file = self.call("CreateFileA", &[0x100, access, 3, 0, disposition, 0x80, 0]);
        assert_ne!(file, INVALID, "access {access:#x}: error {}", self.ctx.shared.borrow().last_error);
        file
    }
    fn write(&mut self, file: u32, text: &str, overlapped: u32) {
        let _ = self.memory.write_bytes(0x400, text.as_bytes());
        assert_eq!(self.call("WriteFile", &[file, 0x400, text.len() as u32, 0x200, overlapped]), 1);
        assert_eq!(self.memory.read_u32(0x200), Some(text.len() as u32));
    }
    fn seek(&mut self, file: u32, offset: u32, method: u32) -> u32 {
        self.call("SetFilePointer", &[file, offset, 0, method])
    }
    fn contents(&self) -> String {
        String::from_utf8(std::fs::read(self.root.join("log.txt")).unwrap()).unwrap()
    }
}

impl Drop for Appending {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Rust's `OpenOptions::new().create(true).append(true)` opens with
/// FILE_GENERIC_WRITE less FILE_WRITE_DATA and OPEN_ALWAYS: each line
/// app-center-gui logged so overwrote the one before (#580).
const RUST_APPEND: u32 = 0x12_0114;

#[test]
fn a_file_opened_to_append_only_is_written_at_its_end() {
    let mut t = Appending::new("kernel32-append");
    for line in ["start\n", "loop\n", "msg 0x800b\n"] {
        let file = t.open(RUST_APPEND, 4);
        t.write(file, line, 0);
        t.call("CloseHandle", &[file]);
    }
    assert_eq!(t.contents(), "start\nloop\nmsg 0x800b\n");
    // Opened so on a file that is there (OPEN_EXISTING): it writes too.
    let file = t.open(RUST_APPEND, 3);
    t.write(file, "more\n", 0);
    t.call("CloseHandle", &[file]);
    assert_eq!(t.contents(), "start\nloop\nmsg 0x800b\nmore\n");
    // CREATE_ALWAYS still empties it first.
    let file = t.open(RUST_APPEND, 2);
    t.write(file, "new\n", 0);
    t.write(file, "two\n", 0);
    t.call("CloseHandle", &[file]);
    assert_eq!(t.contents(), "new\ntwo\n");
}

#[test]
fn a_seek_on_a_handle_that_appends_does_not_move_its_writes() {
    let mut t = Appending::new("kernel32-append-seek");
    let file = t.open(RUST_APPEND | 0x8000_0000, 4);
    t.write(file, "one\n", 0);
    assert_eq!(t.seek(file, 0, 0), 0, "SetFilePointer(0, FILE_BEGIN)");
    t.write(file, "two\n", 0);
    assert_eq!(t.seek(file, 1, 0), 1);
    t.write(file, "three\n", 0);
    assert_eq!(t.contents(), "one\ntwo\nthree\n");
    // It reads where it is put, though.
    assert_eq!(t.seek(file, 4, 0), 4);
    assert_eq!(t.call("ReadFile", &[file, 0x600, 4, 0x200, 0]), 1);
    assert_eq!(t.memory.read_bytes(0x600, 4).unwrap(), b"two\n");
    // An OVERLAPPED offset of 0 on it: still the end.
    let _ = t.memory.write_bytes(0x300, &[0u8; 20]);
    t.write(file, "four\n", 0x300);
    assert_eq!(t.contents(), "one\ntwo\nthree\nfour\n");
    // Its copy (DuplicateHandle) appends as well.
    assert_eq!(t.call("DuplicateHandle", &[u32::MAX, file, u32::MAX, 0x210, 0, 0, 2]), 1);
    let copy = t.memory.read_u32(0x210).unwrap();
    assert_ne!(copy, file);
    assert_eq!(t.seek(copy, 0, 0), 0);
    t.write(copy, "five\n", 0);
    t.call("CloseHandle", &[copy]);
    t.call("CloseHandle", &[file]);
    assert_eq!(t.contents(), "one\ntwo\nthree\nfour\nfive\n");
}

#[test]
fn two_handles_appending_to_one_file_keep_each_other_s_lines() {
    let mut t = Appending::new("kernel32-append-two");
    let first = t.open(RUST_APPEND, 4);
    let second = t.open(RUST_APPEND, 4);
    t.write(first, "a1\n", 0);
    t.write(second, "b1\n", 0);
    t.write(first, "a2\n", 0);
    t.write(second, "b2\n", 0);
    t.call("CloseHandle", &[first]);
    t.call("CloseHandle", &[second]);
    assert_eq!(t.contents(), "a1\nb1\na2\nb2\n");
}

#[test]
fn an_overlapped_write_at_all_ones_goes_to_the_end_of_the_file() {
    // FILE_WRITE_TO_END_OF_FILE in Offset/OffsetHigh, on a handle that
    // writes where it is told (GENERIC_WRITE).
    let mut t = Appending::new("kernel32-append-overlapped");
    let file = t.open(0xC000_0000, 2);
    t.write(file, "abc", 0);
    let _ = t.memory.write_bytes(0x300, &[0u8; 20]);
    // OVERLAPPED (32-bit): Internal, InternalHigh, Offset, OffsetHigh, hEvent.
    let _ = t.memory.write_u32(0x308, u32::MAX);
    let _ = t.memory.write_u32(0x30C, u32::MAX);
    t.write(file, "def", 0x300);
    assert_eq!(t.contents(), "abcdef");
    // Offset 0: over the start, as before.
    let _ = t.memory.write_u32(0x308, 0);
    let _ = t.memory.write_u32(0x30C, 0);
    t.write(file, "X", 0x300);
    t.call("CloseHandle", &[file]);
    assert_eq!(t.contents(), "Xbcdef");
}

/// #1096: two tests running side by side, each with a default
/// context, are two processes. Their file handles have the same
/// numbers (each context starts its handles at the same value); one
/// closing its handle must not let go of the other's share mode or
/// byte-range lock, which the kernel-wide tables key by process and
/// handle.
#[test]
fn parallel_default_contexts_keep_their_own_shares_and_locks() {
    use crate::win32::{GuestMemory, ImportName};
    let opened = ::std::sync::Barrier::new(2);
    let closed = ::std::sync::Barrier::new(2);
    let handles = ::std::sync::Mutex::new(Vec::new());
    let run = |closes: bool| {
        // (One name on each test's own drive C:: two files, as
        // locks and shares both go by the host file, #1110.)
        let drive = crate::win32::crt::TestDir::drive("parallel-shares");
        ::std::fs::write(drive.join("shared.txt"), b"a test's file").unwrap();
        let ctx = crate::win32::ApiContext::default();
        let mut m = crate::win32::nt6::testing::Sparse::new(4);
        m.write_bytes(0x1_0000, b"C:\\shared.txt\0").unwrap();
        let call = |m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| -> (u32, u32) {
            ctx.shared.borrow_mut().last_error = 0;
            let value = crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value;
            (value, ctx.shared.borrow().last_error)
        };
        // Read and write, sharing reading only; then the first 16
        // bytes locked.
        // (No test fails before both have waited: the other would
        // wait for ever.)
        let handle = call(&mut m, "CreateFileA", &[0x1_0000, 0xC000_0000, 1, 0, 3, 0, 0]).0;
        let locked = call(&mut m, "LockFile", &[handle, 0, 0, 16, 0]).0;
        handles.lock().unwrap().push(handle);
        opened.wait();
        let closed_it = closes.then(|| call(&mut m, "CloseHandle", &[handle]).0);
        closed.wait();
        assert_ne!(handle, u32::MAX);
        assert_eq!(locked, 1);
        assert_ne!(closed_it, Some(0));
        if !closes {
            // Its handle still keeps writers out and the range locked.
            assert_eq!(call(&mut m, "CreateFileA", &[0x1_0000, 0x4000_0000, 7, 0, 3, 0, 0]), (u32::MAX, 32), "the share mode went with the other test's handle");
            let reader = call(&mut m, "CreateFileA", &[0x1_0000, 0x8000_0000, 7, 0, 3, 0, 0]).0;
            assert_ne!(reader, u32::MAX);
            assert_eq!(call(&mut m, "LockFile", &[reader, 0, 0, 16, 0]), (0, 33), "the lock went with the other test's handle");
            for handle in [reader, handle] {
                assert_eq!(call(&mut m, "CloseHandle", &[handle]).0, 1);
            }
        }
    };
    ::std::thread::scope(|scope| {
        let keeper = scope.spawn(|| run(false));
        let closer = scope.spawn(|| run(true));
        let (keeper, closer) = (keeper.join(), closer.join());
        if let Err(panic) = keeper.and(closer) {
            ::std::panic::resume_unwind(panic);
        }
    });
    let handles = handles.into_inner().unwrap();
    assert_eq!(handles[0], handles[1], "both contexts' handles have the same number");
}

/// #1297: a test's state made another process (its pid set to a new
/// one, as the spawn tests' parent is) and dropped with a file open lets
/// go of the file's share mode and byte-range lock. Kept, they named the
/// file by its host inode, which the host gave to a file another test
/// made after this test's folder was removed: that test's CreateFile
/// failed with a sharing violation, once in tens of parallel runs.
#[test]
fn a_state_made_another_process_lets_go_of_its_files_shares_and_locks_as_it_goes() {
    use crate::win32::{GuestMemory, ImportName};
    let drive = crate::win32::crt::TestDir::drive("dropped-shares");
    ::std::fs::write(drive.join("held.txt"), b"a file held").unwrap();
    let call = |ctx: &ApiContext, m: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u32]| -> (u32, u32) {
        ctx.shared.borrow_mut().last_error = 0;
        let value = crate::win32::dispatch_with_memory(ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name}")).value;
        (value, ctx.shared.borrow().last_error)
    };
    let mut m = crate::win32::nt6::testing::Sparse::new(4);
    m.write_bytes(0x1_0000, b"C:\\held.txt\0").unwrap();
    {
        let holder = ApiContext::default();
        holder.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        // GENERIC_READ | GENERIC_WRITE, sharing nothing, OPEN_EXISTING;
        // the first 16 bytes locked; never closed.
        let handle = call(&holder, &mut m, "CreateFileA", &[0x1_0000, 0xC000_0000, 0, 0, 3, 0, 0]).0;
        assert_ne!(handle, u32::MAX);
        assert_eq!(call(&holder, &mut m, "LockFile", &[handle, 0, 0, 16, 0]).0, 1);
        let other = ApiContext::default();
        assert_eq!(call(&other, &mut m, "CreateFileA", &[0x1_0000, 0x8000_0000, 7, 0, 3, 0, 0]), (u32::MAX, 32), "held while the state lives");
    }
    let ctx = ApiContext::default();
    let handle = call(&ctx, &mut m, "CreateFileA", &[0x1_0000, 0xC000_0000, 0, 0, 3, 0, 0]).0;
    assert_ne!(handle, u32::MAX, "the share mode went with the state");
    assert_eq!(call(&ctx, &mut m, "LockFile", &[handle, 0, 0, 16, 0]).0, 1, "and the lock");
    assert_eq!(call(&ctx, &mut m, "CloseHandle", &[handle]).0, 1);
}
