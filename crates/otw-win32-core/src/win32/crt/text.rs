//! The narrow string functions of 32-bit MSVCRT, MSVCRT20 and CRTDLL,
//! for strings of any length (#2963).
//!
//! They used to read 4096 bytes of a string and take that for the whole of
//! it: `strlen` of GNU ld's built-in linker script, longer than that, was
//! 4096, and ld copied and parsed a script cut in the middle ("built in
//! linker script:0: syntax error"). Each reads a string no further than
//! its answer needs (`scan_units`): programs go through long texts with
//! one short `strchr`, `strncmp` or `strtok` after another.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{cstr_cmp, GuestMemory};

/// The first unit of the NUL-terminated string at `va` (`wide`: UTF-16)
/// that `stop` holds for, looked for in at most `limit` units: its index
/// and the unit, or the string's length (the limit, or where its memory
/// ends) and None. `stop` sees each unit before it in order. The string
/// is read in a short piece, then a page at a time, and no further than
/// the scan goes: GIMP 3's strspn calls over long texts read the whole
/// text each time, 51 µs a call, seven seconds of its start (#2196).
pub fn scan_units(memory: &mut dyn GuestMemory, va: u64, wide: bool, limit: usize, mut stop: impl FnMut(u16) -> bool) -> (usize, Option<u16>) {
    let unit = if wide { 2 } else { 1 };
    let mut index = 0usize;
    if va == 0 {
        return (0, None);
    }
    let mut piece = 256usize;
    // (As far as `units_until_nul` reads at most.)
    while index < limit && index * unit < 1 << 26 {
        let at = va.wrapping_add((index * unit) as u64);
        let length = piece.min((0x1000 - (at & 0xFFF)) as usize);
        let length = if length < unit { unit } else { length - length % unit };
        // A mapping smaller than a page: shorter reads.
        let Some(chunk) = [length, 64.min(length), unit].into_iter().find_map(|n| memory.read_bytes_at(at, n)) else {
            break;
        };
        for bytes in chunk.chunks_exact(unit) {
            let u = if wide { u16::from_le_bytes([bytes[0], bytes[1]]) } else { u16::from(bytes[0]) };
            if index >= limit || u == 0 {
                return (index, None);
            }
            if stop(u) {
                return (index, Some(u));
            }
            index += 1;
        }
        if chunk.len() < unit {
            break;
        }
        piece = 0x1000;
    }
    (index, None)
}

/// The length of the string at `va`.
fn length(memory: &mut dyn GuestMemory, va: u64) -> usize {
    scan_units(memory, va, false, usize::MAX, |_| false).0
}

/// The string at `va`, of which at most `most` bytes.
pub(super) fn counted(memory: &mut dyn GuestMemory, va: u64, most: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    scan_units(memory, va, false, most, |unit| {
        bytes.push(unit as u8);
        false
    });
    bytes
}

/// The string at `va` whole.
pub(crate) fn whole(memory: &mut dyn GuestMemory, va: u64) -> Vec<u8> {
    counted(memory, va, usize::MAX)
}

/// The order of the strings at `a` and `b`, -1, 0 or 1, in at most `most`
/// bytes of each and no further than they are alike.
pub(crate) fn compare(memory: &mut dyn GuestMemory, a: u64, b: u64, most: usize, fold: bool) -> i32 {
    let (mut at, mut piece) = (0usize, 64usize);
    while at < most {
        let room = piece.min(most - at);
        // (NULL is the empty string, at every offset.)
        let mut read = |va: u64| {
            let mut bytes = if va == 0 { Vec::new() } else { counted(memory, va.wrapping_add(at as u64), room) };
            if fold {
                bytes.make_ascii_lowercase();
            }
            bytes
        };
        let (x, y) = (read(a), read(b));
        let order = cstr_cmp(&x, &y).signum();
        if order != 0 || x.len() < room {
            return order;
        }
        at += room;
        piece = 0x1000;
    }
    0
}

/// `strtok` from `start` on: the token's address, or 0; the place the next
/// call goes on from is kept at `place`. (It stays at the text's end once
/// that is used up: a 32-bit MSVCRT's `_mbstok` goes on from the same
/// place, #2425.)
pub(crate) fn token(memory: &mut dyn GuestMemory, start: u64, delimiters: u64, place: u32) -> u64 {
    let delimiters = whole(memory, delimiters);
    let among = |unit: u16| delimiters.contains(&(unit as u8));
    let (skipped, first) = scan_units(memory, start, false, usize::MAX, |unit| !among(unit));
    let begin = start + skipped as u64;
    if first.is_none() {
        let _ = memory.write_u32(place, begin as u32);
        return 0;
    }
    let (length, delimiter) = scan_units(memory, begin, false, usize::MAX, among);
    let mut next = begin + length as u64;
    if delimiter.is_some() {
        let _ = memory.write_bytes_at(next, &[0]);
        next += 1;
    }
    let _ = memory.write_u32(place, next as u32);
    begin
}

/// Moves `length` bytes a piece at a time, from the end that leaves what is
/// still to be read alone where the two overlap (MSVCRT's `memcpy` is its
/// `memmove`): no buffer is as big as a block of a program's.
pub(crate) fn move_bytes(memory: &mut dyn GuestMemory, to: u64, from: u64, length: u64) {
    const PIECE: u64 = 1 << 20;
    let mut done = 0;
    while done < length {
        let piece = PIECE.min(length - done);
        let at = if to <= from { done } else { length - done - piece };
        let Some(bytes) = memory.read_bytes_at(from.wrapping_add(at), piece as usize) else {
            return;
        };
        if memory.write_bytes_at(to.wrapping_add(at), &bytes).is_none() {
            return;
        }
        done += piece;
    }
}

/// `memcmp`: the first two bytes that differ, one less the other. Where
/// one of the blocks cannot be read, nothing differs any more.
fn compare_bytes(memory: &mut dyn GuestMemory, a: u64, b: u64, length: u64) -> i32 {
    let (mut at, mut piece) = (0u64, 256u64);
    while at < length {
        let room = piece.min(length - at);
        let (Some(x), Some(y)) = (memory.read_bytes_at(a.wrapping_add(at), room as usize), memory.read_bytes_at(b.wrapping_add(at), room as usize)) else {
            return 0;
        };
        if let Some((x, y)) = x.iter().zip(&y).find(|(x, y)| x != y) {
            return i32::from(*x) - i32::from(*y);
        }
        at += room;
        piece = 1 << 16;
    }
    0
}

/// `memchr`: where `byte` is in the `length` bytes at `va`, read a page at
/// a time and no further than it: the count may be more than is there.
fn find_byte(memory: &mut dyn GuestMemory, va: u64, byte: u8, length: u64) -> Option<u64> {
    let mut at = 0u64;
    while at < length {
        let from = va.wrapping_add(at);
        let piece = (0x1000 - (from & 0xFFF)).min(length - at);
        let bytes = memory.read_bytes_at(from, piece as usize)?;
        if let Some(place) = bytes.iter().position(|&b| b == byte) {
            return Some(from + place as u64);
        }
        at += piece;
    }
    None
}

/// `strcpy` and the like: `text` at `to` with its NUL.
fn put(memory: &mut dyn GuestMemory, to: u64, mut text: Vec<u8>) {
    text.push(0);
    let _ = memory.write_bytes_at(to, &text);
}

/// The function `name` with its arguments whole; None: not one of these.
pub(crate) fn call(memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<u64> {
    let arg = |index: usize| args.get(index).copied().unwrap_or(0);
    let found = |at: Option<usize>| at.map_or(0, |at| arg(0) + at as u64);
    Some(match name {
        "strlen" => length(memory, arg(0)) as u64,
        "wcslen" => scan_units(memory, arg(0), true, usize::MAX, |_| false).0 as u64,
        "memcpy" | "memmove" => {
            move_bytes(memory, arg(0), arg(1), arg(2));
            arg(0)
        }
        "memset" => {
            let _ = memory.fill_bytes_at(arg(0), arg(1) as u8, arg(2) as usize);
            arg(0)
        }
        "memcmp" => compare_bytes(memory, arg(0), arg(1), arg(2)) as u32 as u64,
        "memchr" => find_byte(memory, arg(0), arg(1) as u8, arg(2)).unwrap_or(0),
        "strcmp" | "_mbscmp" => compare(memory, arg(0), arg(1), usize::MAX, false) as u32 as u64,
        "_stricmp" | "_strcmpi" | "_mbsicmp" => compare(memory, arg(0), arg(1), usize::MAX, true) as u32 as u64,
        "strncmp" | "_mbsncmp" => compare(memory, arg(0), arg(1), arg(2) as usize, false) as u32 as u64,
        "_strnicmp" | "_mbsnicmp" | "_mbsnbicmp" => compare(memory, arg(0), arg(1), arg(2) as usize, true) as u32 as u64,
        "strcpy" | "_mbscpy" => {
            let text = whole(memory, arg(1));
            put(memory, arg(0), text);
            arg(0)
        }
        "strcat" | "_mbscat" | "strncat" => {
            let most = if name == "strncat" { arg(2) as usize } else { usize::MAX };
            let tail = counted(memory, arg(1), most);
            let end = length(memory, arg(0)) as u64;
            put(memory, arg(0) + end, tail);
            arg(0)
        }
        "strncpy" | "_mbsncpy" | "_mbsnbcpy" => {
            let text = counted(memory, arg(1), arg(2) as usize);
            let _ = memory.write_bytes_at(arg(0), &text);
            // Zeros up to the count written in place (#348).
            let _ = memory.fill_bytes_at(arg(0) + text.len() as u64, 0, arg(2) as usize - text.len());
            arg(0)
        }
        // The terminator is part of the string: looking for 0 finds it.
        "strchr" | "_mbschr" | "strrchr" | "_mbsrchr" => {
            let byte = u16::from(arg(1) as u8);
            if byte == 0 {
                arg(0) + length(memory, arg(0)) as u64
            } else if matches!(name, "strchr" | "_mbschr") {
                let (at, unit) = scan_units(memory, arg(0), false, usize::MAX, |unit| unit == byte);
                found(unit.map(|_| at))
            } else {
                let (mut at, mut last) = (0, None);
                scan_units(memory, arg(0), false, usize::MAX, |unit| {
                    if unit == byte {
                        last = Some(at);
                    }
                    at += 1;
                    false
                });
                found(last)
            }
        }
        "strstr" | "_mbsstr" => {
            let (text, part) = (whole(memory, arg(0)), whole(memory, arg(1)));
            if part.is_empty() {
                arg(0)
            } else {
                found(text.windows(part.len()).position(|window| window == part.as_slice()))
            }
        }
        "strspn" | "_mbsspn" | "strcspn" | "_mbscspn" | "strpbrk" | "_mbspbrk" => {
            let set = whole(memory, arg(1));
            let inside = matches!(name, "strspn" | "_mbsspn");
            let (at, unit) = scan_units(memory, arg(0), false, usize::MAX, |unit| set.contains(&(unit as u8)) != inside);
            if name.ends_with("pbrk") {
                found(unit.map(|_| at))
            } else {
                at as u64
            }
        }
        "_strupr" | "_mbsupr" | "_strlwr" | "_mbslwr" => {
            let mut text = whole(memory, arg(0));
            if name.ends_with("upr") {
                text.make_ascii_uppercase();
            } else {
                text.make_ascii_lowercase();
            }
            let _ = memory.write_bytes_at(arg(0), &text);
            arg(0)
        }
        _ => return None,
    })
}
