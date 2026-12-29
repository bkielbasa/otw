//! The PathCch functions that find and change a path's extension, its
//! last backslash and its `\\?\` prefix in place (#2896: Notepad3 takes
//! its own file name's extension off as it starts). As measured by
//! `scripts/windows-oracle/pathcch2896.c`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{is_drive, unicode, FoldUnits, GuestMemory, GuestMemoryAt, BACKSLASH, E_INSUFFICIENT_BUFFER, E_INVALIDARG, MAX_CCH, S_OK};

const S_FALSE: u64 = 1;
/// HRESULT_FROM_WIN32(ERROR_FILENAME_EXCED_RANGE).
const E_TOO_LONG: u64 = 0x8007_00CE;
/// MAX_PATH: the room the functions that change an extension look at,
/// however much they are told there is.
const MAX_PATH: u64 = 260;
/// PATHCCH_MAX_CCH's kin for extensions: the most units of one, its dot
/// and the terminator not counted.
const MAX_EXTENSION: usize = 255;

const DOT: u16 = b'.' as u16;
const SPACE: u16 = b' ' as u16;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PathCchRemoveExtension" | "PathCchStripPrefix" | "PathCchAddBackslash" | "PathCchRemoveBackslash" => 2,
        "PathCchFindExtension" | "PathCchAddExtension" | "PathCchRenameExtension" => 3,
        "PathCchAddBackslashEx" | "PathCchRemoveBackslashEx" => 4,
        _ => return None,
    })
}

pub(super) fn call(memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let count = arg_count(name)?;
    let arg = |i: usize| if i < count { a.get(i).copied().unwrap_or(0) } else { 0 };
    let (path, size) = (arg(0), arg(1));
    if path == 0 {
        return Some(E_INVALIDARG);
    }
    Some(match name {
        "PathCchFindExtension" => {
            // (path, size, &extension)
            let found = if size <= MAX_CCH { terminated(memory, path, size) } else { None };
            let place = found.as_ref().map_or(0, |text| path + 2 * extension_at(text) as u64);
            let _ = memory.write_ptr_at(arg(2), place);
            if found.is_some() { S_OK } else { E_INVALIDARG }
        }
        "PathCchRemoveExtension" => {
            let Some(text) = changeable(memory, path, size) else { return Some(E_INVALIDARG) };
            let at = extension_at(&text);
            if at == text.len() {
                return Some(S_FALSE);
            }
            unicode::write_wide_at(memory, path + 2 * at as u64, &[], true);
            S_OK
        }
        "PathCchAddExtension" | "PathCchRenameExtension" => {
            // (path, size, extension with its dot or without)
            let Some(text) = changeable(memory, path, size) else { return Some(E_INVALIDARG) };
            let Some(extension) = extension(memory, arg(2)) else { return Some(E_INVALIDARG) };
            let at = extension_at(&text);
            let rename = name == "PathCchRenameExtension";
            if !rename && at < text.len() {
                return Some(S_FALSE);
            }
            let room = size.min(MAX_PATH) as usize - at;
            if extension.len() >= room {
                if rename {
                    // As much of it as fits is there.
                    unicode::write_wide_at(memory, path + 2 * at as u64, &extension[..room - 1], true);
                }
                return Some(if size > MAX_PATH { E_TOO_LONG } else { E_INSUFFICIENT_BUFFER });
            }
            unicode::write_wide_at(memory, path + 2 * at as u64, &extension, true);
            S_OK
        }
        "PathCchAddBackslash" | "PathCchAddBackslashEx" => {
            // (path, size[, &end, &units left])
            let outs = (arg(2), arg(3));
            let Some(text) = terminated(memory, path, size) else {
                give_end(memory, outs, 0, 0);
                return Some(E_INSUFFICIENT_BUFFER);
            };
            let length = text.len() as u64;
            if text.is_empty() || text.last() == Some(&BACKSLASH) {
                give_end(memory, outs, path + 2 * length, size - length);
                return Some(S_FALSE);
            }
            if length + 1 >= size {
                give_end(memory, outs, 0, 0);
                return Some(E_INSUFFICIENT_BUFFER);
            }
            unicode::write_wide_at(memory, path + 2 * length, &[BACKSLASH], true);
            give_end(memory, outs, path + 2 * (length + 1), size - length - 1);
            S_OK
        }
        "PathCchRemoveBackslash" | "PathCchRemoveBackslashEx" => {
            let outs = (arg(2), arg(3));
            let Some(text) = terminated(memory, path, size) else {
                give_end(memory, outs, 0, 0);
                return Some(E_INVALIDARG);
            };
            // The end given is the last backslash's place, removed or not.
            let last = text.last() == Some(&BACKSLASH);
            let end = text.len() - usize::from(last);
            give_end(memory, outs, path + 2 * end as u64, size - end as u64);
            if !last || keeps_backslash(&text) {
                return Some(S_FALSE);
            }
            unicode::write_wide_at(memory, path + 2 * end as u64, &[], true);
            S_OK
        }
        "PathCchStripPrefix" => {
            if size == 0 || size > MAX_CCH {
                return Some(E_INVALIDARG);
            }
            let text = unicode::read_wstr_at(memory, path);
            // `\\?\UNC\server` becomes `\\server`, `\\?\C:` becomes `C:`.
            let (to, from) = if starts(&text, "\\\\?\\UNC\\") {
                if size < 8 {
                    return Some(E_INVALIDARG);
                }
                (2, 8)
            } else if starts(&text, "\\\\?\\") && is_drive(&text[4..]) {
                (0, 4)
            } else {
                return Some(S_FALSE);
            };
            let (rest, room) = (&text[from..], size as usize - to);
            let fits = rest.len() < room;
            unicode::write_wide_at(memory, path + 2 * to as u64, &rest[..rest.len().min(room - 1)], true);
            if fits { S_OK } else { E_INSUFFICIENT_BUFFER }
        }
        _ => return None,
    })
}

/// The path at `path`, if it ends within its `size` units.
fn terminated(memory: &mut dyn GuestMemory, path: u64, size: u64) -> Option<Vec<u16>> {
    let text = unicode::read_wstr_at(memory, path);
    ((text.len() as u64) < size).then_some(text)
}

/// The same for the functions that change an extension.
fn changeable(memory: &mut dyn GuestMemory, path: u64, size: u64) -> Option<Vec<u16>> {
    if size > MAX_CCH {
        return None;
    }
    terminated(memory, path, size.min(MAX_PATH))
}

/// Where `path`'s extension starts: the last dot with neither a backslash
/// nor a space behind it, else the end. (A slash is no separator here.)
fn extension_at(path: &[u16]) -> usize {
    match path.iter().rposition(|unit| [DOT, BACKSLASH, SPACE].contains(unit)) {
        Some(at) if path[at] == DOT => at,
        _ => path.len(),
    }
}

/// The program's extension with its dot (nothing for an empty one or a
/// dot alone); None for one no file name can end with.
fn extension(memory: &mut dyn GuestMemory, at: u64) -> Option<Vec<u16>> {
    if at == 0 {
        return None;
    }
    let text = unicode::read_wstr_at(memory, at);
    let rest = text.strip_prefix(&[DOT]).unwrap_or(&text);
    if rest.len() > MAX_EXTENSION || rest.iter().any(|unit| [DOT, BACKSLASH, SPACE].contains(unit)) {
        return None;
    }
    Some(if rest.is_empty() { Vec::new() } else { [&[DOT], rest].concat() })
}

/// The `...Ex` functions' two optional answers.
fn give_end(memory: &mut dyn GuestMemory, (end_out, left_out): (u64, u64), end: u64, left: u64) {
    for (out, value) in [(end_out, end), (left_out, left)] {
        if out != 0 {
            let _ = memory.write_ptr_at(out, value);
        }
    }
}

/// Whether the backslash `path` ends with is its root's own: `\`, `\\`,
/// `C:\`, `\\?\C:\` and `\\?\UNC\` (not a share's, `\\server\share\`).
fn keeps_backslash(path: &[u16]) -> bool {
    let drive = |rest: &[u16]| rest.len() == 3 && is_drive(rest);
    matches!(path, [BACKSLASH] | [BACKSLASH, BACKSLASH]) || drive(path) || (starts(path, "\\\\?\\") && (drive(&path[4..]) || (path.len() == 8 && starts(path, "\\\\?\\UNC\\"))))
}

/// Whether `path` starts with `prefix`, in either case.
fn starts(path: &[u16], prefix: &str) -> bool {
    let prefix: Vec<u16> = prefix.encode_utf16().collect();
    path.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case_units(&prefix))
}
