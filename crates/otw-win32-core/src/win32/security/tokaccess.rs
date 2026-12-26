//! The access a token's handle was opened with, and what the calls on it
//! need (#2335). OTW gave every token handle every right.
//!
//! As measured on Windows (`scripts/windows-oracle/tokacc2335.c`, Server
//! 2025 and 2022, x64 and x86 alike; kept as
//! `testdata/tokacc2335-windows.txt`):
//!
//! - A token's rights are 0xF01FF. OpenProcessToken grants what was
//!   asked: GENERIC_READ 0x2001A, GENERIC_WRITE 0x201E0, GENERIC_EXECUTE
//!   0x20005, GENERIC_ALL and MAXIMUM_ALLOWED every right; asked for
//!   nothing or for a bit that is none of them (0x200, SYNCHRONIZE):
//!   ERROR_ACCESS_DENIED.
//! - DuplicateToken's handle has TOKEN_IMPERSONATE | TOKEN_QUERY;
//!   DuplicateTokenEx's what was asked, the source's when that is 0.
//! - GetTokenInformation needs TOKEN_QUERY, for TokenSource
//!   TOKEN_QUERY_SOURCE; DuplicateToken and DuplicateTokenEx
//!   TOKEN_DUPLICATE; AdjustTokenPrivileges TOKEN_ADJUST_PRIVILEGES;
//!   ImpersonateLoggedOnUser TOKEN_QUERY and TOKEN_DUPLICATE;
//!   CheckTokenMembership and AccessCheck TOKEN_QUERY; SetThreadToken
//!   TOKEN_IMPERSONATE; GetKernelObjectSecurity READ_CONTROL. Without:
//!   ERROR_ACCESS_DENIED. IsTokenRestricted needs none.
//!
//! The access is kept where a duplicate's is (`sync::access`): a token's
//! handle is one of `kobj`'s.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ApiContext;

/// TOKEN_ALL_ACCESS: every right of a token.
pub const TOKEN_ALL_ACCESS: u32 = 0x000F_01FF;
pub const TOKEN_DUPLICATE: u32 = 0x2;
pub const TOKEN_IMPERSONATE: u32 = 0x4;
pub const TOKEN_QUERY: u32 = 0x8;
const TOKEN_QUERY_SOURCE: u32 = 0x10;
const TOKEN_ADJUST_PRIVILEGES: u32 = 0x20;
const READ_CONTROL: u32 = 0x0002_0000;
/// GetTokenInformation's class TokenSource.
const TOKEN_SOURCE: u32 = 7;

/// What opening a token asking for `desired` grants; None:
/// ERROR_ACCESS_DENIED.
pub fn on_open(desired: u32) -> Option<u32> {
    const GENERIC: u32 = 0xF000_0000;
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    let plain = desired & !(GENERIC | MAXIMUM_ALLOWED);
    if plain & !TOKEN_ALL_ACCESS != 0 {
        return None;
    }
    let mut granted = plain;
    // (Read, write, execute, all and MAXIMUM_ALLOWED.)
    for (bit, rights) in [(0x8000_0000, 0x0002_001A), (0x4000_0000, 0x0002_01E0), (0x2000_0000, 0x0002_0005), (0x1000_0000 | MAXIMUM_ALLOWED, TOKEN_ALL_ACCESS)] {
        if desired & bit != 0 {
            granted |= rights;
        }
    }
    (granted != 0).then_some(granted)
}

/// The access of the process's token handle `handle`; None for a handle
/// that is no token's (a pseudo-handle too: it has every right).
pub fn granted(ctx: &ApiContext, handle: u32) -> Option<u32> {
    super::handles::target(ctx, handle)?;
    Some(crate::win32::sync::access::of(ctx, handle) & TOKEN_ALL_ACCESS)
}

/// The process's new token handle `handle` has `granted`.
pub fn keep(ctx: &ApiContext, handle: u32, granted: u32) {
    crate::win32::sync::access::set(ctx, handle, granted & TOKEN_ALL_ACCESS);
}

/// Whether `handle` is a token's without every right of `rights`.
pub fn lacks(ctx: &ApiContext, handle: u32, rights: u32) -> bool {
    granted(ctx, handle).is_some_and(|granted| granted & rights != rights)
}

/// The argument that is ADVAPI32's `name`'s token and the rights the call
/// needs on it.
fn needs(name: &str, args: &[u32]) -> Option<(usize, u32)> {
    Some(match name {
        "GetTokenInformation" => (0, if args.get(1) == Some(&TOKEN_SOURCE) { TOKEN_QUERY_SOURCE } else { TOKEN_QUERY }),
        "DuplicateToken" | "DuplicateTokenEx" => (0, TOKEN_DUPLICATE),
        "AdjustTokenPrivileges" => (0, TOKEN_ADJUST_PRIVILEGES),
        "ImpersonateLoggedOnUser" => (0, TOKEN_QUERY | TOKEN_DUPLICATE),
        "CheckTokenMembership" => (0, TOKEN_QUERY),
        "SetThreadToken" => (1, TOKEN_IMPERSONATE),
        "GetKernelObjectSecurity" => (0, READ_CONTROL),
        _ => return None,
    })
}

/// Whether ADVAPI32's `name` is refused (ERROR_ACCESS_DENIED) for want of
/// a right on its token's handle.
pub fn refused(ctx: &ApiContext, name: &str, args: &[u32]) -> bool {
    needs(name, args).is_some_and(|(at, rights)| args.get(at).is_some_and(|&handle| lacks(ctx, handle, rights)))
}

#[cfg(all(test, feature = "std"))]
#[path = "tokaccess_tests.rs"]
mod tests;
