//! The calls of UrlCanonicalize, UrlEscape, UrlUnescape, UrlCombine and
//! UrlGetPart, A and W (`url_text` has what they make of the text).
//! Measured (`urla2455.c`, testdata/urla2455-windows.txt, #2455):
//!
//! - The result goes to a buffer of `*length` characters: S_OK and the
//!   length without the terminating zero, or E_POINTER and the one needed
//!   with it, the buffer untouched. It may be the text's own buffer.
//! - NULL for anything, or a length of 0: E_INVALIDARG. UrlCombine alone
//!   takes a length of 0 (E_POINTER) and, W, no buffer (S_OK and the size
//!   needed when `*length` is enough).
//! - The A functions are the W ones through the ANSI code page, but give
//!   S_FALSE for an empty result; UrlEscapeA has no UTF-8 (E_NOTIMPL),
//!   nor has UrlUnescapeA (E_INVALIDARG), which works on the bytes: `%80`
//!   is the byte 80.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::url_text::{
    self, NoPart, URL_DONT_ESCAPE_EXTRA_INFO, URL_ESCAPE_ASCII_URI_COMPONENT, URL_ESCAPE_AS_UTF8, URL_ESCAPE_SPACES_ONLY, URL_UNESCAPE_INPLACE,
};
use crate::win32::{unicode, ApiContext, GuestMemory, GuestMemoryAt};

pub(super) const S_OK: u64 = 0;
pub(super) const S_FALSE: u64 = 1;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_POINTER: u64 = 0x8000_4003;
const E_FAIL: u64 = 0x8000_4005;
const E_UNEXPECTED: u64 = 0x8000_FFFF;
pub(super) const E_INVALIDARG: u64 = 0x8007_0057;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "UrlCanonicalizeA" | "UrlCanonicalizeW" | "UrlEscapeA" | "UrlEscapeW" | "UrlUnescapeA" | "UrlUnescapeW" => 4,
        "UrlCombineA" | "UrlCombineW" | "UrlGetPartA" | "UrlGetPartW" => 5,
        _ => return None,
    })
}

/// A program's text; an A function's bytes one to a unit.
pub(super) fn read(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u16> {
    if wide { unicode::read_wstr_at(memory, va) } else { crate::kernel::memory::read_long_cstr_at(memory, va).into_iter().map(u16::from).collect() }
}

fn write(memory: &mut dyn GuestMemory, va: u64, text: &[u16], wide: bool) {
    if wide {
        unicode::write_wide_at(memory, va, text, true);
    } else {
        let bytes: Vec<u8> = text.iter().map(|&unit| unit as u8).chain([0]).collect();
        let _ = memory.write_bytes_at(va, &bytes);
    }
}

/// `text`, in the function's own units, into the buffer.
fn deliver(memory: &mut dyn GuestMemory, (out, length): (u64, u64), text: &[u16], wide: bool) -> u64 {
    let room = memory.read_u32_at(length).unwrap_or(0) as usize;
    let needed = text.len() + 1;
    if room < needed || out == 0 {
        let _ = memory.write_u32_at(length, needed as u32);
        return if room >= needed && wide { S_OK } else { E_POINTER };
    }
    write(memory, out, text, wide);
    let _ = memory.write_u32_at(length, text.len() as u32);
    S_OK
}

/// [`deliver`] of a W function's result, in the ANSI code page for the A
/// one, which ends it at a zero and has no S_OK for an empty one.
pub(super) fn deliver_converted(memory: &mut dyn GuestMemory, buffer: (u64, u64), text: &[u16], wide: bool) -> u64 {
    if wide {
        return deliver(memory, buffer, text, true);
    }
    let bytes = unicode::wide_to_cp(unicode::ACP, text);
    let bytes: Vec<u16> = bytes.into_iter().take_while(|&byte| byte != 0).map(u16::from).collect();
    match deliver(memory, buffer, &bytes, false) {
        S_OK if bytes.is_empty() => S_FALSE,
        done => done,
    }
}

/// Every address is taken whole: a 64-bit program's may be above 4 GiB
/// (#2007).
pub fn call(_ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let wide = name.ends_with('W');
    let given = |memory: &mut dyn GuestMemory, va: u64| {
        let text = read(memory, va, wide);
        if wide { text } else { unicode::cp_to_wide(unicode::ACP, &text.iter().map(|&unit| unit as u8).collect::<Vec<u8>>()) }
    };
    // (text, out, &length): something is missing.
    let refused = |memory: &mut dyn GuestMemory| a[..3].contains(&0) || memory.read_u32_at(a[2]).unwrap_or(0) == 0;
    Some(match name {
        // (url, out, &length, flags)
        "UrlCanonicalizeA" | "UrlCanonicalizeW" => {
            if refused(memory) {
                return Some(E_INVALIDARG);
            }
            let (url, flags) = (given(memory, a[0]), a[3] as u32);
            let canonical = url_text::canonicalize(&url, flags);
            let done = deliver_converted(memory, (a[1], a[2]), &canonical, wide);
            if done == S_OK && canonical.is_empty() && flags & URL_ESCAPE_SPACES_ONLY != 0 { S_FALSE } else { done }
        }
        "UrlEscapeA" | "UrlEscapeW" => {
            let flags = a[3] as u32;
            if refused(memory) {
                return Some(E_INVALIDARG);
            }
            if !wide && flags & (URL_ESCAPE_AS_UTF8 | URL_ESCAPE_ASCII_URI_COMPONENT) != 0 {
                return Some(E_NOTIMPL);
            }
            let url = given(memory, a[0]);
            deliver_converted(memory, (a[1], a[2]), &url_text::escape(&url, flags), wide)
        }
        // (With URL_UNESCAPE_INPLACE the url alone, no length.)
        "UrlUnescapeA" | "UrlUnescapeW" => {
            let mut flags = a[3] as u32;
            let in_place = flags & URL_UNESCAPE_INPLACE != 0;
            if a[0] == 0 || (!in_place && refused(memory)) {
                return Some(E_INVALIDARG);
            }
            if !wide {
                if !in_place && flags & URL_ESCAPE_AS_UTF8 != 0 {
                    return Some(E_INVALIDARG);
                }
                flags &= !URL_ESCAPE_AS_UTF8;
            }
            let plain = url_text::unescape(&read(memory, a[0], wide), flags & (URL_ESCAPE_AS_UTF8 | URL_DONT_ESCAPE_EXTRA_INFO));
            // (A `%00` is refused by the W function, and ends the A one's
            // text; in place both stop there and fail.)
            let end = plain.iter().position(|&unit| unit == 0);
            let before = &plain[..end.unwrap_or(plain.len())];
            if !in_place {
                return Some(if wide && end.is_some() { E_INVALIDARG } else { deliver(memory, (a[1], a[2]), before, wide) });
            }
            if wide && end.is_some() {
                unicode::write_wide_at(memory, a[0], before, false);
            } else {
                write(memory, a[0], before, wide);
            }
            if end.is_some() { E_INVALIDARG } else { S_OK }
        }
        // (base, relative, out, &length, flags)
        "UrlCombineA" | "UrlCombineW" => {
            if a[0] == 0 || a[1] == 0 || a[3] == 0 {
                return Some(E_INVALIDARG);
            }
            let (base, relative, flags) = (given(memory, a[0]), given(memory, a[1]), a[4] as u32);
            let combined = url_text::combine(&base, &relative, flags);
            let done = deliver_converted(memory, (a[2], a[3]), &combined, wide);
            if done == S_OK && a[2] != 0 && combined.is_empty() && flags & URL_ESCAPE_SPACES_ONLY != 0 { S_FALSE } else { done }
        }
        // (url, out, &length, part, flags)
        "UrlGetPartA" | "UrlGetPartW" => {
            if refused(memory) {
                return Some(E_INVALIDARG);
            }
            let url = given(memory, a[0]);
            match url_text::get_part(&url, a[3] as u32, a[4] & 1 != 0) {
                Ok(part) => deliver_converted(memory, (a[1], a[2]), &part, wide),
                Err(NoPart::Missing) => E_INVALIDARG,
                Err(NoPart::NotOfScheme) => E_FAIL,
                Err(NoPart::Unknown) => E_UNEXPECTED,
            }
        }
        _ => return None,
    })
}
