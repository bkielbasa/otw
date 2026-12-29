//! ADVAPI32's GetEffectiveRightsFromAclA/W (#2831; DB Browser for SQLite
//! imports the wide one, as Qt asks it for a file's permissions): the
//! rights an ACL's entries give a trustee. As Windows answered
//! `bufanim2831.c` (runs 52580157747 and 52580726017, Windows Server
//! 2025):
//!
//! - the entries counted are the trustee's own, Everyone's and those of
//!   the local groups it is a member of (an account: as
//!   NetUserGetLocalGroups; Authenticated Users and INTERACTIVE are in
//!   Users). Not its token's groups: an account does not get what
//!   Authenticated Users, INTERACTIVE, NETWORK or LOCAL are given;
//! - no owner is known, and OWNER RIGHTS is a SID like any other;
//! - an entry denying after one allowing, whomever they name and
//!   inherited or not, is ERROR_INVALID_ACL; so the denials come first;
//! - inherit-only entries are left out; generic bits are not mapped but
//!   dropped, as are ACCESS_SYSTEM_SECURITY and the reserved bits
//!   (MAXIMUM_ALLOWED stays);
//! - no ACL (NULL) gives 0x03FFFFFF; the ACL's revision is not looked at;
//! - a trustee of a form that is neither a name nor objects is read as a
//!   SID; no SID is ERROR_INVALID_SID. The out is written on success
//!   only.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::acl::{self, ACCESS_ALLOWED, ACCESS_DENIED, ACL_REVISION};
use super::super::netapi;
use super::super::object_acl::{rights_granted, Mapping};
use super::{acl_bytes, read_sid, trustee_sid, Sid, Token, INVALID_PARAMETER};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_INVALID_SID: u32 = 1337;
const ERROR_INVALID_ACL: u32 = 1336;
/// What a NULL ACL gives: the standard and specific rights,
/// ACCESS_SYSTEM_SECURITY and MAXIMUM_ALLOWED.
const NULL_ACL_RIGHTS: u32 = 0x03FF_FFFF;
/// The bits of an entry's mask that count.
const ENTRY_RIGHTS: u32 = 0x02FF_FFFF;
/// TRUSTEE_IS_NAME, TRUSTEE_IS_OBJECTS_AND_SID, _AND_NAME.
const NAMED_OR_OBJECTS: [u32; 3] = [1, 3, 4];

/// The SIDs whose entries are `sid`'s.
fn held_by(token: &Token, sid: Sid) -> Vec<Sid> {
    let known = |text: &str| Sid::parse(text).expect("well-known SIDs parse");
    let mut sids = vec![known(super::super::sid::EVERYONE)];
    if sid == known(super::super::sid::AUTHENTICATED_USERS) || sid == known(super::super::sid::INTERACTIVE) {
        sids.push(known(super::super::sid::USERS));
    } else if let Some(user) = netapi::users_of(token).iter().find(|user| user.sid == sid) {
        sids.extend(netapi::local_group_sids(user));
    }
    sids.push(sid);
    sids
}

/// The SID the TRUSTEE at `at` (whole) names.
fn sid_of_trustee(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, wide: bool) -> Result<Sid, u32> {
    let ptr = u64::from(crate::win32::ptr_size(ctx));
    let multiple = memory.read_ptr_at(at).unwrap_or(0);
    let form = memory.read_u32_at(at + ptr + 4).unwrap_or(0);
    if multiple != 0 || NAMED_OR_OBJECTS.contains(&form) {
        return trustee_sid(ctx, memory, at, wide);
    }
    // (The name after three DWORDs, aligned.)
    let sid = memory.read_ptr_at(at + ptr + 12 + if ptr == 8 { 4 } else { 0 }).unwrap_or(0);
    read_sid(memory, sid).ok_or(ERROR_INVALID_SID)
}

fn rights(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, trustee: u64, wide: bool) -> Result<u32, u32> {
    let sid = sid_of_trustee(ctx, memory, trustee, wide)?;
    if at == 0 {
        return Ok(NULL_ACL_RIGHTS);
    }
    let mut bytes = acl_bytes(memory, at);
    if let Some(revision) = bytes.first_mut() {
        *revision = ACL_REVISION;
    }
    let aces = acl::parse(&bytes)?;
    let allowing = aces.iter().position(|ace| ace.kind == ACCESS_ALLOWED);
    if allowing.is_some_and(|first| aces[first..].iter().any(|ace| ace.kind == ACCESS_DENIED)) {
        return Err(ERROR_INVALID_ACL);
    }
    let sids = held_by(&super::super::handles::effective(ctx), sid);
    // (A mapping of nothing: the generic bits are dropped.)
    let nothing = Mapping { read: 0, write: 0, execute: 0, all: 0 };
    Ok(rights_granted(&aces, &sids, &sids, nothing) & ENTRY_RIGHTS)
}

/// GetEffectiveRightsFromAcl(acl, &TRUSTEE, &mask): the error is the
/// value. Its pointers whole (a 64-bit program's may be above 4 GiB).
pub(super) fn effective_rights(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> u32 {
    let w = |index: usize| crate::win32::x64::whole_arg(ctx, args, index);
    let (acl, trustee, out) = (w(0), w(1), w(2));
    // (Windows faults on either.)
    if trustee == 0 || out == 0 {
        return INVALID_PARAMETER;
    }
    match rights(ctx, memory, acl, trustee, wide) {
        Ok(mask) => {
            let _ = memory.write_u32_at(out, mask);
            0
        }
        Err(code) => code,
    }
}
