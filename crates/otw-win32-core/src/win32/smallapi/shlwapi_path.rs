//! SHLWAPI's path functions (#1941): the A forms of the W functions OTW
//! has (each its W function on a UTF-16 copy: OTW's code page has a byte
//! a character, so a position in the copy is the same position in the
//! program's text), and both forms of those it lacked. As Windows
//! answered `api1941.c` (testdata/api1941-windows.txt):
//!
//! - PathSkipRoot: past "X:\", past a leading "\", past "\\server\share\"
//!   (each part up to its backslash, if there is one; "\\?\C:\" so too);
//!   NULL for anything else ("C:", "C:a", a relative path).
//! - PathFindNextComponent: past the first backslash (and a second right
//!   after it), the end without one, NULL for an empty path.
//! - PathIsUNCServer: "\\" and no backslash after; PathIsUNCServerShare:
//!   "\\" and exactly one after (an empty share too).
//! - PathGetArgs: past the first space outside quotes and the spaces
//!   after it, else the end. PathRemoveArgs ends the path at that space
//!   and drops the spaces before it. PathRemoveBlanks moves the path over
//!   its leading spaces (not tabs) and ends it after its last
//!   non-space.
//! - PathCommonPrefix (case aside): up to the last place both paths are
//!   at a backslash or their end, "X:" counted as "X:\" (3, though only
//!   "X:" is written when the first path is just that); PathIsPrefix: the
//!   common prefix is all of the prefix; PathIsSameRoot: both have a root
//!   (PathSkipRoot), the same but for its last backslash.
//! - PathBuildRoot of a drive outside 0-25: an empty string.
//!   PathRenameExtension puts the extension in as it is given (no dot
//!   added); PathAddExtension adds one (".exe" for NULL) only where there
//!   is none. PathIsDirectory: FILE_ATTRIBUTE_DIRECTORY (16) or 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

use super::{api, is_wide, read_text_at, release, scratch, scratch_wide, unit, write_text_at};

const MAX_PATH: usize = 260;
const BACKSLASH: u16 = b'\\' as u16;
const SPACE: u16 = b' ' as u16;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const INVALID: u32 = u32::MAX;

/// How an A function's argument passes to its W function.
#[derive(Clone, Copy, PartialEq)]
enum Arg {
    /// Not text.
    Value,
    /// A path read.
    In,
    /// A path changed in place.
    InOut,
    /// A buffer of MAX_PATH written.
    Out,
}

/// The A functions that are their W functions: the W one, each
/// argument's kind, and whether the value is a position in argument 0.
fn via_wide(name: &str) -> Option<(&'static str, &'static [Arg], bool)> {
    use Arg::*;
    Some(match name {
        "PathAddBackslashA" => ("PathAddBackslashW", &[InOut], true),
        "PathAppendA" => ("PathAppendW", &[InOut, In], false),
        "PathCombineA" => ("PathCombineW", &[Out, In, In], true),
        "PathFindExtensionA" => ("PathFindExtensionW", &[In], true),
        "PathFindFileNameA" => ("PathFindFileNameW", &[In], true),
        "PathRemoveBackslashA" => ("PathRemoveBackslashW", &[InOut], true),
        "PathRemoveExtensionA" => ("PathRemoveExtensionW", &[InOut], false),
        "PathRemoveFileSpecA" => ("PathRemoveFileSpecW", &[InOut], false),
        "PathStripPathA" => ("PathStripPathW", &[InOut], false),
        "PathStripToRootA" => ("PathStripToRootW", &[InOut], false),
        "PathQuoteSpacesA" => ("PathQuoteSpacesW", &[InOut], false),
        "PathUnquoteSpacesA" => ("PathUnquoteSpacesW", &[InOut], false),
        "PathCanonicalizeA" => ("PathCanonicalizeW", &[Out, In], false),
        "PathFileExistsA" => ("PathFileExistsW", &[In], false),
        "PathIsRelativeA" => ("PathIsRelativeW", &[In], false),
        "PathIsUNCA" => ("PathIsUNCW", &[In], false),
        "PathIsURLA" => ("PathIsURLW", &[In], false),
        "PathIsNetworkPathA" => ("PathIsNetworkPathW", &[In], false),
        "PathGetDriveNumberA" => ("PathGetDriveNumberW", &[In], false),
        "PathMatchSpecA" => ("PathMatchSpecW", &[In, In], false),
        _ => return None,
    })
}

pub fn arg_count(name: &str) -> Option<usize> {
    if let Some((_, kinds, _)) = via_wide(name) {
        return Some(kinds.len());
    }
    let base = name.strip_suffix('A').or_else(|| name.strip_suffix('W'))?;
    Some(match base {
        "PathIsDirectory" | "PathIsDirectoryEmpty" | "PathSkipRoot" | "PathGetArgs" | "PathRemoveArgs" | "PathRemoveBlanks"
        | "PathIsFileSpec" | "PathIsUNCServer" | "PathIsUNCServerShare" | "PathFindNextComponent" => 1,
        "PathRenameExtension" | "PathAddExtension" | "PathBuildRoot" | "PathIsPrefix" | "PathIsSameRoot" => 2,
        "PathCommonPrefix" => 3,
        _ => return None,
    })
}

/// An A function done by its W function on UTF-16 copies: a 64-bit
/// program's paths read and written at their whole addresses, and a
/// position in its path given back whole (#2080).
fn call_wide(ctx: &ApiContext, memory: &mut dyn GuestMemory, w: &str, kinds: &[Arg], position: bool, args: &[u32]) -> u32 {
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let mut wide_args = args[..kinds.len()].to_vec();
    let mut own: Vec<u64> = (0..kinds.len()).map(whole).collect();
    let mut copies = Vec::new();
    for (index, &kind) in kinds.iter().enumerate() {
        if kind == Arg::Value || whole(index) == 0 {
            continue;
        }
        let text = if kind == Arg::Out { Vec::new() } else { read_text_at(memory, whole(index), false) };
        let copy = scratch_wide(ctx, memory, &text, MAX_PATH * 4);
        wide_args[index] = copy;
        own[index] = u64::from(copy);
        copies.push((index, copy, text.len()));
    }
    // (The W function's call OTW's own, its copies its arguments.)
    let value = crate::win32::x64::as_call(ctx, &own, || api(ctx, memory, "SHLWAPI.dll", w, &wide_args));
    let mut result = value;
    for &(index, copy, length) in &copies {
        let kind = kinds[index];
        if kind == Arg::InOut || kind == Arg::Out {
            let text = unicode::read_wstr(memory, copy);
            write_text_at(memory, whole(index), &text, false, true);
        }
        if position && index == 0 {
            let room = (length.max(MAX_PATH * 4) as u32 + 1) * 2;
            if (copy..copy + room).contains(&value) {
                result = crate::win32::x64::give_back(ctx, whole(0) + u64::from((value - copy) / 2));
            }
        }
    }
    for (_, copy, _) in copies {
        release(ctx, copy);
    }
    result
}

/// Where PathSkipRoot's subpath starts, if the path has a root.
pub(super) fn skip_root(path: &[u16]) -> Option<usize> {
    let at = |i: usize| path.get(i).copied().unwrap_or(0);
    if at(0) == BACKSLASH && at(1) == BACKSLASH {
        let mut i = 2;
        for _ in 0..2 {
            while at(i) != 0 && at(i) != BACKSLASH {
                i += 1;
            }
            if at(i) == BACKSLASH {
                i += 1;
            }
        }
        return Some(i);
    }
    if at(0) == BACKSLASH {
        return Some(1);
    }
    if at(0) != 0 && at(1) == u16::from(b':') && at(2) == BACKSLASH {
        return Some(3);
    }
    None
}

/// Where the extension starts (the end where there is none), as
/// PathFindExtension finds it.
pub(super) fn extension(path: &[u16]) -> usize {
    let name = path.iter().rposition(|&u| u == BACKSLASH).map_or(0, |i| i + 1);
    path[name..].iter().rposition(|&u| u == u16::from(b'.')).map_or(path.len(), |i| i + name)
}

/// Where PathGetArgs finds the arguments.
fn args_start(path: &[u16]) -> usize {
    let mut quoted = false;
    for (i, &u) in path.iter().enumerate() {
        if u == u16::from(b'"') {
            quoted = !quoted;
        } else if u == SPACE && !quoted {
            return i + path[i..].iter().take_while(|&&c| c == SPACE).count();
        }
    }
    path.len()
}

fn fold(unit: u16) -> u16 {
    if (u16::from(b'A')..=u16::from(b'Z')).contains(&unit) {
        unit + 32
    } else {
        char::from_u32(u32::from(unit)).and_then(|c| c.to_lowercase().next()).filter(|l| (*l as u32) < 0x10000).map_or(unit, |l| l as u32 as u16)
    }
}

/// PathCommonPrefix's length for `a` and `b`.
pub(super) fn common_prefix(a: &[u16], b: &[u16]) -> usize {
    let at = |text: &[u16], i: usize| text.get(i).copied().unwrap_or(0);
    let mut length = 0;
    let mut i = 0;
    loop {
        let (x, y) = (at(a, i), at(b, i));
        if (x == 0 || x == BACKSLASH) && (y == 0 || y == BACKSLASH) {
            length = i;
            if x == 0 || y == 0 {
                break;
            }
        } else if fold(x) != fold(y) {
            break;
        }
        i += 1;
    }
    if length == 2 && at(a, 1) == u16::from(b':') {
        3
    } else {
        length
    }
}

/// The root PathIsSameRoot compares, without its last backslash.
fn root(path: &[u16]) -> Option<Vec<u16>> {
    let end = skip_root(path)?;
    let mut root: Vec<u16> = path[..end].iter().map(|&u| fold(u)).collect();
    if root.last() == Some(&BACKSLASH) {
        root.pop();
    }
    Some(root)
}

/// Whether `path` is a folder with nothing in it but "." and "..".
fn is_empty_directory(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u16]) -> bool {
    const K32: &str = "KERNEL32.dll";
    let copy = scratch_wide(ctx, memory, path, 0);
    let attributes = api(ctx, memory,K32, "GetFileAttributesW", &[copy]);
    release(ctx, copy);
    if attributes == INVALID || attributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return false;
    }
    let mut pattern = path.to_vec();
    if pattern.last() != Some(&BACKSLASH) {
        pattern.push(BACKSLASH);
    }
    pattern.push(u16::from(b'*'));
    let pattern = scratch_wide(ctx, memory, &pattern, 0);
    let data = scratch(ctx, memory, 600);
    let find = api(ctx, memory,K32, "FindFirstFileW", &[pattern, data]);
    let mut empty = true;
    if find != INVALID {
        loop {
            // cFileName, after the 44 bytes before it.
            let name = unicode::read_wstr(memory, data + 44);
            if name != [u16::from(b'.')] && name != [u16::from(b'.'), u16::from(b'.')] {
                empty = false;
                break;
            }
            if api(ctx, memory,K32, "FindNextFileW", &[find, data]) == 0 {
                break;
            }
        }
        api(ctx, memory,K32, "FindClose", &[find]);
    }
    release(ctx, pattern);
    release(ctx, data);
    empty
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    if let Some((w, kinds, position)) = via_wide(name) {
        return Some(call_wide(ctx, memory, w, kinds, position, args));
    }
    let wide = is_wide(name);
    let size = u64::from(unit(wide));
    let base = name.strip_suffix('A').or_else(|| name.strip_suffix('W'))?;
    // A 64-bit program's paths and buffers whole (they may be above
    // 4 GiB), and a pointer into its path given back whole (#2080).
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let give_back = |value: u64| crate::win32::x64::give_back(ctx, value);
    let path = if base == "PathBuildRoot" { Vec::new() } else { read_text_at(memory, whole(0), wide) };
    let at = |i: usize| path.get(i).copied().unwrap_or(0);
    Some(match base {
        "PathSkipRoot" => skip_root(&path).map_or(0, |i| give_back(whole(0) + i as u64 * size)),
        "PathFindNextComponent" => {
            if whole(0) == 0 || path.is_empty() {
                return Some(0);
            }
            let next = match path.iter().position(|&u| u == BACKSLASH) {
                Some(i) if at(i + 1) == BACKSLASH => i + 2,
                Some(i) => i + 1,
                None => path.len(),
            };
            give_back(whole(0) + next as u64 * size)
        }
        "PathIsFileSpec" => u32::from(!path.iter().any(|&u| u == BACKSLASH || u == u16::from(b':'))),
        "PathIsUNCServer" | "PathIsUNCServerShare" => {
            let unc = at(0) == BACKSLASH && at(1) == BACKSLASH;
            let more = path.iter().skip(2).filter(|&&u| u == BACKSLASH).count();
            u32::from(unc && more == usize::from(base == "PathIsUNCServerShare"))
        }
        "PathGetArgs" => give_back(whole(0) + args_start(&path) as u64 * size),
        "PathRemoveArgs" => {
            let start = args_start(&path);
            if start > 0 && path[start - 1] == SPACE {
                // Each space before the arguments a NUL ("a  b " is
                // "a\0\0b " after).
                let end = path[..start].iter().rposition(|&u| u != SPACE).map_or(0, |i| i + 1);
                for at in end..start {
                    write_text_at(memory, whole(0) + at as u64 * size, &[], wide, true);
                }
            }
            0
        }
        "PathRemoveBlanks" => {
            let lead = path.iter().take_while(|&&u| u == SPACE).count();
            let rest = &path[lead..];
            if lead > 0 {
                write_text_at(memory, whole(0), rest, wide, true);
            }
            let end = rest.iter().rposition(|&u| u != SPACE).map_or(0, |i| i + 1);
            if end < rest.len() {
                write_text_at(memory, whole(0) + end as u64 * size, &[], wide, true);
            }
            0
        }
        // (buffer, drive number)
        "PathBuildRoot" => {
            if args[1] < 26 {
                write_text_at(memory, whole(0), &[u16::from(b'A') + args[1] as u16, u16::from(b':'), BACKSLASH], wide, true);
            } else {
                write_text_at(memory, whole(0), &[], wide, true);
            }
            give_back(whole(0))
        }
        // (path, extension)
        "PathRenameExtension" | "PathAddExtension" => {
            let dot = extension(&path);
            let adding = base == "PathAddExtension";
            if adding && dot < path.len() {
                return Some(0);
            }
            let given = if whole(1) == 0 { ".exe".encode_utf16().collect() } else { read_text_at(memory, whole(1), wide) };
            let mut changed = path[..dot].to_vec();
            changed.extend(given);
            if changed.len() >= MAX_PATH {
                return Some(0);
            }
            write_text_at(memory, whole(0), &changed, wide, true);
            1
        }
        "PathIsDirectory" => {
            let copy = scratch_wide(ctx, memory, &path, 0);
            let attributes = api(ctx, memory,"KERNEL32.dll", "GetFileAttributesW", &[copy]);
            release(ctx, copy);
            if attributes != INVALID && attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                FILE_ATTRIBUTE_DIRECTORY
            } else {
                0
            }
        }
        "PathIsDirectoryEmpty" => u32::from(is_empty_directory(ctx, memory, &path)),
        // (first, second, buffer of MAX_PATH or NULL)
        "PathCommonPrefix" => {
            let other = read_text_at(memory, whole(1), wide);
            let length = common_prefix(&path, &other);
            if whole(2) != 0 {
                write_text_at(memory, whole(2), &path[..length.min(path.len())], wide, true);
            }
            length as u32
        }
        // (prefix, path)
        "PathIsPrefix" => {
            let other = read_text_at(memory, whole(1), wide);
            u32::from(common_prefix(&path, &other) == path.len())
        }
        "PathIsSameRoot" => {
            let other = read_text_at(memory, whole(1), wide);
            u32::from(matches!((root(&path), root(&other)), (Some(a), Some(b)) if a == b))
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "shlwapi_path_tests.rs"]
mod tests;
