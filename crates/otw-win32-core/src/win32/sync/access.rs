//! The access a process or thread handle was granted (#1336), as measured
//! on Windows (`scripts/windows-oracle/access1336.c`, Server 2025 and 2022,
//! 64-bit and 32-bit alike; kept as `testdata/access1336-windows.txt`):
//!
//! - OpenThread and OpenProcess grant what was asked, the generic rights
//!   mapped (thread: GENERIC_READ 0x20848, GENERIC_WRITE 0x21437,
//!   GENERIC_EXECUTE 0x121800; process: 0x21410, 0x23BEA, 0x121001;
//!   GENERIC_ALL all), MAXIMUM_ALLOWED all (OTW checks no security
//!   descriptor here), and the *_QUERY_INFORMATION right brings
//!   *_QUERY_LIMITED_INFORMATION along (a thread's SET_INFORMATION its
//!   SET_LIMITED_INFORMATION and SUSPEND_RESUME THREAD_RESUME). Asking
//!   for nothing fails with ERROR_ACCESS_DENIED.
//! - DuplicateHandle with DUPLICATE_SAME_ACCESS keeps the source's; else
//!   the access asked for, mapped the same, even more than the source
//!   had, and nothing at all for MAXIMUM_ALLOWED or 0 (a handle that may
//!   do nothing). The pseudo handles, CreateThread's and CreateProcess's
//!   have every right.
//! - GetThreadId, GetProcessIdOfThread, GetExitCodeThread and
//!   NtQueryInformationThread's ThreadBasicInformation need
//!   THREAD_QUERY_LIMITED_INFORMATION; its ThreadQuerySetWin32StartAddress
//!   and ThreadIsIoPending THREAD_QUERY_INFORMATION. GetProcessId,
//!   GetExitCodeProcess and NtQueryInformationProcess's
//!   ProcessBasicInformation need PROCESS_QUERY_LIMITED_INFORMATION;
//!   WaitForSingleObject SYNCHRONIZE (else WAIT_FAILED). Without: 0 (or
//!   WAIT_FAILED) with ERROR_ACCESS_DENIED, STATUS_ACCESS_DENIED from the
//!   Nt calls; a handle of the wrong kind still fails with
//!   ERROR_INVALID_HANDLE first.
//!
//! Only this process's own handles keep a mask; one handed to another
//! process (DuplicateHandle into it, inheritance) has every right there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::ApiContext;

/// Every right of a process or thread (PROCESS_ALL_ACCESS,
/// THREAD_ALL_ACCESS).
pub const ALL_ACCESS: u32 = 0x001F_FFFF;
pub const SYNCHRONIZE: u32 = 0x0010_0000;
pub const THREAD_QUERY_INFORMATION: u32 = 0x40;
pub const THREAD_QUERY_LIMITED_INFORMATION: u32 = 0x800;
pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
const GENERIC_ALL: u32 = 0x1000_0000;
const GENERIC_EXECUTE: u32 = 0x2000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_READ: u32 = 0x8000_0000;
const DUPLICATE_SAME_ACCESS: u32 = 2;

/// What kind of object a handle's rights are of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Thread,
    Process,
}

/// The rights `desired` grants on an object of `kind`: the generic ones
/// mapped and the ones a right brings along added. `MAXIMUM_ALLOWED` is
/// left to the caller.
fn mapped(kind: Kind, desired: u32) -> u32 {
    let (read, write, execute, implied): (u32, u32, u32, &[(u32, u32)]) = match kind {
        // THREAD_QUERY_INFORMATION, THREAD_SET_INFORMATION,
        // THREAD_SUSPEND_RESUME bring THREAD_QUERY_LIMITED_INFORMATION,
        // THREAD_SET_LIMITED_INFORMATION and THREAD_RESUME.
        Kind::Thread => (0x0002_0848, 0x0002_1437, 0x0012_1800, &[(0x40, 0x800), (0x20, 0x400), (0x2, 0x1000)]),
        // PROCESS_QUERY_INFORMATION brings PROCESS_QUERY_LIMITED_INFORMATION.
        Kind::Process => (0x0002_1410, 0x0002_3BEA, 0x0012_1001, &[(0x400, 0x1000)]),
    };
    let mut granted = desired & ALL_ACCESS;
    for (bit, rights) in [(GENERIC_READ, read), (GENERIC_WRITE, write), (GENERIC_EXECUTE, execute), (GENERIC_ALL, ALL_ACCESS)] {
        if desired & bit != 0 {
            granted |= rights;
        }
    }
    for &(right, brings) in implied {
        if granted & right != 0 {
            granted |= brings;
        }
    }
    granted
}

/// OpenThread's or OpenProcess's grant for `desired`; None when it asks
/// for nothing (ERROR_ACCESS_DENIED on Windows).
pub fn on_open(kind: Kind, desired: u32) -> Option<u32> {
    if desired & MAXIMUM_ALLOWED != 0 {
        return Some(ALL_ACCESS);
    }
    Some(mapped(kind, desired)).filter(|&granted| granted != 0)
}

/// DuplicateHandle's grant: the source's for DUPLICATE_SAME_ACCESS, else
/// `desired` mapped (MAXIMUM_ALLOWED gives nothing there).
pub fn on_duplicate(kind: Kind, source: u32, desired: u32, options: u32) -> u32 {
    if options & DUPLICATE_SAME_ACCESS != 0 {
        source
    } else {
        mapped(kind, desired & !MAXIMUM_ALLOWED)
    }
}

/// Whether this process's `handle` is a thread's or a process's (a
/// started program's PROCESS_INFORMATION.hThread a thread's); None for
/// other handles.
pub fn kind_of(ctx: &ApiContext, handle: u32) -> Option<Kind> {
    use super::Object;
    match handle {
        u32::MAX => return Some(Kind::Process),
        0xFFFF_FFFE => return Some(Kind::Thread),
        _ => {}
    }
    match ctx.shared.borrow().sync.objects.get(&handle) {
        Some(Object::Thread { .. } | Object::RemoteThread { .. } | Object::Process { thread: Some(_), .. }) => return Some(Kind::Thread),
        Some(Object::Process { thread: None, .. }) => return Some(Kind::Process),
        Some(_) => return None,
        None => {}
    }
    super::process_id(ctx, handle).map(|_| Kind::Process)
}

/// Keep `granted` as the access of this process's handle `handle`.
pub fn set(ctx: &ApiContext, handle: u32, granted: u32) {
    let mut shared = ctx.shared.borrow_mut();
    if granted & ALL_ACCESS == ALL_ACCESS {
        shared.sync.access.remove(&handle);
    } else {
        shared.sync.access.insert(handle, granted);
    }
}

/// The access of this process's handle `handle`: every right unless it
/// was opened or duplicated with less.
pub fn of(ctx: &ApiContext, handle: u32) -> u32 {
    ctx.shared.borrow().sync.access.get(&handle).copied().unwrap_or(ALL_ACCESS)
}

/// Whether `handle` lacks `right` (any of its bits gives it).
pub fn denies(ctx: &ApiContext, handle: u32, right: u32) -> bool {
    of(ctx, handle) & right == 0
}
