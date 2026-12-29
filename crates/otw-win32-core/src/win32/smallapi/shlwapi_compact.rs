//! SHLWAPI's PathCompactPath and PathCompactPathEx (#2540): a path made to
//! fit a width in a DC, or a number of characters, by "..." in the place
//! of the folders before its file name. As Windows answered `heidi2804.c`
//! (testdata/heidi2804-compact-windows.txt):
//!
//! - the file name is what follows the last "\" or "/", one at the path's
//!   end not counted ("two\" of "C:\one\two\"); a path of one part
//!   ("C:\", "file.txt") is a name with no folders;
//! - where "...\" and the name fit, as much of the folders as fits goes
//!   before them ("C:\o...\file.txt"); where they do not, the name is cut
//!   ("...\fi...");
//! - PathCompactPath writes "\" for the "/" too, and with room for not
//!   even "...\..." the whole name between them ("...\file.txt...");
//!   PathCompactPathEx writes the path's own and cuts "...\..." to the
//!   room. PathCompactPath always answers 1, with no path too; a width
//!   below 0 leaves the path alone; no DC is a memory DC's font;
//! - PathCompactPathEx keeps a path only where one character more than
//!   the path and its NUL has room.
//!
//! WinMerge puts the names of the two files it compares in their bars with
//! PathCompactPathW, and ended there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

use super::{api, is_wide, read_text_at, release, scratch, scratch_wide, write_text_at};

const GDI32: &str = "GDI32.dll";
const BACKSLASH: u16 = b'\\' as u16;
const SLASH: u16 = b'/' as u16;
const DOTS: [u16; 3] = [b'.' as u16; 3];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PathCompactPathA" | "PathCompactPathW" => 3,
        "PathCompactPathExA" | "PathCompactPathExW" => 4,
        _ => return None,
    })
}

/// Where the file name of `path` starts; 0: it has no folders.
fn name_start(path: &[u16]) -> usize {
    let end = path.len().saturating_sub(1);
    path[..end].iter().rposition(|&u| u == BACKSLASH || u == SLASH).map_or(0, |i| i + 1)
}

/// The most of `0..=most` that `fits`, which does for all below it.
fn longest(most: usize, mut fits: impl FnMut(usize) -> bool) -> Option<usize> {
    if !fits(0) {
        return None;
    }
    let (mut low, mut high) = (0, most);
    while low < high {
        let middle = (low + high).div_ceil(2);
        if fits(middle) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    Some(low)
}

/// `path`, too long as it is, made to fit, `separator` before its name;
/// None: there is no room for even the dots.
fn compact(path: &[u16], separator: u16, mut fits: impl FnMut(&[u16]) -> bool) -> Option<Vec<u16>> {
    let start = name_start(path);
    let name = &path[start..];
    // "...\", before a name with folders.
    let lead: Vec<u16> = if start == 0 { Vec::new() } else { DOTS.into_iter().chain(Some(separator)).collect() };
    if start > 0 {
        let folders = &path[..start - 1];
        let shape = |head: usize| [&folders[..head], &lead, name].concat();
        if let Some(head) = longest(folders.len(), |head| fits(&shape(head))) {
            return Some(shape(head));
        }
    }
    let shape = |kept: usize| [&lead[..], &name[..kept], &DOTS].concat();
    longest(name.len(), |kept| fits(&shape(kept))).map(shape)
}

/// PathCompactPath's text for `path` in `room` pixels of `width`.
fn in_pixels(path: &[u16], room: i32, mut width: impl FnMut(&[u16]) -> i32) -> Option<Vec<u16>> {
    if path.is_empty() || room < 0 || width(path) <= room {
        return None;
    }
    Some(compact(path, BACKSLASH, |text| width(text) <= room).unwrap_or_else(|| {
        let start = name_start(path);
        let lead: &[u16] = if start == 0 { &[] } else { &[DOTS[0], DOTS[1], DOTS[2], BACKSLASH] };
        [lead, &path[start..], &DOTS].concat()
    }))
}

/// PathCompactPathEx's text for `path` in a buffer of `count` characters.
fn in_characters(path: &[u16], count: usize) -> Vec<u16> {
    let room = count.saturating_sub(1);
    if path.len() < room {
        return path.to_vec();
    }
    let start = name_start(path);
    let separator = if start == 0 { BACKSLASH } else { path[start - 1] };
    compact(path, separator, |text| text.len() <= room).unwrap_or_else(|| {
        let all = if start == 0 { DOTS.to_vec() } else { [&DOTS[..], &[separator], &DOTS].concat() };
        all[..room.min(all.len())].to_vec()
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let wide = is_wide(name);
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    if name.starts_with("PathCompactPathEx") {
        // (out, path, characters with the NUL, 0)
        let (out, path) = (whole(0), whole(1));
        if out == 0 || path == 0 || args[2] == 0 {
            return Some(0);
        }
        let path = read_text_at(memory, path, wide);
        write_text_at(memory, out, &in_characters(&path, args[2] as usize), wide, true);
        return Some(1);
    }
    // (dc or NULL, path, pixels)
    let at = whole(1);
    if at == 0 {
        return Some(1);
    }
    let path = read_text_at(memory, at, wide);
    let own_dc = if args[0] == 0 { api(ctx, memory, GDI32, "CreateCompatibleDC", &[0]) } else { 0 };
    let hdc = args[0] | own_dc;
    let text = scratch_wide(ctx, memory, &[], path.len() + 8);
    let size = scratch(ctx, memory, 8);
    let shown = in_pixels(&path, args[2] as i32, |units| {
        unicode::write_wide(memory, text, units, true);
        api(ctx, memory, GDI32, "GetTextExtentPoint32W", &[hdc, text, units.len() as u32, size]);
        memory.read_u32(size).unwrap_or(0) as i32
    });
    release(ctx, text);
    release(ctx, size);
    if own_dc != 0 {
        api(ctx, memory, GDI32, "DeleteDC", &[own_dc]);
    }
    if let Some(shown) = shown {
        write_text_at(memory, at, &shown, wide, true);
    }
    Some(1)
}

#[cfg(test)]
#[path = "shlwapi_compact_tests.rs"]
mod tests;
