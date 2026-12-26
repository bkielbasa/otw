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

const GENERIC: u32 = 0xF000_0000;
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
const ACCESS_SYSTEM_SECURITY: u32 = 0x0100_0000;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_PRIVILEGE_NOT_HELD: u32 = 1314;
/// What a token's handle may have: its rights and SYNCHRONIZE, which
/// DuplicateTokenEx grants when asked (#2371).
const HANDLE_RIGHTS: u32 = 0x001F_01FF;

/// What the generic rights and MAXIMUM_ALLOWED among `desired` are of a
/// token's: read, write, execute, all.
fn mapped(desired: u32) -> u32 {
    let mut granted = 0;
    for (bit, rights) in [(0x8000_0000, 0x0002_001A), (0x4000_0000, 0x0002_01E0), (0x2000_0000, 0x0002_0005), (0x1000_0000 | MAXIMUM_ALLOWED, TOKEN_ALL_ACCESS)] {
        if desired & bit != 0 {
            granted |= rights;
        }
    }
    granted
}

/// What opening a token asking for `desired` grants (OpenProcessToken,
/// OpenThreadToken and NTDLL's four, `obj2369.c`), or the error:
/// ERROR_PRIVILEGE_NOT_HELD for ACCESS_SYSTEM_SECURITY, else
/// ERROR_ACCESS_DENIED.
pub fn on_open(desired: u32) -> Result<u32, u32> {
    if desired & ACCESS_SYSTEM_SECURITY != 0 {
        return Err(ERROR_PRIVILEGE_NOT_HELD);
    }
    let plain = desired & !(GENERIC | MAXIMUM_ALLOWED);
    if plain & !TOKEN_ALL_ACCESS != 0 {
        return Err(ERROR_ACCESS_DENIED);
    }
    match plain | mapped(desired) {
        0 => Err(ERROR_ACCESS_DENIED),
        granted => Ok(granted),
    }
}

/// What DuplicateTokenEx asked for `desired` grants its new handle, the
/// source's handle having `source` (#2371, `obj2369.c`'s "dup-ex"
/// lines): the source's when nothing is asked; else what is asked of a
/// token's rights and the standard ones (SYNCHRONIZE too, and rights the
/// source's handle has not), the bits that are no right dropped (a
/// handle with none may come of it), every right of a token for
/// MAXIMUM_ALLOWED whatever is asked with it. ACCESS_SYSTEM_SECURITY:
/// ERROR_PRIVILEGE_NOT_HELD.
pub fn on_duplicate(source: u32, desired: u32) -> Result<u32, u32> {
    if desired & ACCESS_SYSTEM_SECURITY != 0 {
        return Err(ERROR_PRIVILEGE_NOT_HELD);
    }
    Ok(match desired {
        0 => source,
        desired if desired & MAXIMUM_ALLOWED != 0 => TOKEN_ALL_ACCESS,
        desired => (desired & HANDLE_RIGHTS) | mapped(desired),
    })
}

/// Whether a handle with `access` to a process (`thread` false) or a
/// thread lets its token be opened: PROCESS_QUERY_INFORMATION or
/// PROCESS_QUERY_LIMITED_INFORMATION, THREAD_QUERY_INFORMATION or
/// THREAD_QUERY_LIMITED_INFORMATION (#2371).
pub fn may_open_through(access: u32, thread: bool) -> bool {
    access & if thread { 0x0040 | 0x0800 } else { 0x0400 | 0x1000 } != 0
}

/// The access of the process's token handle `handle`; None for a handle
/// that is no token's (a pseudo-handle too: it has every right).
pub fn granted(ctx: &ApiContext, handle: u32) -> Option<u32> {
    super::handles::target(ctx, handle)?;
    let access = crate::win32::sync::access::of(ctx, handle);
    // (None kept: every right of a token.)
    let every = access & crate::win32::sync::access::ALL_ACCESS == crate::win32::sync::access::ALL_ACCESS;
    Some(if every { TOKEN_ALL_ACCESS } else { access & HANDLE_RIGHTS })
}

/// The process's new token handle `handle` has `granted`.
pub fn keep(ctx: &ApiContext, handle: u32, granted: u32) {
    crate::win32::sync::access::set(ctx, handle, granted & HANDLE_RIGHTS);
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
