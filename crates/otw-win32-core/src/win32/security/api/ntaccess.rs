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
//! What OTW does not do: the rights a token's handle was opened with
//! (Windows: TOKEN_QUERY, else STATUS_ACCESS_DENIED).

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
const GENERIC_RIGHTS: u32 = 0xF000_0000;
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
    let allowed = allowed && desired != 0;
    let _ = memory.write_bytes_at(set, &[0; 8]);
    let _ = memory.write_u32_at(granted_at, if allowed { granted } else { 0 });
    let _ = memory.write_u32_at(status_at, if allowed { STATUS_SUCCESS } else { STATUS_ACCESS_DENIED });
    Ok(())
}

#[cfg(test)]
#[path = "ntaccess_tests.rs"]
mod tests;
