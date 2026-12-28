//! SHLWAPI's smaller URL functions (#2264, #2477): ParseURL, UrlCompare,
//! UrlGetLocation, UrlIsOpaque, UrlIsNoHistory, UrlApplyScheme, UrlFixup
//! (`url_fixup`), UrlHash and HashData. Measured (`shl2264.c`,
//! testdata/shl2264-url-windows.txt):
//!
//! - A scheme is two characters or more, as everywhere (`file_url`), at the
//!   very start: a blank before it, and there is none.
//! - ParseURL's suffix is all after the colon, but for `file:` without `//`
//!   and a third `/`.
//! - UrlCompare is StrCmpW (lstrcmpA) of the two texts unescaped, and no
//!   more: neither case nor `..` nor a port is made alike.
//! - UrlApplyScheme leaves its buffer and length alone where it has nothing
//!   to add (S_FALSE).
//!
//! Not as Windows: UrlIsOpaqueA and UrlIsNoHistoryA say yes to `ab:` and
//! `ab:c` there, the W ones no; here both say no.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::file_url::{self, same};
use super::url_calls::{self, E_INVALIDARG, S_FALSE, S_OK};
use super::{netfx, url_fixup, url_text};
use crate::win32::{assoc_defaults, collate, unicode, ApiContext, GuestMemory, GuestMemoryAt};

/// URL_E_INVALID_SYNTAX.
const E_INVALID_SYNTAX: u64 = 0x8004_1001;

const HASH: u16 = b'#' as u16;
const QUERY: u16 = b'?' as u16;
const SLASH: u16 = b'/' as u16;

const URL_APPLY_DEFAULT: u32 = 1;
const URL_APPLY_GUESSSCHEME: u32 = 2;
const URL_APPLY_GUESSFILE: u32 = 4;
const URL_APPLY_FORCEAPPLY: u32 = 8;

/// What a name without a scheme starts with, and the URL it is then
/// (Windows' `CurrentVersion\URL\Prefixes`).
const PREFIXES: [(&str, &str); 4] = [("ftp", "ftp://"), ("home", "http://"), ("mosaic", "http://"), ("www", "http://")];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "UrlGetLocationA" | "UrlGetLocationW" | "UrlIsNoHistoryA" | "UrlIsNoHistoryW" | "UrlIsOpaqueA" | "UrlIsOpaqueW" => 1,
        "ParseURLA" | "ParseURLW" => 2,
        "UrlCompareA" | "UrlCompareW" | "UrlFixupW" | "UrlHashA" | "UrlHashW" => 3,
        "UrlApplySchemeA" | "UrlApplySchemeW" | "HashData" => 4,
        _ => return None,
    })
}

/// The scheme's number (URL_SCHEME_*), 0 for one without.
fn scheme_number(scheme: &str) -> u32 {
    const NUMBERED: [(&str, u32); 22] = [
        ("ftp", 1), ("http", 2), ("gopher", 3), ("mailto", 4), ("news", 5), ("nntp", 6), ("telnet", 7), ("wais", 8), ("file", 9), ("mk", 10), ("https", 11), ("shell", 12),
        ("snews", 13), ("local", 14), ("javascript", 15), ("vbscript", 16), ("about", 17), ("res", 18), ("hcp", 21), ("search-ms", 24), ("search", 25), ("knownfolder", 26),
    ];
    NUMBERED.iter().find(|(name, _)| scheme.eq_ignore_ascii_case(name)).map_or(0, |(_, number)| *number)
}

/// Where the text after a URL's scheme starts for ParseURL.
fn suffix(url: &[u16], scheme: usize) -> usize {
    let after = scheme + 1;
    if !same(&url[..scheme], "file") || !url[after..].starts_with(&[SLASH; 2]) {
        return after;
    }
    after + 2 + usize::from(url.get(after + 2) == Some(&SLASH))
}

/// UrlGetLocation: where the fragment starts, its `#` included. A `file:`
/// URL has one after a page's name or a query only; an opaque URL none.
fn location(url: &[u16]) -> Option<usize> {
    let scheme = file_url::scheme(url)?;
    if netfx::url_is(&String::from_utf16_lossy(url), netfx::URLIS_OPAQUE) {
        return None;
    }
    let first = url.iter().position(|&unit| unit == HASH)?;
    if same(&url[..scheme], "file") && !url[..first].contains(&QUERY) {
        return file_url::page_fragment(url);
    }
    Some(first)
}

/// UrlApplyScheme: the URL `text` is meant to be, None for one that is one,
/// or that nothing asked for makes one.
fn with_scheme(text: &[u16], flags: u32) -> Option<Vec<u16>> {
    if file_url::scheme(text).is_some() && flags & URL_APPLY_FORCEAPPLY == 0 {
        return None;
    }
    let flags = if flags == 0 { URL_APPLY_DEFAULT } else { flags };
    let before = |scheme: &str| scheme.encode_utf16().chain(text.iter().copied()).collect();
    if flags & URL_APPLY_GUESSFILE != 0 {
        let drive = matches!(text, [letter, colon, ..] if u8::try_from(*letter).is_ok_and(|b| b.is_ascii_alphabetic()) && *colon == u16::from(b':'));
        if drive || text.starts_with(&[u16::from(b'\\'); 2]) {
            return Some(file_url::url_from_path(text, false));
        }
    }
    if flags & URL_APPLY_GUESSSCHEME != 0 {
        let guessed = PREFIXES.iter().find(|(prefix, _)| text.len() > prefix.len() && same(&text[..prefix.len()], prefix));
        if let Some((_, scheme)) = guessed {
            return Some(before(scheme));
        }
    }
    (flags & URL_APPLY_DEFAULT != 0).then(|| before(if text.starts_with(&[SLASH; 2]) { "http:" } else { "http://" }))
}

/// Two texts in StrCmpW's order: -1, 0 or 1.
fn compared(a: Vec<u16>, b: Vec<u16>) -> u64 {
    match collate::nls::compare(&a, &b, 0) {
        core::cmp::Ordering::Less => u64::MAX,
        core::cmp::Ordering::Equal => 0,
        core::cmp::Ordering::Greater => 1,
    }
}

/// HashData: `size` bytes that `data` makes, Pearson's hash with one more
/// start for each.
pub fn hash(data: &[u8], size: usize) -> Vec<u8> {
    let start = |at: usize| data.iter().rev().fold(at as u8, |hash, &byte| TABLE[usize::from(hash ^ byte)]);
    // (The 257th byte and the first start alike.)
    let first: Vec<u8> = (0..size.min(256)).map(start).collect();
    (0..size).map(|at| first[at % 256]).collect()
}

/// [`hash`] of guest memory into guest memory.
fn hash_to(memory: &mut dyn GuestMemory, data: Option<Vec<u8>>, out: u64, size: u32) -> u64 {
    // (Read before it is written: a buffer that is not there is no reason
    // to make up its bytes.)
    let there = out != 0 && memory.read_bytes_at(out, size as usize).is_some();
    let Some(data) = data.filter(|_| there) else { return E_INVALIDARG };
    let _ = memory.write_bytes_at(out, &hash(&data, size as usize));
    S_OK
}

/// Every address is taken whole: a 64-bit program's may be above 4 GiB
/// (#2007).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let wide = name.ends_with('W');
    let unit = if wide { 2 } else { 1 };
    let bytes_of = |units: &[u16]| units.iter().map(|&unit| unit as u8).collect::<Vec<u8>>();
    Some(match name {
        // (url, &PARSEDURL): the size of it, the scheme's address and
        // length, the suffix's, the scheme's number.
        "ParseURLA" | "ParseURLW" => {
            let x64 = memory.ptr_size() == 8;
            let (size, protocol, suffix_at, number) = if x64 { (40, 8, 24, 36) } else { (24, 4, 12, 20) };
            let after_pointer = u64::from(memory.ptr_size());
            if a[0] == 0 || a[1] == 0 || memory.read_u32_at(a[1]) != Some(size) {
                return Some(E_INVALIDARG);
            }
            let url = url_calls::read(memory, a[0], wide);
            let scheme = file_url::scheme(&url);
            let (start, end) = scheme.map_or((0, 0), |scheme| (suffix(&url, scheme), url.len()));
            let at = |index: usize| if scheme.is_some() { a[0] + index as u64 * unit } else { 0 };
            let _ = memory.write_ptr_at(a[1] + protocol, at(0));
            let _ = memory.write_u32_at(a[1] + protocol + after_pointer, scheme.unwrap_or(0) as u32);
            let _ = memory.write_ptr_at(a[1] + suffix_at, at(start));
            let _ = memory.write_u32_at(a[1] + suffix_at + after_pointer, (end - start) as u32);
            let _ = memory.write_u32_at(a[1] + number, scheme.map_or(0, |scheme| scheme_number(&String::from_utf16_lossy(&url[..scheme]))));
            if scheme.is_some() { S_OK } else { E_INVALID_SYNTAX }
        }
        "UrlGetLocationA" | "UrlGetLocationW" => {
            if a[0] == 0 {
                return Some(0);
            }
            let url = url_calls::read(memory, a[0], wide);
            location(&url).map_or(0, |at| a[0] + at as u64 * unit)
        }
        "UrlIsOpaqueA" | "UrlIsOpaqueW" | "UrlIsNoHistoryA" | "UrlIsNoHistoryW" => {
            if a[0] == 0 {
                return Some(0);
            }
            let url = String::from_utf16_lossy(&url_calls::read(memory, a[0], wide));
            if name.starts_with("UrlIsOpaque") {
                u64::from(netfx::url_is(&url, netfx::URLIS_OPAQUE))
            } else {
                // (A BOOL that is 4 for yes.)
                4 * u64::from(netfx::url_is(&url, netfx::URLIS_NOHISTORY))
            }
        }
        // (url, url, whether a slash at the end does not count)
        "UrlCompareA" | "UrlCompareW" => {
            match (a[0], a[1]) {
                (0, 0) => return Some(if wide { -2i64 as u64 } else { 0 }),
                (0, _) | (_, 0) if wide => return Some(-2i64 as u64),
                (0, _) => return Some(u64::MAX),
                (_, 0) => return Some(1),
                _ => {}
            }
            let [x, y] = [a[0], a[1]].map(|at| {
                let mut plain = url_text::unescape(&url_calls::read(memory, at, wide), 0);
                if a[2] as u32 != 0 && plain.last() == Some(&SLASH) {
                    plain.pop();
                }
                if wide { plain } else { unicode::cp_to_wide(unicode::ACP, &bytes_of(&plain)) }
            });
            compared(x, y)
        }
        // (url, out, its size in characters): what does not fit is cut.
        "UrlFixupW" => {
            if a[0] == 0 || a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let hkcu = ctx.shared.borrow().token.hkcu().join("\\");
            let known = |scheme: &str| scheme_number(scheme) != 0 || assoc_defaults::is_protocol(&hkcu, scheme);
            let room = a[2] as u32 as usize;
            let Some(fixed) = url_fixup::fixed(&unicode::read_wstr_at(memory, a[0]), room, known) else { return Some(S_FALSE) };
            if room > 0 {
                unicode::write_wide_at(memory, a[1], &fixed, true);
            }
            S_OK
        }
        // (text, out, &length, flags)
        "UrlApplySchemeA" | "UrlApplySchemeW" => {
            if a[..3].contains(&0) || memory.read_u32_at(a[2]).unwrap_or(0) == 0 {
                return Some(E_INVALIDARG);
            }
            let text = url_calls::read(memory, a[0], wide);
            let text = if wide { text } else { unicode::cp_to_wide(unicode::ACP, &bytes_of(&text)) };
            with_scheme(&text, a[3] as u32).map_or(S_FALSE, |url| url_calls::deliver_converted(memory, (a[1], a[2]), &url, wide))
        }
        // (data, its size, out, its size)
        "HashData" => {
            let data = if a[0] == 0 { None } else { memory.read_bytes_at(a[0], a[1] as u32 as usize) };
            hash_to(memory, data, a[2], a[3] as u32)
        }
        // (url, out, its size): of the text in the ANSI code page.
        "UrlHashA" | "UrlHashW" => {
            let text = (a[0] != 0).then(|| url_calls::read(memory, a[0], wide));
            let data = text.map(|text| if wide { unicode::wide_to_cp(unicode::ACP, &text) } else { bytes_of(&text) });
            hash_to(memory, data, a[1], a[2] as u32)
        }
        _ => return None,
    })
}

/// HashData's permutation, measured byte by byte (`hash-table`).
#[rustfmt::skip]
const TABLE: [u8; 256] = [
    0x01, 0x0E, 0x6E, 0x19, 0x61, 0xAE, 0x84, 0x77, 0x8A, 0xAA, 0x7D, 0x76, 0x1B, 0xE9, 0x8C, 0x33,
    0x57, 0xC5, 0xB1, 0x6B, 0xEA, 0xA9, 0x38, 0x44, 0x1E, 0x07, 0xAD, 0x49, 0xBC, 0x28, 0x24, 0x41,
    0x31, 0xD5, 0x68, 0xBE, 0x39, 0xD3, 0x94, 0xDF, 0x30, 0x73, 0x0F, 0x02, 0x43, 0xBA, 0xD2, 0x1C,
    0x0C, 0xB5, 0x67, 0x46, 0x16, 0x3A, 0x4B, 0x4E, 0xB7, 0xA7, 0xEE, 0x9D, 0x7C, 0x93, 0xAC, 0x90,
    0xB0, 0xA1, 0x8D, 0x56, 0x3C, 0x42, 0x80, 0x53, 0x9C, 0xF1, 0x4F, 0x2E, 0xA8, 0xC6, 0x29, 0xFE,
    0xB2, 0x55, 0xFD, 0xED, 0xFA, 0x9A, 0x85, 0x58, 0x23, 0xCE, 0x5F, 0x74, 0xFC, 0xC0, 0x36, 0xDD,
    0x66, 0xDA, 0xFF, 0xF0, 0x52, 0x6A, 0x9E, 0xC9, 0x3D, 0x03, 0x59, 0x09, 0x2A, 0x9B, 0x9F, 0x5D,
    0xA6, 0x50, 0x32, 0x22, 0xAF, 0xC3, 0x64, 0x63, 0x1A, 0x96, 0x10, 0x91, 0x04, 0x21, 0x08, 0xBD,
    0x79, 0x40, 0x4D, 0x48, 0xD0, 0xF5, 0x82, 0x7A, 0x8F, 0x37, 0x69, 0x86, 0x1D, 0xA4, 0xB9, 0xC2,
    0xC1, 0xEF, 0x65, 0xF2, 0x05, 0xAB, 0x7E, 0x0B, 0x4A, 0x3B, 0x89, 0xE4, 0x6C, 0xBF, 0xE8, 0x8B,
    0x06, 0x18, 0x51, 0x14, 0x7F, 0x11, 0x5B, 0x5C, 0xFB, 0x97, 0xE1, 0xCF, 0x15, 0x62, 0x71, 0x70,
    0x54, 0xE2, 0x12, 0xD6, 0xC7, 0xBB, 0x0D, 0x20, 0x5E, 0xDC, 0xE0, 0xD4, 0xF7, 0xCC, 0xC4, 0x2B,
    0xF9, 0xEC, 0x2D, 0xF4, 0x6F, 0xB6, 0x99, 0x88, 0x81, 0x5A, 0xD9, 0xCA, 0x13, 0xA5, 0xE7, 0x47,
    0xE6, 0x8E, 0x60, 0xE3, 0x3E, 0xB3, 0xF6, 0x72, 0xA2, 0x35, 0xA0, 0xD7, 0xCD, 0xB4, 0x2F, 0x6D,
    0x2C, 0x26, 0x1F, 0x95, 0x87, 0x00, 0xD8, 0x34, 0x3F, 0x17, 0x25, 0x45, 0x27, 0x75, 0x92, 0xB8,
    0xA3, 0xC8, 0xDE, 0xEB, 0xF8, 0xF3, 0xDB, 0x0A, 0x98, 0x83, 0x7B, 0xE5, 0xCB, 0x4C, 0x78, 0xD1,
];

#[cfg(test)]
#[path = "url_more_tests.rs"]
mod tests;
