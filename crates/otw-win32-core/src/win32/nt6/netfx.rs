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

pub const URLIS_OPAQUE: u32 = 1;
pub const URLIS_NOHISTORY: u32 = 2;

/// `UrlIs`: whether `url` is of the kind `URLIS_*` asks about (measured,
/// testdata/fileurl2435-windows.txt, #2435).
pub fn url_is(url: &str, kind: u32) -> bool {
    const URLIS_URL: u32 = 0;
    const URLIS_FILEURL: u32 = 3;
    const URLIS_APPLIABLE: u32 = 4;
    const URLIS_DIRECTORY: u32 = 5;
    const URLIS_HASQUERY: u32 = 6;
    let Some(scheme) = super::url::scheme(url) else { return false };
    let rest = &url[scheme.len() + 1..];
    let scheme = scheme.to_ascii_lowercase();
    let scheme = scheme.as_str();
    // Schemes whose rest is no hierarchy of paths.
    let opaque = matches!(scheme, "mailto" | "javascript" | "vbscript" | "about" | "shell" | "knownfolder");
    match kind {
        URLIS_URL => true,
        URLIS_OPAQUE => opaque,
        URLIS_NOHISTORY => matches!(scheme, "about" | "javascript" | "vbscript" | "res" | "mk"),
        URLIS_FILEURL => scheme == "file",
        // (No text it was asked of, `www.example.com` neither.)
        URLIS_APPLIABLE => false,
        URLIS_DIRECTORY if scheme == "file" => super::file_url::names_folder(&url.encode_utf16().collect::<Vec<u16>>()),
        URLIS_DIRECTORY => names_folder(scheme, if opaque { rest } else { &rest[..rest.find(['?', '#']).unwrap_or(rest.len())] }),
        // (An empty one is none.)
        URLIS_HASQUERY => !opaque && rest.split_once('?').is_some_and(|(_, query)| !query.is_empty() && !query.starts_with('#')),
        _ => false,
    }
}

/// Whether `rest`, a URL's after its scheme and without query and
/// fragment, names a folder: nothing, a server alone, or a path from the
/// root that ends in a slash.
fn names_folder(scheme: &str, rest: &str) -> bool {
    let slash = ['/', '\\'];
    let path = if scheme == "mk" { rest.strip_prefix('@') } else { rest.strip_prefix("//") };
    rest.is_empty() || path.is_some_and(|path| !path.contains(slash)) || ((scheme == "mk" || rest.starts_with(slash)) && rest.ends_with(slash))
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
