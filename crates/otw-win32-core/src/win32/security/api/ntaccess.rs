//! NTDLL's NtAccessCheck (#2210): the MSYS2 runtime's pty master asks it
//! whether the client of its control pipe may signal its events. As
//! Windows answered `scripts/windows-oracle/pipeimp2210.c`
//! (`win32/testdata/pipeimp2210-windows.txt`; Server 2025 and 2022, x64
//! and x86 alike):
//!
//! - The verdict is in *status (STATUS_SUCCESS or STATUS_ACCESS_DENIED)
//!   with the rights granted, and the call STATUS_SUCCESS; asked for
//!   nothing it is denied. The owner may read the descriptor and change its
//!   DACL; no DACL and a NULL one grant what is asked for.
//! - Else the call fails, *granted and *status left alone, in this order: a
//!   generic right STATUS_GENERIC_NOT_MAPPED; no handle
//!   STATUS_INVALID_HANDLE, another object's STATUS_OBJECT_TYPE_MISMATCH; a
//!   primary token STATUS_NO_IMPERSONATION_TOKEN, an anonymous one
//!   STATUS_BAD_IMPERSONATION_LEVEL; no descriptor, or one without an
//!   owner or a group, STATUS_INVALID_SECURITY_DESCR; a privilege set
//!   shorter than 20 bytes STATUS_BUFFER_TOO_SMALL with *length 20.
//! - The privilege set is empty (count and control 0); the count is
//!   cleared before anything else is looked at.
//!
//! - A token's handle opened without TOKEN_QUERY: STATUS_ACCESS_DENIED
//!   (`tokaccess`, #2335).
//! - ACCESS_SYSTEM_SECURITY asked for: *status STATUS_PRIVILEGE_NOT_HELD
//!   (AccessCheck's ERROR_PRIVILEGE_NOT_HELD with a verdict of FALSE,
//!   `tokacc2335.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::object_acl::{access_check, Mapping};
use super::super::token::SECURITY_IMPERSONATION;
use super::*;

const STATUS_SUCCESS: u32 = 0;
const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_BUFFER_TOO_SMALL: u32 = 0xC000_0023;
const STATUS_OBJECT_TYPE_MISMATCH: u32 = 0xC000_0024;
const STATUS_NO_IMPERSONATION_TOKEN: u32 = 0xC000_005C;
const STATUS_INVALID_SECURITY_DESCR: u32 = 0xC000_0079;
const STATUS_BAD_IMPERSONATION_LEVEL: u32 = 0xC000_00A5;
const STATUS_GENERIC_NOT_MAPPED: u32 = 0xC000_00E6;
const STATUS_PRIVILEGE_NOT_HELD: u32 = 0xC000_0061;
const GENERIC_RIGHTS: u32 = 0xF000_0000;
const ACCESS_SYSTEM_SECURITY: u32 = 0x0100_0000;
/// The bits between the standard rights and ACCESS_SYSTEM_SECURITY: no
/// right of any object (0x00200000 was the one asked).
const NO_RIGHT: u32 = 0x00E0_0000;
/// SecurityIdentification: the least a token may be checked at.
const SECURITY_IDENTIFICATION: u32 = SECURITY_IMPERSONATION - 1;

pub fn arg_count(name: &str) -> Option<usize> {
    (name == "NtAccessCheck").then_some(8)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let status = check(ctx, memory, a).map_or_else(|status| status, |()| STATUS_SUCCESS);
    Some(ApiOutcome::wide(u64::from(status), count))
}

/// (descriptor, client token, desired access, &GENERIC_MAPPING, privilege
/// set, &its length, &granted, &status), the addresses whole.
fn check(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Result<(), u32> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let (sd, handle, desired) = (arg(0), arg(1) as u32, arg(2) as u32);
    let (mapping, set, set_length, granted_at, status_at) = (arg(3), arg(4), arg(5), arg(6), arg(7));
    if [mapping, set_length, granted_at, status_at].contains(&0) {
        return Err(STATUS_ACCESS_VIOLATION);
    }
    let words = memory.read_bytes_at(mapping, 16).ok_or(STATUS_ACCESS_VIOLATION)?;
    let length = memory.read_u32_at(set_length).ok_or(STATUS_ACCESS_VIOLATION)?;
    if length >= PRIVILEGE_SET_SIZE {
        memory.write_bytes_at(set, &[0; 4]).filter(|_| set != 0).ok_or(STATUS_ACCESS_VIOLATION)?;
    }
    if desired & GENERIC_RIGHTS != 0 {
        return Err(STATUS_GENERIC_NOT_MAPPED);
    }
    let token = token_of(ctx, handle).ok_or_else(|| if crate::win32::no_handle::is_no_handle(ctx, handle) { STATUS_INVALID_HANDLE } else { STATUS_OBJECT_TYPE_MISMATCH })?;
    // (A handle opened without TOKEN_QUERY, #2335.)
    if super::super::tokaccess::lacks(ctx, handle, super::super::tokaccess::TOKEN_QUERY) {
        return Err(STATUS_ACCESS_DENIED);
    }
    let level = token.limits.impersonation.ok_or(STATUS_NO_IMPERSONATION_TOKEN)?;
    if level < SECURITY_IDENTIFICATION {
        return Err(STATUS_BAD_IMPERSONATION_LEVEL);
    }
    let parts = descriptor_parts(ctx, memory, sd).filter(|parts| parts.owner != 0 && parts.group != 0).ok_or(STATUS_INVALID_SECURITY_DESCR)?;
    if length < PRIVILEGE_SET_SIZE {
        let _ = memory.write_u32_at(set_length, PRIVILEGE_SET_SIZE);
        return Err(STATUS_BUFFER_TOO_SMALL);
    }
    let word = |i: usize| u32::from_le_bytes([words[i * 4], words[i * 4 + 1], words[i * 4 + 2], words[i * 4 + 3]]);
    let mapping = Mapping { read: word(0), write: word(1), execute: word(2), all: word(3) };
    let dacl = (parts.control & descriptor::SE_DACL_PRESENT != 0 && parts.dacl != 0).then(|| acl_bytes(memory, parts.dacl));
    let owner = read_sid(memory, parts.owner);
    let (granted, allowed) = access_check(&token, dacl.as_deref(), owner.as_ref(), desired, mapping);
    // Asked for nothing, or for a bit that is no right (tokacc2335.c:
    // 0x00200000): denied. ACCESS_SYSTEM_SECURITY needs a privilege the
    // token has not.
    let allowed = allowed && desired != 0 && desired & NO_RIGHT == 0;
    let verdict = match allowed {
        _ if desired & ACCESS_SYSTEM_SECURITY != 0 => STATUS_PRIVILEGE_NOT_HELD,
        true => STATUS_SUCCESS,
        false => STATUS_ACCESS_DENIED,
    };
    let _ = memory.write_bytes_at(set, &[0; 8]);
    let _ = memory.write_u32_at(granted_at, if verdict == STATUS_SUCCESS { granted } else { 0 });
    let _ = memory.write_u32_at(status_at, verdict);
    Ok(())
}

/// ADVAPI32's AccessCheck, over the same check (pipeimp2210.c's `win32=`
/// lines, tokacc2335.c): the call fails with the status' error
/// (ERROR_GENERIC_NOT_MAPPED, ERROR_INVALID_HANDLE for no token's handle,
/// ERROR_ACCESS_DENIED for one without TOKEN_QUERY,
/// ERROR_NO_IMPERSONATION_TOKEN, ERROR_BAD_IMPERSONATION_LEVEL,
/// ERROR_INVALID_SECURITY_DESCR, ERROR_INSUFFICIENT_BUFFER); else TRUE
/// with the verdict a BOOL, the last error left alone when it is granted
/// and the verdict's error (ERROR_ACCESS_DENIED, ERROR_PRIVILEGE_NOT_HELD)
/// when it is not.
pub(super) fn win32(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> Result<(), u32> {
    check(ctx, memory, a).map_err(|status| match status {
        STATUS_GENERIC_NOT_MAPPED => 1360,
        STATUS_INVALID_HANDLE | STATUS_OBJECT_TYPE_MISMATCH => 6,
        STATUS_ACCESS_DENIED => ACCESS_DENIED,
        STATUS_NO_IMPERSONATION_TOKEN => 1309,
        STATUS_BAD_IMPERSONATION_LEVEL => 1346,
        STATUS_INVALID_SECURITY_DESCR => INVALID_SECURITY_DESCR,
        STATUS_BUFFER_TOO_SMALL => INSUFFICIENT_BUFFER,
        _ => NOACCESS,
    })?;
    let verdict_at = a.get(7).copied().unwrap_or(0);
    let verdict = memory.read_u32_at(verdict_at).unwrap_or(STATUS_ACCESS_DENIED);
    let _ = memory.write_u32_at(verdict_at, u32::from(verdict == STATUS_SUCCESS));
    match verdict {
        STATUS_SUCCESS => {}
        STATUS_PRIVILEGE_NOT_HELD => set_error(ctx, 1314),
        _ => set_error(ctx, ACCESS_DENIED),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ntaccess_tests.rs"]
mod tests;
