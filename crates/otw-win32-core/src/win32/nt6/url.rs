//! The wide string functions of SHLWAPI that the .NET Framework's assembly
//! loader (Fusion, in `clr.dll`) uses beside its URL functions
//! (`url_calls`, `file_url`), and whether a string is a URL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "PathIsURLW" | "PathRemoveBackslashW" => 1,
        "StrCmpW" | "StrCmpIW" | "StrChrW" | "StrChrIW" | "StrCmpLogicalW" => 2,
        "StrCmpNW" | "StrCmpNIW" | "StrRChrW" => 3,
        _ => return None,
    })
}

pub fn call(_ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    // (Values cut; every string's address whole, `w`: a 64-bit program's
    // may be above 4 GiB, #2007.)
    let p = |i: usize| a[i] as u32;
    let w = |i: usize| a[i];
    let text = |memory: &mut dyn GuestMemory, va: u64| String::from_utf16_lossy(&unicode::read_wstr_at(memory, va));
    let units = |memory: &mut dyn GuestMemory, va: u64| unicode::read_wstr_at(memory, va);
    Some(match name {
        "PathIsURLW" => u64::from(w(0) != 0 && scheme(&text(memory, w(0))).is_some()),
        // CompareStringW's order in the user's locale (the I ones without
        // case; the N ones on the first `len` characters at most), -1 0 1;
        // -2 for a NULL string, as Windows' (#700).
        "StrCmpW" | "StrCmpIW" | "StrCmpNW" | "StrCmpNIW" => {
            if w(0) == 0 || w(1) == 0 {
                return Some((-2i64) as u64);
            }
            let (mut x, mut y) = (units(memory, w(0)), units(memory, w(1)));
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
        "StrCmpLogicalW" => match crate::win32::collate::compare_logical(&text(memory, w(0)), &text(memory, w(1))) {
            core::cmp::Ordering::Less => u32::MAX as u64 | 0xFFFF_FFFF_0000_0000,
            core::cmp::Ordering::Equal => 0,
            core::cmp::Ordering::Greater => 1,
        },
        // (string, character): its first occurrence.
        "StrChrW" | "StrChrIW" => {
            if w(0) == 0 {
                return Some(0);
            }
            let s = units(memory, w(0));
            let wanted = p(1) as u16;
            let fold = |u: u16| if name == "StrChrIW" { unicode::case_map(u, false) } else { u };
            s.iter().position(|&u| fold(u) == fold(wanted)).map_or(0, |at| w(0) + 2 * at as u64)
        }
        // (start, end or NULL, character): its last occurrence before end.
        "StrRChrW" => {
            if w(0) == 0 {
                return Some(0);
            }
            let mut s = units(memory, w(0));
            if w(1) != 0 && w(1) >= w(0) {
                s.truncate(((w(1) - w(0)) / 2) as usize);
            }
            s.iter().rposition(|&u| u == p(2) as u16).map_or(0, |at| w(0) + 2 * at as u64)
        }
        // (path): the backslash ending it gone, unless it is a root; the
        // end of the path.
        "PathRemoveBackslashW" => {
            let mut path = units(memory, w(0));
            let root = path.len() == 3 && path[1] == b':' as u16;
            if path.last() == Some(&(b'\\' as u16)) && !root && path.len() > 1 {
                path.pop();
                let _ = memory.write_bytes_at(w(0) + 2 * path.len() as u64, &[0, 0]);
                w(0) + 2 * path.len() as u64
            } else {
                w(0) + 2 * path.len() as u64 - if path.is_empty() { 0 } else { 2 * u64::from(path.last() == Some(&(b'\\' as u16))) }
            }
        }
        _ => return None,
    })
}

/// A URL's scheme (`file` of `file:///C:/x`): letters, digits, `+`, `-`
/// and `.` before a colon, in any order, at least two (one letter is a
/// drive).
pub fn scheme(url: &str) -> Option<&str> {
    let colon = url.find(':')?;
    let scheme = &url[..colon];
    (scheme.len() >= 2
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
    .then_some(scheme)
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
    fn a_scheme_is_told_from_a_drive() {
        assert!(scheme("C:\\x").is_none());
        assert_eq!(scheme("file:///C:/x"), Some("file"));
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
}
