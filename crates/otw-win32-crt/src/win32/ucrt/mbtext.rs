//! The multibyte string functions OTW still lacked (#2256, #2257), as
//! documented and as Windows answered `crt2256.c`
//! (testdata/crt2256-windows.txt, the `_mbs*` lines; the `932:` ones
//! after `_setmbcp(932)`):
//!
//! - `_mbschr`, `_mbsrchr` and `_mbsstr` look for a whole character: the
//!   second byte of one is not found by itself. `_mbsinc` and `_mbsdec`
//!   go one character on and back.
//! - `_mbsset(string, c)`, `_mbsnset(string, c, characters)` and
//!   `_mbsnbset(string, c, bytes)` write `c` over the string; an odd byte
//!   left at the end of the room for a two-byte `c` becomes a space, as
//!   does the half of a character `_mbsnset`'s last one leaves. In
//!   the `_s` forms a string with no NUL in the size is EINVAL, what was
//!   written behind an emptied first byte.
//! - `_mbsncat` (characters) and `_mbsnbcat` (bytes) add whole
//!   characters: a lead byte cut from its second is left out. (Windows
//!   writes a second NUL when the source ends first; OTW one.)
//!   `_mbsncat_s` that does not fit is ERANGE, the string emptied.
//! - `_mbsnccnt(string, bytes)` counts the characters whole in that many
//!   bytes, `_mbsnbcnt(string, characters)` the bytes of that many.
//! - `_mbsncmp` answers -1, 0 or 1; `_mbsnbicmp(a, b, bytes)`, without
//!   case, the difference of the characters (a 32-bit MSVCRT its sign).
//! - `_mbscoll` and its kin order as the words of the code page's
//!   language ("a" before "B"), and by the characters' numbers when
//!   `_setmbcp` set no page.
//!
//! A NULL string is EINVAL through the invalid-parameter handler.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const NLSCMPERROR: u64 = 0x7FFF_FFFF;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_mbsinc" | "_mbsdup" => 1,
        "_mbschr" | "_mbsrchr" | "_mbsstr" | "_mbsdec" | "_mbsset" | "_mbsnccnt" | "_mbsnbcnt" | "_mbscoll" => 2,
        "_mbsnset" | "_mbsnbset" | "_mbsset_s" | "_mbsncat" | "_mbsnbcat" | "_mbsncmp" | "_mbsnbicmp" | "_mbsncoll"
        | "_mbsnicoll" | "_mbsnbcoll" | "_mbsnbicoll" => 3,
        "_mbsncat_s" | "_mbsnset_s" | "_mbsnbset_s" => 4,
        _ => return None,
    })
}

/// How many bytes the first `most` characters of `text` are.
fn bytes_of(page: u32, text: &[u8], most: u64) -> usize {
    mbcs::characters(page, text).iter().take(usize::try_from(most).unwrap_or(usize::MAX)).map(|&(_, length)| length).sum()
}

/// `length` bytes filled with the character `c`: an odd one left over
/// from a two-byte character is a space.
fn filled(length: usize, c: u32) -> Vec<u8> {
    let [_, _, lead, last] = c.to_be_bytes();
    if lead == 0 {
        return vec![last; length];
    }
    let mut bytes = [lead, last].repeat(length / 2);
    if length % 2 == 1 {
        bytes.push(b' ');
    }
    bytes
}

/// What `most` characters `c` write over `text`: a character of it they
/// end in the middle of leaves a space for its second byte.
fn over(page: u32, text: &[u8], c: u32, most: u64) -> Vec<u8> {
    let size = if c > 0xFF { 2 } else { 1 };
    let length = usize::try_from(most).unwrap_or(usize::MAX).saturating_mul(size).min(text.len());
    let mut bytes = filled(length, c);
    if size == 2 && length < text.len() && mbcs::characters(page, text).iter().all(|&(at, _)| at != length) {
        bytes.push(b' ');
    }
    bytes
}

/// The language `_setmbcp`'s page sorts by.
fn language(page: u32) -> Option<u32> {
    Some(match page {
        932 => 0x411,
        936 => 0x804,
        949 => 0x412,
        950 => 0x404,
        _ => return None,
    })
}

/// How `a` and `b` are ordered: -1, 0 or 1.
fn collated(ctx: &ApiContext, memory: &mut dyn GuestMemory, page: u32, a: &[u8], b: &[u8], fold: bool) -> u64 {
    let order = match language(page) {
        Some(language) => {
            // CompareStringA with SORT_STRINGSORT (and NORM_IGNORECASE).
            let (x, y) = (scratch(ctx, a.len() as u64 + 1), scratch(ctx, b.len() as u64 + 1));
            let _ = memory.write_bytes(x, a);
            let _ = memory.write_bytes(y, b);
            let args = [language, 0x1000 | u32::from(fold), x, a.len() as u32, y, b.len() as u32];
            let order = win32(ctx, memory, "KERNEL32.dll", "CompareStringA", &args) as i32 - 2;
            release_scratch(ctx, x);
            release_scratch(ctx, y);
            order
        }
        None => {
            let folded = |text: &[u8]| if fold { text.to_ascii_lowercase() } else { text.to_vec() };
            folded(a).cmp(&folded(b)) as i32
        }
    };
    u64::from(order as u32)
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let page = mbcs::current(ctx);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    match name {
        "_mbsdup" => return super::call(ctx, memory, "_strdup", a),
        "_mbsinc" => {
            let bytes = memory.read_bytes_at(arg(0), 2).unwrap_or_default();
            let two = matches!(bytes[..], [first, second] if second != 0 && mbcs::lead(page, first));
            return ok(arg(0) + if two { 2 } else { 1 });
        }
        "_mbsdec" => {
            // (start, current): the character before, NULL at the start.
            if arg(1) <= arg(0) || arg(0) == 0 {
                return ok(0);
            }
            let length = (arg(1) - arg(0)).min(1 << 30) as usize;
            // (Back over the lead bytes: an odd number of them, and the
            // byte before `current` is a second one.)
            let mut leads = 0;
            while leads + 1 < length {
                let byte = memory.read_bytes_at(arg(1) - 2 - leads as u64, 1).and_then(|bytes| bytes.first().copied()).unwrap_or(0);
                if !mbcs::lead(page, byte) {
                    break;
                }
                leads += 1;
            }
            return ok(arg(1) - if leads % 2 == 1 { 2 } else { 1 });
        }
        _ => {}
    }
    let compares = ["cmp", "coll"].iter().any(|end| name.ends_with(end));
    if compares && count == 3 && arg(2) == 0 {
        return ok(0);
    }
    let second = compares || matches!(name, "_mbsstr" | "_mbsncat" | "_mbsnbcat");
    if name.ends_with("_s") {
        return ok(secure(ctx, memory, name, a, page));
    }
    if arg(0) == 0 || (second && arg(1) == 0) {
        if matches!(name, "_mbsnccnt" | "_mbsnbcnt") {
            return ok(0);
        }
        invalid::parameter(ctx, memory, EINVAL);
        return ok(if compares { NLSCMPERROR } else { 0 });
    }
    let text = cstr(memory, arg(0));
    ok(match name {
        "_mbschr" | "_mbsrchr" => {
            let wanted = arg(1) as u32;
            if wanted == 0 {
                return ok(arg(0) + text.len() as u64);
            }
            let mut found = mbcs::characters(page, &text).into_iter().filter(|&(at, length)| {
                let value = if length == 2 { u32::from(text[at]) << 8 | u32::from(text[at + 1]) } else { u32::from(text[at]) };
                value == wanted
            });
            let place = if name == "_mbschr" { found.next() } else { found.last() };
            place.map_or(0, |(at, _)| arg(0) + at as u64)
        }
        "_mbsstr" => {
            let wanted = cstr(memory, arg(1));
            if wanted.is_empty() {
                return ok(arg(0));
            }
            let found = mbcs::characters(page, &text).into_iter().find(|&(at, _)| text[at..].starts_with(&wanted));
            found.map_or(0, |(at, _)| arg(0) + at as u64)
        }
        "_mbsset" | "_mbsnset" | "_mbsnbset" => {
            let c = arg(1) as u32;
            let bytes = match name {
                "_mbsset" => filled(text.len(), c),
                "_mbsnset" => over(page, &text, c, arg(2)),
                _ => filled(text.len().min(usize::try_from(arg(2)).unwrap_or(usize::MAX)), c),
            };
            let _ = memory.write_bytes_at(arg(0), &bytes);
            arg(0)
        }
        "_mbsncat" | "_mbsnbcat" => {
            let from = cstr(memory, arg(1));
            put_c(memory, arg(0) + text.len() as u64, taken(page, &from, arg(2), name == "_mbsncat"));
            arg(0)
        }
        "_mbsnccnt" => {
            let within = usize::try_from(arg(1)).unwrap_or(usize::MAX);
            mbcs::characters(page, &text).iter().filter(|&&(at, length)| at + length <= within).count() as u64
        }
        "_mbsnbcnt" => bytes_of(page, &text, arg(1)) as u64,
        _ => {
            let other = cstr(memory, arg(1));
            let characters = !name.starts_with("_mbsnb");
            let most = if count == 3 { arg(2) } else { u64::MAX };
            let (x, y) = (taken(page, &text, most, characters), taken(page, &other, most, characters));
            let fold = name.contains("ic");
            if name.ends_with("coll") {
                collated(ctx, memory, page, x, y, fold)
            } else {
                let sign = !fold || (memory.ptr_size() == 4 && invalid::is_msvcrt(ctx, memory));
                mbstrings::order(&mbstrings::characters(page, x, fold), &mbstrings::characters(page, y, fold), sign)
            }
        }
    })
}

/// What of `text` is in the first `most` characters or bytes, whole
/// characters alone.
fn taken(page: u32, text: &[u8], most: u64, characters: bool) -> &[u8] {
    let length = if characters {
        bytes_of(page, text, most)
    } else {
        let within = usize::try_from(most).unwrap_or(usize::MAX);
        mbcs::characters(page, text).iter().take_while(|&&(at, length)| at + length <= within).map(|&(_, length)| length).sum()
    };
    &text[..length]
}

/// The forms that take the buffer's size: 0 or the error.
fn secure(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64], page: u32) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (to, size) = (arg(0), arg(1));
    if to == 0 || size == 0 {
        return invalid::refused(ctx, memory, EINVAL);
    }
    let text: Vec<u8> = counted_units(memory, to, size, false).into_iter().map(|unit| unit as u8).collect();
    let ended = (text.len() as u64) < size;
    if name == "_mbsncat_s" {
        if arg(2) == 0 || !ended {
            let _ = memory.write_bytes_at(to, &[0]);
            return invalid::refused(ctx, memory, EINVAL);
        }
        let from = cstr(memory, arg(2));
        let added = taken(page, &from, arg(3), true);
        let room = size - text.len() as u64 - 1;
        let fits = taken(page, added, room, false);
        put_c(memory, to + text.len() as u64, fits);
        if fits.len() < added.len() {
            let _ = memory.write_bytes_at(to, &[0]);
            return invalid::refused(ctx, memory, ERANGE);
        }
        return 0;
    }
    let c = arg(2) as u32;
    // (A string that does not end: all but the size's last byte.)
    let text = if ended { &text[..] } else { &text[..size as usize - 1] };
    let bytes = match name {
        "_mbsset_s" => filled(text.len(), c),
        "_mbsnset_s" => over(page, text, c, arg(3)),
        _ => filled(text.len().min(usize::try_from(arg(3)).unwrap_or(usize::MAX)), c),
    };
    let _ = memory.write_bytes_at(to, &bytes);
    if !ended {
        let _ = memory.write_bytes_at(to, &[0]);
        return invalid::refused(ctx, memory, EINVAL);
    }
    0
}
