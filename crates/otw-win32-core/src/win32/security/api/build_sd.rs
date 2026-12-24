//! BuildSecurityDescriptorA/W (#1884): a self-relative security descriptor
//! made of an owner and a group TRUSTEE, EXPLICIT_ACCESS entries for its
//! DACL and audit entries for its SACL, merged into an old descriptor's,
//! in LocalAlloc'd memory. As Windows answers (`api1884.c` round `bsd-*`,
//! Server 2025 and 2022, x64 and x86 alike):
//!
//! - Its control is always SE_SELF_RELATIVE, SE_DACL_PRESENT and
//!   SE_SACL_PRESENT; a DACL or SACL with nothing to make it of is NULL
//!   (offset 0), one every entry was revoked from an empty ACL.
//! - Its parts lie as Windows lays them (`descriptor::build`): the SACL,
//!   the DACL, the owner, the group.
//! - The access entries merge as SetEntriesInAcl merges them
//!   (`acl::set_entries`), the rights unmapped (GENERIC_ALL stays
//!   GENERIC_ALL); an audit entry is a SYSTEM_AUDIT ACE with
//!   SUCCESSFUL_ACCESS or FAILED_ACCESS.
//! - A trustee name no account has: ERROR_NONE_MAPPED, nothing written.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::acl::{self, Ace};
use super::*;

/// grfAccessMode's audit modes.
const SET_AUDIT_SUCCESS: u32 = 5;
const SET_AUDIT_FAILURE: u32 = 6;
const SYSTEM_AUDIT: u8 = 2;
const SUCCESSFUL_ACCESS: u8 = 0x40;
const FAILED_ACCESS: u8 = 0x80;

/// (owner, group, access count, access entries, audit count, audit
/// entries, old descriptor, &size, &descriptor): 0 or the error.
pub(super) fn build_security_descriptor(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let bytes = match build(ctx, memory, args, wide) {
        Ok(bytes) => bytes,
        Err(code) => return code,
    };
    let local_alloc = crate::kernel::pe::ImportName::ByName("LocalAlloc".into());
    let block = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &local_alloc, &[0, bytes.len() as u32], 0).map_or(0, |o| o.value);
    if block == 0 {
        return 8; // ERROR_NOT_ENOUGH_MEMORY
    }
    let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    let _ = memory.write_bytes(block, &bytes);
    let _ = memory.write_u32_at(w(7), bytes.len() as u32);
    let _ = memory.write_ptr_at(w(8), u64::from(block));
    0
}

/// The ACEs of the ACL at `at` (0: none).
fn aces_at(memory: &mut dyn GuestMemory, at: u64) -> Result<Option<Vec<Ace>>, u32> {
    if at == 0 {
        return Ok(None);
    }
    Ok(Some(acl::parse(&acl_bytes(memory, at))?))
}

/// (The trustees, the entries, the old descriptor and its parts at their
/// whole addresses: a 64-bit program's may be above 4 GiB, #2028.)
fn build(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> Result<Vec<u8>, u32> {
    let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    let old = descriptor_parts(ctx, memory, w(6));
    let at = |field: fn(&descriptor::Parts) -> u64| old.as_ref().map_or(0, field);
    let owner = match w(0) {
        0 => read_sid(memory, at(|p| p.owner)),
        trustee => Some(trustee_sid(ctx, memory, trustee, wide)?),
    };
    let group = match w(1) {
        0 => read_sid(memory, at(|p| p.group)),
        trustee => Some(trustee_sid(ctx, memory, trustee, wide)?),
    };
    let entries = explicit_entries(ctx, memory, args[2], w(3), wide)?;
    let audits = explicit_entries(ctx, memory, args[4], w(5), wide)?;
    let old_dacl = aces_at(memory, at(|p| p.dacl))?;
    let old_sacl = aces_at(memory, at(|p| p.sacl))?;
    let dacl = match (old_dacl, entries.is_empty()) {
        (None, true) => Vec::new(),
        (old, _) => acl::build(&acl::set_entries(&old.unwrap_or_default(), &entries)?),
    };
    let sacl = match (old_sacl, audits.is_empty()) {
        (None, true) => Vec::new(),
        (old, _) => {
            let mut aces = Vec::new();
            for entry in &audits {
                let kind = match entry.mode {
                    SET_AUDIT_SUCCESS => SUCCESSFUL_ACCESS,
                    SET_AUDIT_FAILURE => FAILED_ACCESS,
                    _ => return Err(INVALID_PARAMETER),
                };
                // (A kind `acl` keeps as its bytes: the mask, the SID.)
                let body = [entry.permissions.to_le_bytes().as_slice(), &entry.trustee.to_bytes()].concat();
                aces.push(Ace { kind: SYSTEM_AUDIT, flags: (entry.inheritance & 0x0F) as u8 | kind, mask: 0, sid: None, body });
            }
            aces.extend(old.unwrap_or_default());
            acl::build(&aces)
        }
    };
    Ok(descriptor::build(owner.as_ref(), group.as_ref(), Some(&sacl), Some(&dacl), 0))
}

#[cfg(test)]
#[path = "build_sd_tests.rs"]
mod tests;
