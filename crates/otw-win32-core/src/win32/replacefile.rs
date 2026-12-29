//! ReplaceFile (#2451): the replacement takes the replaced file's name,
//! and the replaced file the backup's.
//!
//! Updaters put a new program or DLL in the place of a running one with
//! it: it renames, so it works where a file cannot be deleted or written
//! over (`shares::loaded`). As measured on Windows Server 2025 and 2022,
//! 32- and 64-bit (`scripts/windows-oracle/image2451.c`,
//! `testdata/image2451-windows.txt`):
//!
//! - Without a backup the replaced file is deleted; a loaded image, which
//!   is not, stays in the folder as `NAME~RFxxxxx.TMP`.
//! - A backup there already is replaced; one that cannot be (a loaded
//!   image, a file open by a handle) is ERROR_UNABLE_TO_REMOVE_REPLACED, nothing changed.
//! - The replaced file may be open by handles that share deleting it
//!   (else ERROR_SHARING_VIOLATION), the replacement by none that reads
//!   or writes it, whatever that shares, nor be a loaded image's.
//! - One of the two not there: ERROR_FILE_NOT_FOUND; a read-only file to
//!   replace: ERROR_ACCESS_DENIED.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::path::{Path, PathBuf};

use crate::win32::crt;
use crate::win32::security::FileOp;
use crate::win32::shares::{self, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
use crate::win32::ApiContext;

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_UNABLE_TO_REMOVE_REPLACED: u32 = 1175;
const ERROR_UNABLE_TO_MOVE_REPLACEMENT: u32 = 1176;

/// Puts the file at guest path `replacement` in the place of the one at
/// `replaced`, which goes to `backup` when there is one. None: a plain
/// rename over it does (MoveFileEx, one step for whoever looks), or it is
/// not for this process alone to do (a share, a sandbox's broker).
pub fn replace(ctx: &ApiContext, replaced: &[u8], replacement: &[u8], backup: Option<&[u8]>) -> Option<Result<(), u32>> {
    let paths = crt::Paths::of(ctx);
    // (The disk work without the process's lock, `slow`.)
    crate::win32::slow::io(ctx, || replaced_by(&paths, replaced, replacement, backup))
}

fn replaced_by(paths: &crt::Paths, replaced: &[u8], replacement: &[u8], backup: Option<&[u8]>) -> Option<Result<(), u32>> {
    // (A file OTW only shows on the drive has no file of its own to keep.)
    if crt::shows_only(&paths.absolute(replaced)) {
        return None;
    }
    let ends = (paths.resolve(replaced, FileOp::Delete), paths.resolve(replacement, FileOp::Delete));
    let (Ok(old), Ok(new)) = ends else {
        let missing = [ends.0, ends.1].into_iter().any(|end| end.err() == Some(ERROR_FILE_NOT_FOUND));
        return missing.then_some(Err(ERROR_FILE_NOT_FOUND));
    };
    if !old.is_file() || !new.is_file() {
        return Some(Err(ERROR_FILE_NOT_FOUND));
    }
    let text = |path: &Path| path.to_string_lossy().into_owned();
    if shares::key(&text(&old)) == shares::key(&text(&new)) {
        return None;
    }
    let all = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let free = shares::with(|s| {
        s.check(&text(&old), FILE_SHARE_READ | FILE_SHARE_DELETE, all)?;
        s.check(&text(&new), FILE_SHARE_READ | FILE_SHARE_DELETE, 0)?;
        s.may_write(&text(&new), true, false)
    });
    if let Err(code) = free {
        return Some(Err(code));
    }
    if crate::win32::fileattr::read_only(&old) {
        return Some(Err(ERROR_ACCESS_DENIED));
    }
    let in_use = shares::with(|s| s.is_open(&text(&old)) || s.may_take_place(&text(&old)).is_err());
    let aside = match backup {
        None if !in_use => return None,
        None => aside(&old),
        Some(backup) => match crt::replacing_whole(|| paths.resolve(backup, FileOp::Write)) {
            Ok(backup) => backup,
            Err(code) => return Some(Err(code)),
        },
    };
    if backup.is_some() && std::fs::symlink_metadata(&aside).is_ok() {
        let kept = aside.is_dir() || crate::win32::fileattr::read_only(&aside);
        if kept || shares::with(|s| s.may_replace(&text(&aside), false)).is_err() {
            return Some(Err(ERROR_UNABLE_TO_REMOVE_REPLACED));
        }
    }
    if step(&old, &aside).is_err() {
        return Some(Err(ERROR_UNABLE_TO_REMOVE_REPLACED));
    }
    if step(&new, &old).is_err() {
        // (Both files by their names again.)
        let _ = step(&aside, &old);
        return Some(Err(ERROR_UNABLE_TO_MOVE_REPLACEMENT));
    }
    if backup.is_none() && shares::with(|s| s.may_delete_file(&text(&aside))).is_ok() {
        let file = shares::File::of(&text(&aside));
        if std::fs::remove_file(&aside).is_ok() {
            shares::with(|s| s.unlinked(&file));
            crt::note_deleted(&aside);
        }
    }
    Some(Ok(()))
}

/// One rename, and what is kept by the file's name with it.
fn step(from: &Path, to: &Path) -> Result<(), ()> {
    let to_key = to.to_string_lossy().into_owned();
    let moved = shares::File::of(&from.to_string_lossy());
    crt::move_host(from, to).map_err(|_| ())?;
    shares::with(|s| s.rename(&moved, &to_key));
    crate::win32::locks::with(|l| l.rename(&moved.key, &to_key));
    crt::note_moved(from, to);
    Ok(())
}

/// The name a replaced file that cannot be deleted stays by:
/// `NAME~RFxxxxx.TMP`, one nobody has.
fn aside(file: &Path) -> PathBuf {
    let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let mut number = 0x1_0000u32;
    loop {
        let path = file.with_file_name(format!("{name}~RF{number:05x}.TMP"));
        if std::fs::symlink_metadata(&path).is_err() || number == 0xF_FFFF {
            return path;
        }
        number += 1;
    }
}
