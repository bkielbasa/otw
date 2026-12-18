//! SHLWAPI's URL functions and the wide string functions beside them, as
//! the .NET Framework's assembly loader (Fusion, in `clr.dll`) uses them:
//! an application's base and each assembly's code base are `file://`
//! URLs, made from paths, combined, canonicalized, taken apart and turned
//! back into paths.
//!
//! What they do follows Windows': a DOS path canonicalizes to
//! `file:///C:/dir/file` (`file://C:\dir\file` with
//! `URL_FILE_USE_PATHURL`), `.` and `..` are worked out, spaces and unsafe
//! characters are escaped unless the caller asks for them unescaped.
//! Results go to a buffer of a given size: `S_OK` and the length written
//! (without the terminating zero), or `E_POINTER` and the size needed
//! (with it).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_POINTER: u64 = 0x8000_4003;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_FAIL: u64 = 0x8000_4005;

pub const URL_UNESCAPE: u32 = 0x1000_0000;
pub const URL_ESCAPE_UNSAFE: u32 = 0x2000_0000;
pub const URL_ESCAPE_SPACES_ONLY: u32 = 0x0400_0000;
pub const URL_DONT_SIMPLIFY: u32 = 0x0800_0000;
pub const URL_ESCAPE_PERCENT: u32 = 0x0000_1000;
pub const URL_FILE_USE_PATHURL: u32 = 0x0001_0000;
pub const URL_UNESCAPE_INPLACE: u32 = 0x0010_0000;
pub const URL_DONT_UNESCAPE_EXTRA_INFO: u32 = 0x0200_0000;
pub const URL_ESCAPE_SEGMENT_ONLY: u32 = 0x0000_2000;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PathIsURLW" | "PathRemoveBackslashW" | "StrToIntW" => 1,
        "StrCmpW" | "StrCmpIW" | "StrChrW" | "StrChrIW" | "StrCmpLogicalW" => 2,
        "StrCmpNW" | "StrCmpNIW" | "StrRChrW" => 3,
        "UrlCanonicalizeW" | "UrlUnescapeW" | "UrlEscapeW" | "PathCreateFromUrlW" | "UrlCreateFromPathW" => 4,
        "UrlGetPartW" | "UrlCombineW" => 5,
        _ => return None,
    })
}

/// A result string into (buffer, &length): S_OK, or E_POINTER with the
/// size needed.
fn deliver(memory: &mut dyn GuestMemory, out: u32, length: u32, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().collect();
    let room = memory.read_u32(length).unwrap_or(0) as usize;
    if units.len() + 1 > room || out == 0 {
        let _ = memory.write_u32(length, units.len() as u32 + 1);
        return E_POINTER;
    }
    unicode::write_wide(memory, out, &units, true);
    let _ = memory.write_u32(length, units.len() as u32);
    S_OK
}

pub fn call(_ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    let text = |memory: &mut dyn GuestMemory, va: u32| String::from_utf16_lossy(&unicode::read_wstr(memory, va));
    let units = |memory: &mut dyn GuestMemory, va: u32| unicode::read_wstr(memory, va);
    Some(match name {
        "PathIsURLW" => u64::from(p(0) != 0 && scheme(&text(memory, p(0))).is_some()),
        // CompareStringW's order in the user's locale (the I ones without
        // case; the N ones on the first `len` characters at most), -1 0 1;
        // -2 for a NULL string, as Windows' (#700).
        "StrCmpW" | "StrCmpIW" | "StrCmpNW" | "StrCmpNIW" => {
            if p(0) == 0 || p(1) == 0 {
                return Some((-2i64) as u64);
            }
            let (mut x, mut y) = (units(memory, p(0)), units(memory, p(1)));
            if name.starts_with("StrCmpN") {
                let n = p(2) as i32;
                if n <= 0 {
                    return Some(0);
                }
                x.truncate(n as usize);
                y.truncate(n as usize);
            }
            let flags = if name.contains('I') { crate::win32::collate::nls::NORM_IGNORECASE } else { 0 };
            match crate::win32::collate::nls::compare(&x, &y, flags) {
                core::cmp::Ordering::Less => u32::MAX as u64 | 0xFFFF_FFFF_0000_0000,
                core::cmp::Ordering::Equal => 0,
                core::cmp::Ordering::Greater => 1,
            }
        }
        // Explorer's order (#697): without case, with accents beside
        // their letters, digits as numbers ("file2" before "file10").
        "StrCmpLogicalW" => match crate::win32::collate::compare_logical(&text(memory, p(0)), &text(memory, p(1))) {
            core::cmp::Ordering::Less => u32::MAX as u64 | 0xFFFF_FFFF_0000_0000,
            core::cmp::Ordering::Equal => 0,
            core::cmp::Ordering::Greater => 1,
        },
        // (string, character): its first occurrence.
        "StrChrW" | "StrChrIW" => {
            if p(0) == 0 {
                return Some(0);
            }
            let s = units(memory, p(0));
            let wanted = p(1) as u16;
            let fold = |u: u16| if name == "StrChrIW" { unicode::case_map(u, false) } else { u };
            s.iter().position(|&u| fold(u) == fold(wanted)).map_or(0, |at| p(0) as u64 + 2 * at as u64)
        }
        // (start, end or NULL, character): its last occurrence before end.
        "StrRChrW" => {
            if p(0) == 0 {
                return Some(0);
            }
            let mut s = units(memory, p(0));
            if p(1) != 0 && p(1) >= p(0) {
                s.truncate(((p(1) - p(0)) / 2) as usize);
            }
            s.iter().rposition(|&u| u == p(2) as u16).map_or(0, |at| p(0) as u64 + 2 * at as u64)
        }
        "StrToIntW" => str_to_int(&text(memory, p(0))) as i64 as u64,
        // (path): the backslash ending it gone, unless it is a root; the
        // end of the path.
        "PathRemoveBackslashW" => {
            let mut path = units(memory, p(0));
            let root = path.len() == 3 && path[1] == b':' as u16;
            if path.last() == Some(&(b'\\' as u16)) && !root && path.len() > 1 {
                path.pop();
                let _ = memory.write_bytes(p(0) + 2 * path.len() as u32, &[0, 0]);
                p(0) as u64 + 2 * path.len() as u64
            } else {
                p(0) as u64 + 2 * path.len() as u64 - if path.is_empty() { 0 } else { 2 * u64::from(path.last() == Some(&(b'\\' as u16))) }
            }
        }
        // (url, out, &length, flags)
        "UrlCanonicalizeW" => {
            let url = text(memory, p(0));
            deliver(memory, p(1), p(2), &canonicalize(&url, p(3)))
        }
        "UrlEscapeW" => {
            let url = text(memory, p(0));
            deliver(memory, p(1), p(2), &escape(&url, p(3)))
        }
        "UrlUnescapeW" => {
            let url = text(memory, p(0));
            let plain = unescape(&url, p(3) & URL_DONT_UNESCAPE_EXTRA_INFO != 0);
            if p(3) & URL_UNESCAPE_INPLACE != 0 {
                let units: Vec<u16> = plain.encode_utf16().collect();
                unicode::write_wide(memory, p(0), &units, true);
                S_OK
            } else {
                deliver(memory, p(1), p(2), &plain)
            }
        }
        // (base, relative, out, &length, flags)
        "UrlCombineW" => {
            let (base, relative) = (text(memory, p(0)), text(memory, p(1)));
            deliver(memory, p(2), p(3), &combine(&base, &relative, p(4)))
        }
        // (url, out, &length, part, flags)
        "UrlGetPartW" => {
            let url = text(memory, p(0));
            match get_part(&url, p(3)) {
                Some(part) => deliver(memory, p(1), p(2), &part),
                None => {
                    if url.is_empty() || scheme(&url).is_none() {
                        E_INVALIDARG
                    } else {
                        deliver(memory, p(1), p(2), "");
                        E_FAIL
                    }
                }
            }
        }
        // (url, out, &length, reserved): a file URL's path.
        "PathCreateFromUrlW" => {
            let url = text(memory, p(0));
            match path_from_url(&url) {
                Some(path) => deliver(memory, p(1), p(2), &path),
                None => E_INVALIDARG,
            }
        }
        // (path, out, &length, reserved): S_FALSE for something already a URL.
        "UrlCreateFromPathW" => {
            let path = text(memory, p(0));
            if scheme(&path).is_some() {
                let result = deliver(memory, p(1), p(2), &path);
                return Some(if result == S_OK { S_FALSE } else { result });
            }
            deliver(memory, p(1), p(2), &canonicalize(&path, 0))
        }
        _ => return None,
    })
}

/// A URL's scheme (`file` of `file:///C:/x`): letters, digits, `+`, `-`
/// and `.` before a colon, at least two (one letter is a drive).
pub fn scheme(url: &str) -> Option<&str> {
    let colon = url.find(':')?;
    let scheme = &url[..colon];
    (scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
    .then_some(scheme)
}

/// `StrToInt`: an optional sign and the decimal digits that follow it.
pub fn str_to_int(text: &str) -> i32 {
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let value = digits.bytes().take_while(u8::is_ascii_digit).fold(0i32, |n, d| n.wrapping_mul(10).wrapping_add((d - b'0') as i32));
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

/// Whether `text` is a DOS path: `C:\...`, `C:/...` or `\\server\share`.
fn is_dos_path(text: &str) -> bool {
    let b = text.as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || text.starts_with("\\\\")
}

/// Characters a URL may not hold as they are.
fn unsafe_char(c: char) -> bool {
    !c.is_ascii() || c.is_ascii_control() || matches!(c, ' ' | '"' | '<' | '>' | '{' | '}' | '|' | '^' | '`' | '\\')
}

/// `UrlEscape`: unsafe characters (only spaces with
/// `URL_ESCAPE_SPACES_ONLY`; `%` too with `URL_ESCAPE_PERCENT`) as `%XX`
/// of their UTF-8 bytes. The query and fragment are left as they are; a
/// file URL's backslashes too.
pub fn escape(url: &str, flags: u32) -> String {
    let file = scheme(url).is_some_and(|s| s.eq_ignore_ascii_case("file"));
    let mut out = String::with_capacity(url.len());
    let mut extra = false;
    for c in url.chars() {
        if matches!(c, '?' | '#') && flags & URL_ESCAPE_SEGMENT_ONLY == 0 {
            extra = true;
        }
        let escape = !extra
            && if flags & URL_ESCAPE_SPACES_ONLY != 0 {
                c == ' '
            } else {
                (unsafe_char(c) && !(file && c == '\\')) || (c == '%' && flags & URL_ESCAPE_PERCENT != 0) || (flags & URL_ESCAPE_SEGMENT_ONLY != 0 && c == '/')
            };
        if escape {
            let mut bytes = [0u8; 4];
            for byte in c.encode_utf8(&mut bytes).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `UrlUnescape`: `%XX` sequences as the bytes they stand for (UTF-8);
/// with `keep_extra`, not in the query and fragment.
pub fn unescape(url: &str, keep_extra: bool) -> String {
    let bytes = url.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut at = 0;
    let mut extra = false;
    while at < bytes.len() {
        let b = bytes[at];
        if matches!(b, b'?' | b'#') {
            extra = true;
        }
        if b == b'%' && !(keep_extra && extra) && at + 2 < bytes.len() && bytes[at + 1].is_ascii_hexdigit() && bytes[at + 2].is_ascii_hexdigit() {
            let hex = core::str::from_utf8(&bytes[at + 1..at + 3]).unwrap_or("00");
            out.push(u8::from_str_radix(hex, 16).unwrap_or(0));
            at += 3;
        } else {
            out.push(b);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `.` and `..` segments of a URL's path worked out (never above its
/// root, `keep` bytes from its start: the scheme, authority and a drive).
fn simplify(url: &str, keep: usize) -> String {
    let (head, rest) = url.split_at(keep.min(url.len()));
    let (path, extra) = match rest.find(['?', '#']) {
        Some(at) => rest.split_at(at),
        None => (rest, ""),
    };
    let mut segments: Vec<&str> = Vec::new();
    let parts: Vec<&str> = path.split('/').collect();
    for (index, segment) in parts.iter().enumerate() {
        let last = index + 1 == parts.len();
        match *segment {
            "." => {
                if last {
                    segments.push("");
                }
            }
            ".." => {
                if segments.len() > 1 || (segments.len() == 1 && !segments[0].is_empty()) {
                    segments.pop();
                }
                if last {
                    segments.push("");
                }
            }
            other => segments.push(other),
        }
    }
    format!("{head}{}{extra}", segments.join("/"))
}

/// Where a URL's path starts: after `scheme://authority` (and a file
/// URL's drive, `/C:`), or after `scheme:`.
fn path_start(url: &str) -> usize {
    let Some(scheme) = scheme(url) else { return 0 };
    let after = scheme.len() + 1;
    if url[after..].starts_with("//") {
        let authority = url[after + 2..].find('/').map_or(url.len(), |at| after + 2 + at);
        let rest = &url[authority..];
        // file:///C:/ keeps its drive.
        let b = rest.as_bytes();
        if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && matches!(b[2], b':' | b'|') {
            return authority + 3;
        }
        authority
    } else {
        after
    }
}

/// `UrlCanonicalize`.
pub fn canonicalize(url: &str, flags: u32) -> String {
    let url = url.trim();
    let mut canonical = if is_dos_path(url) {
        // A path: a file URL of it.
        if flags & URL_FILE_USE_PATHURL != 0 {
            format!("file://{url}")
        } else if let Some(unc) = url.strip_prefix("\\\\") {
            format!("file://{}", unc.replace('\\', "/"))
        } else {
            format!("file:///{}", url.replace('\\', "/"))
        }
    } else if let Some(scheme) = scheme(url) {
        let rest = &url[scheme.len()..];
        let mut text = format!("{}{rest}", scheme.to_ascii_lowercase());
        if scheme.eq_ignore_ascii_case("file") && flags & URL_FILE_USE_PATHURL == 0 {
            // file:C:\x, file://C:\x and file:///C:\x: one form.
            let path = text["file:".len()..].trim_start_matches(['/', '\\']).to_owned();
            let b = path.as_bytes();
            let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && matches!(b[1], b':' | b'|');
            text = if drive {
                format!("file:///{}", path.replace('\\', "/"))
            } else if rest.starts_with("//") || rest.starts_with("\\\\") {
                format!("file://{}", path.replace('\\', "/"))
            } else {
                text.replace('\\', "/")
            };
        }
        text
    } else {
        url.to_owned()
    };
    if flags & URL_DONT_SIMPLIFY == 0 && scheme(&canonical).is_some() && !canonical.contains('\\') {
        canonical = simplify(&canonical, path_start(&canonical));
    }
    if flags & URL_UNESCAPE != 0 {
        unescape(&canonical, flags & URL_DONT_UNESCAPE_EXTRA_INFO != 0)
    } else if flags & (URL_ESCAPE_SPACES_ONLY | URL_ESCAPE_UNSAFE | URL_ESCAPE_PERCENT) != 0 {
        escape(&canonical, flags)
    } else {
        // Spaces and unsafe characters are escaped by default.
        escape(&canonical, 0)
    }
}

/// `UrlCombine`: `relative` taken against `base`, canonicalized.
pub fn combine(base: &str, relative: &str, flags: u32) -> String {
    if scheme(relative).is_some() || is_dos_path(relative) || base.is_empty() {
        return canonicalize(relative, flags);
    }
    let base = canonicalize(base, flags & !(URL_UNESCAPE | URL_ESCAPE_SPACES_ONLY | URL_ESCAPE_UNSAFE));
    let start = path_start(&base);
    let joined = if relative.starts_with('/') || relative.starts_with('\\') {
        // From the root: the scheme, authority (and drive) of the base.
        format!("{}{}", &base[..start], relative.replace('\\', "/"))
    } else if relative.is_empty() {
        base.clone()
    } else {
        let without_extra = &base[..base.find(['?', '#']).unwrap_or(base.len())];
        let folder = without_extra.rfind('/').filter(|&at| at + 1 >= start).map_or(without_extra.len(), |at| at + 1);
        let separator = if folder == without_extra.len() && !without_extra.ends_with('/') { "/" } else { "" };
        format!("{}{separator}{}", &without_extra[..folder], relative.replace('\\', "/"))
    };
    canonicalize(&joined, flags)
}

/// `UrlGetPart`: URL_PART_SCHEME (1), _HOSTNAME (2), _USERNAME (3),
/// _PASSWORD (4), _PORT (5), _QUERY (6). None when the URL has no such
/// part.
pub fn get_part(url: &str, part: u32) -> Option<String> {
    let scheme = scheme(url)?;
    if part == 1 {
        return Some(scheme.to_owned());
    }
    let rest = &url[scheme.len() + 1..];
    if part == 6 {
        return rest.find('?').map(|at| rest[at + 1..rest.find('#').unwrap_or(rest.len()).max(at + 1)].to_owned());
    }
    let authority = rest.strip_prefix("//")?;
    let authority = &authority[..authority.find(['/', '?', '#']).unwrap_or(authority.len())];
    let (user_info, host_port) = match authority.rfind('@') {
        Some(at) => (Some(&authority[..at]), &authority[at + 1..]),
        None => (None, authority),
    };
    let (host, port) = match host_port.rfind(':') {
        Some(at) => (&host_port[..at], Some(&host_port[at + 1..])),
        None => (host_port, None),
    };
    match part {
        2 => Some(host.to_owned()),
        3 => user_info.map(|u| u.split(':').next().unwrap_or("").to_owned()),
        4 => user_info.and_then(|u| u.split_once(':').map(|(_, p)| p.to_owned())),
        5 => port.map(str::to_owned),
        _ => None,
    }
}

/// `PathCreateFromUrl`: a file URL's path (`file:///C:/a%20b` is
/// `C:\a b`, `file://server/share` is `\\server\share`).
pub fn path_from_url(url: &str) -> Option<String> {
    let scheme = scheme(url)?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let rest = unescape(&url[scheme.len() + 1..], false);
    let rest = rest.replace('/', "\\");
    let trimmed = rest.trim_start_matches('\\');
    let b = trimmed.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && matches!(b[1], b':' | b'|') {
        let mut path = trimmed.to_owned();
        path.replace_range(1..2, ":");
        return Some(path);
    }
    if let Some(unc) = rest.strip_prefix("\\\\") {
        if unc.to_ascii_lowercase().starts_with("localhost\\") {
            return Some(unc["localhost\\".len()..].to_owned());
        }
        return Some(format!("\\\\{unc}"));
    }
    Some(rest)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    #[test]
    fn str_cmp_logical_sorts_as_explorer() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let mut cmp = |a: &str, b: &str| {
            unicode::write_wide(&mut memory, 0x1000, &a.encode_utf16().collect::<Vec<_>>(), true);
            unicode::write_wide(&mut memory, 0x2000, &b.encode_utf16().collect::<Vec<_>>(), true);
            call(&ctx, &mut memory, "StrCmpLogicalW", &[0x1000, 0x2000]).unwrap() as u32 as i32
        };
        assert_eq!(cmp("file2.txt", "file10.txt"), -1);
        assert_eq!(cmp("ÉCOLE.doc", "egg.txt"), -1);
        assert_eq!(cmp("Żółw.txt", "zebra.txt"), 1);
        assert_eq!(cmp("README", "readme"), 0);
        assert_eq!(arg_count("StrCmpLogicalW"), Some(2));
    }

    /// #700: StrCmpW, StrCmpIW and the N ones compare as CompareStringW
    /// (Windows' shlwapi): "a" before "B", É with E, "co-op" after "coop".
    #[test]
    fn str_cmp_compares_as_compare_string() {
        let ctx = ApiContext::default();
        let mut memory = crate::win32::nt6::testing::Sparse::new(4);
        let mut cmp = |name: &str, a: &str, b: &str, n: u64| {
            unicode::write_wide(&mut memory, 0x1000, &a.encode_utf16().collect::<Vec<_>>(), true);
            unicode::write_wide(&mut memory, 0x2000, &b.encode_utf16().collect::<Vec<_>>(), true);
            call(&ctx, &mut memory, name, &[0x1000, 0x2000, n]).unwrap() as u32 as i32
        };
        assert_eq!(cmp("StrCmpW", "a", "B", 0), -1);
        assert_eq!(cmp("StrCmpW", "a", "A", 0), -1);
        assert_eq!(cmp("StrCmpIW", "a", "A", 0), 0);
        assert_eq!(cmp("StrCmpIW", "\u{C9}clair", "zebra", 0), -1);
        assert_eq!(cmp("StrCmpW", "co-op", "coop", 0), 1);
        assert_eq!(cmp("StrCmpNW", "abcX", "abcY", 3), 0);
        assert_eq!(cmp("StrCmpNIW", "ABCx", "abcy", 4), -1);
        assert_eq!(call(&ctx, &mut crate::win32::nt6::testing::Sparse::new(4), "StrCmpW", &[0, 0x2000]).unwrap() as u32 as i32, -2, "NULL");
    }

    #[test]
    fn a_path_canonicalizes_to_a_file_url() {
        // An application's base, as clr.dll's assembly loader makes it.
        assert_eq!(canonicalize("C:\\apps\\hello\\", 0), "file:///C:/apps/hello/");
        assert_eq!(canonicalize("C:\\Program Files\\App\\a.dll", 0), "file:///C:/Program%20Files/App/a.dll");
        assert_eq!(canonicalize("C:\\Program Files\\App\\a.dll", URL_UNESCAPE), "file:///C:/Program Files/App/a.dll");
        assert_eq!(canonicalize("C:\\apps\\a.dll", URL_FILE_USE_PATHURL), "file://C:\\apps\\a.dll");
        assert_eq!(canonicalize("\\\\server\\share\\a.dll", 0), "file://server/share/a.dll");
        assert_eq!(canonicalize("file://C:\\apps\\x.exe", 0), "file:///C:/apps/x.exe");
        assert_eq!(canonicalize("FILE:///C:/a/./b/../c.dll", 0), "file:///C:/a/c.dll");
        assert_eq!(canonicalize("file:///C:/../../x", 0), "file:///C:/x", "never above the drive");
        assert_eq!(canonicalize("http://h/a/b/../c?x=a b", 0), "http://h/a/c?x=a b");
        assert_eq!(canonicalize("http://h/a b", URL_ESCAPE_SPACES_ONLY), "http://h/a%20b");
    }

    #[test]
    fn urls_combine_against_their_base() {
        assert_eq!(combine("file:///C:/apps/hello/", "hello.exe", 0), "file:///C:/apps/hello/hello.exe");
        assert_eq!(combine("file:///C:/apps/hello/hello.exe", "lib/a.dll", 0), "file:///C:/apps/hello/lib/a.dll");
        assert_eq!(combine("file:///C:/apps/hello/", "../other/b.dll", 0), "file:///C:/apps/other/b.dll");
        assert_eq!(combine("file:///C:/apps/hello/", "/x.dll", 0), "file:///C:/x.dll");
        assert_eq!(combine("http://h/a/b", "c", 0), "http://h/a/c");
        assert_eq!(combine("file:///C:/apps/", "D:\\x.dll", 0), "file:///D:/x.dll");
    }

    #[test]
    fn file_urls_turn_back_into_paths() {
        assert_eq!(path_from_url("file:///C:/Program%20Files/App/a.dll").as_deref(), Some("C:\\Program Files\\App\\a.dll"));
        assert_eq!(path_from_url("file://C:\\apps\\a.dll").as_deref(), Some("C:\\apps\\a.dll"));
        assert_eq!(path_from_url("file:///C|/apps/a.dll").as_deref(), Some("C:\\apps\\a.dll"));
        assert_eq!(path_from_url("file://server/share/a.dll").as_deref(), Some("\\\\server\\share\\a.dll"));
        assert_eq!(path_from_url("http://h/a"), None);
    }

    /// A 32-bit caller reaches the same code (#444: the 32-bit clr.dll
    /// turns its program's codebase back into a path; a 32-bit stub that
    /// answered E_INVALIDARG failed the program's load with it).
    #[test]
    fn a_32_bit_caller_turns_a_file_url_into_a_path() {
        struct Flat(Vec<u8>);
        impl GuestMemory for Flat {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
                Some(())
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.write_bytes(va, &value.to_le_bytes())
            }
        }
        let ctx = crate::win32::ApiContext::default();
        let mut memory = Flat(vec![0; 0x2000]);
        let url: Vec<u16> = "file:///C:/apps/hello32/hello32.exe".encode_utf16().collect();
        unicode::write_wide(&mut memory, 0x100, &url, true);
        let _ = memory.write_u32(0x10, 260);
        // No 32-bit handler of its own: the shared code, by `x86`.
        assert_eq!(crate::win32::modern::arg_count("PathCreateFromUrlW"), None);
        assert!(crate::win32::x86::serves("SHLWAPI.dll", "PathCreateFromUrlW"));
        let outcome = crate::win32::x86::call(&ctx, &mut memory, "SHLWAPI.dll", "PathCreateFromUrlW", &[0x100, 0x400, 0x10, 0]).unwrap();
        assert_eq!((outcome.value, outcome.arg_count), (0, 4));
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut memory, 0x400)), "C:\\apps\\hello32\\hello32.exe");
    }

    #[test]
    fn urls_are_taken_apart() {
        let url = "http://user:pw@host.example:8080/a/b?q=1#f";
        assert_eq!(get_part(url, 1).as_deref(), Some("http"));
        assert_eq!(get_part(url, 2).as_deref(), Some("host.example"));
        assert_eq!(get_part(url, 3).as_deref(), Some("user"));
        assert_eq!(get_part(url, 4).as_deref(), Some("pw"));
        assert_eq!(get_part(url, 5).as_deref(), Some("8080"));
        assert_eq!(get_part(url, 6).as_deref(), Some("q=1"));
        assert_eq!(get_part("file:///C:/a", 2).as_deref(), Some(""));
        assert_eq!(get_part("C:\\a", 1), None);
    }

    #[test]
    fn escapes_and_strings() {
        assert_eq!(escape("file:///C:/a b/c%d", 0), "file:///C:/a%20b/c%d");
        assert_eq!(escape("file:///C:/a b/c%d", URL_ESCAPE_PERCENT), "file:///C:/a%20b/c%25d");
        assert_eq!(unescape("a%20b%2fc?x=%20", true), "a b/c?x=%20");
        assert_eq!(unescape("a%20b%2fc?x=%20", false), "a b/c?x= ");
        assert_eq!(unescape("100%", false), "100%");
        assert_eq!(str_to_int("-42abc"), -42);
        assert_eq!(str_to_int("+7"), 7);
        assert_eq!(str_to_int(" 5"), 0, "no blanks skipped");
        assert!(scheme("C:\\x").is_none());
        assert_eq!(scheme("file:///C:/x"), Some("file"));
    }
}
