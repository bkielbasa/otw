//! LHashValOfNameSys and LHashValOfNameSysA: the hash a type library
//! keeps of each name (ITypeLib::IsName and FindName take it), as
//! sa1609.c round ms1636 measured it (runs 51330809049 and 51332636442,
//! about 94,000 hashes: every byte alone and after and before 'a' in 33
//! locales and 6 system kinds, names of up to 100 bytes, the group of
//! every locale Windows lists and of every primary language with
//! sublanguages 0 to 5).
//!
//! The hash of bytes b1..bn is `h % 65599` in the low word, h starting at
//! 0x0DEADBEE and becoming `h * 37 + weight(b)` (32-bit) for each byte,
//! the weight from the locale group's table (`hashtables`, case folded:
//! 'a' and 'A' weigh the same, '.' nothing). In a DBCS locale a lead byte
//! takes the next byte with it, both weighed by the Western table; a lead
//! byte at the end is left out. The high word is the group in bits 20-23
//! and 1 in bits 16-19 for SYS_MAC (whose tables differ for 8 groups).
//! LHashValOfNameSys hashes its UTF-16 name as the ANSI code page has it
//! (best fits included, whatever the locale's own code page); a NULL name
//! is 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::hashtables::{LEADS, TABLES};

const SEED: u32 = 0x0DEA_DBEE;
const PRIME: u32 = 65599;
const SYS_MAC: u32 = 2;

/// The locale group of `lcid`: Western 1, Central European 2, Cyrillic
/// 3, Japanese 4, Korean 5, Simplified Chinese 6, Traditional Chinese 7,
/// Greek 8, Icelandic 9, Turkish 10, Norwegian (Nynorsk) 11, Irish 12,
/// Arabic and Farsi 13, Hebrew 14. A locale's sort ID matters only where
/// a whole LCID is listed (Hungarian's technical sort is Western).
pub fn group(lcid: u32) -> u8 {
    let lang = lcid & 0xFFFF;
    let (primary, sub) = (lang & 0x3FF, lang >> 10);
    if lcid & 0xFF == 0x01 {
        return 13;
    }
    match primary {
        0x11 => return 4,
        0x12 => return 5,
        0x04 if sub <= 5 => return if sub == 1 || sub == 3 { 7 } else { 6 },
        _ => {}
    }
    match lcid {
        0x405 | 0x40E | 0x415 | 0x41B => 2,
        0x419 => 3,
        0x408 => 8,
        0x40F => 9,
        0x41F => 10,
        0x814 => 11,
        0x1809 => 12,
        0x429 => 13,
        0x40D => 14,
        _ => 1,
    }
}

fn table(group: u8, mac: bool) -> &'static [u8; 256] {
    let find = |mac: bool| TABLES.iter().find(|(g, m, _)| *g == group && *m == mac).map(|(_, _, t)| t);
    find(mac).or_else(|| find(false)).unwrap_or(&TABLES[0].2)
}

fn is_lead(group: u8, byte: u8) -> bool {
    LEADS.iter().any(|(g, mac, ranges)| *g == group && !*mac && ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&byte)))
}

/// LHashValOfNameSysA(syskind, lcid, name).
pub fn hash_bytes(syskind: u32, lcid: u32, name: &[u8]) -> u32 {
    let group = group(lcid);
    let mac = syskind == SYS_MAC;
    let weights = table(group, mac);
    let western = table(1, false);
    let mut h = SEED;
    let mut i = 0;
    while i < name.len() {
        let byte = name[i];
        if is_lead(group, byte) {
            let Some(&trail) = name.get(i + 1) else { break };
            h = h.wrapping_mul(37).wrapping_add(u32::from(western[usize::from(byte)]));
            h = h.wrapping_mul(37).wrapping_add(u32::from(western[usize::from(trail)]));
            i += 2;
        } else {
            h = h.wrapping_mul(37).wrapping_add(u32::from(weights[usize::from(byte)]));
            i += 1;
        }
    }
    u32::from(group) << 20 | u32::from(mac) << 16 | ((h % PRIME) & 0xFFFF)
}

/// LHashValOfNameSys(syskind, lcid, name): the name in the ANSI code page.
pub fn hash_wide(syskind: u32, lcid: u32, name: &[u16]) -> u32 {
    let bytes = crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, name);
    hash_bytes(syskind, lcid, &bytes)
}

#[cfg(test)]
#[path = "hash_tests.rs"]
mod tests;
