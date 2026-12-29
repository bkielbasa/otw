//! SearchPathW and SearchPathA (#2538): one search for both. Measured
//! (`search2538.c`, testdata/search2538-windows.txt), the same in 32-bit
//! and 64-bit programs:
//!
//! - Without lpPath: the program's folder, the current one, System32,
//!   SYSTEM, the Windows folder, `PATH`'s. In the safe search mode
//!   (SetSearchPathMode) the current folder is after the Windows folder;
//!   with no mode set it is where the documentation has it for the unsafe
//!   one. SetDllDirectory changes nothing.
//! - lpPath and `PATH` are taken as they are, parted by `;`: a blank or a
//!   quote is part of a folder's name. An empty part is the current folder,
//!   but there is none after a `;` at the end, and none in an empty text.
//! - Blanks at the end of the name are none of it. A name with a drive, a
//!   `\` at its start or `.\` or `..\` there is not searched for: it is that
//!   path, or that path with the extension put after it, whether it has one
//!   or not. Any other, `sub\file` too, is looked for in every folder, with
//!   the extension only when the name's last part has no dot, and then never
//!   without it.
//! - A folder is found as a file is. One whose attributes may not be read
//!   is passed over by the search and is there when it is named by its
//!   path. The answer is the full path, spelled
//!   as the caller and the folders spell it, not as the drive does.
//! - Whatever is not found is ERROR_FILE_NOT_FOUND; no name, or one of
//!   blanks, ERROR_INVALID_PARAMETER; success leaves the last error alone.
//! - The A function writes only when all of it fits. The W one sets
//!   *lpFilePart to NULL then, and empties the buffer when it is too small
//!   or when a search without lpPath found nothing. *lpFilePart of a path
//!   that ends in `\` is the buffer's start.
//!
//! - Without lpPath a file of a side-by-side assembly is that one, there or
//!   not (`sxs`, #2653).
//!
//! Not as Windows: common controls version 6 is found in System32, OTW
//! having no WinSxS folder.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{crt, unicode, ApiContext, GuestMemory, GuestMemoryAt};

use super::{is_wide, kernel32_state, set_error, shell_more, whole_all};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_PARAMETER: u32 = 87;

pub fn arg_count(name: &str) -> Option<usize> {
    matches!(name, "SearchPathA" | "SearchPathW").then_some(6)
}

fn is_slash(byte: u8) -> bool {
    byte == b'\\' || byte == b'/'
}

/// Whether `name` says itself where it is, so that it is not searched for.
fn is_placed(name: &[u8]) -> bool {
    let after_dots = name.strip_prefix(b"..").or_else(|| name.strip_prefix(b"."));
    name.get(1) == Some(&b':') || name.first().is_some_and(|&b| is_slash(b)) || after_dots.is_some_and(|rest| rest.first().is_some_and(|&b| is_slash(b)))
}

fn without_blanks(name: &[u8]) -> &[u8] {
    &name[..name.iter().rposition(|&b| b != b' ').map_or(0, |last| last + 1)]
}

/// The folders of a search path; an empty one is the current folder.
fn parts(path: &[u8]) -> Vec<Vec<u8>> {
    let mut parts: Vec<Vec<u8>> = path.split(|&b| b == b';').map(<[u8]>::to_vec).collect();
    if parts.last().is_some_and(Vec::is_empty) {
        parts.pop();
    }
    parts
}

/// The folders searched without lpPath. (A Windows 95 program's system
/// folder is SYSTEM, and it knows no other.)
fn default_folders(ctx: &ApiContext) -> Vec<Vec<u8>> {
    let safe = kernel32_state::safe_search(ctx);
    let (program, windows_95) = {
        let shared = ctx.shared.borrow();
        let program = shared.program_path.iter().rposition(|&b| b == b'\\').map(|end| shared.program_path[..=end].to_vec());
        (program, !shared.x64 && !shared.needs_nt)
    };
    let mut folders: Vec<Vec<u8>> = program.into_iter().collect();
    if !safe {
        folders.push(Vec::new());
    }
    if !windows_95 {
        folders.push(b"C:\\WINDOWS\\SYSTEM32".to_vec());
    }
    folders.extend([b"C:\\WINDOWS\\SYSTEM".to_vec(), b"C:\\WINDOWS".to_vec()]);
    if safe {
        folders.push(Vec::new());
    }
    folders.extend(parts(crate::win32::env::get(ctx, "PATH").unwrap_or_default().as_bytes()));
    folders
}

/// `path` in full when there is a file or folder of that name, as the
/// process's file system redirector shows it; one whose attributes the
/// process may not read when `denied`.
fn there(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[u8], denied: bool) -> Option<Vec<u8>> {
    let mut full = crt::full_path_name_for(ctx, path);
    // (Dots and blanks at the end of a name are none of it; OTW's
    // GetFullPathName leaves them, #2539.)
    if !full.starts_with(b"\\\\?\\") && !full.starts_with(b"\\\\.\\") {
        while full.last().is_some_and(|&b| b == b'.' || b == b' ') {
            full.pop();
        }
    }
    match shell_more::attributes(ctx, memory, &crt::path_wide(&full)) {
        Ok(_) => Some(full),
        Err(ERROR_ACCESS_DENIED) if denied => Some(full),
        Err(_) => None,
    }
}

/// The full path of `name` (UTF-8, as OTW's paths are) as SearchPath finds
/// it in the folders of `path`, or in those searched without one. The last
/// error is left alone.
pub(super) fn find(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: Option<&[u8]>, name: &[u8], extension: &[u8]) -> Option<Vec<u8>> {
    let name = without_blanks(name);
    if name.is_empty() {
        return None;
    }
    let error = ctx.shared.borrow().last_error;
    let extended = [name, extension].concat();
    let found = if is_placed(name) {
        there(ctx, memory, name, true).or_else(|| if extension.is_empty() { None } else { there(ctx, memory, &extended, true) })
    } else {
        let last = name.rsplit(|&b| is_slash(b)).next().unwrap_or(name);
        let name = if last.contains(&b'.') { name } else { &extended };
        let private = || crate::win32::sxs::file(ctx, memory.current_thread(), &String::from_utf8_lossy(name)).map(String::into_bytes);
        path.is_none().then(private).flatten().or_else(|| {
            let folders = path.map_or_else(|| default_folders(ctx), parts);
            folders.iter().find_map(|folder| {
                let folder = if folder.is_empty() { b".".as_slice() } else { folder };
                there(ctx, memory, &[folder, b"\\", name].concat(), false)
            })
        })
    };
    ctx.shared.borrow_mut().last_error = error;
    found
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let wide = is_wide(name);
    // (path, name, extension, size in characters, buffer, &part)
    let whole = whole_all(ctx, args);
    let (size, buffer, part_at) = (args[3] as usize, whole[4], whole[5]);
    let mut texts = [None, None, None];
    for (text, &at) in texts.iter_mut().zip(&whole) {
        if at != 0 {
            *text = Some(if wide { crt::wide_path(&unicode::read_wstr_at(memory, at)) } else { crt::read_path_at(ctx, memory, at) });
        }
    }
    let [path, file, extension] = texts;
    if wide && part_at != 0 {
        let _ = memory.write_ptr_at(part_at, 0);
    }
    let empty = |memory: &mut dyn GuestMemory| {
        if wide && buffer != 0 && size != 0 {
            unicode::write_wide_at(memory, buffer, &[], true);
        }
    };
    let file = file.unwrap_or_default();
    if without_blanks(&file).is_empty() {
        set_error(ctx, ERROR_INVALID_PARAMETER);
        return Some(0);
    }
    let Some(found) = find(ctx, memory, path.as_deref(), &file, &extension.unwrap_or_default()) else {
        if path.is_none() && !is_placed(&file) {
            empty(memory);
        }
        set_error(ctx, ERROR_FILE_NOT_FOUND);
        return Some(0);
    };
    // The text in the caller's characters.
    let (units, bytes) = if wide { (crt::path_wide(&found), Vec::new()) } else { (Vec::new(), crt::path_out(ctx, memory, &found)) };
    let length = units.len() + bytes.len();
    if buffer == 0 || size <= length {
        empty(memory);
        return Some(length as u32 + 1);
    }
    let last = if wide {
        unicode::write_wide_at(memory, buffer, &units, true);
        units.iter().rposition(|&u| u == u16::from(b'\\'))
    } else {
        let _ = memory.write_bytes_at(buffer, &[bytes.as_slice(), &[0]].concat());
        bytes.iter().rposition(|&b| b == b'\\')
    };
    if part_at != 0 {
        let part = last.map_or(0, |at| at + 1);
        let part = if part == length { 0 } else { part };
        let _ = memory.write_ptr_at(part_at, buffer + (part * if wide { 2 } else { 1 }) as u64);
    }
    Some(length as u32)
}

#[cfg(test)]
#[path = "kernel32_search_tests.rs"]
mod tests;
