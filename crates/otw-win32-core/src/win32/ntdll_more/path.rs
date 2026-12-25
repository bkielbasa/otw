//! DOS paths as the run-time library reads them, as Windows Server 2025
//! answered `conf2255 path` (Server 2022 differs in one thing: it takes a
//! DOS device name as a path's last part too, `C:\dir\con`):
//!
//! - RtlDetermineDosPathNameType_U: 1 `\\server`, 2 `X:\`, 3 `X:rel`,
//!   4 `\rooted`, 5 relative, 6 `\\.\x` or `\\?\x`, 7 `\\.` or `\\?`.
//! - RtlIsDosDeviceName_U: for a bare device name (NUL, CON, PRN, AUX,
//!   COM1-9, LPT1-9, CONIN$, CONOUT$; trailing spaces, dots or a colon
//!   do not count), also after a drive (`C:nul`), the name's offset in
//!   bytes in the high word and its length in bytes in the low; else 0.
//! - RtlGetFullPathName_U(path, bytes, buffer, &file part): the full path
//!   (slashes turned, `.` and `..` resolved, the last part's trailing dots
//!   and spaces dropped, a trailing separator kept; a device name becomes
//!   `\\.\name`), its length in bytes; with too little room the bytes
//!   needed with the terminator; 0 for an empty path. The file part is
//!   NULL when the path ends with a separator or is only a root.
//! - RtlDosPathNameToNtPathName_U(_WithStatus): the full path after
//!   `\??\` (`\??\UNC\` for `\\server`), what follows `\\?\` as it is, in
//!   a buffer of the heap's; an empty path is FALSE
//!   (STATUS_OBJECT_NAME_INVALID).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::unicode;

const SEP: u16 = b'\\' as u16;
const SLASH: u16 = b'/' as u16;
const COLON: u16 = b':' as u16;
const DOT: u16 = b'.' as u16;
const SPACE: u16 = b' ' as u16;
const QUESTION: u16 = b'?' as u16;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlDetermineDosPathNameType_U" | "RtlIsDosDeviceName_U" => 1,
        "RtlGetFullPathName_U" | "RtlDosPathNameToNtPathName_U" | "RtlDosPathNameToNtPathName_U_WithStatus" => 4,
        _ => return None,
    })
}

fn is_sep(unit: u16) -> bool {
    unit == SEP || unit == SLASH
}

fn is_letter(unit: u16) -> bool {
    u8::try_from(unit).is_ok_and(|b| b.is_ascii_alphabetic())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// RtlDetermineDosPathNameType_U's answer.
pub fn path_type(path: &[u16]) -> u32 {
    let at = |index: usize| path.get(index).copied().unwrap_or(0);
    if is_sep(at(0)) {
        if !is_sep(at(1)) {
            return 4;
        }
        if at(2) != DOT && at(2) != QUESTION {
            return 1;
        }
        if is_sep(at(3)) {
            return 6;
        }
        return if at(3) == 0 { 7 } else { 1 };
    }
    if at(0) != 0 && at(1) == COLON {
        return if is_sep(at(2)) { 2 } else { 3 };
    }
    5
}

/// RtlIsDosDeviceName_U's answer: the device name's offset and length in
/// characters.
pub fn dos_device(path: &[u16]) -> Option<(usize, usize)> {
    let offset = if path.len() >= 2 && is_letter(path[0]) && path[1] == COLON { 2 } else { 0 };
    let name = &path[offset..];
    if name.iter().any(|&unit| is_sep(unit)) {
        return None;
    }
    let mut end = name.len();
    while end > 0 && (name[end - 1] == SPACE || name[end - 1] == DOT) {
        end -= 1;
    }
    if end > 0 && name[end - 1] == COLON {
        end -= 1;
    }
    let text: String = name[..end].iter().map(|&unit| char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}').to_ascii_lowercase()).collect();
    let numbered = |prefix: &str| {
        text.strip_prefix(prefix).is_some_and(|rest| {
            let mut chars = rest.chars();
            matches!((chars.next(), chars.next()), (Some('1'..='9' | '\u{B9}' | '\u{B2}' | '\u{B3}'), None))
        })
    };
    let device = matches!(text.as_str(), "nul" | "con" | "prn" | "aux" | "conin$" | "conout$") || numbered("com") || numbered("lpt");
    device.then_some((offset, end))
}

/// The full path of `path` in the directory `cwd` (`X:\...`, no trailing
/// separator unless a root), and where its file part starts.
pub fn full_path(path: &[u16], cwd: &[u16]) -> Option<(Vec<u16>, Option<usize>)> {
    if path.is_empty() {
        return None;
    }
    if let Some((offset, length)) = dos_device(path) {
        let mut out = wide("\\\\.\\");
        out.extend_from_slice(&path[offset..offset + length]);
        return Some((out, None));
    }
    let turned: Vec<u16> = path.iter().map(|&unit| if unit == SLASH { SEP } else { unit }).collect();
    let drive_root = |letter: u16| vec![letter, COLON, SEP];
    let cwd_root: Vec<u16> = cwd.iter().take(3).copied().collect();
    let cwd_parts: Vec<Vec<u16>> = cwd.get(3..).unwrap_or(&[]).split(|&unit| unit == SEP).filter(|part| !part.is_empty()).map(<[u16]>::to_vec).collect();
    // The root (kept as it is), the parts under it the path starts from,
    // and the rest of the path. `shares`: a UNC path's server and share
    // belong to its root.
    let (root, mut parts, rest, shares): (Vec<u16>, Vec<Vec<u16>>, &[u16], usize) = match path_type(&turned) {
        1 => (turned[..2].to_vec(), Vec::new(), &turned[2..], 2),
        2 => (drive_root(turned[0]), Vec::new(), &turned[3..], 0),
        3 => {
            let same = cwd.first().is_some_and(|&letter| char::from_u32(u32::from(letter)).map(|c| c.to_ascii_lowercase()) == char::from_u32(u32::from(turned[0])).map(|c| c.to_ascii_lowercase()));
            if same { (cwd_root, cwd_parts, &turned[2..], 0) } else { (drive_root(turned[0]), Vec::new(), &turned[2..], 0) }
        }
        4 => (cwd_root, Vec::new(), &turned[1..], 0),
        6 => (turned[..4].to_vec(), Vec::new(), &turned[4..], 0),
        7 => return Some((turned, None)),
        _ => (cwd_root, cwd_parts, &turned[..], 0),
    };
    let trailing = rest.last() == Some(&SEP);
    let given: Vec<&[u16]> = rest.split(|&unit| unit == SEP).filter(|part| !part.is_empty()).collect();
    for (index, part) in given.iter().enumerate() {
        if *part == [DOT] {
            continue;
        }
        if *part == [DOT, DOT] {
            if parts.len() > shares {
                parts.pop();
            }
            continue;
        }
        let mut part = part.to_vec();
        // (The last part's trailing dots and spaces go, unless it is dots only.)
        if index + 1 == given.len() && !trailing && part.iter().any(|&unit| unit != DOT) {
            while matches!(part.last(), Some(&SPACE) | Some(&DOT)) {
                part.pop();
            }
        }
        if !part.is_empty() {
            parts.push(part);
        }
    }
    let mut out = root;
    let mut file = None;
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push(SEP);
        }
        if index + 1 == parts.len() && index >= shares {
            file = Some(out.len());
        }
        out.extend_from_slice(part);
    }
    if trailing && !parts.is_empty() {
        out.push(SEP);
        file = None;
    }
    Some((out, file))
}

/// The NT path of a DOS path, and where its file part starts.
pub fn nt_path(path: &[u16], cwd: &[u16]) -> Option<(Vec<u16>, Option<usize>)> {
    let prefix = wide("\\??\\");
    if path.starts_with(&prefix) {
        let file = path.iter().rposition(|&unit| unit == SEP).map(|at| at + 1).filter(|&at| at < path.len() && at > 4);
        return Some((path.to_vec(), file));
    }
    if path.len() >= 4 && is_sep(path[0]) && is_sep(path[1]) && path[2] == QUESTION && is_sep(path[3]) {
        // (After `\\?\` the path is taken as it is.)
        let mut out = prefix;
        out.extend_from_slice(&path[4..]);
        let file = out.iter().rposition(|&unit| unit == SEP).map(|at| at + 1).filter(|&at| at < out.len() && at > 4);
        return Some((out, file));
    }
    let (full, file) = full_path(path, cwd)?;
    let (skip, lead) = match path_type(&full) {
        1 => (2, "\\??\\UNC\\"),
        6 => (4, "\\??\\"),
        _ => (0, "\\??\\"),
    };
    let mut out = wide(lead);
    let shift = out.len() - skip;
    out.extend_from_slice(&full[skip..]);
    Some((out, file.map(|at| at + shift)))
}

/// The DOS path of an NT path (`\??\C:\x`, `\??\UNC\server\share`).
pub fn dos_of_nt(path: &[u16]) -> Vec<u16> {
    let text = String::from_utf16_lossy(path);
    let dos = match text.strip_prefix("\\??\\").or_else(|| text.strip_prefix("\\DosDevices\\")) {
        Some(rest) => match rest.strip_prefix("UNC\\") {
            Some(share) => format!("\\\\{share}"),
            None => rest.to_string(),
        },
        None => text,
    };
    wide(&dos)
}

/// The process's current directory.
fn current_directory(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Vec<u16> {
    let scratch = alloc(ctx, 2 * 520);
    win32(ctx, memory, "KERNEL32.dll", "GetCurrentDirectoryW", &[519, u64::from(scratch)]);
    let mut cwd = unicode::read_wstr(memory, scratch);
    free(ctx, scratch);
    if cwd.len() > 3 && cwd.last() == Some(&SEP) {
        cwd.pop();
    }
    if cwd.len() < 3 {
        cwd = wide("C:\\");
    }
    cwd
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| super::arg(a, i);
    let path = if arg(0) == 0 { Vec::new() } else { unicode::read_wstr_at(memory, arg(0)) };
    Some(match name {
        "RtlDetermineDosPathNameType_U" => u64::from(path_type(&path)),
        "RtlIsDosDeviceName_U" => dos_device(&path).map_or(0, |(offset, length)| (offset as u64 * 2) << 16 | length as u64 * 2),
        // (path, the buffer's bytes, buffer, &file part)
        "RtlGetFullPathName_U" => {
            let cwd = current_directory(ctx, memory);
            let Some((full, file)) = full_path(&path, &cwd) else {
                if arg(3) != 0 {
                    let _ = memory.write_ptr_at(arg(3), 0);
                }
                return Some(0);
            };
            let bytes = full.len() as u64 * 2;
            let room = arg(1) & 0xFFFF_FFFF;
            if bytes + 2 > room {
                // (The buffer is cleared, as Windows leaves it.)
                if arg(2) != 0 {
                    let _ = memory.fill_bytes_at(arg(2), 0, room.min(0x1_0000) as usize);
                }
                return Some(bytes + 2);
            }
            let mut out = wide_bytes(&full);
            out.extend_from_slice(&[0, 0]);
            let _ = memory.write_bytes_at(arg(2), &out);
            if arg(3) != 0 {
                let _ = memory.write_ptr_at(arg(3), file.map_or(0, |at| arg(2) + 2 * at as u64));
            }
            bytes
        }
        // (path, &NT name, &file part, relative name)
        "RtlDosPathNameToNtPathName_U" | "RtlDosPathNameToNtPathName_U_WithStatus" => {
            let with_status = name.ends_with("WithStatus");
            let cwd = current_directory(ctx, memory);
            let made = nt_path(&path, &cwd).filter(|(text, _)| text.len() * 2 + 2 <= 0xFFFF);
            let Some((text, file)) = made else { return Some(if with_status { u64::from(STATUS_OBJECT_NAME_INVALID) } else { 0 }) };
            let buffer = alloc_wide(ctx, memory, &text);
            if buffer == 0 {
                return Some(if with_status { u64::from(STATUS_NO_MEMORY) } else { 0 });
            }
            set_counted(memory, arg(1), (text.len() * 2) as u16, (text.len() * 2 + 2) as u16, u64::from(buffer));
            if arg(2) != 0 {
                let _ = memory.write_ptr_at(arg(2), file.map_or(0, |at| u64::from(buffer) + 2 * at as u64));
            }
            // (No relative name: the whole path is in the NT name.)
            if arg(3) != 0 {
                let ptr = u64::from(memory.ptr_size());
                let _ = memory.fill_bytes_at(arg(3), 0, (3 * ptr) as usize);
            }
            if with_status { u64::from(STATUS_SUCCESS) } else { 1 }
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;
