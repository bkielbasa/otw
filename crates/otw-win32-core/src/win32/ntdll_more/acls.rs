//! The run-time library's access control lists, security descriptors and
//! service SIDs, and the native token calls, as Windows answered
//! `ntdll2255 sec` where the documentation leaves something open:
//!
//! - RtlAddAce puts whole ACEs at an index (past the end: at it) and
//!   raises the ACL's revision to the one given; no room is
//!   STATUS_BUFFER_TOO_SMALL, though of the functions that make the ACE
//!   it is STATUS_ALLOTTED_SPACE_EXCEEDED.
//! - RtlSelfRelativeToAbsoluteSD writes all five sizes and nothing else
//!   when one part has too little room; an absolute descriptor is
//!   STATUS_BAD_DESCRIPTOR_FORMAT.
//! - A service's SID is S-1-5-80 (a virtual account's: the number given)
//!   and the SHA-1 of the upper-cased UTF-16 name.
//! - NtDuplicateToken with no quality of service makes an anonymous
//!   impersonation token. NtPrivilegeCheck marks what it found
//!   SE_PRIVILEGE_USED_FOR_ACCESS.
//! - RtlAdjustPrivilege of a thread without a token is STATUS_NO_TOKEN.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::native::descriptor_parts;
use super::*;
use crate::win32::nt::rtl_native::{add_ace, sid_bytes};

const STATUS_INVALID_INFO_CLASS: u32 = 0xC000_0003;
const STATUS_PRIVILEGE_NOT_HELD: u32 = 0xC000_0061;
const STATUS_INVALID_ACL: u32 = 0xC000_0077;
const STATUS_INVALID_SID: u32 = 0xC000_0078;
const STATUS_INVALID_SECURITY_DESCR: u32 = 0xC000_0079;
const STATUS_NO_TOKEN: u32 = 0xC000_007C;
const ADVAPI: &str = "ADVAPI32.dll";

const SE_SACL_PRESENT: u16 = 0x10;
const SE_SACL_DEFAULTED: u16 = 0x20;
const SE_SELF_RELATIVE: u16 = 0x8000;
const SYSTEM_AUDIT_ACE_TYPE: u8 = 2;
const SYSTEM_MANDATORY_LABEL_ACE_TYPE: u8 = 0x11;
const SE_PRIVILEGE_ENABLED: u32 = 2;
const SE_PRIVILEGE_USED_FOR_ACCESS: u32 = 0x8000_0000;
const TOKEN_ADJUST_PRIVILEGES: u64 = 0x20;
const TOKEN_QUERY: u64 = 8;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "RtlValidSid" | "RtlLengthSecurityDescriptor" | "RtlImpersonateSelf" => 1,
        "RtlDeleteAce" | "RtlMapGenericMask" | "RtlCopyLuid" => 2,
        "RtlValidRelativeSecurityDescriptor" | "RtlCreateServiceSid" | "RtlCheckTokenMembership" | "NtPrivilegeCheck" => 3,
        "RtlAddAccessDeniedAce" | "RtlQueryInformationAcl" | "RtlGetSaclSecurityDescriptor" | "RtlSetSaclSecurityDescriptor"
        | "RtlCreateVirtualAccountSid" | "RtlAdjustPrivilege" => 4,
        "RtlAddAce" => 5,
        "RtlAddAuditAccessAce" | "RtlAddMandatoryAce" | "NtDuplicateToken" | "NtFilterToken" => 6,
        "RtlAddAuditAccessAceEx" => 7,
        "RtlSelfRelativeToAbsoluteSD" => 11,
        _ => return None,
    })
}

/// The ACL at `va`, whole, and where each of its ACEs starts (then where
/// the last one ends).
fn acl(memory: &mut dyn GuestMemory, va: u64) -> Option<(Vec<u8>, Vec<usize>)> {
    let size = usize::from(read_u16(memory, va + 2));
    let bytes = memory.read_bytes_at(va, size).filter(|bytes| bytes.len() >= 8)?;
    let count = u16::from_le_bytes([bytes[4], bytes[5]]);
    let starts = ace_starts(&bytes[8..], Some(count))?.into_iter().map(|at| at + 8).collect();
    Some((bytes, starts))
}

/// Where each ACE of `bytes` starts and the last one ends: `count` of
/// them, or as many as fill `bytes` exactly.
fn ace_starts(bytes: &[u8], count: Option<u16>) -> Option<Vec<usize>> {
    let mut starts = vec![0];
    let mut at = 0;
    while count.map_or(at < bytes.len(), |count| starts.len() <= usize::from(count)) {
        let length = usize::from(u16::from_le_bytes([*bytes.get(at + 2)?, *bytes.get(at + 3)?]));
        if length < 4 || at + length > bytes.len() {
            return None;
        }
        at += length;
        starts.push(at);
    }
    Some(starts)
}

/// The SID S-1-5-`first`- and the SHA-1 of `name` in upper case.
pub fn named_sid(first: u32, name: &[u16]) -> Vec<u8> {
    let upper: Vec<u16> = name.iter().map(|&unit| crate::win32::modern::simple_upper(unit)).collect();
    let mut sid = vec![1, 6, 0, 0, 0, 0, 0, 5];
    sid.extend_from_slice(&first.to_le_bytes());
    sid.extend_from_slice(&crate::win32::hash::sha1(&wide_bytes(&upper)));
    sid
}

/// Whether the `length` bytes at `sd` are a self-relative descriptor
/// whose parts are all inside them, with those `required`
/// (SECURITY_INFORMATION: owner, group, DACL, SACL).
fn valid_relative(memory: &mut dyn GuestMemory, sd: u64, length: u32, required: u32) -> bool {
    let Some(bytes) = memory.read_bytes_at(sd, length as usize).filter(|bytes| bytes.len() >= 20) else { return false };
    let control = u16::from_le_bytes([bytes[2], bytes[3]]);
    if bytes[0] != 1 || control & SE_SELF_RELATIVE == 0 {
        return false;
    }
    // (The header's order: owner, group, SACL, DACL.)
    [(4usize, 1u32, 0u16), (8, 2, 0), (12, 8, SE_SACL_PRESENT), (16, 4, 4)].into_iter().all(|(slot, wanted, present)| {
        let offset = u32::from_le_bytes([bytes[slot], bytes[slot + 1], bytes[slot + 2], bytes[slot + 3]]) as usize;
        if present != 0 && control & present == 0 {
            return required & wanted == 0;
        }
        if offset == 0 {
            return present != 0 || required & wanted == 0;
        }
        let Some(part) = bytes.get(offset..).filter(|part| offset >= 20 && part.len() >= 8) else { return false };
        if present == 0 {
            part[0] == 1 && part[1] <= 15 && part.len() >= 8 + 4 * usize::from(part[1])
        } else {
            let size = usize::from(u16::from_le_bytes([part[2], part[3]]));
            size >= 8 && part.get(8..size).is_some_and(|aces| ace_starts(aces, Some(u16::from_le_bytes([part[4], part[5]]))).is_some())
        }
    })
}

/// RtlSelfRelativeToAbsoluteSD: (relative, absolute, &size, DACL, &size,
/// SACL, &size, owner, &size, group, &size).
fn to_absolute(memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let arg = |i: usize| super::arg(a, i);
    let Some((control, [sacl, dacl, owner, group])) = descriptor_parts(memory, arg(0)) else { return STATUS_INVALID_SECURITY_DESCR };
    if control & SE_SELF_RELATIVE == 0 {
        return STATUS_BAD_DESCRIPTOR_FORMAT;
    }
    let ptr = memory.ptr_size() as usize;
    let mut fits = true;
    for (index, needed) in [5 * ptr, dacl.len(), sacl.len(), owner.len(), group.len()].into_iter().enumerate() {
        let at = arg(2 + 2 * index);
        fits &= memory.read_u32_at(at).unwrap_or(0) as usize >= needed;
        let _ = memory.write_u32_at(at, needed as u32);
    }
    if !fits {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let mut header = vec![1, 0];
    header.extend_from_slice(&(control & !SE_SELF_RELATIVE).to_le_bytes());
    header.resize(ptr, 0);
    for (part, at) in [(&owner, arg(7)), (&group, arg(9)), (&sacl, arg(5)), (&dacl, arg(3))] {
        let _ = memory.write_bytes_at(at, part);
        header.extend_from_slice(&(if part.is_empty() { 0 } else { at }).to_le_bytes()[..ptr]);
    }
    let _ = memory.write_bytes_at(arg(1), &header);
    STATUS_SUCCESS
}

/// The privileges of `token` (LUID, attributes).
fn privileges(ctx: &ApiContext, memory: &mut dyn GuestMemory, token: u64) -> Option<Vec<(u64, u32)>> {
    const ROOM: u32 = 1024;
    const TOKEN_PRIVILEGES: u64 = 3;
    let scratch = u64::from(alloc(ctx, ROOM as usize + 4));
    let ok = win32(ctx, memory, ADVAPI, "GetTokenInformation", &[token, TOKEN_PRIVILEGES, scratch, u64::from(ROOM), scratch + u64::from(ROOM)]) as u32 != 0;
    let count = memory.read_u32_at(scratch).unwrap_or(0).min(ROOM / 12 - 1);
    let list = (0..u64::from(count)).map(|i| (memory.read_u64_at(scratch + 4 + 12 * i).unwrap_or(0), memory.read_u32_at(scratch + 12 + 12 * i).unwrap_or(0))).collect();
    free(ctx, scratch as u32);
    ok.then_some(list)
}

/// NtPrivilegeCheck(token, PRIVILEGE_SET, &result): its count, whether
/// all are necessary, then LUIDs and attributes.
fn privilege_check(ctx: &ApiContext, memory: &mut dyn GuestMemory, token: u64, set: u64, result: u64) -> u32 {
    let Some(held) = privileges(ctx, memory, token) else { return status_of(last_error(ctx)) };
    let count = memory.read_u32_at(set).unwrap_or(0).min(64);
    let all = memory.read_u32_at(set + 4).unwrap_or(0) & 1 != 0;
    let mut found = 0;
    for index in 0..u64::from(count) {
        let at = set + 8 + 12 * index;
        let luid = memory.read_u64_at(at).unwrap_or(0);
        if held.iter().any(|&(l, attributes)| l == luid && attributes & SE_PRIVILEGE_ENABLED != 0) {
            found += 1;
            let attributes = memory.read_u32_at(at + 8).unwrap_or(0);
            let _ = memory.write_u32_at(at + 8, attributes | SE_PRIVILEGE_USED_FOR_ACCESS);
        }
    }
    let _ = memory.write_bytes_at(result, &[u8::from(if all { found == count } else { found > 0 })]);
    STATUS_SUCCESS
}

/// RtlAdjustPrivilege(privilege, enable, the thread's token, &was enabled).
fn adjust_privilege(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let arg = |i: usize| super::arg(a, i);
    let luid = u64::from(arg(0) as u32);
    let scratch = u64::from(alloc(ctx, 32));
    let access = TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY;
    // (The current process's and the current thread's pseudo handles.)
    let opened = if arg(2) as u8 != 0 {
        win32(ctx, memory, ADVAPI, "OpenThreadToken", &[0xFFFF_FFFE, access, 0, scratch])
    } else {
        win32(ctx, memory, ADVAPI, "OpenProcessToken", &[0xFFFF_FFFF, access, scratch])
    };
    if opened as u32 == 0 {
        free(ctx, scratch as u32);
        return match last_error(ctx) {
            1008 => STATUS_NO_TOKEN,
            error => status_of(error),
        };
    }
    let token = memory.read_ptr_at(scratch).unwrap_or(0);
    let before = privileges(ctx, memory, token).unwrap_or_default().into_iter().find(|&(l, _)| l == luid);
    // TOKEN_PRIVILEGES: one, its LUID and attributes.
    let mut wanted = 1u32.to_le_bytes().to_vec();
    wanted.extend_from_slice(&luid.to_le_bytes());
    wanted.extend_from_slice(&(if arg(1) as u8 != 0 { SE_PRIVILEGE_ENABLED } else { 0 }).to_le_bytes());
    let _ = memory.write_bytes_at(scratch + 8, &wanted);
    let status = match before {
        None => STATUS_PRIVILEGE_NOT_HELD,
        Some((_, attributes)) => {
            let ok = win32(ctx, memory, ADVAPI, "AdjustTokenPrivileges", &[token, 0, scratch + 8, 16, 0, 0]) as u32 != 0;
            if ok {
                let _ = memory.write_bytes_at(arg(3), &[u8::from(attributes & SE_PRIVILEGE_ENABLED != 0)]);
                STATUS_SUCCESS
            } else {
                status_of(last_error(ctx))
            }
        }
    };
    win32(ctx, memory, "KERNEL32.dll", "CloseHandle", &[token]);
    free(ctx, scratch as u32);
    status
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let arg = |i: usize| super::arg(a, i);
    let p = |i: usize| super::arg(a, i) as u32;
    let status = |s: u32| Some(u64::from(s));
    let done = |ctx: &ApiContext, ok: u64| Some(u64::from(if ok as u32 != 0 { STATUS_SUCCESS } else { status_of(last_error(ctx)) }));
    let ptr = u64::from(memory.ptr_size());
    match name {
        "RtlValidSid" => Some(u64::from(arg(0) != 0 && sid_bytes(memory, arg(0)).is_some())),
        // The header (an absolute one's has five pointers' room) and the parts.
        "RtlLengthSecurityDescriptor" => {
            let (control, parts) = descriptor_parts(memory, arg(0)).unwrap_or_default();
            let header = if control & SE_SELF_RELATIVE != 0 { 20 } else { 5 * ptr as usize };
            Some((header + parts.iter().map(|part| part.len().next_multiple_of(4)).sum::<usize>()) as u64)
        }
        "RtlMapGenericMask" => {
            win32(ctx, memory, ADVAPI, "MapGenericMask", a);
            Some(0)
        }
        "RtlCopyLuid" => {
            let luid = memory.read_bytes_at(arg(1), 8).unwrap_or_default();
            let _ = memory.write_bytes_at(arg(0), &luid);
            Some(0)
        }
        // ── Access control lists ──
        // (ACL, revision, mask, SID)
        "RtlAddAccessDeniedAce" => status(add_ace(memory, arg(0), p(1), 1, 0, p(2), arg(3))),
        // (ACL, revision, [flags,] mask, SID, successes, failures)
        "RtlAddAuditAccessAce" | "RtlAddAuditAccessAceEx" => {
            let next = usize::from(name.ends_with("Ex"));
            let flags = if next == 1 { p(2) as u8 } else { 0 };
            let audited = u8::from(p(4 + next) as u8 != 0) << 6 | u8::from(p(5 + next) as u8 != 0) << 7;
            status(add_ace(memory, arg(0), p(1), SYSTEM_AUDIT_ACE_TYPE, flags | audited, p(2 + next), arg(3 + next)))
        }
        // (ACL, revision, flags, SID, type, mask)
        "RtlAddMandatoryAce" => {
            if p(4) as u8 != SYSTEM_MANDATORY_LABEL_ACE_TYPE {
                return status(STATUS_INVALID_PARAMETER);
            }
            status(add_ace(memory, arg(0), p(1), SYSTEM_MANDATORY_LABEL_ACE_TYPE, p(2) as u8, p(5), arg(3)))
        }
        // (ACL, revision, index, ACEs, their bytes)
        "RtlAddAce" => {
            let Some((mut bytes, starts)) = acl(memory, arg(0)) else { return status(STATUS_INVALID_ACL) };
            let more = memory.read_bytes_at(arg(3), p(4) as usize).unwrap_or_default();
            let Some(added) = ace_starts(&more, None) else { return status(STATUS_INVALID_PARAMETER) };
            let (count, end) = (starts.len() - 1, starts[starts.len() - 1]);
            if end + more.len() > bytes.len() {
                return status(STATUS_BUFFER_TOO_SMALL);
            }
            let at = starts[(p(2) as usize).min(count)];
            bytes.copy_within(at..end, at + more.len());
            bytes[at..at + more.len()].copy_from_slice(&more);
            bytes[0] = bytes[0].max(p(1) as u8);
            bytes[4..6].copy_from_slice(&((count + added.len() - 1) as u16).to_le_bytes());
            let _ = memory.write_bytes_at(arg(0), &bytes);
            status(STATUS_SUCCESS)
        }
        "RtlDeleteAce" => {
            let Some((mut bytes, starts)) = acl(memory, arg(0)) else { return status(STATUS_INVALID_ACL) };
            let (count, end) = (starts.len() - 1, starts[starts.len() - 1]);
            let index = p(1) as usize;
            if index >= count {
                return status(STATUS_INVALID_PARAMETER);
            }
            let (from, to) = (starts[index], starts[index + 1]);
            bytes.copy_within(to..end, from);
            bytes[end - (to - from)..end].fill(0);
            bytes[4..6].copy_from_slice(&((count - 1) as u16).to_le_bytes());
            let _ = memory.write_bytes_at(arg(0), &bytes);
            status(STATUS_SUCCESS)
        }
        // (ACL, &information, its bytes, class): the revision (1), or
        // the ACEs, the bytes used and free (2).
        "RtlQueryInformationAcl" => {
            let Some((bytes, starts)) = acl(memory, arg(0)) else { return status(STATUS_INVALID_ACL) };
            let used = starts[starts.len() - 1];
            let information = match p(3) {
                1 => vec![u32::from(bytes[0])],
                2 => vec![starts.len() as u32 - 1, used as u32, (bytes.len() - used) as u32],
                _ => return status(STATUS_INVALID_INFO_CLASS),
            };
            if (p(2) as usize) < 4 * information.len() {
                return status(STATUS_BUFFER_TOO_SMALL);
            }
            let words: Vec<u8> = information.iter().flat_map(|word| word.to_le_bytes()).collect();
            let _ = memory.write_bytes_at(arg(1), &words);
            status(STATUS_SUCCESS)
        }
        // ── Security descriptors ──
        // (descriptor, &present, &SACL, &defaulted): BOOLEANs.
        "RtlGetSaclSecurityDescriptor" => {
            let head = memory.read_bytes_at(arg(0), 4).unwrap_or_default();
            if head.first() != Some(&1) {
                return status(STATUS_INVALID_SECURITY_DESCR);
            }
            let control = u16::from_le_bytes([head[2], head[3]]);
            let present = control & SE_SACL_PRESENT != 0;
            let _ = memory.write_bytes_at(arg(1), &[u8::from(present)]);
            if present {
                let sacl = if control & SE_SELF_RELATIVE != 0 {
                    match memory.read_u32_at(arg(0) + 12).unwrap_or(0) {
                        0 => 0,
                        offset => arg(0) + u64::from(offset),
                    }
                } else {
                    memory.read_ptr_at(arg(0) + 3 * ptr).unwrap_or(0)
                };
                let _ = memory.write_ptr_at(arg(2), sacl);
                let _ = memory.write_bytes_at(arg(3), &[u8::from(control & SE_SACL_DEFAULTED != 0)]);
            }
            status(STATUS_SUCCESS)
        }
        // (descriptor, present, SACL, defaulted)
        "RtlSetSaclSecurityDescriptor" => {
            let head = memory.read_bytes_at(arg(0), 4).unwrap_or_default();
            if head.first() != Some(&1) || head[3] & 0x80 != 0 {
                return status(STATUS_INVALID_SECURITY_DESCR);
            }
            let mut control = u16::from_le_bytes([head[2], head[3]]) & !(SE_SACL_PRESENT | SE_SACL_DEFAULTED);
            if arg(1) as u8 != 0 {
                control |= SE_SACL_PRESENT | if arg(3) as u8 != 0 { SE_SACL_DEFAULTED } else { 0 };
                let _ = memory.write_ptr_at(arg(0) + 3 * ptr, arg(2));
            }
            write_u16(memory, arg(0) + 2, control);
            status(STATUS_SUCCESS)
        }
        "RtlValidRelativeSecurityDescriptor" => Some(u64::from(valid_relative(memory, arg(0), p(1), p(2)))),
        "RtlSelfRelativeToAbsoluteSD" => status(to_absolute(memory, a)),
        // (name, [first number,] SID, &its bytes)
        "RtlCreateServiceSid" | "RtlCreateVirtualAccountSid" => {
            let (first, sid_at, size_at) = if name == "RtlCreateServiceSid" { (80, arg(1), arg(2)) } else { (p(1), arg(2), arg(3)) };
            let sid = named_sid(first, &counted_wide(memory, arg(0)));
            let room = memory.read_u32_at(size_at).unwrap_or(0) as usize;
            let _ = memory.write_u32_at(size_at, sid.len() as u32);
            if room < sid.len() {
                return status(STATUS_BUFFER_TOO_SMALL);
            }
            let _ = memory.write_bytes_at(sid_at, &sid);
            status(STATUS_SUCCESS)
        }
        // ── Tokens ──
        "RtlImpersonateSelf" => {
            let ok = win32(ctx, memory, ADVAPI, "ImpersonateSelf", a);
            done(ctx, ok)
        }
        // (token or NULL, SID, &member): a BOOLEAN.
        "RtlCheckTokenMembership" => {
            if sid_bytes(memory, arg(1)).is_none() {
                return status(STATUS_INVALID_SID);
            }
            let scratch = u64::from(alloc(ctx, 4));
            let ok = win32(ctx, memory, ADVAPI, "CheckTokenMembership", &[arg(0), arg(1), scratch]);
            let member = memory.read_u32_at(scratch).unwrap_or(0) != 0;
            free(ctx, scratch as u32);
            if ok as u32 != 0 {
                let _ = memory.write_bytes_at(arg(2), &[u8::from(member)]);
            }
            done(ctx, ok)
        }
        "NtPrivilegeCheck" => status(privilege_check(ctx, memory, arg(0), arg(1), arg(2))),
        "RtlAdjustPrivilege" => status(adjust_privilege(ctx, memory, a)),
        // (token, access, OBJECT_ATTRIBUTES, effective only, type, &new):
        // the level is the attributes' SECURITY_QUALITY_OF_SERVICE's.
        "NtDuplicateToken" => {
            if !matches!(p(4), 1 | 2) {
                return status(STATUS_INVALID_PARAMETER);
            }
            let quality = if arg(2) == 0 { 0 } else { memory.read_ptr_at(arg(2) + 5 * ptr).unwrap_or(0) };
            let level = if quality == 0 { 0 } else { memory.read_u32_at(quality + 4).unwrap_or(0) };
            let ok = win32(ctx, memory, ADVAPI, "DuplicateTokenEx", &[arg(0), arg(1), 0, u64::from(level), arg(4), arg(5)]);
            done(ctx, ok)
        }
        // (token, flags, SIDs to disable, privileges to delete,
        // restricting SIDs, &new): TOKEN_GROUPS, TOKEN_PRIVILEGES.
        "NtFilterToken" => {
            let mut list = |at: u64, first: u64| if at == 0 { (0, 0) } else { (u64::from(memory.read_u32_at(at).unwrap_or(0)), at + first) };
            let (disabled, deleted, restricting) = (list(arg(2), ptr), list(arg(3), 4), list(arg(4), ptr));
            let args = [arg(0), arg(1), disabled.0, disabled.1, deleted.0, deleted.1, restricting.0, restricting.1, arg(5)];
            let ok = win32(ctx, memory, ADVAPI, "CreateRestrictedToken", &args);
            done(ctx, ok)
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "acls_tests.rs"]
mod tests;
