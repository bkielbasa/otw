//! Hard links (#1657): CreateHardLinkW and CreateHardLinkA, and
//! NtSetInformationFile's FileLinkInformation and FileLinkInformationEx
//! (`set`), over the host's hard link on the host runner and the drive's
//! file system on the bare-metal kernel (NTFS has them, FAT none), as
//! measured on Windows (`scripts/windows-oracle/ntfile1599.c link1657`,
//! Server 2025 and 2022, 64-bit and 32-bit alike):
//!
//! - a link is another name of the same file: what is written through one
//!   is read through the others, every name counts in NumberOfLinks
//!   (GetFileInformationByHandle, FileStandardInformation,
//!   FileStandardLinkInformation), deleting one leaves the others;
//! - a name taken is STATUS_OBJECT_NAME_COLLISION (ERROR_ALREADY_EXISTS),
//!   a folder's name and the file's own names too; with ReplaceIfExists
//!   (FileLinkInformationEx's flag 1) a file's name is taken over (one of
//!   the file's own is left as it is), but not a folder's nor that of a
//!   file a handle is open on (STATUS_ACCESS_DENIED);
//! - a folder has no links (its handle: STATUS_FILE_IS_A_DIRECTORY;
//!   CreateHardLink of one ERROR_ACCESS_DENIED); a link to another drive
//!   is STATUS_NOT_SAME_DEVICE (ERROR_NOT_SAME_DEVICE), one on FAT
//!   STATUS_INVALID_DEVICE_REQUEST (ERROR_INVALID_FUNCTION), whatever the
//!   name; a folder that is not there STATUS_OBJECT_PATH_NOT_FOUND;
//! - the handle needs no rights (one opened to read, or for its
//!   attributes, links), and CreateHardLink links a file open without
//!   sharing.
//!
//! On shares (`ntfile1599.c link1680u`, #1680): `\\localhost\C$` links
//! as a drive does, a share and a drive are STATUS_NOT_SAME_DEVICE
//! (ERROR_NOT_SAME_DEVICE), a server that is not there
//! STATUS_BAD_NETWORK_PATH (ERROR_BAD_NETPATH) whichever side it is on.
//! OTW's SMB client makes no links: two names on shares it reaches are
//! STATUS_NOT_SUPPORTED.
//!
//! The collision, the denial and the folder's status are written in the
//! IO_STATUS_BLOCK too (`set`), the others not.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::security::FileOp;
use crate::win32::{ApiContext, GuestMemory};

pub(crate) const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
pub(crate) const STATUS_OBJECT_NAME_COLLISION: u32 = 0xC000_0035;
pub(crate) const STATUS_OBJECT_PATH_NOT_FOUND: u32 = 0xC000_003A;
pub(crate) const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
pub(crate) const STATUS_FILE_IS_A_DIRECTORY: u32 = 0xC000_00BA;
pub(crate) const STATUS_NOT_SAME_DEVICE: u32 = 0xC000_00D4;
pub(crate) const STATUS_INVALID_DEVICE_REQUEST: u32 = 0xC000_0010;
pub(crate) const STATUS_NOT_SUPPORTED: u32 = 0xC000_00BB;
pub(crate) const STATUS_BAD_NETWORK_PATH: u32 = 0xC000_00BE;
pub(crate) const STATUS_BAD_NETWORK_NAME: u32 = 0xC000_00CC;

/// The drive letter of an absolute guest path (None: a share's).
fn drive(absolute: &[u8]) -> Option<u8> {
    (absolute.len() >= 2 && absolute[1] == b':' && absolute[0].is_ascii_alphabetic()).then(|| absolute[0].to_ascii_uppercase())
}

/// Whether the drive of the file at `host` has hard links: one whose
/// files are told apart from their names (FAT's are not, #1183).
fn has_links(host: &std::path::Path) -> bool {
    std::fs::metadata(host).ok().as_ref().and_then(crate::win32::shares::identity).is_some()
}

/// The NTSTATUS of a host link that failed.
fn status_of_error(error: &std::io::Error) -> u32 {
    match error.kind() {
        std::io::ErrorKind::AlreadyExists => STATUS_OBJECT_NAME_COLLISION,
        std::io::ErrorKind::NotFound => STATUS_OBJECT_PATH_NOT_FOUND,
        std::io::ErrorKind::Unsupported => STATUS_INVALID_DEVICE_REQUEST,
        _ => STATUS_ACCESS_DENIED,
    }
}

/// Make guest path `to` another name of the file at guest path `from`
/// (there, no folder), replacing a file there with `replace`: the
/// NTSTATUS it fails with.
pub(crate) fn link(ctx: &ApiContext, from: &[u8], to: &[u8], replace: bool) -> Result<(), u32> {
    let (from, to) = (crate::win32::crt::absolute(ctx, from), crate::win32::crt::absolute(ctx, to));
    if let Some(status) = on_shares(ctx, &from, &to) {
        return Err(status);
    }
    let (Some(a), Some(b)) = (drive(&from), drive(&to)) else {
        return Err(STATUS_NOT_SUPPORTED);
    };
    if a != b {
        return Err(STATUS_NOT_SAME_DEVICE);
    }
    // The drive's own file (never one OTW only shows there: a link to it
    // would write it).
    let source = crate::win32::crt::host_path_to_write(&from).ok_or(STATUS_OBJECT_PATH_NOT_FOUND)?;
    let paths = crate::win32::crt::Paths::of(ctx);
    crate::win32::slow::io(ctx, move || {
        if !has_links(&source) {
            return Err(STATUS_INVALID_DEVICE_REQUEST);
        }
        // (The name is made whole: no copy first of a file a drive only
        // shows, #933.)
        let target = crate::win32::crt::replacing_whole(|| paths.resolve(&to, FileOp::Write)).map_err(super::status_of)?;
        if !target.parent().is_some_and(|parent| parent.is_dir()) {
            return Err(STATUS_OBJECT_PATH_NOT_FOUND);
        }
        if let Ok(there) = std::fs::symlink_metadata(&target) {
            if !replace {
                return Err(STATUS_OBJECT_NAME_COLLISION);
            }
            let own = std::fs::metadata(&source).ok().as_ref().and_then(crate::win32::shares::identity);
            if own.is_some() && crate::win32::shares::identity(&there) == own {
                // One of the file's own names: it stays as it is.
                return Ok(());
            }
            // (A loaded image's keeps its place as from a rename, #2451.)
            let open = crate::win32::shares::with(|s| s.is_open(&target.to_string_lossy()) || s.may_take_place(&target.to_string_lossy()).is_err());
            if there.is_dir() || open || !crate::win32::crt::replace_shown(&target) {
                return Err(STATUS_ACCESS_DENIED);
            }
            std::fs::remove_file(&target).map_err(|_| STATUS_ACCESS_DENIED)?;
        }
        std::fs::hard_link(&source, &target).map_err(|error| status_of_error(&error))?;
        crate::win32::crt::note_made(paths.token(), &target);
        Ok(())
    })
}

/// What a link between `from` and `to` (absolute guest paths) is when
/// either is on a share (`ntfile1599.c link1680u`, #1680): a share that
/// is not reached STATUS_BAD_NETWORK_PATH (whichever side), a share and a
/// drive STATUS_NOT_SAME_DEVICE, two names on shares OTW reaches
/// STATUS_NOT_SUPPORTED (Windows links them there; OTW's SMB client makes
/// no links). None: both on drives.
fn on_shares(ctx: &ApiContext, from: &[u8], to: &[u8]) -> Option<u32> {
    let (a, b) = (super::symlink::network_error(ctx, from), super::symlink::network_error(ctx, to));
    let unreached = |error: u32| match error {
        50 => None,
        53 => Some(STATUS_BAD_NETWORK_PATH),
        67 => Some(STATUS_BAD_NETWORK_NAME),
        _ => Some(STATUS_ACCESS_DENIED),
    };
    if let Some(status) = a.and_then(unreached).or_else(|| b.and_then(unreached)) {
        return Some(status);
    }
    match (a, b) {
        (None, None) => None,
        (Some(_), Some(_)) => Some(STATUS_NOT_SUPPORTED),
        _ => Some(STATUS_NOT_SAME_DEVICE),
    }
}

/// The Win32 error CreateHardLink fails with for a link's NTSTATUS.
fn win32_error(status: u32) -> u32 {
    match status {
        STATUS_BAD_NETWORK_PATH => 53,
        STATUS_BAD_NETWORK_NAME => 67,
        STATUS_OBJECT_NAME_COLLISION => 183,
        STATUS_NOT_SAME_DEVICE => 17,
        STATUS_INVALID_DEVICE_REQUEST => 1,
        STATUS_OBJECT_NAME_NOT_FOUND => 2,
        STATUS_OBJECT_PATH_NOT_FOUND => 3,
        STATUS_ACCESS_DENIED | STATUS_FILE_IS_A_DIRECTORY => 5,
        STATUS_NOT_SUPPORTED => 50,
        _ => 87,
    }
}

/// CreateHardLinkW or CreateHardLinkA(new name, existing file, security
/// attributes): 1, or 0 and the last error. The existing file is looked
/// up first (ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND; a folder
/// ERROR_ACCESS_DENIED), then the link made.
pub fn create_hard_link(ctx: &ApiContext, memory: &mut dyn GuestMemory, wide: bool, new: u64, existing: u64) -> u32 {
    // (The names whole: a 64-bit program's may be above 4 GiB, #2007.)
    let read = |memory: &mut dyn GuestMemory, va: u64| {
        if wide { crate::win32::crt::wide_path(&crate::win32::unicode::read_wstr_at(memory, va)) } else { crate::win32::crt::read_path_at(ctx, memory, va) }
    };
    let (to, from) = (read(memory, new), read(memory, existing));
    // (A share's names: what the link says of them, before the file is
    // looked for, #1680.)
    let shared = on_shares(ctx, &crate::win32::crt::absolute(ctx, &from), &crate::win32::crt::absolute(ctx, &to));
    let found = if let Some(status) = shared {
        Err(win32_error(status))
    } else {
        let paths = crate::win32::crt::Paths::of(ctx);
        let from = from.clone();
        crate::win32::slow::io(ctx, move || {
            let host = paths.resolve(&from, FileOp::Read)?;
            match std::fs::metadata(&host) {
                Ok(metadata) if metadata.is_dir() => Err(5),
                Ok(_) => Ok(()),
                Err(_) if host.parent().is_some_and(|parent| parent.is_dir()) => Err(2),
                Err(_) => Err(3),
            }
        })
    };
    let done = found.and_then(|()| link(ctx, &from, &to, false).map_err(win32_error));
    if std::env::var_os("OTW_TRACE_FILES").is_some() {
        eprintln!("[file] CreateHardLink {:?} -> {:?}: {done:?}", String::from_utf8_lossy(&to), String::from_utf8_lossy(&from));
    }
    match done {
        Ok(()) => 1,
        Err(error) => {
            ctx.shared.borrow_mut().last_error = error;
            0
        }
    }
}

#[cfg(test)]
#[path = "link_tests.rs"]
mod tests;
