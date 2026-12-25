//! SHLWAPI's character and substring searches OTW lacked (#2229): the A
//! forms of StrChr, StrRChr and StrStr, the case-blind StrRChrI and
//! StrRStrI, the counted StrChrN and StrPBrk. As Windows answered
//! `conf2229.c` (testdata/conf2229-windows-x64.txt, x86 the same):
//!
//! - NUL is never found; a NULL string finds nothing.
//! - The I forms fold the code page's letters as well as ASCII's (é finds
//!   É).
//! - StrRChr's `end` is excluded (a character at it is not found); a NULL
//!   end is the whole string. StrRStrI takes the last match that starts
//!   before `end`, also one that runs past it.
//! - An empty search string, or an empty set for StrPBrk, finds nothing.
//! - StrChrN looks at the first `count` characters (up to the NUL).
//!
//! Each result points into the string the caller gave (whole for a
//! 64-bit program's, #2080).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

use super::{is_wide, read_text_at, unit};

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "StrChrA" | "StrChrIA" | "StrStrA" | "StrPBrkA" | "StrPBrkW" => 2,
        "StrRChrA" | "StrRChrIA" | "StrRChrIW" | "StrRStrIA" | "StrRStrIW" | "StrChrNW" | "StrChrNIW" => 3,
        _ => return None,
    })
}

/// A unit as the I forms compare it: its lower case (one unit for one).
fn fold(unit: u16) -> u16 {
    let Some(c) = char::from_u32(u32::from(unit)) else { return unit };
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) if (l as u32) < 0x10000 => l as u32 as u16,
        _ => unit,
    }
}

/// The character a caller passes by value: a W function's unit, an A
/// function's code page byte as its unit.
fn wanted(value: u32, wide: bool) -> u16 {
    if wide {
        value as u16
    } else {
        unicode::cp_unit(unicode::ACP, value as u8)
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let wide = is_wide(name);
    let whole = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let size = u64::from(unit(wide));
    let blind = name.contains("ChrI") || name.contains("StrI") || name.contains("ChrNI");
    let key = |u: u16| if blind { fold(u) } else { u };
    let start = whole(0);
    if start == 0 {
        return Some(0);
    }
    let text = read_text_at(memory, start, wide);
    let at = |index: Option<usize>| index.map_or(0, |i| crate::win32::x64::give_back(ctx, start + i as u64 * size));
    // How many characters from the start an `end` argument leaves (all
    // for NULL or one before the start).
    let before = |end: u64| if end == 0 || end < start { text.len() } else { (((end - start) / size) as usize).min(text.len()) };
    Some(match name {
        // (string, character)
        "StrChrA" | "StrChrIA" => {
            let c = key(wanted(args[1], wide));
            at(if c == 0 { None } else { text.iter().position(|&u| key(u) == c) })
        }
        // (string, character, count)
        "StrChrNW" | "StrChrNIW" => {
            let c = key(wanted(args[1], wide));
            let n = (args[2] as usize).min(text.len());
            at(if c == 0 { None } else { text[..n].iter().position(|&u| key(u) == c) })
        }
        // (start, end or NULL, character)
        "StrRChrA" | "StrRChrIA" | "StrRChrIW" => {
            let c = key(wanted(args[2], wide));
            let n = before(whole(1));
            at(if c == 0 { None } else { text[..n].iter().rposition(|&u| key(u) == c) })
        }
        // (string, search)
        "StrStrA" => {
            let search = if whole(1) == 0 { Vec::new() } else { read_text_at(memory, whole(1), wide) };
            at(super::super::shlwapi::find_wide(&text, &search, false))
        }
        // (start, end or NULL, search): the last match starting before end.
        "StrRStrIA" | "StrRStrIW" => {
            let search: Vec<u16> = if whole(2) == 0 { Vec::new() } else { read_text_at(memory, whole(2), wide) };
            if search.is_empty() || search.len() > text.len() {
                return Some(0);
            }
            let n = before(whole(1));
            let search: Vec<u16> = search.into_iter().map(fold).collect();
            at((0..n.min(text.len() - search.len() + 1))
                .rev()
                .find(|&i| text[i..i + search.len()].iter().zip(&search).all(|(&a, &b)| fold(a) == b)))
        }
        // (string, set): the first character that is in the set.
        "StrPBrkA" | "StrPBrkW" => {
            let set = if whole(1) == 0 { Vec::new() } else { read_text_at(memory, whole(1), wide) };
            at(text.iter().position(|u| set.contains(u)))
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "shlwapi_find_tests.rs"]
mod tests;
