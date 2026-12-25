//! What the .NET Framework 4 runtime (`clr.dll`, `mscoreei.dll`) asks of
//! Windows beyond what .NET 8's runtime does (`clr.rs`): SHLWAPI's URL
//! tests (assembly paths may be `file://` URLs).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "UrlIsW" | "UrlIsA" => 2,
        _ => return None,
    })
}

pub fn call(_ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    Some(match name {
        // (The URL whole: a 64-bit program's may be above 4 GiB, with a
        // low half of 0, #2028.)
        "UrlIsW" | "UrlIsA" => {
            if a[0] == 0 {
                return Some(0);
            }
            let text: Vec<u16> = if name == "UrlIsW" {
                unicode::read_wstr_at(memory, a[0])
            } else {
                crate::win32::read_cstr_at(memory, a[0]).into_iter().map(u16::from).collect()
            };
            u64::from(url_is(&String::from_utf16_lossy(&text), p(1)))
        }
        _ => return None,
    })
}

/// The scheme of a URL (`file` of `file:///C:/x`): letters, digits, `+`,
/// `-` and `.` before a colon, at least two of them (one letter and a
/// colon is a drive).
fn scheme(url: &str) -> Option<&str> {
    let colon = url.find(':')?;
    let scheme = &url[..colon];
    (scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
    .then_some(scheme)
}

/// `UrlIs`: whether `url` is of the kind `URLIS_*` asks about.
pub fn url_is(url: &str, kind: u32) -> bool {
    const URLIS_URL: u32 = 0;
    const URLIS_OPAQUE: u32 = 1;
    const URLIS_NOHISTORY: u32 = 2;
    const URLIS_FILEURL: u32 = 3;
    const URLIS_APPLIABLE: u32 = 4;
    const URLIS_DIRECTORY: u32 = 5;
    const URLIS_HASQUERY: u32 = 6;
    let scheme = scheme(url).map(str::to_ascii_lowercase);
    match kind {
        URLIS_URL => scheme.is_some(),
        // Schemes whose rest is no hierarchy of paths.
        URLIS_OPAQUE => scheme.is_some_and(|s| matches!(s.as_str(), "mailto" | "news" | "javascript" | "vbscript" | "about" | "shell")),
        URLIS_NOHISTORY => scheme.is_some_and(|s| matches!(s.as_str(), "about" | "javascript" | "vbscript" | "mailto" | "shell")),
        URLIS_FILEURL => scheme.as_deref() == Some("file"),
        URLIS_APPLIABLE => scheme.is_some(),
        URLIS_DIRECTORY => scheme.is_some() && url.ends_with('/'),
        URLIS_HASQUERY => scheme.is_some() && url.contains('?'),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;

    use super::*;

    #[test]
    fn url_is_tells_file_urls_from_paths() {
        // clr.dll asks of each assembly's code base.
        assert!(url_is("file:///C:/apps/hello/hello.exe", 3));
        assert!(url_is("FILE://server/share/a.dll", 3));
        assert!(!url_is("C:\\apps\\hello\\hello.exe", 3));
        assert!(!url_is("C:\\apps\\hello\\hello.exe", 0), "a drive is no scheme");
        assert!(url_is("http://example.com/a.dll", 0));
        assert!(!url_is("http://example.com/a.dll", 3));
        assert!(url_is("mailto:a@b", 1));
        assert!(!url_is("http://a/b", 1));
        assert!(url_is("http://a/b/", 5));
        assert!(url_is("http://a/b?c", 6));
        assert!(!url_is("\\\\server\\share\\a.dll", 0));
    }
}
