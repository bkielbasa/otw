//! `_makepath`, `_wmakepath`, `_memicmp`, `_getmbcp` and
//! `_get_heap_handle` (#2229), MSVCRT's and the UCRT's alike, as Windows
//! answered `conf2229.c` (testdata/conf2229-windows-x64.txt and -x86):
//!
//! - `_makepath(path, drive, dir, name, ext)`: a drive is its first
//!   character and ':' ("c" and "c:" give "c:", "cd" "c:"); a folder gets
//!   a '\' unless it ends in '\' or '/'; an extension a '.' unless it
//!   starts with one; NULL and empty parts are left out. `_makepath_s`
//!   composes the same (Microsoft's documentation: the colon is inserted
//!   when the drive lacks it).
//! - `_memicmp(a, b, count)`: the first `count` bytes, A-Z as a-z (no
//!   other letters folded), NULs compared as any byte; a 64-bit program's
//!   answer is the difference of the first pair that differs (-32 for
//!   '[' and '{'), a 32-bit one's -1, 0 or 1. Count 0: 0. A NULL with a
//!   count: EINVAL and _NLSCMPERROR (documented).
//! - `_getmbcp`: 0, no multibyte code page set.
//! - `_get_heap_handle`: the process's heap (the UCRT's answer; MSVCRT
//!   keeps a heap of its own there, which OTW does not).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::strings::units_at;
use super::*;

/// `_memicmp`'s answer for a NULL argument.
const NLSCMPERROR: u64 = 0x7FFF_FFFF;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_getmbcp" | "_get_heap_handle" => 0,
        "_memicmp" => 3,
        "_makepath" | "_wmakepath" => 5,
        _ => return None,
    })
}

/// `_makepath_s(path, size, drive, dir, name, ext)` and `_wmakepath_s`: a
/// path that does not fit is ERANGE, the text emptied and what fitted left
/// behind its first character; MSVCRT and NTDLL leave the last place as it
/// was (#2489).
pub(super) fn secure(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64], wide: bool) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let mut part = |i: usize| if arg(i) == 0 { Vec::new() } else { units_at(memory, arg(i), wide) };
    let text = compose([&part(2), &part(3), &part(4), &part(5)]);
    let (path, size) = (arg(0), arg(1));
    let answer = if invalid::is_msvcrt(ctx, memory) && path != 0 && size != 0 && text.len() as u64 >= size {
        write_units(memory, path, &text[..size as usize - 1], wide, false);
        write_units(memory, path, &[], wide, true);
        ERANGE
    } else {
        secure_copy(memory, path, size, &text, wide, false)
    };
    invalid::copied(ctx, memory, answer)
}

/// A path composed of its parts as `_makepath` composes it.
pub(super) fn compose(parts: [&[u16]; 4]) -> Vec<u16> {
    let [drive, dir, name, ext] = parts;
    let mut text = Vec::new();
    if let Some(&letter) = drive.first() {
        text.extend_from_slice(&[letter, u16::from(b':')]);
    }
    if !dir.is_empty() {
        text.extend_from_slice(dir);
        if !matches!(dir.last(), Some(&0x5C) | Some(&0x2F)) {
            text.push(u16::from(b'\\'));
        }
    }
    text.extend_from_slice(name);
    if !ext.is_empty() {
        if ext[0] != u16::from(b'.') {
            text.push(u16::from(b'.'));
        }
        text.extend_from_slice(ext);
    }
    text
}

/// `_memicmp` of `a` and `b`: the difference at the first pair of bytes
/// that differ after A-Z are made lower case (`sign_only`: -1 or 1).
pub(super) fn memicmp(a: &[u8], b: &[u8], sign_only: bool) -> i32 {
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (i32::from(x.to_ascii_lowercase()), i32::from(y.to_ascii_lowercase()));
        if x != y {
            return if sign_only { (x - y).signum() } else { x - y };
        }
    }
    0
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "_makepath" | "_wmakepath" => {
            let wide = name == "_wmakepath";
            let parts: Vec<Vec<u16>> = (1..5).map(|i| if arg(i) == 0 { Vec::new() } else { units_at(memory, arg(i), wide) }).collect();
            let text = compose([&parts[0], &parts[1], &parts[2], &parts[3]]);
            if arg(0) != 0 {
                format::write_units(memory, arg(0), &text, wide, true);
            }
            0
        }
        "_memicmp" => {
            let length = arg(2) as usize;
            if length == 0 {
                0
            } else if arg(0) == 0 || arg(1) == 0 {
                set_errno(ctx, memory, EINVAL);
                NLSCMPERROR
            } else {
                let x = memory.read_bytes_at(arg(0), length).unwrap_or_default();
                let y = memory.read_bytes_at(arg(1), length).unwrap_or_default();
                memicmp(&x, &y, memory.ptr_size() == 4) as i64 as u64
            }
        }
        // (The page `_setmbcp` set, `mbcs`, #2256: none at first.)
        "_getmbcp" => u64::from(mbcs::current(ctx)),
        "_get_heap_handle" => {
            let import = crate::kernel::pe::ImportName::ByName("GetProcessHeap".into());
            crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &import, &[], 0).map_or(0, |o| u64::from(o.value))
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}

#[cfg(test)]
#[path = "makepath_tests.rs"]
mod tests;
