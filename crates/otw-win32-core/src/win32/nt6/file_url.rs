//! `file:` URLs and paths, as SHLWAPI turns one into the other
//! (PathCreateFromUrlA/W, UrlCreateFromPathA/W) and as ShellExecute reads
//! them (`shellexec`). Measured (`fileurl2435.c`,
//! testdata/fileurl2435-windows.txt, #2435):
//!
//! - `%XX` is one UTF-16 unit (U+0000 to U+00FF), not a byte of UTF-8:
//!   `%C3%A9` is two characters. The other way only units up to U+00FF are
//!   escaped; the rest stay as they are, in a URL too.
//! - A `?` ends the path. A `#` belongs to the path's name, except after
//!   a name of [`PAGES`], where it starts a fragment.
//! - How many slashes follow `file:` says whether a drive, a server or a
//!   folder of the current drive is next; `localhost` is no server.
//! - The A functions are the W ones through the ANSI code page.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory, GuestMemoryAt};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_POINTER: u64 = 0x8000_4003;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;

const HASH: u16 = b'#' as u16;
const QUERY: u16 = b'?' as u16;
const COLON: u16 = b':' as u16;
const BAR: u16 = b'|' as u16;
const PERCENT: u16 = b'%' as u16;
const SLASH: u16 = b'/' as u16;
const BACKSLASH: u16 = b'\\' as u16;

/// The names whose `#` starts a fragment. (Not `.xhtml`, `.mht`, `.svg`.)
const PAGES: [&str; 5] = [".htm", ".html", ".xml", ".pdf", ".hta"];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PathCreateFromUrlA" | "PathCreateFromUrlW" | "UrlCreateFromPathA" | "UrlCreateFromPathW" => 4,
        "PathCreateFromUrlAlloc" => 3,
        _ => return None,
    })
}

/// (Every address whole: a 64-bit program's may be above 4 GiB, #2007.)
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let wide = name.ends_with('W');
    Some(match name {
        // (text, out, &length, reserved)
        "PathCreateFromUrlA" | "PathCreateFromUrlW" => converted(memory, wide, a, |url| path_from_url(&url).map(|path| (path, S_OK))),
        // (Already a URL: as it is.)
        "UrlCreateFromPathA" | "UrlCreateFromPathW" => {
            converted(memory, wide, a, |path| Some(if scheme(&path).is_some() { (path, S_FALSE) } else { (url_from_path(&path, false), S_OK) }))
        }
        // (url, &path, reserved): the path in LocalAlloc's memory, NULL
        // where there is none (#2455).
        "PathCreateFromUrlAlloc" => {
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            let path = if a[0] == 0 { None } else { path_from_url(&unicode::read_wstr_at(memory, a[0])) };
            let block = path.as_ref().map_or(0, |path| {
                let size = 2 * (path.len() as u32 + 1);
                let name = crate::kernel::pe::ImportName::ByName("LocalAlloc".into());
                crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &name, &[0, size], 0).map_or(0, |outcome| outcome.value)
            });
            let _ = memory.write_ptr_at(a[1], block.into());
            match path {
                None => E_INVALIDARG,
                Some(_) if block == 0 => E_OUTOFMEMORY,
                Some(path) => {
                    unicode::write_wide_at(memory, block.into(), &path, true);
                    S_OK
                }
            }
        }
        _ => return None,
    })
}

/// (text, out, &length, reserved): `text` put through `convert`, which
/// gives the result and the HRESULT it is given with.
fn converted(memory: &mut dyn GuestMemory, wide: bool, a: &[u64], convert: impl FnOnce(Vec<u16>) -> Option<(Vec<u16>, u64)>) -> u64 {
    let (text, out, length) = (a[0], a[1], a[2]);
    if text == 0 || out == 0 || length == 0 {
        return E_INVALIDARG;
    }
    let room = memory.read_u32_at(length).unwrap_or(0) as usize;
    if room == 0 {
        return E_INVALIDARG;
    }
    let text = if wide { unicode::read_wstr_at(memory, text) } else { unicode::cp_to_wide(unicode::ACP, &crate::kernel::memory::read_long_cstr_at(memory, text)) };
    let Some((result, done)) = convert(text) else { return E_INVALIDARG };
    // The length written, or with the terminating zero the one needed.
    if result.len() >= room {
        let _ = memory.write_u32_at(length, result.len() as u32 + 1);
        return E_POINTER;
    }
    if wide {
        unicode::write_wide_at(memory, out, &result, true);
    } else {
        let mut bytes = unicode::wide_to_cp(unicode::ACP, &result);
        bytes.push(0);
        let _ = memory.write_bytes_at(out, &bytes);
    }
    let _ = memory.write_u32_at(length, result.len() as u32);
    done
}

pub(super) fn is_slash(unit: u16) -> bool {
    unit == SLASH || unit == BACKSLASH
}

pub(super) fn same(units: &[u16], text: &str) -> bool {
    String::from_utf16_lossy(units).eq_ignore_ascii_case(text)
}

/// The length of a URL's scheme: letters, digits, `+`, `-` and `.` before a
/// colon, at least two (one is a drive).
pub(super) fn scheme(text: &[u16]) -> Option<usize> {
    let colon = text.iter().position(|&u| u == COLON)?;
    let of_scheme = |&u: &u16| u8::try_from(u).is_ok_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
    (colon >= 2 && text[..colon].iter().all(of_scheme)).then_some(colon)
}

/// Whether `text` starts with a drive, `C:` or `C|` (any letter there is).
pub(super) fn is_drive(text: &[u16]) -> bool {
    matches!(text, [letter, COLON | BAR, ..] if char::from_u32(u32::from(*letter)).is_some_and(char::is_alphabetic))
}

/// Where the fragment after a name of [`PAGES`] starts.
pub(super) fn page_fragment(text: &[u16]) -> Option<usize> {
    let ends_page = |name: &[u16]| PAGES.iter().any(|page| name.len() >= page.len() && same(&name[name.len() - page.len()..], page));
    (0..text.len()).find(|&at| text[at] == HASH && ends_page(&text[..at]))
}

/// A `file:` URL's text after the scheme, without query and fragment: the
/// slashes it starts with, counted, and the rest. None for another URL.
fn taken_apart(url: &[u16]) -> Option<(usize, &[u16])> {
    let after = scheme(url).filter(|&length| same(&url[..length], "file"))? + 1;
    let rest = &url[after..];
    let rest = &rest[..rest.iter().position(|&u| u == QUERY).unwrap_or(rest.len())];
    let rest = &rest[..page_fragment(rest).unwrap_or(rest.len())];
    let slashes = rest.iter().take_while(|&&u| is_slash(u)).count();
    Some((slashes, &rest[slashes..]))
}

/// Whether so many slashes come before a server's name.
pub(super) fn before_server(slashes: usize) -> bool {
    matches!(slashes, 2 | 4..=6)
}

/// Whether a `file:` URL names a folder by its spelling
/// (URLIS_DIRECTORY): it ends in a slash, or has nothing after its server.
pub fn names_folder(url: &[u16]) -> bool {
    taken_apart(url).is_some_and(|(slashes, rest)| match rest.last() {
        None => true,
        Some(&last) => is_slash(last) || (before_server(slashes) && !is_drive(rest) && !rest.iter().any(|&u| is_slash(u))),
    })
}

/// `%XX` as the unit it stands for.
fn unescaped(text: &[u16]) -> Vec<u16> {
    let digit = |at: usize| text.get(at).and_then(|&u| char::from_u32(u32::from(u))).and_then(|c| c.to_digit(16));
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        match (text[at], digit(at + 1), digit(at + 2)) {
            (PERCENT, Some(high), Some(low)) => {
                out.push((high * 16 + low) as u16);
                at += 3;
            }
            (unit, ..) => {
                out.push(unit);
                at += 1;
            }
        }
    }
    out
}

/// PathCreateFromUrl: the path a `file:` URL names (`C:\a b` of
/// `file:///C:/a%20b`, `\\server\share` of `file://server/share`; empty
/// for `file:///`). None for another URL, or with a `%00` in it.
pub fn path_from_url(url: &[u16]) -> Option<Vec<u16>> {
    let (slashes, rest) = taken_apart(url)?;
    // (What follows a `#` that is part of a name keeps its slashes.)
    let (rest, tail) = rest.split_at(rest.iter().position(|&u| u == HASH).unwrap_or(rest.len()));
    let mut out: Vec<u16> = Vec::new();
    let with_drive = |out: &mut Vec<u16>, path: &[u16]| {
        out.extend_from_slice(path);
        if is_drive(path) {
            let colon = out.len() - path.len() + 1;
            out[colon] = COLON;
        }
    };
    if rest.is_empty() && tail.is_empty() {
        return Some(out);
    }
    if is_drive(rest) && !matches!(slashes, 5 | 6) {
        with_drive(&mut out, rest);
    } else if before_server(slashes) {
        let (server, path) = rest.split_at(rest.iter().position(|&u| is_slash(u)).unwrap_or(rest.len()));
        if same(server, "localhost") && (tail.is_empty() || !path.is_empty()) {
            let path = &path[path.iter().take_while(|&&u| is_slash(u)).count()..];
            if !is_drive(path) && !(path.is_empty() && tail.is_empty()) {
                out.push(BACKSLASH);
            }
            with_drive(&mut out, path);
        } else {
            out.extend([BACKSLASH; 2]);
            out.extend_from_slice(server);
            // (A drive follows the server's name with nothing between.)
            let skipped = usize::from((path.len() == 1 && tail.is_empty()) || path.get(1..).is_some_and(is_drive));
            out.extend_from_slice(&path[skipped..]);
        }
    } else {
        if slashes > 0 {
            out.push(BACKSLASH);
        }
        out.extend_from_slice(rest);
    }
    out.iter_mut().filter(|u| **u == SLASH).for_each(|u| *u = BACKSLASH);
    out.extend(tail.iter().map(|&u| if u == BACKSLASH { SLASH } else { u }));
    let path = unescaped(&out);
    (!path.contains(&0)).then_some(path)
}

/// Whether a path's unit is escaped in its URL.
fn is_escaped(unit: u16) -> bool {
    matches!(unit, 0..=0x20 | 0x7F..=0xFF) || u8::try_from(unit).is_ok_and(|b| b"\"#%&<>?[]^`{|}".contains(&b))
}

/// UrlCreateFromPath: the URL of a path (`file:///C:/a%20b` of `C:\a b`;
/// `file:a` of a relative one). `keep_query`: as UrlCanonicalize makes it,
/// where a `?` stays as it is, a `#` after it is escaped, and no slash
/// follows a `.` or `..` that ends the path.
pub fn url_from_path(path: &[u16], keep_query: bool) -> Vec<u16> {
    let blank = |u: &u16| *u <= 0x20;
    let start = path.iter().position(|u| !blank(u)).unwrap_or(path.len());
    let end = path.iter().rposition(|u| !blank(u)).map_or(start, |last| last + 1);
    let path: Vec<u16> = path[start..end].iter().copied().filter(|u| !matches!(*u, 9 | 10 | 13)).collect();
    // A fragment, which stays as it is: after a page's name, or the first
    // `#` when a `?` comes before it.
    let first = path.iter().position(|&u| u == HASH || u == QUERY).filter(|&at| path[at] == QUERY && !keep_query);
    let after_query = first.and_then(|_| path.iter().position(|&u| u == HASH));
    let (path, fragment) = path.split_at(page_fragment(&path).or(after_query).unwrap_or(path.len()));
    let slashes = path.iter().take_while(|&&u| is_slash(u)).count();
    let mut rest = &path[slashes..];
    let mut url: Vec<u16> = "file:".encode_utf16().collect();
    let slash = |count: usize| core::iter::repeat_n(SLASH, count);
    let mut bare_server = false;
    if is_drive(rest) || matches!(slashes, 1 | 3) || (slashes > 0 && rest.is_empty()) {
        url.extend(slash(3));
    } else if slashes > 0 {
        url.extend(slash(2));
        let server = rest.iter().position(|&u| is_slash(u)).unwrap_or(rest.len());
        bare_server = server == rest.len();
        if same(&rest[..server], "localhost") {
            rest = &rest[server..];
        }
    }
    for &unit in rest {
        match unit {
            BACKSLASH => url.push(SLASH),
            QUERY if keep_query => url.push(unit),
            _ if is_escaped(unit) => url.extend(format!("%{unit:02X}").encode_utf16()),
            _ => url.push(unit),
        }
    }
    let last = rest.rsplit(|&u| is_slash(u)).next().unwrap_or_default();
    if bare_server || (!keep_query && (same(last, ".") || same(last, ".."))) {
        url.push(SLASH);
    }
    url.extend_from_slice(fragment);
    url
}

#[cfg(test)]
#[path = "file_url_tests.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::units as tests_units;
