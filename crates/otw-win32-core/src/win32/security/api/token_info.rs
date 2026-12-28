//! What a token tells about itself (GetTokenInformation) and its privileges.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A copy of `sid` in the process's heap, its address written at `out`.
/// `out` whole (a 64-bit program's above 4 GiB, #2028).
pub(super) fn write_new_sid(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: impl Into<u64>, sid: &Sid) {
    let bytes = sid.to_bytes();
    let at = alloc(ctx, bytes.len() as u32);
    let _ = memory.write_bytes(at, &bytes);
    let _ = memory.write_ptr_at(out.into(), u64::from(at));
}

/// TOKEN_SOURCE's SourceIdentifier (a LUID).
const TOKEN_SOURCE_ID: u64 = 0x0001_0000;

/// What GetTokenInformation returns for an information class, laid out
/// at `base`; `None` for a class it does not answer.
pub fn token_information(token: &Token, class: u32, base: u64, ptr: u32) -> Option<Vec<u8>> {
    let dword = |value: u32| Some(value.to_le_bytes().to_vec());
    match class {
        // TokenUser: one SID_AND_ATTRIBUTES (deny-only in a lockdown).
        1 => {
            let attributes = if token.user_deny_only() { super::super::token::GROUP_USE_FOR_DENY_ONLY } else { 0 };
            Some(sid_table(base, ptr, Vec::new(), &[(token.user.sid.clone(), attributes)]))
        }
        // TokenRestrictedSids: like TokenGroups.
        11 => {
            let sids: Vec<(Sid, u32)> = token.limits.restricting.iter().map(|sid| (sid.clone(), 7)).collect();
            let mut head = (sids.len() as u32).to_le_bytes().to_vec();
            head.resize(ptr as usize, 0);
            Some(sid_table(base, ptr, head, &sids))
        }
        // TokenDefaultDacl: a pointer to the ACL, then the ACL (one set,
        // else Windows' own: `private::default_dacl`).
        6 => {
            let acl = token.limits.default_dacl.clone().unwrap_or_else(|| super::super::acl::build(&super::super::private::default_dacl(token)));
            let mut out = (base + u64::from(ptr)).to_le_bytes()[..ptr as usize].to_vec();
            out.extend_from_slice(&acl);
            Some(out)
        }
        // TokenSource (#2371, `obj2369.c`): who made the token, eight
        // characters ("User32 " and a NUL for a logon at the screen, also
        // of a copy), and the source's own LUID, which is not zero (its
        // value is the logon's: one fixed here).
        7 => {
            let mut out = b"User32 \0".to_vec();
            out.extend_from_slice(&TOKEN_SOURCE_ID.to_le_bytes());
            Some(out)
        }
        // TokenType: primary 1, impersonation 2.
        8 => dword(if token.limits.impersonation.is_some() { 2 } else { 1 }),
        // TokenImpersonationLevel: only for an impersonation token.
        9 => token.limits.impersonation.and_then(dword),
        // TokenStatistics: its id, the logon session, never expiring, the
        // type and level, the counts.
        10 => {
            let mut out = vec![0u8; 56];
            let id = 0x1000 + token.integrity_rid() as u64 + token.limits.restricting.len() as u64 * 0x10_0000;
            out[0..8].copy_from_slice(&id.to_le_bytes());
            out[8..16].copy_from_slice(&0x3E7u64.to_le_bytes());
            out[16..24].copy_from_slice(&i64::MAX.to_le_bytes());
            out[24..28].copy_from_slice(&(if token.limits.impersonation.is_some() { 2u32 } else { 1 }).to_le_bytes());
            out[28..32].copy_from_slice(&token.limits.impersonation.unwrap_or(0).to_le_bytes());
            out[40..44].copy_from_slice(&(token.groups().len() as u32).to_le_bytes());
            Some(out)
        }
        // TokenHasRestrictions.
        21 => dword(u32::from(token.is_restricted() || !token.limits.deny_only.is_empty() || token.limits.no_privileges)),
        // TokenLogonSid: like TokenGroups, the logon session's SID alone
        // (Chromium's sandbox adds it to its restricting SIDs, #441).
        28 => {
            let mut head = 1u32.to_le_bytes().to_vec();
            head.resize(ptr as usize, 0);
            let attributes = super::super::token::GROUP_MANDATORY | super::super::token::GROUP_ENABLED_BY_DEFAULT | super::super::token::GROUP_ENABLED | super::super::token::GROUP_LOGON_ID;
            Some(sid_table(base, ptr, head, &[(token.logon_sid(), attributes)]))
        }
        // TokenGroups: the count (padded to a pointer), the entries.
        2 => {
            let groups = token.groups();
            let mut head = (groups.len() as u32).to_le_bytes().to_vec();
            head.resize(ptr as usize, 0);
            Some(sid_table(base, ptr, head, &groups))
        }
        // TokenPrivileges: the count, then each LUID and its attributes.
        3 => {
            let privileges = privileges(token);
            let mut out = (privileges.len() as u32).to_le_bytes().to_vec();
            for (luid, attributes) in privileges {
                out.extend_from_slice(&u64::from(luid).to_le_bytes());
                out.extend_from_slice(&attributes.to_le_bytes());
            }
            Some(out)
        }
        // TokenOwner, TokenPrimaryGroup: a pointer to a SID.
        4 | 5 => {
            let mut out = (base + u64::from(ptr)).to_le_bytes()[..ptr as usize].to_vec();
            out.extend_from_slice(&token.user.sid.to_bytes());
            Some(out)
        }
        // TokenSessionId.
        12 => dword(1),
        18 => dword(token.elevation_type() as u32),
        20 => dword(u32::from(token.elevated)),
        // TokenVirtualizationAllowed, TokenVirtualizationEnabled.
        23 => dword(u32::from(!token.elevated && !token.is_legacy())),
        24 => dword(u32::from(token.virtualized)),
        // TokenIntegrityLevel: a TOKEN_MANDATORY_LABEL.
        25 => Some(sid_table(base, ptr, Vec::new(), &[(token.integrity(), super::super::token::GROUP_INTEGRITY)])),
        // TokenUIAccess.
        26 => dword(0),
        // TokenIsAppContainer; TokenAppContainerNumber.
        29 | 32 => dword(u32::from(token.limits.app_container.is_some())),
        // TokenCapabilities: like TokenGroups (SE_GROUP_ENABLED and the
        // rest), none for a token that is no AppContainer's.
        30 => {
            let sids: Vec<(Sid, u32)> = token.limits.app_container.iter().flat_map(|ac| ac.capabilities.iter().map(|sid| (sid.clone(), 7))).collect();
            let mut head = (sids.len() as u32).to_le_bytes().to_vec();
            head.resize(ptr as usize, 0);
            Some(sid_table(base, ptr, head, &sids))
        }
        // TokenAppContainerSid: a pointer to the package's SID (NULL for
        // a token that is no AppContainer's).
        31 => {
            let Some(app_container) = &token.limits.app_container else {
                return Some(vec![0; ptr as usize]);
            };
            let mut out = (base + u64::from(ptr)).to_le_bytes()[..ptr as usize].to_vec();
            out.extend_from_slice(&app_container.package.to_bytes());
            Some(out)
        }
        27 => dword(1),
        _ => None,
    }
}

pub(super) const SE_PRIVILEGE_ENABLED: u32 = 2;
pub(super) const SE_PRIVILEGE_REMOVED: u32 = 4;
pub(super) const CHANGE_NOTIFY: &str = "SeChangeNotifyPrivilege";

/// The privileges by their LUIDs, from 2 on (the Windows Driver Kit's
/// SE_*_PRIVILEGE: SE_CREATE_TOKEN_PRIVILEGE is 2). Native programs name
/// a privilege by its number (RtlAdjustPrivilege, #2255).
const PRIVILEGES: [&str; 35] = [
    "SeCreateTokenPrivilege", "SeAssignPrimaryTokenPrivilege", "SeLockMemoryPrivilege", "SeIncreaseQuotaPrivilege",
    "SeMachineAccountPrivilege", "SeTcbPrivilege", "SeSecurityPrivilege", "SeTakeOwnershipPrivilege", "SeLoadDriverPrivilege",
    "SeSystemProfilePrivilege", "SeSystemtimePrivilege", "SeProfileSingleProcessPrivilege", "SeIncreaseBasePriorityPrivilege",
    "SeCreatePagefilePrivilege", "SeCreatePermanentPrivilege", "SeBackupPrivilege", "SeRestorePrivilege", "SeShutdownPrivilege",
    "SeDebugPrivilege", "SeAuditPrivilege", "SeSystemEnvironmentPrivilege", CHANGE_NOTIFY, "SeRemoteShutdownPrivilege",
    "SeUndockPrivilege", "SeSyncAgentPrivilege", "SeEnableDelegationPrivilege", "SeManageVolumePrivilege",
    "SeImpersonatePrivilege", "SeCreateGlobalPrivilege", "SeTrustedCredManAccessPrivilege", "SeRelabelPrivilege",
    "SeIncreaseWorkingSetPrivilege", "SeTimeZonePrivilege", "SeCreateSymbolicLinkPrivilege",
    "SeDelegateSessionUserImpersonatePrivilege",
];

/// The LUID of a privilege's name (LookupPrivilegeValue); a name that is
/// none has one of OTW's past Windows'.
pub fn privilege_luid(name: &str) -> u32 {
    match PRIVILEGES.iter().position(|known| known.eq_ignore_ascii_case(name)) {
        Some(index) => index as u32 + 2,
        None => 100 + name.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b.to_ascii_lowercase()))) % 1000,
    }
}

/// A token's privileges (LUID, SE_PRIVILEGE_* attributes): a user's few,
/// an elevated administrator's more; a restricted token
/// (DISABLE_MAX_PRIVILEGE) keeps only SeChangeNotifyPrivilege, and a
/// lockdown token not even that.
pub fn privileges(token: &Token) -> Vec<(u32, u32)> {
    if token.limits.no_traverse {
        return Vec::new();
    }
    // SE_PRIVILEGE_ENABLED_BY_DEFAULT | SE_PRIVILEGE_ENABLED.
    let mut list = vec![(privilege_luid(CHANGE_NOTIFY), 3)];
    if token.limits.no_privileges {
        return list;
    }
    for name in ["SeShutdownPrivilege", "SeUndockPrivilege", "SeIncreaseWorkingSetPrivilege", "SeTimeZonePrivilege"] {
        list.push((privilege_luid(name), 0));
    }
    if token.is_admin() {
        for name in ["SeBackupPrivilege", "SeRestorePrivilege", "SeDebugPrivilege", "SeSystemtimePrivilege", "SeTakeOwnershipPrivilege"] {
            list.push((privilege_luid(name), 0));
        }
        // Enabled by default: making sections in `Global\` (#438).
        list.push((privilege_luid("SeCreateGlobalPrivilege"), 3));
        // Held, not enabled: CreateSymbolicLink enables it itself
        // (`ntfile1599.c link1680p`, #1680).
        list.push((privilege_luid("SeCreateSymbolicLinkPrivilege"), 0));
    }
    list
}

/// IsUserAnAdmin: an administrator, elevated.
pub fn is_user_an_admin(ctx: &ApiContext) -> u32 {
    u32::from(ctx.shared.borrow().token.is_admin())
}
