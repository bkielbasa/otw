//! A rename of an open file through its handle: SetFileInformationByHandle's
//! FileRenameInfo (3) and FileRenameInfoEx (22), and NtSetInformationFile's
//! FileRenameInformation(Ex) (`set`). Qt's QSaveFile commits every save so
//! (QSettings' too, #1887): its temporary, opened with DELETE access and no
//! sharing, renamed onto the target with ReplaceIfExists.
//!
//! As measured on Windows (`scripts/windows-oracle/rename1887.c`, Server
//! 2025 and 2022, x64 and x86 alike, `testdata/rename1887-windows.txt`):
//! - FILE_RENAME_INFO: ReplaceIfExists a BOOLEAN (a first DWORD of 0x100
//!   replaces nothing), RootDirectory, FileNameLength, FileName; a buffer
//!   shorter than the whole struct (24 bytes, 16 in a 32-bit process) is
//!   ERROR_BAD_LENGTH. The name is read up to its NUL: FileNameLength 0, odd
//!   or past the buffer, and a buffer one WCHAR short, rename all the same.
//! - The name is a Win32 path: `\\?\` and `\??\` forms, `/` for `\`; a
//!   relative name is relative to the current folder, not to the file's.
//!   A RootDirectory at all is ERROR_INVALID_PARAMETER (FAT:
//!   ERROR_INVALID_NAME).
//! - The handle needs DELETE (ERROR_ACCESS_DENIED); its own lack of sharing
//!   is no matter, nor another handle of the file that shares everything
//!   (it reads on). A taken name is ERROR_ALREADY_EXISTS without
//!   ReplaceIfExists; with it, a read-only file or a directory there is
//!   ERROR_ACCESS_DENIED (FAT: ERROR_ALREADY_EXISTS), and so is a file
//!   there open by any handle, whatever it shares.
//! - FileRenameInfoEx's Flags: REPLACE_IF_EXISTS 1, POSIX_SEMANTICS 2,
//!   IGNORE_READONLY_ATTRIBUTE 0x40 (a read-only file there replaced), the
//!   bits 4, 8, 0x10, 0x20, 0x80 and 0x100 taken; any other is
//!   ERROR_NOT_SUPPORTED. With POSIX_SEMANTICS a file there open by handles
//!   that all share delete is replaced (they read the old file on), else
//!   ERROR_SHARING_VIOLATION. On FAT the class is ERROR_INVALID_PARAMETER,
//!   whatever the flags.
//! - Afterwards the handle names the new path: it writes on, renames again,
//!   deletes it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

#[cfg(test)]
#[path = "rename_tests.rs"]
mod tests;

const DELETE: u32 = 0x1_0000;

const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_BAD_LENGTH: u32 = 24;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_NAME: u32 = 123;
const ERROR_ALREADY_EXISTS: u32 = 183;

/// FileRenameInfoEx's flags.
pub const FILE_RENAME_FLAG_REPLACE_IF_EXISTS: u32 = 0x1;
pub const FILE_RENAME_FLAG_POSIX_SEMANTICS: u32 = 0x2;
pub const FILE_RENAME_FLAG_IGNORE_READONLY_ATTRIBUTE: u32 = 0x40;
/// The flags Windows takes (the others: ERROR_NOT_SUPPORTED).
const KNOWN_FLAGS: u32 = 0x1FF;

/// How a rename treats a taken name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct How {
    pub replace: bool,
    pub posix: bool,
    pub ignore_read_only: bool,
    /// The drive is NTFS (else FAT: a read-only file or a directory there
    /// is a name taken).
    pub ntfs: bool,
}

impl How {
    /// FileRenameInfoEx's (and FileRenameInformationEx's) Flags.
    pub fn of_flags(flags: u32, ntfs: bool) -> Self {
        Self {
            replace: flags & FILE_RENAME_FLAG_REPLACE_IF_EXISTS != 0,
            posix: flags & FILE_RENAME_FLAG_POSIX_SEMANTICS != 0,
            ignore_read_only: flags & FILE_RENAME_FLAG_IGNORE_READONLY_ATTRIBUTE != 0,
            ntfs,
        }
    }
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// The test thread's drives' file system, NTFS or not (None: as
    /// `OTW_DRIVE_X_FS` says).
    static TEST_NTFS: core::cell::Cell<Option<bool>> = const { core::cell::Cell::new(None) };
}

/// A test's drives are NTFS (or not) from now on, on its thread.
#[cfg(any(test, feature = "testing"))]
pub fn test_ntfs(ntfs: bool) {
    TEST_NTFS.with(|n| n.set(Some(ntfs)));
}

/// Whether the drive of guest path `path` is NTFS (`OTW_DRIVE_X_FS`).
pub fn on_ntfs(ctx: &ApiContext, path: &[u8]) -> bool {
    #[cfg(any(test, feature = "testing"))]
    if let Some(ntfs) = TEST_NTFS.with(core::cell::Cell::get) {
        return ntfs;
    }
    let full = crate::win32::crt::absolute(ctx, path);
    match full.as_slice() {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => crate::win32::crt::drive_file_system(*letter).0.eq_ignore_ascii_case("NTFS"),
        _ => false,
    }
}

/// SetFileInformationByHandle(handle, FileRenameInfo or FileRenameInfoEx,
/// `info`, `size`): Ok, or the Win32 error.
pub fn set_by_handle(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32, ex: bool, info: u64, size: u32) -> Result<(), u32> {
    let ptr = memory.ptr_size();
    // ReplaceIfExists (or Flags) padded to a pointer, RootDirectory,
    // FileNameLength, FileName[1], the whole padded to a pointer.
    let whole = (2 * ptr + 4 + 2).next_multiple_of(ptr);
    if size < whole {
        return Err(ERROR_BAD_LENGTH);
    }
    let from = ctx.shared.borrow().file_paths.get(&handle).cloned().ok_or(ERROR_INVALID_HANDLE)?;
    let ntfs = on_ntfs(ctx, &from);
    if ex && !ntfs {
        return Err(ERROR_INVALID_PARAMETER);
    }
    // (The information whole: a 64-bit program's may be above 4 GiB,
    // #2007.)
    let first = memory.read_u32_at(info).unwrap_or(0);
    if ex && first & !KNOWN_FLAGS != 0 {
        return Err(ERROR_NOT_SUPPORTED);
    }
    if memory.read_ptr_at(info + u64::from(ptr)).unwrap_or(0) != 0 {
        return Err(if ntfs { ERROR_INVALID_PARAMETER } else { ERROR_INVALID_NAME });
    }
    let units = crate::win32::unicode::read_wstr_at(memory, info + u64::from(2 * ptr + 4));
    let name = String::from_utf16_lossy(&units);
    let how = if ex { How::of_flags(first, ntfs) } else { How { replace: first & 0xFF != 0, ntfs, ..How::default() } };
    rename_open(ctx, handle, &win32_name(&name), how)
}

/// A rename's name as a Win32 path: `\??\C:\x` is `C:\x`, `/` is `\`.
pub fn win32_name(name: &str) -> Vec<u8> {
    let name = name.replace('/', "\\");
    let name = if name.starts_with("\\??\\") { super::win32_path(&name).unwrap_or(name) } else { name };
    name.into_bytes()
}

/// Rename the file open as `handle` to guest path `to` (relative to the
/// current folder): Ok, or the Win32 error. The handle then names `to`.
pub fn rename_open(ctx: &ApiContext, handle: u32, to: &[u8], how: How) -> Result<(), u32> {
    use crate::win32::security::FileOp;
    use crate::win32::shares;
    let from = ctx.shared.borrow().file_paths.get(&handle).cloned().ok_or(ERROR_INVALID_HANDLE)?;
    if crate::win32::sync::access::file_denies(ctx, handle, DELETE) {
        return Err(ERROR_ACCESS_DENIED);
    }
    // On a share (#479).
    if let Some(done) = crate::win32::netfs::move_or_copy(ctx, &from, to, true, how.replace) {
        return if done != 0 { Ok(()) } else { Err(ctx.shared.borrow().last_error) };
    }
    let owner = (ctx.shared.borrow().pid, handle);
    let paths = crate::win32::crt::Paths::of(ctx);
    crate::win32::slow::io(ctx, || {
        let from = paths.resolve(&from, FileOp::Delete)?;
        let to = crate::win32::crt::replacing_whole(|| paths.resolve(to, FileOp::Write))?;
        let (from_key, to_key) = (from.to_string_lossy().into_owned(), to.to_string_lossy().into_owned());
        let moved = shares::File::of(&from_key);
        // (This handle's own sharing is no matter: the others' is.)
        shares::with(|s| s.may_delete(&from_key, Some(owner)))?;
        crate::win32::file_errors::before_move(&from, &to)?;
        let taken = to.exists() && shares::key(&to_key) != moved.key;
        if taken {
            if !how.replace {
                return Err(ERROR_ALREADY_EXISTS);
            }
            let read_only = crate::win32::fileattr::read_only(&to) && !how.ignore_read_only;
            if to.is_dir() || read_only {
                return Err(if how.ntfs { ERROR_ACCESS_DENIED } else { ERROR_ALREADY_EXISTS });
            }
            shares::with(|s| s.may_replace(&to_key, how.posix))?;
            // The handles open on the file replaced read it on, as deleted.
            let replaced = shares::File::of(&to_key);
            shares::with(|s| s.unlinked(&replaced));
            // A folder replaces a file too, as MoveFileEx's (the host
            // renames a folder only onto a free name or a folder, #2333).
            if from.is_dir() {
                std::fs::remove_file(&to).map_err(|_| ERROR_ACCESS_DENIED)?;
                crate::win32::crt::note_deleted(&to);
            }
        }
        crate::win32::crt::move_host(&from, &to).map_err(|_| crate::win32::crt::move_error(&from, &to))?;
        shares::with(|s| s.rename(&moved, &to_key));
        crate::win32::locks::with(|l| l.rename(&moved.key, &to_key));
        crate::win32::crt::note_moved(&from, &to);
        Ok(())
    })?;
    let to = crate::win32::crt::absolute(ctx, to);
    ctx.shared.borrow_mut().file_paths.insert(handle, to);
    Ok(())
}
