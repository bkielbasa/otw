//! DefineDosDevice, which gives a name (a drive letter, for `subst`)
//! something to stand for, and SetVolumeMountPoint (#2260), as measured
//! by `scripts/windows-oracle/kern2260.c`, section `dos`:
//!
//! - DefineDosDevice(flags, name, target): the name stands for the
//!   target's full path, `\??\C:\one`, or with DDD_RAW_TARGET_PATH for the
//!   target as it is. A name defined again stands for both, the newest
//!   first (`crt::define_device`).
//! - With DDD_REMOVE_DEFINITION the newest one that begins with the target
//!   (DDD_EXACT_MATCH_ON_REMOVE: is it) goes; without a target the newest.
//! - Refused: an unknown flag, the exact match without the removal, no
//!   target but for a removal: ERROR_INVALID_PARAMETER; an empty name or
//!   target: ERROR_INVALID_NAME; a name with a `\`: ERROR_PATH_NOT_FOUND.
//! - SetVolumeMountPoint(folder, volume): both end in `\`, else
//!   ERROR_INVALID_NAME; the volume is named by its GUID; the folder is
//!   there and empty. A drive's root is ERROR_DIR_NOT_EMPTY whatever the
//!   volume.
//!
//! What OTW does not do is ERROR_NOT_SUPPORTED: a definition over a drive
//! or a device there is (or its removal), and mounting a volume where
//! nothing speaks against it. No WM_DEVICECHANGE tells of a new letter. A
//! process below medium integrity defines nothing (ERROR_ACCESS_DENIED):
//! the names are for the whole session.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{is_wide, read_text_at, set_error, whole};
use crate::win32::security::FileOp;
use crate::win32::{crt, ApiContext, GuestMemory};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_NAME: u32 = 123;
const ERROR_DIR_NOT_EMPTY: u32 = 145;
const ERROR_DIRECTORY: u32 = 267;

const DDD_RAW_TARGET_PATH: u32 = 1;
const DDD_REMOVE_DEFINITION: u32 = 2;
const DDD_EXACT_MATCH_ON_REMOVE: u32 = 4;
const DDD_NO_BROADCAST_SYSTEM: u32 = 8;
const MEDIUM_INTEGRITY: u32 = 0x2000;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "DefineDosDeviceA" | "DefineDosDeviceW" => 3,
        "SetVolumeMountPointA" | "SetVolumeMountPointW" => 2,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let mut text = |i: usize| {
        let at = whole(ctx, args, i);
        (at != 0).then(|| String::from_utf16_lossy(&read_text_at(memory, at, is_wide(name))))
    };
    let done = if name.starts_with("Define") {
        define(ctx, args[0], &text(1).unwrap_or_default(), text(2))
    } else {
        match (text(0), text(1)) {
            (Some(folder), Some(volume)) => Err(why_not_mounted(ctx, &folder, &volume)),
            _ => Err(ERROR_INVALID_PARAMETER),
        }
    };
    Some(match done {
        Ok(()) => 1,
        Err(error) => {
            set_error(ctx, error);
            0
        }
    })
}

fn define(ctx: &ApiContext, flags: u32, name: &str, target: Option<String>) -> Result<(), u32> {
    let remove = flags & DDD_REMOVE_DEFINITION != 0;
    let exact = flags & DDD_EXACT_MATCH_ON_REMOVE != 0;
    let known = DDD_RAW_TARGET_PATH | DDD_REMOVE_DEFINITION | DDD_EXACT_MATCH_ON_REMOVE | DDD_NO_BROADCAST_SYSTEM;
    if flags & !known != 0 || (!remove && (exact || target.is_none())) {
        return Err(ERROR_INVALID_PARAMETER);
    }
    if name.is_empty() || target.as_deref() == Some("") {
        return Err(ERROR_INVALID_NAME);
    }
    if name.contains('\\') {
        return Err(ERROR_PATH_NOT_FOUND);
    }
    if ctx.shared.borrow().token.integrity_rid() < MEDIUM_INTEGRITY {
        return Err(ERROR_ACCESS_DENIED);
    }
    if crt::is_own_device(name) {
        return Err(ERROR_NOT_SUPPORTED);
    }
    let target = target.map(|target| {
        if flags & DDD_RAW_TARGET_PATH != 0 {
            return target;
        }
        format!("\\??\\{}", String::from_utf8_lossy(&crt::full_path_name_for(ctx, target.as_bytes())))
    });
    match target {
        Some(target) if !remove => crt::define_device(name, target),
        target => crt::undefine_device(name, target.as_deref(), exact)?,
    }
    Ok(())
}

/// Why `volume` is not mounted at `folder`.
fn why_not_mounted(ctx: &ApiContext, folder: &str, volume: &str) -> u32 {
    if !folder.ends_with('\\') {
        return ERROR_INVALID_NAME;
    }
    let root = matches!(folder.as_bytes(), [letter, b':', b'\\'] if letter.is_ascii_alphabetic());
    if root && crt::drive_letters() & 1 << (folder.as_bytes()[0].to_ascii_uppercase() - b'A') != 0 {
        return ERROR_DIR_NOT_EMPTY;
    }
    if !volume.ends_with('\\') {
        return ERROR_INVALID_NAME;
    }
    if !crate::win32::nt6::volume::is_volume(volume) {
        return ERROR_INVALID_PARAMETER;
    }
    if root {
        return ERROR_NOT_SUPPORTED;
    }
    match crt::resolve(ctx, folder.trim_end_matches('\\').as_bytes(), FileOp::List) {
        Err(error) => error,
        Ok(host) if host.is_dir() => {
            let empty = std::fs::read_dir(&host).is_ok_and(|mut entries| entries.next().is_none());
            if empty { ERROR_NOT_SUPPORTED } else { ERROR_DIR_NOT_EMPTY }
        }
        Ok(host) if host.exists() => ERROR_DIRECTORY,
        Ok(_) => ERROR_FILE_NOT_FOUND,
    }
}

#[cfg(test)]
#[path = "kernel32_dosdev_tests.rs"]
mod tests;
