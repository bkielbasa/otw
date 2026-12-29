//! SetVolumeLabel (#2694; Rufus asks for it before it starts), as measured
//! by `scripts/windows-oracle/label2694.c`:
//!
//! - The root is looked at first: "" and a drive that is not there are
//!   ERROR_PATH_NOT_FOUND, a path without its last `\` ERROR_INVALID_NAME,
//!   but for a drive's (`X:`, `X:/`: the label is set and the last error
//!   says ERROR_INVALID_NAME all the same); a folder, and a drive defined
//!   as one, ERROR_DIR_NOT_ROOT; one that is not there
//!   ERROR_FILE_NOT_FOUND; a share ERROR_NOT_SUPPORTED, or
//!   ERROR_BAD_NET_NAME when it is not there. `\\?\X:\`, `\\.\X:\` and the
//!   volume's own name are the drive, no root the current drive.
//! - Then the caller: an administrator, elevated, else ERROR_ACCESS_DENIED.
//! - Then the label, or ERROR_LABEL_TOO_LONG, also for a character the
//!   file system does not take: NTFS takes 32 of any; exFAT 11, no control
//!   character and none of `"*/:<>?\|`; FAT 11 of the OEM code page, none
//!   of `+,.;=[]` either, as capitals and without the spaces at its end.
//!   No label, or an empty one, leaves the volume without.
//! - Done, the last error is ERROR_MORE_DATA (left alone without a root).
//!
//! The label is kept for the session (`crt::set_drive_label`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{is_wide, read_text_at, set_error, unicode, whole};
use crate::win32::security::sid::{self, Sid};
use crate::win32::{crt, netfs, ApiContext, GuestMemory};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_PATH_NOT_FOUND: u32 = 3;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_BAD_NET_NAME: u32 = 67;
const ERROR_INVALID_NAME: u32 = 123;
const ERROR_DIR_NOT_ROOT: u32 = 144;
const ERROR_LABEL_TOO_LONG: u32 = 154;
const ERROR_MORE_DATA: u32 = 234;

const NTFS_LONGEST: usize = 32;
const FAT_LONGEST: usize = 11;

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "SetVolumeLabelA" | "SetVolumeLabelW").then_some(2)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let mut text = |i: usize| {
        let at = whole(ctx, args, i);
        (at != 0).then(|| read_text_at(memory, at, is_wide(name)))
    };
    let root = text(0).map(|units| String::from_utf16_lossy(&units));
    let label = text(1).unwrap_or_default();
    Some(match set(ctx, root.as_deref(), &label) {
        Ok(error) => {
            if let Some(error) = error {
                set_error(ctx, error);
            }
            1
        }
        Err(error) => {
            set_error(ctx, error);
            0
        }
    })
}

/// The volume of `root` called `label`: the last error left behind (None:
/// as it was), or why not.
fn set(ctx: &ApiContext, root: Option<&str>, label: &[u16]) -> Result<Option<u32>, u32> {
    let (letter, left) = match root {
        Some(root) => {
            let (letter, closed) = drive_of(ctx, root)?;
            (letter, Some(if closed { ERROR_MORE_DATA } else { ERROR_INVALID_NAME }))
        }
        None => (drive_of(ctx, "\\")?.0, None),
    };
    if !may_set(ctx) {
        return Err(ERROR_ACCESS_DENIED);
    }
    let label = accepted(&crt::drive_file_system(letter).0, label).ok_or(ERROR_LABEL_TOO_LONG)?;
    crt::set_drive_label(letter, label);
    Ok(left)
}

/// Whether the caller, as whom it acts now, is an administrator with full
/// rights (or the legacy user, who has them all).
fn may_set(ctx: &ApiContext) -> bool {
    let token = crate::win32::security::handles::effective(ctx);
    token.is_legacy() || Sid::parse(sid::ADMINISTRATORS).is_some_and(|admins| token.granting_sids().contains(&admins))
}

/// The drive whose root `root` is, and whether it ends in `\`.
fn drive_of(ctx: &ApiContext, root: &str) -> Result<(u8, bool), u32> {
    if root.is_empty() {
        return Err(ERROR_PATH_NOT_FOUND);
    }
    let closed = root.ends_with('\\');
    let path = root.replace('/', "\\");
    if crt::is_unc(path.as_bytes()) {
        return Err(match (closed, netfs::drive_type(ctx, path.as_bytes())) {
            (false, _) => ERROR_INVALID_NAME,
            (true, Some(4)) => ERROR_NOT_SUPPORTED,
            (true, _) => ERROR_BAD_NET_NAME,
        });
    }
    if let Some(letter) = (b'C'..=b'Z').find(|&letter| crate::win32::nt6::volume::volume_name(letter).eq_ignore_ascii_case(&path)) {
        return there(letter).map(|letter| (letter, true));
    }
    let plain = path.strip_prefix("\\\\?\\").or_else(|| path.strip_prefix("\\\\.\\")).unwrap_or(&path);
    if let [letter, b':'] | [letter, b':', b'\\'] = *plain.as_bytes() {
        if letter.is_ascii_alphabetic() {
            return there(letter).map(|letter| (letter, closed));
        }
    }
    if !path.ends_with('\\') {
        return Err(ERROR_INVALID_NAME);
    }
    let full = crt::full_path_name_for(ctx, plain.as_bytes());
    if let [letter, b':', b'\\'] = full[..] {
        return there(letter).map(|letter| (letter, closed));
    }
    let folder = crt::host_path(full.strip_suffix(b"\\").unwrap_or(&full));
    Err(if folder.is_some_and(|folder| folder.is_dir()) { ERROR_DIR_NOT_ROOT } else { ERROR_FILE_NOT_FOUND })
}

/// `letter` as a drive with a volume of its own.
fn there(letter: u8) -> Result<u8, u32> {
    let letter = letter.to_ascii_uppercase();
    if netfs::mapped(letter) {
        return Err(ERROR_NOT_SUPPORTED);
    }
    if crt::defined_folder_is_there(letter).is_some() {
        return Err(ERROR_DIR_NOT_ROOT);
    }
    if crt::own_drive_letters() & 1 << (letter - b'A') == 0 {
        return Err(ERROR_PATH_NOT_FOUND);
    }
    Ok(letter)
}

/// `label` as a volume of file system `system` keeps it; None for one it
/// does not take.
fn accepted(system: &str, label: &[u16]) -> Option<String> {
    let fat = system.eq_ignore_ascii_case("FAT32") || system.eq_ignore_ascii_case("FAT");
    if !fat && !system.eq_ignore_ascii_case("exFAT") {
        return (label.len() <= NTFS_LONGEST).then(|| String::from_utf16_lossy(label));
    }
    let refused = |unit: u16| unit < 0x20 || u8::try_from(unit).is_ok_and(|b| b"\"*/:<>?\\|".contains(&b) || (fat && b"+,.;=[]".contains(&b)));
    if label.len() > FAT_LONGEST || label.iter().any(|&unit| refused(unit)) {
        return None;
    }
    if !fat {
        return Some(String::from_utf16_lossy(label));
    }
    let units: Option<Vec<u16>> = label.iter().map(|&unit| capital(unit)).collect();
    Some(String::from_utf16_lossy(&units?).trim_end_matches(' ').into())
}

/// The capital of `unit`, a character of the OEM code page (its own where
/// the code page lacks the capital).
fn capital(unit: u16) -> Option<u16> {
    let known = |unit: u16| unicode::cp_byte(unicode::OEMCP, unit).is_some();
    let mut upper = char::from_u32(u32::from(unit))?.to_uppercase();
    let one = upper.next().and_then(|c| u16::try_from(u32::from(c)).ok()).filter(|&u| upper.next().is_none() && known(u));
    one.or_else(|| known(unit).then_some(unit))
}

#[cfg(test)]
#[path = "kernel32_label_tests.rs"]
mod tests;
