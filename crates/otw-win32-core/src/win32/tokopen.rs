//! What NTDLL's NtOpenProcessToken(Ex) and NtOpenThreadToken(Ex) answer
//! (#2371), over ADVAPI32's OpenProcessToken and OpenThreadToken, which
//! grant the handle what was asked (`security::tokaccess`). OTW answered
//! STATUS_INVALID_HANDLE for every failure and gave every right.
//!
//! As measured on Windows (`scripts/windows-oracle/obj2369.c`, Server
//! 2025 and 2022, x64 and x86 alike; kept as
//! `security/testdata/obj2369-tokens-windows.txt`):
//!
//! - Asked for nothing or for a bit that is none of a token's:
//!   STATUS_ACCESS_DENIED; ACCESS_SYSTEM_SECURITY:
//!   STATUS_PRIVILEGE_NOT_HELD; a process's or thread's handle that may
//!   not query it: STATUS_ACCESS_DENIED.
//! - No handle: STATUS_INVALID_HANDLE; another object's (an event's):
//!   STATUS_OBJECT_TYPE_MISMATCH, whatever was asked.
//! - A thread that impersonates no one: STATUS_NO_TOKEN, whatever was
//!   asked.
//! - No place for the token: STATUS_ACCESS_VIOLATION.
//! - The Ex calls' handle attributes: OBJ_INHERIT makes the handle one a
//!   child inherits; OBJ_KERNEL_HANDLE and a bit that is none are
//!   ignored.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u32 = 0;
const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const STATUS_PRIVILEGE_NOT_HELD: u32 = 0xC000_0061;
const STATUS_NO_TOKEN: u32 = 0xC000_007C;
const STATUS_CANT_OPEN_ANONYMOUS: u32 = 0xC000_00A6;
const OBJ_INHERIT: u32 = 0x2;

/// The status of ADVAPI32's last error `error` for an open through the
/// process's or thread's handle `through`.
pub fn status(ctx: &ApiContext, error: u32, through: u32) -> u32 {
    match error {
        5 => STATUS_ACCESS_DENIED,
        998 => STATUS_ACCESS_VIOLATION,
        1008 => STATUS_NO_TOKEN,
        1314 => STATUS_PRIVILEGE_NOT_HELD,
        1347 => STATUS_CANT_OPEN_ANONYMOUS,
        _ if crate::win32::no_handle::is_no_handle(ctx, through) => STATUS_INVALID_HANDLE,
        _ => STATUS_OBJECT_TYPE_MISMATCH,
    }
}

/// ADVAPI32's open through `through` returned (`opened`: with a handle in
/// OTW's `slot`): the handle goes to the program's `out`, inheritable
/// when the `attributes` say so, and the call's status.
pub fn opened(ctx: &ApiContext, memory: &mut dyn GuestMemory, opened: bool, through: u32, slot: u32, out: u64, attributes: u32) -> u32 {
    let handle = if opened { memory.read_ptr(slot).unwrap_or(0) } else { 0 };
    if slot != 0 {
        crate::win32::ntnative::free(ctx, slot);
    }
    if out == 0 {
        return STATUS_ACCESS_VIOLATION;
    }
    if !opened {
        return status(ctx, ctx.shared.borrow().last_error, through);
    }
    if attributes & OBJ_INHERIT != 0 {
        crate::win32::ntnative::kernel(ctx, memory, "SetHandleInformation", &[handle as u32, 1, 1]);
    }
    let _ = memory.write_ptr_at(out, handle);
    STATUS_SUCCESS
}

#[cfg(all(test, feature = "std"))]
#[path = "tokopen_tests.rs"]
mod tests;
