//! The error a file call fails with when what it was given is the wrong
//! kind of thing or in the wrong state (#2333): an installer tells a
//! folder it may not write from one that only holds something by the
//! code, and OTW answered ERROR_ACCESS_DENIED to most of these.
//!
//! As measured on Windows (`scripts/windows-oracle/fserr2333.c`, Server
//! 2025, x64 and x86 alike; kept as `testdata/fserr2333-windows.txt` and
//! replayed line by line by `kernel32::errors_tests`):
//!
//! - A name whose folder is not there, or lies below a file, is
//!   ERROR_PATH_NOT_FOUND (3); one that is only itself missing
//!   ERROR_FILE_NOT_FOUND (2).
//! - RemoveDirectory: a file ERROR_DIRECTORY (267); the current folder
//!   ERROR_SHARING_VIOLATION (the caller's check), then a read-only
//!   folder ERROR_ACCESS_DENIED (5), then one holding anything
//!   ERROR_DIR_NOT_EMPTY (145).
//! - DeleteFile: a folder 5; a file named with a final backslash 267.
//! - MoveFile: a folder into itself ERROR_INVALID_PARAMETER (87); a
//!   target below a file 5, below a folder that is not there 3.
//! - CopyFile: from or onto a folder 5; onto itself 32; onto a file that
//!   may not be there ERROR_FILE_EXISTS (80).
//! - CreateFile: CREATE_ALWAYS over a folder (with
//!   FILE_FLAG_BACKUP_SEMANTICS) 80; a read-only folder does not open to
//!   be deleted on close (5).
//! - A disposition by handle: anything read-only 5 (NT:
//!   STATUS_CANNOT_DELETE), then a folder holding anything 145
//!   (STATUS_DIRECTORY_NOT_EMPTY).
//! - NtOpenFile and NtCreateFile: FILE_NON_DIRECTORY_FILE on a folder
//!   STATUS_FILE_IS_A_DIRECTORY; FILE_DIRECTORY_FILE on a file
//!   STATUS_NOT_A_DIRECTORY, or STATUS_OBJECT_NAME_COLLISION when it was
//!   to be made; FILE_DELETE_ON_CLOSE on anything read-only
//!   STATUS_CANNOT_DELETE.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::path::Path;

pub const ERROR_FILE_NOT_FOUND: u32 = 2;
pub const ERROR_PATH_NOT_FOUND: u32 = 3;
pub const ERROR_ACCESS_DENIED: u32 = 5;
pub const ERROR_SHARING_VIOLATION: u32 = 32;
pub const ERROR_FILE_EXISTS: u32 = 80;
pub const ERROR_INVALID_PARAMETER: u32 = 87;
pub const ERROR_DIR_NOT_EMPTY: u32 = 145;
pub const ERROR_DIRECTORY: u32 = 267;

pub const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
pub const STATUS_OBJECT_NAME_COLLISION: u32 = 0xC000_0035;
pub const STATUS_OBJECT_PATH_NOT_FOUND: u32 = 0xC000_003A;
pub const STATUS_FILE_IS_A_DIRECTORY: u32 = 0xC000_00BA;
pub const STATUS_DIRECTORY_NOT_EMPTY: u32 = 0xC000_0101;
pub const STATUS_NOT_A_DIRECTORY: u32 = 0xC000_0103;
pub const STATUS_CANNOT_DELETE: u32 = 0xC000_0121;

const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
const CREATE_ALWAYS: u32 = 2;
/// NtCreateFile's options and its disposition that makes.
const FILE_DIRECTORY_FILE: u32 = 0x1;
const FILE_NON_DIRECTORY_FILE: u32 = 0x40;
const FILE_DELETE_ON_CLOSE: u32 = 0x1000;
const FILE_CREATE: u32 = 2;

/// What a host path names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing {
    File,
    Folder,
    /// Nothing, in a folder that is there.
    Missing,
    /// Nothing: its folder is not there, or is a file.
    NoPath,
}

impl Thing {
    pub fn of(host: &Path) -> Self {
        if host.is_dir() {
            Thing::Folder
        } else if host.exists() {
            Thing::File
        } else if host.parent().is_some_and(Path::is_dir) {
            Thing::Missing
        } else {
            Thing::NoPath
        }
    }

    /// The error for one that is not there.
    fn missing(self) -> Option<u32> {
        match self {
            Thing::Missing => Some(ERROR_FILE_NOT_FOUND),
            Thing::NoPath => Some(ERROR_PATH_NOT_FOUND),
            Thing::File | Thing::Folder => None,
        }
    }
}

/// ERROR_FILE_NOT_FOUND or ERROR_PATH_NOT_FOUND for `host`, which is not
/// there.
pub fn not_found(host: &Path) -> u32 {
    Thing::of(host).missing().unwrap_or(ERROR_FILE_NOT_FOUND)
}

/// Whether the guest path `guest` ends with a backslash that is not a
/// drive's root's: it names a folder.
pub fn named_as_folder(guest: &[u8]) -> bool {
    matches!(guest.last(), Some(b'\\' | b'/')) && !is_root(guest)
}

/// Whether the guest path `guest` is a drive's root (`C:\`, `C:`).
pub fn is_root(guest: &[u8]) -> bool {
    matches!(guest, [letter, b':'] | [letter, b':', b'\\' | b'/'] if letter.is_ascii_alphabetic())
}

/// Whether the guest path `guest` is a full path on a drive (`C:\...`):
/// no device, pipe or share.
pub fn on_drive(guest: &[u8]) -> bool {
    matches!(guest, [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic())
}

/// Whether the guest path `guest` is the process's current folder.
pub fn is_current(ctx: &crate::win32::ApiContext, guest: &[u8]) -> bool {
    let current = ctx.shared.borrow().current_dir.clone();
    crate::win32::kernel32::same_folder(&crate::win32::crt::absolute(ctx, guest), &current)
}

fn folder_read_only(host: &Path) -> bool {
    crate::win32::fileattr::of_path(host).is_some_and(|attributes| attributes & crate::win32::fileattr::READONLY != 0)
}

fn holds_anything(host: &Path) -> bool {
    std::fs::read_dir(host).is_ok_and(|mut entries| entries.next().is_some())
}

/// Whether `host` (a file or a folder) is read-only.
fn read_only(host: &Path) -> bool {
    if host.is_dir() { folder_read_only(host) } else { crate::win32::fileattr::read_only(host) }
}

/// Why RemoveDirectory does not remove `host`, if it is clear before
/// trying.
pub fn remove_directory(host: &Path) -> Option<u32> {
    match Thing::of(host) {
        Thing::File => Some(ERROR_DIRECTORY),
        Thing::Folder if folder_read_only(host) => Some(ERROR_ACCESS_DENIED),
        Thing::Folder if holds_anything(host) => Some(ERROR_DIR_NOT_EMPTY),
        Thing::Folder => None,
        missing => missing.missing(),
    }
}

/// Why DeleteFile does not delete `host`, named `guest`, if it is clear
/// from what it is (a read-only file and its sharing are the caller's).
pub fn delete_file(guest: &[u8], host: &Path) -> Option<u32> {
    match Thing::of(host) {
        Thing::Folder => Some(ERROR_ACCESS_DENIED),
        Thing::File => named_as_folder(guest).then_some(ERROR_DIRECTORY),
        missing => missing.missing(),
    }
}

/// Why `from` does not move to `to`, before what is at `to` is looked
/// at.
pub fn before_move(from: &Path, to: &Path) -> Result<(), u32> {
    let moved = Thing::of(from);
    if let Some(code) = moved.missing() {
        return Err(code);
    }
    if moved == Thing::Folder && to != from && to.starts_with(from) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if Thing::of(to) == Thing::NoPath {
        // (Below a file: denied; below nothing: no path.)
        let below_file = to.parent().is_some_and(|parent| parent.exists());
        return Err(if below_file { ERROR_ACCESS_DENIED } else { ERROR_PATH_NOT_FOUND });
    }
    Ok(())
}

/// Why CopyFile does not copy `from` to `to` (a read-only target that
/// may be replaced is the caller's).
pub fn copy_file(from: &Path, to: &Path, fail_if_exists: bool) -> Option<u32> {
    match Thing::of(from) {
        Thing::Folder => return Some(ERROR_ACCESS_DENIED),
        Thing::File => {}
        missing => return missing.missing(),
    }
    match Thing::of(to) {
        Thing::NoPath => Some(ERROR_PATH_NOT_FOUND),
        Thing::Folder => Some(ERROR_ACCESS_DENIED),
        Thing::File if same_file(from, to) => Some(ERROR_SHARING_VIOLATION),
        Thing::File if fail_if_exists => Some(ERROR_FILE_EXISTS),
        Thing::File | Thing::Missing => None,
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    let identity = |path: &Path| std::fs::metadata(path).ok().and_then(|metadata| crate::win32::shares::identity(&metadata));
    a == b || matches!((identity(a), identity(b)), (Some(x), Some(y)) if x == y)
}

/// Why CreateFile (its dwCreationDisposition and dwFlagsAndAttributes)
/// does not open `host`, named `guest`, where what is there decides
/// before the open is tried.
pub fn create_file(guest: &[u8], host: &Path, disposition: u32, flags: u32) -> Option<u32> {
    let backup = flags & FILE_FLAG_BACKUP_SEMANTICS != 0;
    match Thing::of(host) {
        Thing::NoPath => Some(ERROR_PATH_NOT_FOUND),
        Thing::File => named_as_folder(guest).then_some(ERROR_DIRECTORY),
        Thing::Folder if backup && disposition == CREATE_ALWAYS => Some(ERROR_FILE_EXISTS),
        Thing::Folder if backup && flags & FILE_FLAG_DELETE_ON_CLOSE != 0 && folder_read_only(host) => Some(ERROR_ACCESS_DENIED),
        Thing::Folder | Thing::Missing => None,
    }
}

/// Why GetFileAttributes of `host`, named `guest`, fails though the name
/// resolved.
pub fn attributes(guest: &[u8], host: &Path) -> Option<u32> {
    match Thing::of(host) {
        Thing::NoPath => Some(ERROR_PATH_NOT_FOUND),
        Thing::File => named_as_folder(guest).then_some(ERROR_DIRECTORY),
        Thing::Folder | Thing::Missing => None,
    }
}

/// Why `host` is not to be deleted through a handle (FileDispositionInfo
/// and its Ex, which may ignore read-only).
pub fn disposition(host: &Path, ignore_read_only: bool) -> Option<u32> {
    if !ignore_read_only && read_only(host) {
        return Some(ERROR_ACCESS_DENIED);
    }
    (host.is_dir() && holds_anything(host)).then_some(ERROR_DIR_NOT_EMPTY)
}

/// [`disposition`] as NtSetInformationFile's status.
pub fn nt_disposition(host: &Path, ignore_read_only: bool) -> Option<u32> {
    disposition(host, ignore_read_only).map(|code| if code == ERROR_DIR_NOT_EMPTY { STATUS_DIRECTORY_NOT_EMPTY } else { STATUS_CANNOT_DELETE })
}

/// The status NtOpenFile or NtCreateFile (its CreateOptions and
/// CreateDisposition) fails with for `host`, named `guest`, where what is
/// there decides.
pub fn nt_open(guest: &[u8], host: &Path, options: u32, disposition: u32) -> Option<u32> {
    let thing = Thing::of(host);
    let refused = match thing {
        Thing::NoPath => Some(STATUS_OBJECT_PATH_NOT_FOUND),
        Thing::File if options & FILE_DIRECTORY_FILE != 0 => Some(if disposition == FILE_CREATE { STATUS_OBJECT_NAME_COLLISION } else { STATUS_NOT_A_DIRECTORY }),
        Thing::File if named_as_folder(guest) => Some(STATUS_NOT_A_DIRECTORY),
        Thing::Folder if options & FILE_NON_DIRECTORY_FILE != 0 => Some(STATUS_FILE_IS_A_DIRECTORY),
        _ => None,
    };
    refused.or_else(|| (options & FILE_DELETE_ON_CLOSE != 0 && matches!(thing, Thing::File | Thing::Folder) && read_only(host)).then_some(STATUS_CANNOT_DELETE))
}

/// What NtDeleteFile does with `host`.
#[derive(Debug, PartialEq, Eq)]
pub enum NtDelete {
    /// Its status, nothing deleted.
    Status(u32),
    /// A file: DeleteFile's.
    File,
    /// A folder: removed if it holds nothing, STATUS_SUCCESS either way.
    Folder,
}

pub fn nt_delete(host: &Path) -> NtDelete {
    match Thing::of(host) {
        Thing::Missing => NtDelete::Status(STATUS_OBJECT_NAME_NOT_FOUND),
        Thing::NoPath => NtDelete::Status(STATUS_OBJECT_PATH_NOT_FOUND),
        _ if read_only(host) => NtDelete::Status(STATUS_CANNOT_DELETE),
        Thing::File => NtDelete::File,
        Thing::Folder => NtDelete::Folder,
    }
}
