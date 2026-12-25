//! KERNEL32's GetPackagePathByFullName and GetPackagesByPackageFamily
//! (#2197: VS Code's Code.exe imports them; Chromium asks for the
//! packages of a family, e.g. to find a packaged app).
//!
//! As measured on Windows (`scripts/windows-oracle/vsc2197.c`, section
//! `pkg`, Server 2025 and 2022, x86 and x64 alike;
//! `testdata/vsc2197-windows.txt`), each returning an error code (the
//! last error left alone):
//!
//! - GetPackagePathByFullName(name, &length, path): a well-formed package
//!   full name (Name_Version_Architecture_ResourceId_PublisherId) that is
//!   not installed: ERROR_NOT_FOUND, the length left as it was; a name
//!   that is no full name, NULL, or no length: ERROR_INVALID_PARAMETER; an
//!   empty name: ERROR_MORE_DATA.
//! - GetPackagesByPackageFamily(family, &count, names, &length, buffer): a
//!   well-formed family name (Name_PublisherId) of which nothing is
//!   installed: ERROR_SUCCESS with count and length 0; a count or length
//!   that is not 0 without its array or buffer, a malformed or NULL name,
//!   no count or no length: ERROR_INVALID_PARAMETER (both left as they
//!   were); an empty name: ERROR_MORE_DATA.
//!
//! OTW installs no packages: every well-formed name is one not installed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::read_text_at;
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_SUCCESS: u64 = 0;
const ERROR_INVALID_PARAMETER: u64 = 87;
const ERROR_MORE_DATA: u64 = 234;
const ERROR_NOT_FOUND: u64 = 1168;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetPackagePathByFullName" => 3,
        "GetPackagesByPackageFamily" => 5,
        _ => return None,
    })
}

/// A package name's Name part: letters, digits, `.` and `-`, 3 to 50 of
/// them.
fn is_name(text: &str) -> bool {
    (3..=50).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}

/// A publisher id: 13 characters of Crockford's base 32, lower case.
fn is_publisher(text: &str) -> bool {
    text.len() == 13 && text.bytes().all(|b| b.is_ascii_digit() || (b.is_ascii_lowercase() && !matches!(b, b'i' | b'l' | b'o' | b'u')))
}

/// Whether `text` is a package family name (Name_PublisherId).
pub fn is_family_name(text: &str) -> bool {
    matches!(text.split('_').collect::<Vec<_>>().as_slice(), [name, publisher] if is_name(name) && is_publisher(publisher))
}

/// Whether `text` is a package full name
/// (Name_Version_Architecture_ResourceId_PublisherId).
pub fn is_full_name(text: &str) -> bool {
    let parts: Vec<&str> = text.split('_').collect();
    let [name, version, architecture, resource, publisher] = parts.as_slice() else { return false };
    let version_ok = version.split('.').count() == 4 && version.split('.').all(|n| n.parse::<u16>().is_ok());
    let architecture_ok = ["x86", "x64", "arm", "arm64", "neutral", "x86a64"].iter().any(|a| a.eq_ignore_ascii_case(architecture));
    let resource_ok = resource.is_empty() || is_name(resource) || resource.starts_with('~');
    is_name(name) && version_ok && architecture_ok && resource_ok && is_publisher(publisher)
}

pub fn call(_ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    if arg(0) == 0 {
        return Some(ERROR_INVALID_PARAMETER);
    }
    let text = read_text_at(memory, arg(0), true);
    Some(if name == "GetPackagePathByFullName" {
        if arg(1) == 0 {
            ERROR_INVALID_PARAMETER
        } else if text.is_empty() {
            ERROR_MORE_DATA
        } else if !is_full_name(&text) {
            ERROR_INVALID_PARAMETER
        } else {
            ERROR_NOT_FOUND
        }
    } else {
        let (count_at, names, length_at, buffer) = (arg(1), arg(2), arg(3), arg(4));
        if count_at == 0 || length_at == 0 {
            return Some(ERROR_INVALID_PARAMETER);
        }
        let count = memory.read_u32_at(count_at).unwrap_or(0);
        let length = memory.read_u32_at(length_at).unwrap_or(0);
        if text.is_empty() {
            ERROR_MORE_DATA
        } else if !is_family_name(&text) || (count != 0 && names == 0) || (length != 0 && buffer == 0) {
            ERROR_INVALID_PARAMETER
        } else {
            let _ = memory.write_u32_at(count_at, 0);
            let _ = memory.write_u32_at(length_at, 0);
            ERROR_SUCCESS
        }
    })
}

#[cfg(test)]
#[path = "packages_tests.rs"]
mod tests;
