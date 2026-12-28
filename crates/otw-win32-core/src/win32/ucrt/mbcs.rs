//! The multibyte character functions (#2256, #2257), MSVCRT's and the
//! UCRT's alike, as Windows answered `conf2256.c`
//! (testdata/conf2256-windows-x64.txt and -x86, `mbcs`):
//!
//! - `_setmbcp(page)`: 932, 936, 949 and 950 become the multibyte code
//!   page (0, and `_getmbcp` gives the page); a single-byte page, 0
//!   (_MB_CP_SBCS), -2 (OEM), -3 (ANSI) and -4 (the locale's) leave none
//!   (`_getmbcp` 0); a page that is none, and 65001 in MSVCRT, -1.
//! - Lead bytes are 0x81-0x9F and 0xE0-0xFC in 932, 0x81-0xFE in the other
//!   three; trail bytes 0x40-0x7E and 0x80-0xFC in 932, 0x40-0xFE in 936,
//!   0x41-0xFE in 949, 0x40-0x7E and 0xA1-0xFE in 950. `_ismbblead` and
//!   `_ismbbtrail` give the `_mbctype` table's bit (4 and 8).
//! - `_mbbtype(c, type)`: with type 1 a trail byte is _MBC_TRAIL (2), any
//!   other _MBC_ILLEGAL (-1); else a lead byte is _MBC_LEAD (1), 0x20-0x7E
//!   and 932's 0xA1-0xDF _MBC_SINGLE (0), the rest illegal. With no
//!   multibyte page only 0x20-0x7E is single and nothing leads or trails.
//! - In a string a lead byte and the byte after it are one character,
//!   whatever that byte is, unless it is the NUL: then the string ends
//!   before the lead byte for `_mbslen`, `_mbsninc` and `_mbsrev`,
//!   `_mbsnextc` gives the lead byte alone and `_mbccpy` writes a NUL.
//!   `_mbsbtype` gives -1 past the end (0 everywhere with no multibyte
//!   page); `_ismbslead` and `_ismbstrail` give -1 for true.
//!   `_mbsspn` counts bytes; `_mbsspnp` is NULL when every character is in
//!   the set.
//! - 932 only (elsewhere 0, or the character unchanged): `_ismbcl0`
//!   0x8140-0x889E, `_ismbcl1` 0x889F-0x9872, `_ismbcl2` 0x989F-0xEAA4,
//!   each with a legal trail byte; `_ismbchira` 0x829F-0x82F1,
//!   `_ismbckata` 0x8340-0x8396; `_mbctohira` and `_mbctokata` between
//!   them (0x8394-0x8396 have no hiragana); `_mbcjistojms` and
//!   `_mbcjmstojis` between JIS X 0208 and Shift JIS (0 for what is not a
//!   character); `_mbbtombc` and `_mbctombb` by the measured table
//!   (`data/mbcs932.txt`: 0x20-0xDF to full width, and back).
//! - `_mbctolower`, `_mbctoupper`: A-Z and a-z, and 932's full-width
//!   letters (0x8260-0x8279, 0x8281-0x829A).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// 932's single-byte to double-byte table and its way back, as measured.
const TABLE_932: &str = include_str!("data/mbcs932.txt");

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_setmbcp" | "_ismbblead" | "_ismbbtrail" | "_mbslen" | "_mbsnextc" | "_mbsrev" | "_ismbcl0" | "_ismbcl1"
        | "_ismbcl2" | "_ismbclegal" | "_ismbckata" | "_ismbchira" | "_mbbtombc" | "_mbctombb" | "_mbcjistojms"
        | "_mbcjmstojis" | "_mbctohira" | "_mbctokata" | "_mbctolower" | "_mbctoupper" => 1,
        "_mbclen" => 1,
        "_mbbtype_l" => 3,
        "_mbbtype" | "_mbsninc" | "_mbsspnp" | "_mbsspn" | "_mbsbtype" | "_ismbslead" | "_ismbstrail" | "_mbccpy" => 2,
        _ => return None,
    })
}

/// The multibyte code page `_setmbcp` set: 0 for none.
pub(super) fn current(ctx: &ApiContext) -> u32 {
    state(ctx, |s| s.mbcp)
}

/// Whether `byte` starts a two-byte character in `page`.
pub(super) fn lead(page: u32, byte: u8) -> bool {
    match page {
        932 => matches!(byte, 0x81..=0x9F | 0xE0..=0xFC),
        936 | 949 | 950 => matches!(byte, 0x81..=0xFE),
        _ => false,
    }
}

/// Whether `byte` may end a two-byte character in `page`.
pub(super) fn trail(page: u32, byte: u8) -> bool {
    match page {
        932 => matches!(byte, 0x40..=0x7E | 0x80..=0xFC),
        936 => matches!(byte, 0x40..=0xFE),
        949 => matches!(byte, 0x41..=0xFE),
        950 => matches!(byte, 0x40..=0x7E | 0xA1..=0xFE),
        _ => false,
    }
}

/// `_mbbtype(byte, kind)`.
pub(super) fn byte_type(page: u32, byte: u8, kind: u32) -> i32 {
    if kind == 1 {
        return if trail(page, byte) { 2 } else { -1 };
    }
    if lead(page, byte) {
        1
    } else if matches!(byte, 0x20..=0x7E) || (page == 932 && matches!(byte, 0xA1..=0xDF)) {
        0
    } else {
        -1
    }
}

/// The `_mbctype` table of `page`: 257 bytes, the entry of byte `b` at
/// `b + 1`: 4 a lead byte, 8 a trail byte, 0x10 an upper-case and 0x20 a
/// lower-case letter, and 932's kana (1) and kana punctuation (2).
pub(super) fn table(page: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; 257];
    for b in 0..=255u8 {
        let mut bits = 0;
        if lead(page, b) {
            bits |= 4;
        }
        if trail(page, b) {
            bits |= 8;
        }
        if b.is_ascii_uppercase() {
            bits |= 0x10;
        }
        if b.is_ascii_lowercase() {
            bits |= 0x20;
        }
        if page == 932 {
            bits |= match b {
                0xA1..=0xA5 => 2,
                0xA6..=0xDF => 1,
                _ => 0,
            };
        }
        bytes[usize::from(b) + 1] = bits;
    }
    bytes
}

/// The characters of `text` as (offset, length): a lead byte and the
/// byte after it are one; a lead byte last ends the string.
pub(super) fn characters(page: u32, text: &[u8]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if lead(page, text[i]) {
            if i + 1 >= text.len() {
                break;
            }
            out.push((i, 2));
            i += 2;
        } else {
            out.push((i, 1));
            i += 1;
        }
    }
    out
}

/// `_mbsbtype` of the byte at `index` of `text`.
pub(super) fn string_type(page: u32, text: &[u8], index: usize) -> i32 {
    if page == 0 {
        return 0;
    }
    let mut i = 0;
    while i < text.len() {
        if lead(page, text[i]) {
            if index == i {
                return 1;
            }
            if index == i + 1 && i + 1 < text.len() {
                // (949's 0x40 after a lead byte is no trail byte: illegal.)
                return if trail(page, text[i + 1]) { 2 } else { -1 };
            }
            i += 2;
        } else {
            if index == i {
                return byte_type(page, text[i], 0);
            }
            i += 1;
        }
    }
    -1
}

fn legal(c: u32) -> bool {
    lead(932, (c >> 8) as u8) && c >> 16 == 0 && matches!(c as u8, 0x40..=0x7E | 0x80..=0xFC)
}

/// JIS X 0208 to Shift JIS; 0 for what is no JIS character.
pub(super) fn jis_to_sjis(c: u32) -> u32 {
    let (hi, lo) = (c >> 8, c & 0xFF);
    if c >> 16 != 0 || !(0x21..=0x7E).contains(&hi) || !(0x21..=0x7E).contains(&lo) {
        return 0;
    }
    let low = if hi & 1 == 1 { lo + 0x1F + u32::from(lo >= 0x60) } else { lo + 0x7E };
    let high = (hi - 0x21) / 2 + 0x81;
    let high = if high > 0x9F { high + 0x40 } else { high };
    high << 8 | low
}

/// Shift JIS to JIS X 0208; 0 for what is no Shift JIS character.
pub(super) fn sjis_to_jis(c: u32) -> u32 {
    if !legal(c) {
        return 0;
    }
    let (hi, lo) = (c >> 8, c & 0xFF);
    let hi = if hi >= 0xE0 { hi - 0x40 } else { hi };
    let row = (hi - 0x81) * 2 + 0x21;
    let (row, low) = if lo >= 0x9F { (row + 1, lo - 0x7E) } else { (row, lo - 0x1F - u32::from(lo >= 0x80)) };
    if row > 0x7E {
        return 0;
    }
    row << 8 | low
}

/// `_mbbtombc` of 932: the full-width form of a single-byte character.
pub(super) fn to_double(c: u32) -> u32 {
    let Some(line) = TABLE_932.lines().find_map(|l| l.strip_prefix("_mbbtombc table:")) else { return c };
    if !(0x20..0xE0).contains(&c) {
        return c;
    }
    line.split_whitespace().nth(c as usize - 0x20).and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or(c)
}

/// `_mbctombb` of 932: the single-byte form of a double-byte character.
pub(super) fn to_single(c: u32) -> u32 {
    let Some(line) = TABLE_932.lines().find_map(|l| l.strip_prefix("_mbctombb table:")) else { return c };
    let key = format!("{c:x}=");
    line.split_whitespace().find_map(|v| v.strip_prefix(key.as_str())).and_then(|v| u32::from_str_radix(v, 16).ok()).unwrap_or(c)
}

/// The one-argument character functions of code page 932.
fn character_932(name: &str, c: u32) -> u32 {
    match name {
        "_ismbcl0" => u32::from(legal(c) && (0x8140..=0x889E).contains(&c)),
        "_ismbcl1" => u32::from(legal(c) && (0x889F..=0x9872).contains(&c)),
        "_ismbcl2" => u32::from(legal(c) && (0x989F..=0xEAA4).contains(&c)),
        "_ismbckata" => u32::from((0x8340..=0x8396).contains(&c) && c != 0x837F),
        "_ismbchira" => u32::from((0x829F..=0x82F1).contains(&c)),
        "_mbbtombc" => to_double(c),
        "_mbctombb" => to_single(c),
        "_mbcjistojms" => jis_to_sjis(c),
        "_mbcjmstojis" => sjis_to_jis(c),
        "_mbctohira" => match c {
            0x8340..=0x837E => c - 0xA1,
            0x8380..=0x8393 => c - 0xA2,
            _ => c,
        },
        "_mbctokata" => match c {
            0x829F..=0x82DD => c + 0xA1,
            0x82DE..=0x82F1 => c + 0xA2,
            _ => c,
        },
        _ => c,
    }
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let page = current(ctx);
    let c = arg(0) as u32;
    let truth = |yes: bool| if yes { u64::from(u32::MAX) } else { 0 };
    let value: u64 = match name {
        "_setmbcp" => {
            let asked = c as i32;
            let new = match asked {
                932 | 936 | 949 | 950 => Some(asked as u32),
                -4..=0 => Some(0),
                65001 => None,
                _ => (win32(ctx, memory, "KERNEL32.dll", "IsValidCodePage", &[c]) != 0).then_some(0),
            };
            match new {
                Some(new) => {
                    state(ctx, |s| s.mbcp = new);
                    // (MSVCRT's `_mbctype`, where a program has asked for it.)
                    if let Some(at) = state(ctx, |s| s.statics.get("mbctype").copied()) {
                        let _ = memory.write_bytes(at, &table(new));
                    }
                    0
                }
                None => {
                    // (No such code page: EINVAL, nothing called; #2479.)
                    set_errno(ctx, memory, EINVAL);
                    u64::from(u32::MAX)
                }
            }
        }
        "_ismbblead" => u64::from(lead(page, c as u8)) * 4,
        "_ismbbtrail" => u64::from(trail(page, c as u8)) * 8,
        // (`_mbbtype_l`'s locale is not read: the page is `_setmbcp`'s.)
        "_mbbtype" | "_mbbtype_l" => byte_type(page, c as u8, arg(1) as u32) as u32 as u64,
        // The bytes of the character at the pointer: 1 or 2 (documented).
        "_mbclen" => {
            let first = memory.read_bytes_at(arg(0), 1).and_then(|b| b.first().copied()).unwrap_or(0);
            if lead(page, first) {
                2
            } else {
                1
            }
        }
        "_ismbclegal" => u64::from(c >> 16 == 0 && lead(page, (c >> 8) as u8) && trail(page, c as u8)),
        "_mbctolower" | "_mbctoupper" => {
            let lower = name == "_mbctolower";
            u64::from(match c {
                0x41..=0x5A if lower => c + 0x20,
                0x61..=0x7A if !lower => c - 0x20,
                0x8260..=0x8279 if lower && page == 932 => c + 0x21,
                0x8281..=0x829A if !lower && page == 932 => c - 0x21,
                _ => c,
            })
        }
        "_ismbcl0" | "_ismbcl1" | "_ismbcl2" | "_ismbckata" | "_ismbchira" => {
            u64::from(if page == 932 { character_932(name, c) } else { 0 })
        }
        "_mbbtombc" | "_mbctombb" | "_mbcjistojms" | "_mbcjmstojis" | "_mbctohira" | "_mbctokata" => {
            u64::from(if page == 932 { character_932(name, c) } else { c })
        }
        "_mbslen" => characters(page, &cstr(memory, arg(0))).len() as u64,
        "_mbsnextc" => {
            let bytes = memory.read_bytes_at(arg(0), 1).unwrap_or_default();
            let first = bytes.first().copied().unwrap_or(0);
            let second = if lead(page, first) { memory.read_bytes_at(arg(0) + 1, 1).and_then(|b| b.first().copied()).unwrap_or(0) } else { 0 };
            if second != 0 {
                u64::from(first) << 8 | u64::from(second)
            } else {
                u64::from(first)
            }
        }
        "_mbsninc" => {
            if arg(0) == 0 {
                return Some(ApiOutcome::wide(0, count));
            }
            let text = cstr(memory, arg(0));
            let characters = characters(page, &text);
            let wanted = (arg(1) as usize).min(characters.len());
            let offset = characters.get(wanted).map_or_else(|| characters.last().map_or(0, |&(at, length)| at + length), |&(at, _)| at);
            arg(0) + offset as u64
        }
        "_mbsbtype" => string_type(page, &cstr(memory, arg(0)), arg(1) as usize) as u32 as u64,
        "_ismbslead" | "_ismbstrail" => {
            // (By the byte's place in its pair, whatever the trail byte is.)
            let text = cstr(memory, arg(0));
            let index = arg(1).wrapping_sub(arg(0)) as usize;
            let characters = characters(page, &text);
            let first = characters.iter().any(|&(at, length)| length == 2 && at == index)
                || (lead(page, text.get(index).copied().unwrap_or(0)) && index + 1 == text.len() && characters.iter().all(|&(at, length)| at + length <= index));
            // (The NUL after a lead byte that ends the string is its second
            // byte: `cxx2327.c`, `_ismbstrail past the end`, #2328.)
            let read: usize = characters.iter().map(|&(_, length)| length).sum();
            let second = characters.iter().any(|&(at, length)| length == 2 && at + 1 == index)
                || (read < text.len() && index == text.len());
            truth(if name == "_ismbslead" { first } else { second })
        }
        "_mbsrev" => {
            let text = cstr(memory, arg(0));
            let mut out = Vec::with_capacity(text.len());
            for &(at, length) in characters(page, &text).iter().rev() {
                out.extend_from_slice(&text[at..at + length]);
            }
            put_c(memory, arg(0), &out);
            arg(0)
        }
        "_mbsspn" | "_mbsspnp" => {
            let (text, set) = (cstr(memory, arg(0)), cstr(memory, arg(1)));
            let members: Vec<&[u8]> = characters(page, &set).iter().map(|&(at, length)| &set[at..at + length]).collect();
            let characters = characters(page, &text);
            let outside = characters.iter().find(|&&(at, length)| !members.contains(&&text[at..at + length]));
            match (name, outside) {
                ("_mbsspn", Some(&(at, _))) => at as u64,
                ("_mbsspn", None) => characters.last().map_or(0, |&(at, length)| at + length) as u64,
                (_, Some(&(at, _))) => arg(0) + at as u64,
                (_, None) => 0,
            }
        }
        "_mbccpy" => {
            let bytes = memory.read_bytes_at(arg(1), 1).unwrap_or_default();
            let first = bytes.first().copied().unwrap_or(0);
            let out = if lead(page, first) {
                match memory.read_bytes_at(arg(1) + 1, 1).and_then(|b| b.first().copied()).unwrap_or(0) {
                    0 => vec![0],
                    second => vec![first, second],
                }
            } else {
                vec![first]
            };
            let _ = memory.write_bytes_at(arg(0), &out);
            0
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}

/// The block the loader left for the `_mbctype` a program imports by
/// name becomes the table (#2328).
pub(crate) fn adopt(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) {
    state(ctx, |s| s.statics.insert("mbctype".into(), at));
    let _ = memory.write_bytes(at, &table(current(ctx)));
}

/// The address of MSVCRT's `_mbctype` table, kept as `_setmbcp` changes
/// the page.
pub(crate) fn mbctype(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    if let Some(at) = state(ctx, |s| s.statics.get("mbctype").copied()) {
        return at;
    }
    let at = static_block(ctx, memory, "mbctype", 257);
    let _ = memory.write_bytes(at, &table(current(ctx)));
    at
}
