//! The path functions of Windows 8 (`PathCch*`, api-ms-win-core-path):
//! where a path's root ends, joining two paths and making a path
//! canonical (`.` and `..` worked out). Python finds its standard library
//! with them. Results are HRESULTs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory, GuestMemoryAt};

const S_OK: u64 = 0;
const E_INVALIDARG: u64 = 0x8007_0057;
/// HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER).
const E_INSUFFICIENT_BUFFER: u64 = 0x8007_007A;
/// PATHCCH_MAX_CCH: the longest path the functions make.
const MAX_CCH: u64 = 0x8000;

const BACKSLASH: u16 = b'\\' as u16;
const SLASH: u16 = b'/' as u16;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PathCchSkipRoot" | "PathCchRemoveBackslash" | "PathCchAddBackslash" | "PathCchStripToRoot"
        | "PathCchRemoveFileSpec" | "PathIsUNCEx" => 2,
        "PathCchCanonicalize" | "PathCchAppend" => 3,
        "PathCchCombine" | "PathCchCanonicalizeEx" | "PathCchAppendEx" => 4,
        "PathCchCombineEx" => 5,
        "PathCchIsRoot" => 1,
        _ => return None,
    })
}

pub fn call(_ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    // The paths whole: a 64-bit program's may be above 4 GiB (#1963).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    let text = |memory: &mut dyn GuestMemory, va: u64| if va == 0 { Vec::new() } else { unicode::read_wstr_at(memory, va) };
    Some(match name {
        "PathCchSkipRoot" => {
            if w(0) == 0 || w(1) == 0 {
                return Some(E_INVALIDARG);
            }
            let path = text(memory, w(0));
            match root_length(&path) {
                Some(length) => {
                    let _ = memory.write_ptr_at(w(1), w(0) + 2 * length as u64);
                    S_OK
                }
                None => E_INVALIDARG,
            }
        }
        "PathCchIsRoot" => {
            let path = text(memory, w(0));
            u64::from(!path.is_empty() && root_length(&path).is_some_and(|n| n == path.len()))
        }
        "PathIsUNCEx" => {
            let path = text(memory, w(0));
            match unc_server(&path) {
                Some(at) => {
                    if w(1) != 0 {
                        let _ = memory.write_ptr_at(w(1), w(0) + 2 * at as u64);
                    }
                    1
                }
                None => 0,
            }
        }
        "PathCchCombine" | "PathCchCombineEx" | "PathCchAppend" | "PathCchAppendEx" => {
            // Combine(out, size, first, second[, flags]); Append(path,
            // size, more[, flags]) into the path itself.
            let append = name.starts_with("PathCchAppend");
            let (out, size) = (w(0), a[1]);
            let (first, second) = if append { (w(0), w(2)) } else { (w(2), w(3)) };
            if out == 0 || size == 0 || size > MAX_CCH {
                return Some(E_INVALIDARG);
            }
            let (first, second) = (text(memory, first), text(memory, second));
            put(memory, out, size, &canonical(&combine(&first, &second)))
        }
        "PathCchCanonicalize" | "PathCchCanonicalizeEx" => {
            let (out, size) = (w(0), a[1]);
            if out == 0 || size == 0 || size > MAX_CCH {
                return Some(E_INVALIDARG);
            }
            let path = text(memory, w(2));
            put(memory, out, size, &canonical(&path))
        }
        "PathCchRemoveBackslash" | "PathCchAddBackslash" | "PathCchStripToRoot" | "PathCchRemoveFileSpec" => {
            // (path, size): changed in place; S_FALSE (1) when nothing was.
            let (path_va, size) = (w(0), a[1]);
            if path_va == 0 || size == 0 {
                return Some(E_INVALIDARG);
            }
            let path = text(memory, path_va);
            let root = root_length(&path).unwrap_or(0);
            let changed = match name {
                "PathCchRemoveBackslash" => {
                    (path.len() > root && path.last() == Some(&BACKSLASH)).then(|| path[..path.len() - 1].to_vec())
                }
                "PathCchAddBackslash" => (path.last() != Some(&BACKSLASH)).then(|| [&path[..], &[BACKSLASH]].concat()),
                "PathCchStripToRoot" => {
                    if root == 0 {
                        return Some(E_INVALIDARG);
                    }
                    (path.len() > root).then(|| path[..root].to_vec())
                }
                _ => {
                    let cut = path[root..].iter().rposition(|&u| u == BACKSLASH).map(|i| root + i).unwrap_or(root);
                    (cut < path.len()).then(|| path[..cut.max(root)].to_vec())
                }
            };
            match changed {
                Some(new) => put(memory, path_va, size, &new),
                None => 1,
            }
        }
        _ => return None,
    })
}

/// Write `path` with its terminator if it fits in `size` units.
fn put(memory: &mut dyn GuestMemory, out: u64, size: u64, path: &[u16]) -> u64 {
    if path.len() as u64 >= size {
        unicode::write_wide_at(memory, out, &[], true);
        return E_INSUFFICIENT_BUFFER;
    }
    unicode::write_wide_at(memory, out, path, true);
    S_OK
}

fn is_separator(unit: u16) -> bool {
    unit == BACKSLASH || unit == SLASH
}

fn is_drive(path: &[u16]) -> bool {
    path.len() >= 2 && path[1] == b':' as u16 && (path[0] as u8 as char).is_ascii_alphabetic() && path[0] < 0x80
}

/// Where the server name of a UNC path starts (`\\server\share`,
/// `\\?\UNC\server\share`).
fn unc_server(path: &[u16]) -> Option<usize> {
    let long: Vec<u16> = "\\\\?\\UNC\\".encode_utf16().collect();
    if path.len() >= long.len() && path[..long.len()].eq_ignore_ascii_case_units(&long) {
        return Some(long.len());
    }
    let prefix: Vec<u16> = "\\\\?\\".encode_utf16().collect();
    if path.starts_with(&prefix) {
        return None;
    }
    (path.len() >= 2 && path[0] == BACKSLASH && path[1] == BACKSLASH).then_some(2)
}

trait FoldUnits {
    fn eq_ignore_ascii_case_units(&self, other: &[u16]) -> bool;
}

impl FoldUnits for [u16] {
    fn eq_ignore_ascii_case_units(&self, other: &[u16]) -> bool {
        let fold = |u: u16| if (b'a' as u16..=b'z' as u16).contains(&u) { u - 32 } else { u };
        self.len() == other.len() && self.iter().zip(other).all(|(&a, &b)| fold(a) == fold(b))
    }
}

/// How many units the root of `path` takes, its backslash included:
/// `C:\`, `C:`, `\`, `\\server\share\`, `\\?\C:\`, `\\?\UNC\server\share\`.
/// `None` for a relative path.
pub fn root_length(path: &[u16]) -> Option<usize> {
    let prefix: Vec<u16> = "\\\\?\\".encode_utf16().collect();
    if let Some(server) = unc_server(path) {
        // server, backslash, share, backslash
        let mut at = server;
        for part in 0..2 {
            while at < path.len() && path[at] != BACKSLASH {
                at += 1;
            }
            if at < path.len() && part == 1 {
                at += 1;
            } else if part == 0 {
                if at >= path.len() {
                    return Some(at);
                }
                at += 1;
            }
        }
        return Some(at);
    }
    let (skip, rest) = if path.starts_with(&prefix) { (prefix.len(), &path[prefix.len()..]) } else { (0, path) };
    if is_drive(rest) {
        let with_slash = rest.len() > 2 && is_separator(rest[2]);
        return Some(skip + if with_slash { 3 } else { 2 });
    }
    if skip == 0 && !path.is_empty() && is_separator(path[0]) {
        return Some(1);
    }
    None
}

/// `second` after `first`: `second` alone when it has a root of its own
/// (a lone backslash takes `first`'s drive).
pub fn combine(first: &[u16], second: &[u16]) -> Vec<u16> {
    if second.is_empty() {
        return first.to_vec();
    }
    if first.is_empty() {
        return second.to_vec();
    }
    match root_length(second) {
        Some(1) => {
            let root = root_length(first).unwrap_or(0);
            let drive = &first[..root.min(2).min(first.len())];
            if is_drive(drive) { [drive, second].concat() } else { second.to_vec() }
        }
        Some(_) => second.to_vec(),
        None => {
            let mut out = first.to_vec();
            if out.last().is_some_and(|&u| !is_separator(u)) {
                out.push(BACKSLASH);
            }
            out.extend_from_slice(second);
            out
        }
    }
}

/// `path` with `.` and `..` worked out and forward slashes made back ones;
/// `..` stops at the root. A trailing backslash stays.
pub fn canonical(path: &[u16]) -> Vec<u16> {
    let path: Vec<u16> = path.iter().map(|&u| if u == SLASH { BACKSLASH } else { u }).collect();
    let root = root_length(&path).unwrap_or(0);
    let mut out = path[..root].to_vec();
    let rest = &path[root..];
    let trailing = rest.last() == Some(&BACKSLASH);
    let mut parts: Vec<&[u16]> = Vec::new();
    for part in rest.split(|&u| u == BACKSLASH) {
        match part {
            [] => {}
            [0x2E] => {}
            [0x2E, 0x2E] => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            out.push(BACKSLASH);
        }
        out.extend_from_slice(part);
    }
    if trailing && !parts.is_empty() {
        out.push(BACKSLASH);
    }
    // A drive alone gets its backslash ("C:" from "C:\a\.." is "C:\").
    if out.len() == 2 && is_drive(&out) && root == 3 {
        out.push(BACKSLASH);
    }
    out
}

#[cfg(test)]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn w(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn s(units: &[u16]) -> String {
        String::from_utf16_lossy(units)
    }

    #[test]
    fn roots() {
        assert_eq!(root_length(&w("C:\\Python\\Lib")), Some(3));
        assert_eq!(root_length(&w("C:")), Some(2));
        assert_eq!(root_length(&w("\\x")), Some(1));
        assert_eq!(root_length(&w("\\\\server\\share\\x")), Some(15));
        assert_eq!(root_length(&w("\\\\server")), Some(8));
        assert_eq!(root_length(&w("\\\\?\\C:\\x")), Some(7));
        assert_eq!(root_length(&w("\\\\?\\UNC\\srv\\sh\\x")), Some(15));
        assert_eq!(root_length(&w("Lib\\os.py")), None);
        assert_eq!(root_length(&w("")), None);
    }

    #[test]
    fn combining_and_canonical_paths() {
        // Python joins its home with the standard library's zip.
        assert_eq!(s(&canonical(&combine(&w("C:\\Python"), &w("python312.zip")))), "C:\\Python\\python312.zip");
        assert_eq!(s(&canonical(&combine(&w("C:\\Python\\"), &w("Lib")))), "C:\\Python\\Lib");
        assert_eq!(s(&canonical(&combine(&w("C:\\Python"), &w("D:\\x")))), "D:\\x");
        assert_eq!(s(&canonical(&combine(&w("C:\\Python"), &w("\\x")))), "C:\\x");
        assert_eq!(s(&canonical(&w("C:\\a\\.\\b\\..\\c"))), "C:\\a\\c");
        assert_eq!(s(&canonical(&w("C:\\a\\..\\.."))), "C:\\");
        assert_eq!(s(&canonical(&w("C:/a/b/"))), "C:\\a\\b\\");
        assert_eq!(s(&canonical(&w("a\\..\\b"))), "b");
    }
}
