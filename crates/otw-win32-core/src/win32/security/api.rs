//! The security functions programs call (ADVAPI32, SECUR32, SHELL32):
//! process tokens, SIDs, account names. They answer from the process's
//! token (`SharedState::token`), truthfully: an administrator who is not
//! elevated is not a member of Administrators, as Windows filters the
//! group. Windows 95 programs (told they run on Windows 95, which has no
//! security) still find OpenProcessToken and its kin not implemented.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::descriptor;
use super::sid::{self, Sid};
use super::token::{Token, COMPUTER};
use crate::win32::{read_cstr, unicode, ApiContext, ApiOutcome, GuestMemory};

const INSUFFICIENT_BUFFER: u32 = 122;
const MORE_DATA: u32 = 234;
const INVALID_PARAMETER: u32 = 87;
const NONE_MAPPED: u32 = 1332;
const NO_TOKEN: u32 = 1008;
const NOT_ALL_ASSIGNED: u32 = 1300;
const CALL_NOT_IMPLEMENTED: u32 = 120;
/// ERROR_NO_SUCH_LOGON_SESSION: a token with no linked token.
const NO_SUCH_LOGON_SESSION: u32 = 1312;
const E_INVALIDARG: u32 = 0x8007_0057;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "IsUserAnAdmin" | "RevertToSelf" | "RegDisablePredefinedCache" | "RegDisablePredefinedCacheEx" => 0,
        "SetKernelObjectSecurity" => 3,
        "IsValidAcl" => 1,
        "DeleteAce" => 2,
        "GetAce" => 3,
        "GetAclInformation" => 4,
        "AddAce" => 5,
        "BuildTrusteeWithSidW" | "BuildTrusteeWithSidA" | "DeriveAppContainerSidFromAppContainerName" => 2,
        "CreateAppContainerProfile" => 6,
        "DeleteAppContainerProfile" | "AppContainerUnregisterSid" | "AppContainerFreeMemory" => 1,
        "AppContainerRegisterSid" => 3,
        "AppContainerLookupMoniker" | "GetAppContainerFolderPath" => 2,
        "GetAppContainerNamedObjectPath" => 5,
        "DeriveCapabilitySidsFromName" => 5,
        "NtCreateLowBoxToken" => 9,
        "RtlDeriveCapabilitySidsFromName" | "CreateAppContainerToken" => 3,
        "ImpersonateLoggedOnUser" | "ImpersonateSelf" | "IsTokenRestricted" => 1,
        "SetThreadToken" => 2,
        "SetTokenInformation" => 4,
        "CreateProcessAsUserW" | "CreateProcessAsUserA" => 11,
        "FreeSid" | "GetSidSubAuthorityCount" | "GetSidIdentifierAuthority" | "GetSecurityDescriptorLength" => 1,
        "GetUserNameA" | "GetUserNameW" | "EqualSid" | "GetSidSubAuthority" | "ConvertSidToStringSidA" | "ConvertSidToStringSidW"
        | "ConvertStringSidToSidA" | "ConvertStringSidToSidW" => 2,
        "OpenProcessToken" | "CheckTokenMembership" | "GetUserNameExA" | "GetUserNameExW" | "LookupPrivilegeValueA" | "LookupPrivilegeValueW"
        | "GetSecurityDescriptorOwner" | "GetSecurityDescriptorGroup" => 3,
        "OpenThreadToken" | "CreateWellKnownSid" | "GetSecurityDescriptorDacl" | "GetSecurityDescriptorSacl" => 4,
        "GetTokenInformation" => 5,
        "SetEntriesInAclW" | "SetEntriesInAclA" => 4,
        "BuildExplicitAccessWithNameW" | "BuildExplicitAccessWithNameA" => 5,
        "BuildTrusteeWithNameW" | "BuildTrusteeWithNameA" => 2,
        "SetFileSecurityW" | "SetFileSecurityA" => 3,
        "GetFileSecurityW" | "GetFileSecurityA" => 5,
        "ConvertSecurityDescriptorToStringSecurityDescriptorW" | "ConvertSecurityDescriptorToStringSecurityDescriptorA" => 5,
        "ConvertStringSecurityDescriptorToSecurityDescriptorA" => 4,
        "SetNamedSecurityInfoW" | "SetNamedSecurityInfoA" | "SetSecurityInfo" => 7,
        "GetNamedSecurityInfoW" | "GetNamedSecurityInfoA" => 8,
        "CreateRestrictedToken" => 9,
        "DuplicateToken" | "GetUserProfileDirectoryW" | "GetUserProfileDirectoryA" => 3,
        "DuplicateTokenEx" => 6,
        "AdjustTokenPrivileges" => 6,
        "LookupAccountSidA" | "LookupAccountSidW" | "LookupAccountNameA" | "LookupAccountNameW" => 7,
        "AllocateAndInitializeSid" => 11,
        "AccessCheck" => 8,
        "CreatePrivateObjectSecurity" | "ConvertToAutoInheritPrivateObjectSecurity" | "SetPrivateObjectSecurityEx" => 6,
        "CreatePrivateObjectSecurityEx" => 8,
        "CreatePrivateObjectSecurityWithMultipleInheritance" => 9,
        "SetPrivateObjectSecurity" | "GetPrivateObjectSecurity" => 5,
        "DestroyPrivateObjectSecurity" => 1,
        _ => return None,
    })
}

/// An ACL's bytes, as long as its header says it is.
fn acl_bytes(memory: &mut dyn GuestMemory, acl: u32) -> Vec<u8> {
    let head = memory.read_bytes(acl, 8).unwrap_or_default();
    if head.len() < 8 {
        return head;
    }
    let size = (u16::from_le_bytes([head[2], head[3]]) as usize).max(8);
    memory.read_bytes(acl, size).unwrap_or(head)
}

fn set_error(ctx: &ApiContext, code: u32) {
    ctx.shared.borrow_mut().last_error = code;
}

fn fail(ctx: &ApiContext, code: u32) -> u32 {
    set_error(ctx, code);
    0
}

fn token(ctx: &ApiContext) -> Token {
    ctx.shared.borrow().token.clone()
}

/// The token a handle stands for (see `handles`).
fn token_of(ctx: &ApiContext, handle: u32) -> Option<Token> {
    super::handles::read(ctx, handle)
}

/// A token handle of the calling process (or a token pseudo-handle).
fn is_token(ctx: &ApiContext, handle: u32) -> bool {
    super::handles::target(ctx, handle).is_some() || handle == super::handles::CURRENT_THREAD_TOKEN
}

/// The (process, thread) a thread handle names: the calling thread
/// (`GetCurrentThread`), a thread of this process, or the first thread
/// of a process it started (CreateProcess's thread handle).
fn thread_of(ctx: &ApiContext, handle: u32) -> Option<(u32, u32)> {
    let shared = ctx.shared.borrow();
    if handle == u32::MAX - 1 {
        return Some((shared.pid, shared.current_thread));
    }
    match shared.sync.objects.get(&handle) {
        Some(crate::win32::sync::Object::Thread { id, .. }) => Some((shared.pid, *id)),
        Some(crate::win32::sync::Object::Process { pid, .. }) => Some((*pid, super::handles::main_thread(*pid))),
        _ => None,
    }
}

/// An administrator's other token (UAC's split token): the elevated one
/// of an unelevated process, the limited one of an elevated process. A
/// standard user (or the legacy user) has none.
pub fn linked(token: &Token) -> Option<Token> {
    if token.elevation_type() == super::token::ElevationType::Default {
        return None;
    }
    let mut other = token.clone();
    other.elevated = !token.elevated;
    other.virtualized = false;
    Some(other)
}

/// A program told it runs on Windows 95.
fn windows_95(ctx: &ApiContext) -> bool {
    let shared = ctx.shared.borrow();
    !shared.x64 && !shared.needs_nt
}

fn alloc(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

/// ERROR_INVALID_SECURITY_DESCR.
const INVALID_SECURITY_DESCR: u32 = 1338;
const ACCESS_DENIED: u32 = 5;
const NOACCESS: u32 = 998;
/// PRIVILEGE_SET with its one LUID_AND_ATTRIBUTES.
const PRIVILEGE_SET_SIZE: u32 = 20;

/// Where a program's security descriptor keeps its parts.
fn descriptor_parts(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u32) -> Option<descriptor::Parts> {
    if va == 0 {
        return None;
    }
    let head = memory.read_bytes(va, 40).or_else(|| memory.read_bytes(va, 20))?;
    descriptor::parts(&head, va as u64, crate::win32::ptr_size(ctx) == 8)
}

fn read_sid(memory: &mut dyn GuestMemory, va: u32) -> Option<Sid> {
    if va == 0 {
        return None;
    }
    let head = memory.read_bytes(va, 8)?;
    let bytes = memory.read_bytes(va, Sid::length(head[1].min(15) as usize))?;
    Sid::from_bytes(&bytes)
}

fn read_text(memory: &mut dyn GuestMemory, va: u32, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    if wide {
        String::from_utf16_lossy(&unicode::read_wstr(memory, va))
    } else {
        String::from_utf8_lossy(&read_cstr(memory, va)).into_owned()
    }
}

/// Write `text` with its terminator (ANSI or UTF-16).
fn write_text(memory: &mut dyn GuestMemory, va: u32, text: &str, wide: bool) {
    if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        unicode::write_wide(memory, va, &units, true);
    } else {
        let mut bytes = unicode::string_to_cp(text);
        bytes.push(0);
        let _ = memory.write_bytes(va, &bytes);
    }
}

/// The accounts' names and SIDs, for looking them up.
fn account_of_sid(token: &Token, sid: &Sid) -> Option<(String, String, u32)> {
    if *sid == token.user.sid {
        return Some((COMPUTER.into(), token.user.name.clone(), 1));
    }
    if let Some((domain, name, kind)) = sid::well_known(sid) {
        return Some((domain.into(), name.into(), kind));
    }
    let accounts = super::store::load();
    accounts.by_sid(sid).map(|a| (COMPUTER.to_string(), a.name.clone(), 1))
}

fn sid_of_name(token: &Token, name: &str) -> Option<(Sid, String, u32)> {
    let short = name.rsplit_once('\\').map(|(domain, short)| (Some(domain), short)).unwrap_or((None, name));
    let (domain, short) = short;
    let ours = domain.is_none_or(|d| d.eq_ignore_ascii_case(COMPUTER) || d == ".");
    if ours && short.eq_ignore_ascii_case(&token.user.name) {
        return Some((token.user.sid.clone(), COMPUTER.into(), 1));
    }
    if let Some((sid, domain, _, kind)) = sid::well_known_named(name) {
        return Some((sid, domain.into(), kind));
    }
    if !ours {
        return None;
    }
    let accounts = super::store::load();
    if domain.is_none() && short.eq_ignore_ascii_case(COMPUTER) {
        // The computer itself: its domain SID (SidTypeDomain).
        return Some((Sid::new(5, &[21, accounts.machine[0], accounts.machine[1], accounts.machine[2]]), COMPUTER.into(), 3));
    }
    accounts.find(short).map(|a| (accounts.sid(a), COMPUTER.to_string(), 1))
}

/// SID_AND_ATTRIBUTES entries followed by their SIDs, laid out at `base`
/// for a process with `ptr`-byte pointers, after `head` bytes of header.
fn sid_table(base: u32, ptr: u32, head: Vec<u8>, entries: &[(Sid, u32)]) -> Vec<u8> {
    let entry = 2 * ptr;
    let mut out = head;
    let mut sid_at = base + out.len() as u32 + entry * entries.len() as u32;
    let mut sids = Vec::new();
    for (sid, attributes) in entries {
        let bytes = sid.to_bytes();
        let mut record = vec![0u8; entry as usize];
        record[..ptr as usize].copy_from_slice(&u64::from(sid_at).to_le_bytes()[..ptr as usize]);
        record[ptr as usize..ptr as usize + 4].copy_from_slice(&attributes.to_le_bytes());
        out.extend_from_slice(&record);
        sid_at += bytes.len() as u32;
        sids.extend_from_slice(&bytes);
    }
    out.extend_from_slice(&sids);
    out
}

/// The named capability that makes an AppContainer a less privileged
/// one (not one of ALL APPLICATION PACKAGES).
pub const LPAC_CAPABILITY: &str = "WIN://NOALLAPPPKG";

/// A copy of `sid` in the process's heap, its address written at `out`.
fn write_new_sid(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u32, sid: &Sid) {
    let bytes = sid.to_bytes();
    let at = alloc(ctx, bytes.len() as u32);
    let _ = memory.write_bytes(at, &bytes);
    let _ = memory.write_ptr(out, u64::from(at));
}

/// What GetTokenInformation returns for an information class, laid out
/// at `base`; `None` for a class it does not answer.
pub fn token_information(token: &Token, class: u32, base: u32, ptr: u32) -> Option<Vec<u8>> {
    let dword = |value: u32| Some(value.to_le_bytes().to_vec());
    match class {
        // TokenUser: one SID_AND_ATTRIBUTES (deny-only in a lockdown).
        1 => {
            let attributes = if token.user_deny_only() { super::token::GROUP_USE_FOR_DENY_ONLY } else { 0 };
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
            let acl = token.limits.default_dacl.clone().unwrap_or_else(|| super::acl::build(&super::private::default_dacl(token)));
            let mut out = u64::from(base + ptr).to_le_bytes()[..ptr as usize].to_vec();
            out.extend_from_slice(&acl);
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
            let attributes = super::token::GROUP_MANDATORY | super::token::GROUP_ENABLED_BY_DEFAULT | super::token::GROUP_ENABLED | super::token::GROUP_LOGON_ID;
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
            let mut out = u64::from(base + ptr).to_le_bytes()[..ptr as usize].to_vec();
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
        25 => Some(sid_table(base, ptr, Vec::new(), &[(token.integrity(), super::token::GROUP_INTEGRITY)])),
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
            let mut out = u64::from(base + ptr).to_le_bytes()[..ptr as usize].to_vec();
            out.extend_from_slice(&app_container.package.to_bytes());
            Some(out)
        }
        27 => dword(1),
        _ => None,
    }
}

const SE_PRIVILEGE_ENABLED: u32 = 2;
const SE_PRIVILEGE_REMOVED: u32 = 4;
const CHANGE_NOTIFY: &str = "SeChangeNotifyPrivilege";

/// The LUID OTW gives a privilege's name (LookupPrivilegeValue).
pub fn privilege_luid(name: &str) -> u32 {
    2 + name.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b.to_ascii_lowercase()))) % 30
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
    }
    list
}

/// IsUserAnAdmin: an administrator, elevated.
pub fn is_user_an_admin(ctx: &ApiContext) -> u32 {
    u32::from(ctx.shared.borrow().token.is_admin())
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let wide = name.ends_with('W');
    let ptr = crate::win32::ptr_size(ctx);
    let value = match name {
        // Windows 95 has none of these.
        "OpenProcessToken" | "GetTokenInformation" | "AdjustTokenPrivileges" | "AllocateAndInitializeSid" | "LookupPrivilegeValueA" | "LookupPrivilegeValueW"
            if windows_95(ctx) =>
        {
            fail(ctx, CALL_NOT_IMPLEMENTED)
        }
        // OpenProcessToken(process, access, &token).
        "OpenProcessToken" => {
            if args[2] == 0 {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            let me = ctx.shared.borrow().pid;
            let pid = if args[0] == u32::MAX { Some(me) } else { crate::win32::sync::process_id(ctx, args[0]) };
            let Some(pid) = pid else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            let handle = super::handles::process_handle(ctx, pid);
            let _ = memory.write_ptr(args[2], u64::from(handle));
            1
        }
        // OpenThreadToken(thread, access, as self, &token): the token the
        // thread impersonates, as a token of its own; ERROR_NO_TOKEN when
        // it impersonates no one (callers then take the process's).
        "OpenThreadToken" => {
            let Some((pid, thread)) = thread_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            match super::handles::thread_token(pid, thread) {
                Some(token) => {
                    let handle = super::handles::new_handle(ctx, token);
                    let _ = memory.write_ptr(args[3], u64::from(handle));
                    1
                }
                None => fail(ctx, NO_TOKEN),
            }
        }
        // GetTokenInformation(token, class, buffer, length, &needed).
        "GetTokenInformation" => {
            let Some(token) = token_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            // TokenLinkedToken: a new handle to the other token.
            let found = if args[1] == 19 {
                if linked(&token).is_none() {
                    return Some(ApiOutcome::new(fail(ctx, NO_SUCH_LOGON_SESSION), count));
                }
                Some(vec![0u8; ptr as usize])
            } else {
                token_information(&token, args[1], args[2], ptr)
            };
            let Some(mut bytes) = found else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            if args[4] != 0 {
                let _ = memory.write_u32(args[4], bytes.len() as u32);
            }
            if args[2] == 0 || (args[3] as usize) < bytes.len() {
                fail(ctx, INSUFFICIENT_BUFFER)
            } else {
                if args[1] == 19 {
                    let other = linked(&token).expect("checked above");
                    let handle = super::handles::new_handle(ctx, other);
                    bytes = u64::from(handle).to_le_bytes()[..ptr as usize].to_vec();
                }
                let _ = memory.write_bytes(args[2], &bytes);
                1
            }
        }
        // SetTokenInformation(token, class, information, length): the
        // integrity level (lowered, never raised) and the default DACL.
        "SetTokenInformation" => {
            let changed = match args[1] {
                25 => {
                    let sid_at = memory.read_ptr(args[2]).unwrap_or(0) as u32;
                    let Some(rid) = read_sid(memory, sid_at).filter(|sid| sid.authority == 16).and_then(|sid| sid.rid()) else {
                        return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
                    };
                    if !is_token(ctx, args[0]) {
                        return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
                    }
                    if !super::handles::modify(ctx, args[0], |token| token.set_integrity(rid)) {
                        // ERROR_PRIVILEGE_NOT_HELD: raising it.
                        return Some(ApiOutcome::new(fail(ctx, 1314), count));
                    }
                    if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
                        let token = token(ctx);
                        eprintln!(
                            "[access] process {:#x}: token {:#x} at integrity {rid:#x}; the process runs at {:#x}, restricted to {:?}, {} SIDs deny-only{}; its broker intercepts {:?}",
                            ctx.shared.borrow().pid,
                            args[0],
                            token.integrity_rid(),
                            token.limits.restricting.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                            token.limits.deny_only.len(),
                            token.limits.app_container.as_ref().map_or(String::new(), |ac| format!(
                                ", in AppContainer {}{} with {} capabilities",
                                ac.package,
                                if ac.lpac { " (less privileged)" } else { "" },
                                ac.capabilities.len()
                            )),
                            crate::win32::ntfile::interceptions(ctx, memory)
                        );
                    }
                    true
                }
                6 => {
                    let acl_at = memory.read_ptr(args[2]).unwrap_or(0) as u32;
                    let size = memory.read_bytes(acl_at + 2, 2).map_or(8, |b| u16::from_le_bytes([b[0], b[1]]) as usize);
                    let acl = (acl_at != 0).then(|| memory.read_bytes(acl_at, size.max(8)).unwrap_or_default());
                    super::handles::modify(ctx, args[0], |token| {
                        token.limits.default_dacl = acl;
                        true
                    })
                }
                // TokenSessionId and the rest: accepted.
                _ => is_token(ctx, args[0]),
            };
            if changed {
                1
            } else {
                fail(ctx, INVALID_HANDLE)
            }
        }
        // SetThreadToken(&thread or null, token or null): the thread
        // impersonates the token (or stops).
        "SetThreadToken" => {
            let thread = if args[0] == 0 {
                let shared = ctx.shared.borrow();
                Some((shared.pid, shared.current_thread))
            } else {
                let handle = memory.read_ptr(args[0]).unwrap_or(0) as u32;
                thread_of(ctx, handle)
            };
            let Some((pid, thread)) = thread else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            if args[1] == 0 {
                super::handles::set_thread_token(pid, thread, None);
                return Some(ApiOutcome::new(1, count));
            }
            let Some(token) = token_of(ctx, args[1]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            if token.limits.impersonation.is_none() {
                return Some(ApiOutcome::new(fail(ctx, 1349), count)); // ERROR_BAD_TOKEN_TYPE
            }
            super::handles::set_thread_token(pid, thread, Some(token));
            1
        }
        // CreateProcessAsUser(token, then CreateProcess's ten): the new
        // process runs as the token (a sandbox's lockdown token).
        "CreateProcessAsUserW" | "CreateProcessAsUserA" => {
            let Some(mut token) = token_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            if token.limits.impersonation.is_some() {
                return Some(ApiOutcome::new(fail(ctx, 1349), count)); // ERROR_BAD_TOKEN_TYPE
            }
            token.limits.impersonation = None;
            ctx.shared.borrow_mut().pending_token = Some(token);
            let create = if wide { "CreateProcessW" } else { "CreateProcessA" };
            let name = crate::kernel::pe::ImportName::ByName(create.into());
            // (The program's own arguments passed on: an A call's text in
            // the code page, #726.)
            let value = crate::win32::dispatch_forwarded(ctx, memory, "KERNEL32.dll", &name, &args[1..11], 0).map_or(0, |o| o.value);
            // Not taken when it failed early.
            ctx.shared.borrow_mut().pending_token = None;
            value
        }
        // ImpersonateLoggedOnUser(token): the calling thread acts as it.
        "ImpersonateLoggedOnUser" => {
            let Some(mut token) = token_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            token.limits.impersonation.get_or_insert(super::token::SECURITY_IMPERSONATION);
            let (pid, thread) = { let shared = ctx.shared.borrow(); (shared.pid, shared.current_thread) };
            super::handles::set_thread_token(pid, thread, Some(token));
            1
        }
        // ImpersonateSelf(level): the thread acts as the process.
        "ImpersonateSelf" => {
            let mut token = token(ctx);
            token.limits.impersonation = Some(args[0]);
            let (pid, thread) = { let shared = ctx.shared.borrow(); (shared.pid, shared.current_thread) };
            super::handles::set_thread_token(pid, thread, Some(token));
            1
        }
        "RevertToSelf" => {
            let (pid, thread) = { let shared = ctx.shared.borrow(); (shared.pid, shared.current_thread) };
            super::handles::set_thread_token(pid, thread, None);
            1
        }
        // HKEY_CURRENT_USER is looked up afresh on each open already.
        "RegDisablePredefinedCache" | "RegDisablePredefinedCacheEx" => 0,
        // (object, what, descriptor): an event's, a mutex's, a
        // semaphore's or a section's DACL is kept (#421); OTW's other
        // objects keep no descriptors of their own (a sandboxed process
        // labels its process object so).
        // A kernel object's handle, or a file's or a key's.
        "SetKernelObjectSecurity" => match set_from_descriptor(ctx, memory, any_handle_object(ctx, args[0]), args[1], args[2]) {
            0 => 1,
            code => fail(ctx, code),
        },
        // (acl, index, &ace): where the ACE is in the ACL.
        "GetAce" => match super::acl::spans(&acl_bytes(memory, args[0])) {
            Ok((spans, _)) => match spans.get(args[1] as usize) {
                Some(&(at, _)) => {
                    let _ = memory.write_ptr(args[2], args[0] as u64 + at as u64);
                    1
                }
                None => fail(ctx, 87),
            },
            Err(code) => fail(ctx, code),
        },
        // (acl, index)
        "DeleteAce" => {
            let mut acl = acl_bytes(memory, args[0]);
            match super::acl::delete_ace(&mut acl, args[1] as usize) {
                Ok(()) => {
                    let _ = memory.write_bytes(args[0], &acl);
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (acl, revision, index, ACEs, their length)
        "AddAce" => {
            let mut acl = acl_bytes(memory, args[0]);
            let aces = memory.read_bytes(args[3], args[4] as usize).unwrap_or_default();
            match super::acl::add_aces(&mut acl, args[2], &aces) {
                Ok(()) => {
                    let _ = memory.write_bytes(args[0], &acl);
                    1
                }
                Err(code) => fail(ctx, code),
            }
        }
        // (acl, &information, its length, class): AclRevisionInformation
        // (1) or AclSizeInformation (2: ACEs, bytes used, bytes free).
        "GetAclInformation" => {
            let acl = acl_bytes(memory, args[0]);
            match (super::acl::spans(&acl), args[3]) {
                (Err(code), _) => fail(ctx, code),
                (Ok(_), 1) if args[2] >= 4 => {
                    let _ = memory.write_u32(args[1], acl[0] as u32);
                    1
                }
                (Ok((spans, used)), 2) if args[2] >= 12 => {
                    let mut info = (spans.len() as u32).to_le_bytes().to_vec();
                    info.extend_from_slice(&(used as u32).to_le_bytes());
                    info.extend_from_slice(&((acl.len() - used) as u32).to_le_bytes());
                    let _ = memory.write_bytes(args[1], &info);
                    1
                }
                (Ok(_), 1 | 2) => fail(ctx, 122), // ERROR_INSUFFICIENT_BUFFER
                _ => fail(ctx, 87),
            }
        }
        // (acl): its header and entries parse, within its size.
        "IsValidAcl" => {
            let head = memory.read_bytes(args[0], 8).unwrap_or_default();
            let valid = head.len() == 8 && matches!(head[0], 2 | 4) && {
                let size = u16::from_le_bytes([head[2], head[3]]) as usize;
                size >= 8 && memory.read_bytes(args[0], size).is_some_and(|bytes| super::acl::parse(&bytes).is_ok())
            };
            if !valid {
                set_error(ctx, 1336); // ERROR_INVALID_ACL
            }
            u32::from(valid)
        }
        // (&trustee, sid): TRUSTEE_IS_SID, of an unknown kind.
        "BuildTrusteeWithSidW" | "BuildTrusteeWithSidA" => {
            // The name after the pointer and three DWORDs (aligned).
            let name = if ptr == 8 { 24 } else { 16 };
            let mut trustee = vec![0u8; name + ptr as usize];
            trustee[name..].copy_from_slice(&u64::from(args[1]).to_le_bytes()[..ptr as usize]);
            let _ = memory.write_bytes(args[0], &trustee);
            0
        }
        "IsTokenRestricted" => match token_of(ctx, args[0]) {
            Some(token) => u32::from(token.is_restricted()),
            None => fail(ctx, INVALID_HANDLE),
        },
        // CheckTokenMembership(token or 0, sid, &is member).
        "CheckTokenMembership" => {
            let Some(sid) = read_sid(memory, args[1]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let token = if args[0] == 0 { Some(super::handles::effective(ctx)) } else { token_of(ctx, args[0]) };
            let Some(token) = token else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            let member = token.is_member(&sid);
            let _ = memory.write_u32(args[2], u32::from(member));
            1
        }
        "IsUserAnAdmin" => is_user_an_admin(ctx),
        // AdjustTokenPrivileges: granted only to an elevated process (the
        // call succeeds either way; ERROR_NOT_ALL_ASSIGNED says which).
        // (token, disable all, TOKEN_PRIVILEGES, length, previous, &length):
        // removing a privilege (SE_PRIVILEGE_REMOVED: a sandbox's lockdown
        // taking even SeChangeNotifyPrivilege) changes the token; enabling
        // one only an elevated token may (ERROR_NOT_ALL_ASSIGNED says so).
        "AdjustTokenPrivileges" => {
            if args[5] != 0 {
                let _ = memory.write_u32(args[5], 4);
            }
            if args[4] != 0 && args[3] >= 4 {
                let _ = memory.write_u32(args[4], 0);
            }
            let wanted: Vec<(u32, u32)> = if args[2] == 0 {
                Vec::new()
            } else {
                let count = memory.read_u32(args[2]).unwrap_or(0).min(64);
                (0..count).map(|i| (memory.read_u32(args[2] + 4 + 12 * i).unwrap_or(0), memory.read_u32(args[2] + 12 + 12 * i).unwrap_or(0))).collect()
            };
            let removed: Vec<u32> = wanted.iter().filter(|(_, attributes)| attributes & SE_PRIVILEGE_REMOVED != 0).map(|&(luid, _)| luid).collect();
            if !removed.is_empty() {
                super::handles::modify(ctx, args[0], |token| {
                    token.limits.no_privileges = true;
                    if removed.contains(&privilege_luid(CHANGE_NOTIFY)) {
                        token.limits.no_traverse = true;
                    }
                    true
                });
            }
            // Asking for all to be disabled (no list) is no enabling either.
            let enabling = args[1] == 0 && (wanted.is_empty() || wanted.iter().any(|(_, attributes)| attributes & SE_PRIVILEGE_ENABLED != 0));
            let elevated = token_of(ctx, args[0]).unwrap_or_else(|| token(ctx)).elevated;
            set_error(ctx, if enabling && !elevated { NOT_ALL_ASSIGNED } else { 0 });
            1
        }
        // LookupPrivilegeValue(system, name, &luid): a LUID per name.
        "LookupPrivilegeValueA" | "LookupPrivilegeValueW" => {
            let text = read_text(memory, args[1], wide);
            let luid = privilege_luid(&text);
            let _ = memory.write_bytes(args[2], &[luid.to_le_bytes(), 0u32.to_le_bytes()].concat());
            1
        }
        // GetUserName(buffer, &size in characters, terminator included).
        "GetUserNameA" | "GetUserNameW" => {
            let name = token(ctx).user.name;
            let needed = name.encode_utf16().count() as u32 + 1;
            let capacity = memory.read_u32(args[1]).unwrap_or(0);
            let _ = memory.write_u32(args[1], needed);
            if args[0] == 0 || capacity < needed {
                fail(ctx, INSUFFICIENT_BUFFER)
            } else {
                write_text(memory, args[0], &name, wide);
                1
            }
        }
        // GetUserNameEx(format, buffer, &size): the SAM name (2) or the
        // display name (3); a computer outside a domain has no others.
        "GetUserNameExA" | "GetUserNameExW" => {
            let token = token(ctx);
            let text = match args[0] {
                2 => token.sam_name(),
                3 => token.user.name.clone(),
                _ => return Some(ApiOutcome::new(fail(ctx, NONE_MAPPED), count)),
            };
            let needed = text.encode_utf16().count() as u32 + 1;
            let capacity = memory.read_u32(args[2]).unwrap_or(0);
            if args[1] == 0 || capacity < needed {
                let _ = memory.write_u32(args[2], needed);
                fail(ctx, MORE_DATA)
            } else {
                write_text(memory, args[1], &text, wide);
                let _ = memory.write_u32(args[2], needed - 1);
                1
            }
        }
        // LookupAccountSid(system, sid, name, &name chars, domain, &domain
        // chars, &use).
        "LookupAccountSidA" | "LookupAccountSidW" => {
            let Some(sid) = read_sid(memory, args[1]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let Some((domain, account, kind)) = account_of_sid(&token(ctx), &sid) else {
                return Some(ApiOutcome::new(fail(ctx, NONE_MAPPED), count));
            };
            let (name_room, domain_room) = (memory.read_u32(args[3]).unwrap_or(0), memory.read_u32(args[5]).unwrap_or(0));
            let (name_needed, domain_needed) = (account.encode_utf16().count() as u32 + 1, domain.encode_utf16().count() as u32 + 1);
            if args[2] == 0 || args[4] == 0 || name_room < name_needed || domain_room < domain_needed {
                let _ = memory.write_u32(args[3], name_needed);
                let _ = memory.write_u32(args[5], domain_needed);
                fail(ctx, INSUFFICIENT_BUFFER)
            } else {
                write_text(memory, args[2], &account, wide);
                write_text(memory, args[4], &domain, wide);
                let _ = memory.write_u32(args[3], name_needed - 1);
                let _ = memory.write_u32(args[5], domain_needed - 1);
                if args[6] != 0 {
                    let _ = memory.write_u32(args[6], kind);
                }
                1
            }
        }
        // LookupAccountName(system, name, sid, &sid bytes, domain, &domain
        // chars, &use).
        "LookupAccountNameA" | "LookupAccountNameW" => {
            let text = read_text(memory, args[1], wide);
            let Some((sid, domain, kind)) = sid_of_name(&token(ctx), &text) else {
                return Some(ApiOutcome::new(fail(ctx, NONE_MAPPED), count));
            };
            let bytes = sid.to_bytes();
            let (sid_room, domain_room) = (memory.read_u32(args[3]).unwrap_or(0), memory.read_u32(args[5]).unwrap_or(0));
            let domain_needed = domain.encode_utf16().count() as u32 + 1;
            if args[2] == 0 || args[4] == 0 || (sid_room as usize) < bytes.len() || domain_room < domain_needed {
                let _ = memory.write_u32(args[3], bytes.len() as u32);
                let _ = memory.write_u32(args[5], domain_needed);
                fail(ctx, INSUFFICIENT_BUFFER)
            } else {
                let _ = memory.write_bytes(args[2], &bytes);
                write_text(memory, args[4], &domain, wide);
                let _ = memory.write_u32(args[3], bytes.len() as u32);
                let _ = memory.write_u32(args[5], domain_needed - 1);
                if args[6] != 0 {
                    let _ = memory.write_u32(args[6], kind);
                }
                1
            }
        }
        // AllocateAndInitializeSid(&authority, count, s0..s7, &sid).
        "AllocateAndInitializeSid" => {
            let authority = memory.read_bytes(args[0], 6).unwrap_or_default();
            let mut value = [0u8; 8];
            value[2..2 + authority.len().min(6)].copy_from_slice(&authority[..authority.len().min(6)]);
            let count_subs = (args[1] & 0xFF).min(8) as usize;
            let sid = Sid::new(u64::from_be_bytes(value), &args[2..2 + count_subs]);
            let bytes = sid.to_bytes();
            let block = alloc(ctx, bytes.len() as u32);
            let _ = memory.write_bytes(block, &bytes);
            let _ = memory.write_ptr(args[10], u64::from(block));
            u32::from(block != 0)
        }
        "FreeSid" => {
            ctx.shared.borrow_mut().heap.free(args[0]);
            0
        }
        // USERENV's DeriveAppContainerSidFromAppContainerName(name, &sid):
        // the AppContainer's SID (FreeSid frees it).
        "DeriveAppContainerSidFromAppContainerName" => {
            let name = read_text(memory, args[0], true);
            if args[1] == 0 || name.is_empty() {
                E_INVALIDARG
            } else {
                write_new_sid(ctx, memory, args[1], &sid::app_container(&name));
                0
            }
        }
        // CreateAppContainerProfile(name, display name, description,
        // capabilities, count, &sid): registered, with its SID;
        // HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS) when it is already.
        "CreateAppContainerProfile" => {
            let name = read_text(memory, args[0], true);
            if name.is_empty() || args[5] == 0 {
                E_INVALIDARG
            } else {
                let package = sid::app_container(&name);
                if !super::app_container::register(&package, &name) {
                    0x8007_00B7
                } else {
                    // Its profile folder, in the caller's user's profile
                    // (#396).
                    super::app_container::create_profile(&token(ctx), &name);
                    write_new_sid(ctx, memory, args[5], &package);
                    0
                }
            }
        }
        "DeleteAppContainerProfile" => {
            let name = read_text(memory, args[0], true);
            super::app_container::unregister(&sid::app_container(&name));
            super::app_container::delete_profile(&token(ctx), &name);
            0
        }
        // GetAppContainerFolderPath(package SID as text, &path): the
        // package's `AC` folder, to free with CoTaskMemFree;
        // HRESULT_FROM_WIN32(ERROR_NOT_FOUND) for a package that is not
        // registered.
        "GetAppContainerFolderPath" => {
            let package = Sid::parse(&read_text(memory, args[0], true));
            match package.and_then(|package| super::app_container::moniker(&package)) {
                _ if args[1] == 0 => E_INVALIDARG,
                Some(moniker) => {
                    let path = super::app_container::folder(&token(ctx), &moniker);
                    let units: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                    let at = alloc(ctx, units.len() as u32);
                    let _ = memory.write_bytes(at, &units);
                    let _ = memory.write_ptr(args[1], u64::from(at));
                    0
                }
                None => {
                    let _ = memory.write_ptr(args[1], 0);
                    0x8007_0490
                }
            }
        }
        // GetAppContainerNamedObjectPath(token, package SID, length,
        // buffer, &length): BOOL. Where the package's named objects are
        // (`AppContainerNamedObjects\<SID>`): the given SID's, else the
        // token's (NULL: the caller's) AppContainer's.
        "GetAppContainerNamedObjectPath" => {
            let package = match read_sid(memory, args[1]) {
                Some(package) => Some(package),
                None => {
                    let token = if args[0] == 0 { Some(token(ctx)) } else { token_of(ctx, args[0]) };
                    token.and_then(|t| t.limits.app_container.map(|ac| ac.package))
                }
            };
            let Some(package) = package else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let path = super::app_container::named_object_path(&package);
            let units: Vec<u16> = path.encode_utf16().collect();
            let needed = units.len() as u32 + 1;
            if args[4] != 0 {
                let _ = memory.write_u32(args[4], needed);
            }
            if args[3] == 0 || args[2] < needed {
                return Some(ApiOutcome::new(fail(ctx, INSUFFICIENT_BUFFER), count));
            }
            unicode::write_wide(memory, args[3], &units, true);
            1
        }
        // KERNELBASE's AppContainerRegisterSid(sid, moniker, display name)
        // and AppContainerUnregisterSid(sid): Chromium's sandbox makes its
        // AppContainer profiles with them.
        "AppContainerRegisterSid" => match read_sid(memory, args[0]) {
            Some(package) => {
                let moniker = read_text(memory, args[1], true);
                super::app_container::register(&package, &moniker);
                // Windows makes its profile folder too (#396).
                if !moniker.is_empty() {
                    super::app_container::create_profile(&token(ctx), &moniker);
                }
                0
            }
            None => E_INVALIDARG,
        },
        "AppContainerUnregisterSid" => {
            if let Some(package) = read_sid(memory, args[0]) {
                super::app_container::unregister(&package);
            }
            0
        }
        // AppContainerLookupMoniker(sid, &moniker): its name, to free
        // with AppContainerFreeMemory; HRESULT_FROM_WIN32(ERROR_NOT_FOUND).
        "AppContainerLookupMoniker" => match read_sid(memory, args[0]).and_then(|package| super::app_container::moniker(&package)) {
            Some(moniker) if args[1] != 0 => {
                let units: Vec<u8> = moniker.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                let at = alloc(ctx, units.len() as u32);
                let _ = memory.write_bytes(at, &units);
                let _ = memory.write_ptr(args[1], u64::from(at));
                0
            }
            Some(_) => E_INVALIDARG,
            None => 0x8007_0490,
        },
        "AppContainerFreeMemory" => {
            ctx.shared.borrow_mut().heap.free(args[0]);
            1
        }
        // DeriveCapabilitySidsFromName(name, &group SIDs, &count, &SIDs,
        // &count): one of each, LocalFree'd (each SID and both arrays).
        "DeriveCapabilitySidsFromName" => {
            let name = read_text(memory, args[0], true);
            if name.is_empty() || args.iter().take(5).skip(1).any(|&a| a == 0) {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            let (capability, group) = sid::capability(&name);
            if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
                eprintln!("[access] capability {name}: {capability}");
            }
            for (list, count_at, sid) in [(args[1], args[2], group), (args[3], args[4], capability)] {
                let array = alloc(ctx, ptr);
                write_new_sid(ctx, memory, array, &sid);
                let _ = memory.write_ptr(list, u64::from(array));
                let _ = memory.write_u32(count_at, 1);
            }
            1
        }
        // NTDLL's RtlDeriveCapabilitySidsFromName(&UNICODE_STRING name,
        // group SID, capability SID): both written into the caller's
        // buffers (SECURITY_MAX_SID_SIZE each). Chromium's Sid::FromNamedCapability.
        "RtlDeriveCapabilitySidsFromName" => {
            let length = memory.read_bytes(args[0], 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
            let buffer = memory.read_ptr(args[0] + ptr).unwrap_or(0) as u32;
            let units: Vec<u16> = memory.read_bytes(buffer, length as usize).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let name = String::from_utf16_lossy(&units);
            if args[0] == 0 || name.is_empty() || args[1] == 0 || args[2] == 0 {
                return Some(ApiOutcome::new(0xC000_000D, count)); // STATUS_INVALID_PARAMETER
            }
            let (capability, group) = sid::capability(&name);
            if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
                eprintln!("[access] capability {name}: {capability}");
            }
            let _ = memory.write_bytes(args[1], &group.to_bytes());
            let _ = memory.write_bytes(args[2], &capability.to_bytes());
            0
        }
        // KERNELBASE's CreateAppContainerToken(token or NULL for the
        // process's, &SECURITY_CAPABILITIES, &new token): BOOL. Chromium's
        // AccessToken::CreateAppContainer makes the CDM's token so.
        "CreateAppContainerToken" => {
            let existing = if args[0] == 0 { Some(token(ctx)) } else { token_of(ctx, args[0]) };
            let package = memory.read_ptr(args[1]).and_then(|at| read_sid(memory, at as u32));
            let (Some(existing), Some(package)) = (existing, package) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let list = memory.read_ptr(args[1] + ptr).unwrap_or(0) as u32;
            let listed = memory.read_u32(args[1] + 2 * ptr).unwrap_or(0).min(64);
            let mut capabilities: Vec<Sid> = (0..listed)
                .filter_map(|i| {
                    let at = memory.read_ptr(list + i * 2 * ptr)? as u32;
                    read_sid(memory, at)
                })
                .collect();
            // The capability that opts out of ALL APPLICATION PACKAGES:
            // a less privileged AppContainer.
            let opt_out = sid::capability(LPAC_CAPABILITY).0;
            let lpac = capabilities.contains(&opt_out);
            capabilities.retain(|sid| *sid != opt_out);
            let lowbox = existing.lowbox(super::token::AppContainer { package, capabilities, lpac });
            let handle = super::handles::new_handle(ctx, lowbox);
            let _ = memory.write_ptr(args[2], u64::from(handle));
            1
        }
        // NtCreateLowBoxToken(&token, existing, access, attributes,
        // package SID, capability count, capabilities (SID_AND_ATTRIBUTES),
        // handle count, handles): the token as an AppContainer's.
        "NtCreateLowBoxToken" => {
            let (Some(existing), Some(package)) = (token_of(ctx, args[1]), read_sid(memory, args[4])) else {
                return Some(ApiOutcome::new(0xC000_000D, count)); // STATUS_INVALID_PARAMETER
            };
            let capabilities = (0..args[5].min(64))
                .filter_map(|i| {
                    let at = memory.read_ptr(args[6] + i * 2 * ptr)? as u32;
                    read_sid(memory, at)
                })
                .collect();
            let lowbox = existing.lowbox(super::token::AppContainer { package, capabilities, lpac: false });
            let handle = super::handles::new_handle(ctx, lowbox);
            let _ = memory.write_ptr(args[0], u64::from(handle));
            0
        }
        "EqualSid" => u32::from(matches!((read_sid(memory, args[0]), read_sid(memory, args[1])), (Some(a), Some(b)) if a == b)),
        // Pointers into the SID itself.
        "GetSidSubAuthority" => args[0] + 8 + 4 * args[1],
        "GetSidSubAuthorityCount" => args[0] + 1,
        "GetSidIdentifierAuthority" => args[0] + 2,
        // CreateWellKnownSid(type, domain, sid, &size): the WELL_KNOWN_SID_TYPEs
        // programs use.
        "CreateWellKnownSid" => {
            let Some(text) = well_known_sid(args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let bytes = Sid::parse(text).expect("well-known SIDs parse").to_bytes();
            let capacity = memory.read_u32(args[3]).unwrap_or(0);
            let _ = memory.write_u32(args[3], bytes.len() as u32);
            if args[2] == 0 || (capacity as usize) < bytes.len() {
                fail(ctx, INSUFFICIENT_BUFFER)
            } else {
                let _ = memory.write_bytes(args[2], &bytes);
                1
            }
        }
        // ConvertSidToStringSid(sid, &string): LocalAlloc'd text.
        "ConvertSidToStringSidA" | "ConvertSidToStringSidW" => {
            let Some(sid) = read_sid(memory, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, 1337), count)); // ERROR_INVALID_SID
            };
            let text = sid.to_string();
            let block = alloc(ctx, (text.len() as u32 + 1) * if wide { 2 } else { 1 });
            write_text(memory, block, &text, wide);
            let _ = memory.write_ptr(args[1], u64::from(block));
            1
        }
        "ConvertStringSidToSidA" | "ConvertStringSidToSidW" => {
            let text = read_text(memory, args[0], wide);
            let Some(sid) = Sid::parse(&text) else {
                return Some(ApiOutcome::new(fail(ctx, 1337), count));
            };
            let bytes = sid.to_bytes();
            let block = alloc(ctx, bytes.len() as u32);
            let _ = memory.write_bytes(block, &bytes);
            let _ = memory.write_ptr(args[1], u64::from(block));
            1
        }
        // (descriptor, &owner or &group, &defaulted)
        "GetSecurityDescriptorOwner" | "GetSecurityDescriptorGroup" => {
            let Some(parts) = descriptor_parts(ctx, memory, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_SECURITY_DESCR), count));
            };
            let (sid, defaulted) = if name.ends_with("Owner") {
                (parts.owner, parts.control & descriptor::SE_OWNER_DEFAULTED != 0)
            } else {
                (parts.group, parts.control & descriptor::SE_GROUP_DEFAULTED != 0)
            };
            let _ = memory.write_ptr(args[1], sid);
            if args[2] != 0 {
                let _ = memory.write_u32(args[2], defaulted as u32);
            }
            1
        }
        // (descriptor, &present, &acl, &defaulted)
        // AccessCheck(descriptor, client token, desired access,
        // &GENERIC_MAPPING, privilege set, &its length, &granted, &status):
        // TRUE with the verdict in *status (FALSE: ERROR_ACCESS_DENIED),
        // FALSE when the call itself is wrong. LibreOffice asks it whether
        // it may write to its folders and files as it starts (#482).
        "AccessCheck" => {
            let Some(token) = token_of(ctx, args[1]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            let Some(parts) = descriptor_parts(ctx, memory, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_SECURITY_DESCR), count));
            };
            let words = memory.read_bytes(args[3], 16).filter(|_| args[3] != 0 && args[6] != 0 && args[7] != 0);
            let Some(words) = words else {
                return Some(ApiOutcome::new(fail(ctx, NOACCESS), count));
            };
            let word = |i: usize| u32::from_le_bytes([words[i * 4], words[i * 4 + 1], words[i * 4 + 2], words[i * 4 + 3]]);
            let mapping = super::object_acl::Mapping { read: word(0), write: word(1), execute: word(2), all: word(3) };
            // The privileges used: none. The buffer must hold an empty set.
            if args[5] != 0 {
                if memory.read_u32(args[5]).unwrap_or(0) < PRIVILEGE_SET_SIZE || args[4] == 0 {
                    let _ = memory.write_u32(args[5], PRIVILEGE_SET_SIZE);
                    return Some(ApiOutcome::new(fail(ctx, INSUFFICIENT_BUFFER), count));
                }
                let _ = memory.write_bytes(args[4], &[0; 8]);
            }
            let dacl = (parts.control & descriptor::SE_DACL_PRESENT != 0 && parts.dacl != 0).then(|| acl_bytes(memory, parts.dacl as u32));
            let owner = read_sid(memory, parts.owner as u32);
            let (granted, allowed) = super::object_acl::access_check(&token, dacl.as_deref(), owner.as_ref(), args[2], mapping);
            let _ = memory.write_u32(args[6], granted);
            let _ = memory.write_u32(args[7], allowed as u32);
            set_error(ctx, if allowed { 0 } else { ACCESS_DENIED });
            1
        }
        "CreatePrivateObjectSecurity"
        | "CreatePrivateObjectSecurityEx"
        | "CreatePrivateObjectSecurityWithMultipleInheritance"
        | "SetPrivateObjectSecurity"
        | "SetPrivateObjectSecurityEx"
        | "GetPrivateObjectSecurity"
        | "DestroyPrivateObjectSecurity"
        | "ConvertToAutoInheritPrivateObjectSecurity" => match private_object(ctx, memory, name, args) {
            Ok(()) => {
                set_error(ctx, 0);
                1
            }
            Err(code) => fail(ctx, code),
        },
        "GetSecurityDescriptorDacl" | "GetSecurityDescriptorSacl" => {
            let Some(parts) = descriptor_parts(ctx, memory, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_SECURITY_DESCR), count));
            };
            let (present, defaulted, acl) = if name.ends_with("Dacl") {
                (descriptor::SE_DACL_PRESENT, descriptor::SE_DACL_DEFAULTED, parts.dacl)
            } else {
                (descriptor::SE_SACL_PRESENT, descriptor::SE_SACL_DEFAULTED, parts.sacl)
            };
            let is_present = parts.control & present != 0;
            let _ = memory.write_u32(args[1], is_present as u32);
            // The other two are left alone when there is no list.
            if is_present {
                let _ = memory.write_ptr(args[2], acl);
                if args[3] != 0 {
                    let _ = memory.write_u32(args[3], (parts.control & defaulted != 0) as u32);
                }
            }
            1
        }
        "GetSecurityDescriptorLength" => match descriptor_parts(ctx, memory, args[0]) {
            Some(parts) => {
                let mut sid_length = |at: u64| memory.read_bytes(at as u32 + 1, 1).map_or(0, |n| Sid::length(n[0] as usize) as u32);
                let owner = sid_length(parts.owner);
                let group = sid_length(parts.group);
                let mut acl = |at: u64| memory.read_bytes(at as u32, 4).unwrap_or_default();
                let (sacl, dacl) = (acl(parts.sacl), acl(parts.dacl));
                descriptor::length(
                    &parts,
                    |at| if at == parts.owner { owner } else { group },
                    |at| if at == parts.sacl { sacl.clone() } else { dacl.clone() },
                )
            }
            None => 0,
        },
        // BuildExplicitAccessWithName(&EXPLICIT_ACCESS, trustee name,
        // permissions, mode, inheritance): a trustee by name
        // (TRUSTEE_IS_NAME, of unknown type), not one of several.
        "BuildExplicitAccessWithNameW" | "BuildExplicitAccessWithNameA" => {
            for (offset, value) in [(0, args[2]), (4, args[3]), (8, args[4])] {
                let _ = memory.write_u32(args[0] + offset, value);
            }
            build_trustee(memory, args[0] + 12, ptr, 1, args[1]);
            0
        }
        // BuildTrusteeWithName(&TRUSTEE, name).
        "BuildTrusteeWithNameW" | "BuildTrusteeWithNameA" => {
            build_trustee(memory, args[0], ptr, 1, args[1]);
            0
        }
        // The security of files and other named objects: what Windows
        // would show for a file, folder or key (its DACL with what is
        // handed down to it, its owner, its label, #452); for a kernel
        // object the DACL kept for it.
        // (name, object type, information, &owner, &group, &DACL, &SACL,
        // &descriptor): the error is the value.
        "GetNamedSecurityInfoW" | "GetNamedSecurityInfoA" => {
            let text = read_text(memory, args[0], wide);
            if args[1] == SE_FILE_OBJECT && file_missing(ctx, &text) {
                return Some(ApiOutcome::new(2, count)); // ERROR_FILE_NOT_FOUND
            }
            let object = named_object(ctx, &text, args[1]);
            crate::win32::nt::security_info(ctx, memory, object.as_ref(), args[2], [args[3], args[4], args[5], args[6], args[7]])
        }
        // (name or handle, object type, information, owner, group, DACL,
        // SACL): the owner, DACL and label are kept on the object
        // (`set_security`, #421, #452); the group and an audit SACL are
        // not. The error is the value.
        "SetNamedSecurityInfoW" | "SetNamedSecurityInfoA" => {
            let text = read_text(memory, args[0], wide);
            let object = named_object(ctx, &text, args[1]);
            set_security(ctx, memory, object, args[2], [args[3], args[5], args[6]], None)
        }
        "SetSecurityInfo" => {
            let object = handle_object(ctx, args[0], args[1]);
            set_security(ctx, memory, object, args[2], [args[3], args[5], args[6]], None)
        }
        // (name, information, descriptor): TRUE, or FALSE and the error.
        "SetFileSecurityW" | "SetFileSecurityA" => {
            let text = read_text(memory, args[0], wide);
            let object = named_object(ctx, &text, SE_FILE_OBJECT);
            match set_from_descriptor(ctx, memory, object, args[1], args[2]) {
                0 => 1,
                code => fail(ctx, code),
            }
        }
        // (descriptor, revision, information, &string, &length): the
        // parts asked for as SDDL, in a LocalAlloc'd string (icacls-like
        // programs print a file's descriptor so, #452).
        "ConvertSecurityDescriptorToStringSecurityDescriptorW" | "ConvertSecurityDescriptorToStringSecurityDescriptorA" => {
            let wide = name.ends_with('W');
            let Some(text) = copy_descriptor(ctx, memory, args[0]).and_then(|bytes| descriptor::to_sddl(&bytes, args[2])) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_SECURITY_DESCR), count));
            };
            let units = text.chars().count() as u32 + 1;
            let block = alloc(ctx, if wide { units * 2 } else { units });
            write_text(memory, block, &text, wide);
            let _ = memory.write_ptr(args[3], u64::from(block));
            if args[4] != 0 {
                let _ = memory.write_u32(args[4], units);
            }
            1
        }
        // (string, revision, &descriptor, &size): the ANSI one (the wide
        // one is `modern`'s).
        "ConvertStringSecurityDescriptorToSecurityDescriptorA" => {
            let text = read_text(memory, args[0], false);
            let Some(bytes) = descriptor::from_sddl(&text) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_ACL), count));
            };
            let block = alloc(ctx, bytes.len() as u32);
            let _ = memory.write_bytes(block, &bytes);
            let _ = memory.write_ptr(args[2], u64::from(block));
            if args[3] != 0 {
                let _ = memory.write_u32(args[3], bytes.len() as u32);
            }
            1
        }
        // (name, information, descriptor buffer, its length, &needed):
        // the self-relative descriptor GetNamedSecurityInfo would give;
        // too small a buffer, ERROR_INSUFFICIENT_BUFFER and the size.
        "GetFileSecurityW" | "GetFileSecurityA" => {
            let text = read_text(memory, args[0], wide);
            if file_missing(ctx, &text) {
                return Some(ApiOutcome::new(fail(ctx, 2), count));
            }
            let object = named_object(ctx, &text, SE_FILE_OBJECT);
            let bytes = shown_descriptor(ctx, object.as_ref(), args[1]);
            let _ = memory.write_u32(args[4], bytes.len() as u32);
            if args[3] < bytes.len() as u32 || args[2] == 0 {
                return Some(ApiOutcome::new(fail(ctx, 122), count));
            }
            let _ = memory.write_bytes(args[2], &bytes);
            1
        }
        // (count, EXPLICIT_ACCESS entries, old ACL, &new ACL): the error
        // is the value. The new ACL is LocalAlloc'd, for the program to free.
        "SetEntriesInAclW" | "SetEntriesInAclA" => match set_entries_in_acl(ctx, memory, args, wide) {
            Ok(acl) => {
                let _ = memory.write_ptr(args[3], u64::from(acl));
                0
            }
            Err(code) => code,
        },
        // (token, flags, disable count, SID_AND_ATTRIBUTES, delete count,
        // privileges, restrict count, SID_AND_ATTRIBUTES, &new token): a
        // new primary token the access checks hold to what was taken away
        // (`Token::restricted`).
        "CreateRestrictedToken" => {
            let Some(token) = token_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            // DISABLE_MAX_PRIVILEGE, SANDBOX_INERT, LUA_TOKEN, WRITE_RESTRICTED.
            if args[1] & !0xF != 0 || args[8] == 0 {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            let mut sids = |count: u32, at: u32| -> Option<Vec<Sid>> {
                (0..count.min(256))
                    .map(|index| {
                        let sid_at = memory.read_ptr(at + index * 2 * ptr)? as u32;
                        read_sid(memory, sid_at)
                    })
                    .collect()
            };
            let (Some(deny_only), Some(restricting)) = (sids(args[2], args[3]), sids(args[6], args[7])) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let new = token.restricted(&deny_only, args[1] & 1 != 0 || args[4] != 0, &restricting);
            let handle = super::handles::new_handle(ctx, new);
            let _ = memory.write_ptr(args[8], u64::from(handle));
            1
        }
        // DuplicateToken(token, level, &new) and DuplicateTokenEx(token,
        // access, attributes, level, type, &new): a new token, the same as
        // the old, primary (type 1) or impersonating at the level asked.
        "DuplicateToken" | "DuplicateTokenEx" => {
            let (out, level, primary) = if name == "DuplicateToken" { (args[2], args[1], false) } else { (args[5], args[3], args[4] == 1) };
            let Some(mut token) = token_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            if out == 0 {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            token.limits.impersonation = (!primary).then_some(level);
            let handle = super::handles::new_handle(ctx, token);
            let _ = memory.write_ptr(out, u64::from(handle));
            1
        }
        // GetUserProfileDirectory(token, buffer, &size in characters): the
        // token's user's profile folder (C:\Users\<name>); the A one's in
        // the code page, a character it lacks as its best fit ("Łukasz"
        // as "Lukasz" in 1252), as Windows converts it (#716).
        "GetUserProfileDirectoryW" | "GetUserProfileDirectoryA" => {
            if args[2] == 0 {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            let Some(token) = token_of(ctx, args[0]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            };
            let profile = super::profile::Folders::of(&token).profile;
            let units: Vec<u16> = profile.encode_utf16().collect();
            let ansi = if wide { Vec::new() } else { crate::win32::unicode::wide_to_cp(crate::win32::unicode::ACP, &units) };
            let needed = if wide { units.len() } else { ansi.len() } as u32 + 1;
            let room = memory.read_u32(args[2]).unwrap_or(0);
            let _ = memory.write_u32(args[2], needed);
            if args[1] == 0 || room < needed {
                return Some(ApiOutcome::new(fail(ctx, INSUFFICIENT_BUFFER), count));
            }
            let bytes: Vec<u8> = if wide {
                units.iter().chain([&0]).flat_map(|u| u.to_le_bytes()).collect()
            } else {
                ansi.into_iter().chain([0]).collect()
            };
            let _ = memory.write_bytes(args[1], &bytes);
            1
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

const INVALID_HANDLE: u32 = 6;


/// SE_OBJECT_TYPE: files and folders, registry keys (and their 32- and
/// 64-bit views), kernel objects.
pub const SE_FILE_OBJECT: u32 = 1;
pub const SE_REGISTRY_KEY: u32 = 4;
pub const SE_KERNEL_OBJECT: u32 = 6;
const SE_REGISTRY_WOW64_32KEY: u32 = 12;
const SE_REGISTRY_WOW64_64KEY: u32 = 13;
/// PROTECTED_DACL_SECURITY_INFORMATION: inherit nothing from above.
const PROTECTED_DACL: u32 = 0x8000_0000;
/// SE_DACL_PROTECTED in a descriptor's control.
const SE_DACL_PROTECTED: u16 = 0x1000;
/// ERROR_INVALID_ACL.
const INVALID_ACL: u32 = 1336;

/// The object SetNamedSecurityInfo and GetNamedSecurityInfo name, of
/// SE_OBJECT_TYPE `kind`: a file or folder (relative to the current
/// folder), a key (`MACHINE\…`, `CURRENT_USER\…`), a named kernel
/// object. None for others, and for a kernel object nobody has.
pub fn named_object(ctx: &ApiContext, name: &str, kind: u32) -> Option<super::object_acl::Object> {
    use super::object_acl;
    match kind {
        SE_FILE_OBJECT => object_acl::file(&String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, name.as_bytes()))),
        SE_REGISTRY_KEY | SE_REGISTRY_WOW64_32KEY | SE_REGISTRY_WOW64_64KEY => object_acl::named_key(&token(ctx), name),
        SE_KERNEL_OBJECT => {
            // `\BaseNamedObjects\X` is the global namespace's X.
            let name = match name.get(..18) {
                Some(start) if start.eq_ignore_ascii_case("\\BaseNamedObjects\\") => format!("Global\\{}", &name[18..]),
                _ => name.to_string(),
            };
            let key = crate::win32::kobj::object_key_to_open(ctx, &name);
            crate::win32::kobj::with(|k| k.named_id(&key)).map(object_acl::Object::Kernel)
        }
        _ => None,
    }
}

/// The object `handle` is, of SE_OBJECT_TYPE `kind`: a file OTW opened,
/// an open key, a shared event, mutex, semaphore or section.
pub fn handle_object(ctx: &ApiContext, handle: u32, kind: u32) -> Option<super::object_acl::Object> {
    use super::object_acl;
    match kind {
        SE_FILE_OBJECT => {
            let path = ctx.shared.borrow().file_paths.get(&handle).cloned()?;
            object_acl::file(&String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, &path)))
        }
        SE_REGISTRY_KEY | SE_REGISTRY_WOW64_32KEY | SE_REGISTRY_WOW64_64KEY => crate::win32::registry::handle_path(handle).map(|path| object_acl::key(&path)),
        SE_KERNEL_OBJECT => {
            let pid = ctx.shared.borrow().pid;
            crate::win32::kobj::with(|k| k.object_id(pid, handle)).map(object_acl::Object::Kernel)
        }
        _ => None,
    }
}

/// A program's descriptor at `at` (either layout) as a self-relative one.
pub fn copy_descriptor(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) -> Option<Vec<u8>> {
    let parts = descriptor_parts(ctx, memory, at)?;
    let owner = read_sid(memory, parts.owner as u32);
    let group = read_sid(memory, parts.group as u32);
    let mut list = |present: u16, at: u64| (parts.control & present != 0).then(|| if at == 0 { Vec::new() } else { read_acl(memory, at as u32).unwrap_or_default() });
    let dacl = list(descriptor::SE_DACL_PRESENT, parts.dacl);
    let sacl = list(descriptor::SE_SACL_PRESENT, parts.sacl);
    let control = parts.control & !(descriptor::SE_SELF_RELATIVE | descriptor::SE_DACL_PRESENT | descriptor::SE_SACL_PRESENT);
    Some(descriptor::build(owner.as_ref(), group.as_ref(), sacl.as_deref(), dacl.as_deref(), control))
}

/// The object a handle of any kind is: a kernel object, a file, a key.
pub fn any_handle_object(ctx: &ApiContext, handle: u32) -> Option<super::object_acl::Object> {
    handle_object(ctx, handle, SE_KERNEL_OBJECT).or_else(|| handle_object(ctx, handle, SE_FILE_OBJECT)).or_else(|| handle_object(ctx, handle, SE_REGISTRY_KEY))
}

/// An ACL a program holds at `at`, as long as its header says.
fn read_acl(memory: &mut dyn GuestMemory, at: u32) -> Option<Vec<u8>> {
    let head = memory.read_bytes(at, 8)?;
    let size = u16::from_le_bytes([head[2], head[3]]) as usize;
    (size >= 8).then(|| memory.read_bytes(at, size)).flatten()
}

/// SetSecurityInfo's and SetNamedSecurityInfo's work on a DACL alone:
/// see [`set_security`].
pub fn set_object_dacl(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Option<super::object_acl::Object>, information: u32, dacl: u32) -> u32 {
    set_security(ctx, memory, object, information & !(descriptor::OWNER_SECURITY_INFORMATION | descriptor::LABEL_SECURITY_INFORMATION), [0, dacl, 0], None)
}

/// UNPROTECTED_DACL_SECURITY_INFORMATION: inherit from above again.
const UNPROTECTED_DACL: u32 = 0x2000_0000;
/// ERROR_INVALID_OWNER, ERROR_INVALID_LABEL.
const INVALID_OWNER: u32 = 1307;
const INVALID_LABEL: u32 = 1347;

/// What SetNamedSecurityInfo and SetSecurityInfo (`low_level` None), and
/// SetFileSecurity, SetKernelObjectSecurity and RegSetKeySecurity
/// (Some: the descriptor's control) do to `object` with the parts
/// `information` names, at `[owner, dacl, sacl]` (#421, #452):
/// - DACL_SECURITY_INFORMATION: the ACL at `dacl` (0: a NULL DACL)
///   becomes its DACL. Set by name or handle, it is protected from
///   inheritance with PROTECTED_DACL_SECURITY_INFORMATION, inherits again
///   with UNPROTECTED_DACL_SECURITY_INFORMATION, else stays as it was;
///   the entries marked INHERITED in it are what the folders above hand
///   down, worked out again (a protected one keeps them as its own). Set
///   from a descriptor (SetFileSecurity…), it is kept as it is and
///   inherits nothing, as Windows' low-level calls do, unless the
///   descriptor asks for inheritance (SE_DACL_AUTO_INHERIT_REQ).
/// - OWNER_SECURITY_INFORMATION: the SID at `owner`, if the token may
///   make it the owner (its user; any, for an elevated administrator),
///   else ERROR_INVALID_OWNER.
/// - LABEL_SECURITY_INFORMATION: the mandatory label in the SACL at
///   `sacl` (none there, or no SACL: it has none of its own), handed down
///   as its entry's flags say; ERROR_INVALID_LABEL for a label above the
///   token's own level, as Windows refuses one without SeRelabelPrivilege.
///
/// Objects OTW keeps nothing for (None) take it as before, without a
/// word. ERROR_ACCESS_DENIED when the process may not change it
/// (`access::may_change_security`, #530: its owner, an elevated
/// administrator, or one granted WRITE_DAC). Nothing changes unless all
/// of it can. The error is the value.
pub fn set_security(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Option<super::object_acl::Object>, information: u32, [owner_at, dacl_at, sacl_at]: [u32; 3], low_level: Option<u16>) -> u32 {
    use super::object_acl::{self, Object};
    const OWNER: u32 = descriptor::OWNER_SECURITY_INFORMATION;
    const DACL: u32 = descriptor::DACL_SECURITY_INFORMATION;
    const LABEL: u32 = descriptor::LABEL_SECURITY_INFORMATION;
    if information & (OWNER | DACL | LABEL) == 0 {
        return 0;
    }
    let Some(object) = object else {
        return 0;
    };
    let token = token(ctx);
    if !super::access::may_change_security(&token, &object) {
        if std::env::var_os("OTW_TRACE_ACCESS").is_some() {
            eprintln!("[access] {} may not change the security of {object:?}", token.user.name);
        }
        return super::access::ACCESS_DENIED;
    }
    let file_or_key = matches!(object, Object::File(_) | Object::Key(_));
    // Everything is read and checked before anything changes.
    let dacl = if information & DACL == 0 {
        None
    } else if dacl_at == 0 {
        Some(None)
    } else {
        match read_acl(memory, dacl_at) {
            Some(bytes) if super::acl::parse(&bytes).is_ok() => Some(Some(bytes)),
            _ => return INVALID_ACL,
        }
    };
    let owner = if information & OWNER == 0 {
        None
    } else {
        match read_sid(memory, owner_at) {
            Some(sid) if token.is_admin() || (sid == token.user.sid && !token.user_deny_only()) || sid == object_acl::default_owner(&token) => Some(sid),
            _ => return INVALID_OWNER,
        }
    };
    let label = if information & LABEL == 0 {
        None
    } else {
        let label = if sacl_at == 0 { None } else { read_acl(memory, sacl_at).as_deref().and_then(object_acl::label_of) };
        if label.is_some_and(|label| label.rid > token.integrity_rid()) {
            return INVALID_LABEL;
        }
        Some(label)
    };
    // A file, folder or key whose owner OTW does not know yet: whoever
    // first sets its DACL (it may, so it can write there) is taken for
    // it, so that an elevated program's folder is the administrators', and
    // a user who shuts a key of theirs may open it again (#530, #538).
    if file_or_key && object_acl::owner(&object).is_none() {
        object_acl::set_owner(object.clone(), owner.clone().unwrap_or_else(|| object_acl::default_owner(&token)));
    }
    if let Some(owner) = owner {
        object_acl::set_owner(object.clone(), owner);
    }
    if let Some(dacl) = dacl {
        let (protected, control, inherit) = match low_level {
            // As it is: nothing inherited into it.
            Some(control) if file_or_key && control & descriptor::SE_DACL_AUTO_INHERIT_REQ == 0 => {
                (true, control & (descriptor::SE_DACL_PROTECTED | descriptor::SE_DACL_AUTO_INHERITED), false)
            }
            Some(control) => {
                let protected = control & descriptor::SE_DACL_PROTECTED != 0;
                (protected, object_acl::default_control(protected), true)
            }
            None => {
                let protected = if information & PROTECTED_DACL != 0 {
                    true
                } else if information & UNPROTECTED_DACL != 0 {
                    false
                } else {
                    object_acl::shown_protected(&object)
                };
                (protected, object_acl::default_control(protected), true)
            }
        };
        let dacl = match dacl {
            Some(bytes) if inherit && file_or_key => {
                let aces = super::acl::parse(&bytes).unwrap_or_default();
                let aces: Vec<super::acl::Ace> = if protected {
                    aces.into_iter().map(|mut ace| {
                        ace.flags &= !super::acl::INHERITED;
                        ace
                    }).collect()
                } else {
                    aces.into_iter().filter(|ace| ace.flags & super::acl::INHERITED == 0).collect()
                };
                Some(super::acl::build(&aces))
            }
            other => other,
        };
        if let Err(code) = object_acl::set_shown(object.clone(), dacl.as_deref(), protected, control) {
            return code;
        }
    }
    match label {
        Some(Some(label)) => object_acl::set_label(object, label),
        Some(None) => object_acl::remove_label(&object),
        None => {}
    }
    0
}

/// [`set_security`] without the check: an object just made, its DACL at
/// `dacl` (0: NULL) with the descriptor's `control`.
fn store_dacl(memory: &mut dyn GuestMemory, object: super::object_acl::Object, protected: bool, control: u16, dacl: u32) -> u32 {
    let bytes = if dacl == 0 {
        None
    } else {
        match read_acl(memory, dacl) {
            Some(bytes) => Some(bytes),
            None => return INVALID_ACL,
        }
    };
    match super::object_acl::set_shown(object, bytes.as_deref(), protected, control & (descriptor::SE_DACL_PROTECTED | descriptor::SE_DACL_AUTO_INHERITED)) {
        Ok(()) => 0,
        Err(code) => code,
    }
}

/// [`set_security`] from a security descriptor (SetFileSecurity,
/// SetKernelObjectSecurity, RegSetKeySecurity): its owner, its DACL (none
/// present: a NULL DACL), its SACL's label, as `information` asks.
pub fn set_from_descriptor(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Option<super::object_acl::Object>, information: u32, at: u32) -> u32 {
    let Some(parts) = descriptor_parts(ctx, memory, at) else {
        return INVALID_SECURITY_DESCR;
    };
    let present = |bit: u16, at: u64| if parts.control & bit != 0 { at as u32 } else { 0 };
    let dacl = present(descriptor::SE_DACL_PRESENT, parts.dacl);
    let sacl = present(descriptor::SE_SACL_PRESENT, parts.sacl);
    set_security(ctx, memory, object, information, [parts.owner as u32, dacl, sacl], Some(parts.control))
}

/// The self-relative descriptor GetNamedSecurityInfo, GetSecurityInfo,
/// GetFileSecurity and RegGetKeySecurity give for `object`, with the
/// parts `information` asks for (#452). A file, folder or key: what
/// Windows would show ([`super::object_acl::view`]): its DACL with what
/// is handed down to it, its owner, its label. A kernel object (or one
/// OTW does not know): the DACL kept for it (else a NULL one), its owner
/// if known (else the user), its label.
pub fn shown_descriptor(ctx: &ApiContext, object: Option<&super::object_acl::Object>, information: u32) -> Vec<u8> {
    use super::object_acl;
    let token = token(ctx);
    let user = token.user.sid.clone();
    let group = sid::primary_group(&user);
    let place = object.and_then(|object| super::access::place(&token, object).map(|place| (object, place)));
    let (owner, dacl, control, label) = match place {
        Some((object, place)) => {
            let view = object_acl::view(object, &place);
            (view.owner, view.dacl.map(|aces| super::acl::build(&aces)), view.control, view.label)
        }
        None => {
            let dacl = object.and_then(object_acl::dacl).flatten();
            let owner = object.and_then(object_acl::owner).unwrap_or(user);
            let label = object.and_then(object_acl::label).map(|label| label.ace(label.flags()));
            let control = if object.is_some_and(object_acl::protected) { descriptor::SE_DACL_PROTECTED } else { 0 };
            (owner, dacl, control, label)
        }
    };
    let wants = |bit: u32| information & bit != 0;
    let sacl = label.filter(|_| wants(descriptor::LABEL_SECURITY_INFORMATION)).map(|ace| super::acl::build(&[ace]));
    let dacl = wants(descriptor::DACL_SECURITY_INFORMATION).then(|| dacl.unwrap_or_default());
    let mut control = if dacl.is_some() { control & (descriptor::SE_DACL_PROTECTED | descriptor::SE_DACL_AUTO_INHERITED) } else { 0 };
    if sacl.is_some() {
        control |= descriptor::SE_SACL_AUTO_INHERITED;
    }
    descriptor::build(
        wants(descriptor::OWNER_SECURITY_INFORMATION).then_some(&owner),
        wants(descriptor::GROUP_SECURITY_INFORMATION).then_some(&group),
        sacl.as_deref(),
        dacl.as_deref(),
        control,
    )
}

/// Whether the file or folder `name` names is not there (GetNamedSecurity
/// Info and GetFileSecurity: ERROR_FILE_NOT_FOUND). One OTW cannot look
/// for (not on a drive it has) is taken to be there.
fn file_missing(ctx: &ApiContext, name: &str) -> bool {
    let path = crate::win32::crt::absolute(ctx, name.as_bytes());
    crate::win32::crt::host_path(&path).is_some_and(|host| std::fs::metadata(host).is_err())
}

/// A named kernel object made with SECURITY_ATTRIBUTES at `attributes`
/// (0: none), after it was given the security Windows gives one made
/// without (`kobj::secure_default`): its descriptor's DACL, if the
/// descriptor has one (SE_DACL_PRESENT; a NULL one opens it to all), is
/// the object's, and its SACL's mandatory label, if any, its label
/// (#421, #438). A descriptor with no DACL (a label only, say) keeps the
/// default one, as on Windows.
pub fn secure_new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: super::object_acl::Object, attributes: u32) {
    let ptr = crate::win32::ptr_size(ctx);
    let descriptor = if attributes == 0 { 0 } else { memory.read_ptr(attributes + ptr).unwrap_or(0) as u32 };
    let Some(parts) = descriptor_parts(ctx, memory, descriptor) else {
        return;
    };
    if parts.control & descriptor::SE_DACL_PRESENT != 0 {
        let _ = store_dacl(memory, object.clone(), parts.control & SE_DACL_PROTECTED != 0, parts.control, parts.dacl as u32);
    }
    if parts.control & descriptor::SE_SACL_PRESENT != 0 && parts.sacl != 0 {
        if let Some(label) = read_acl(memory, parts.sacl as u32).as_deref().and_then(super::object_acl::label_of) {
            super::object_acl::set_label(object, label);
        }
    }
}

/// A file or folder `guest` that the process just made (CreateDirectory,
/// CreateFile making a new one), with the SECURITY_ATTRIBUTES at
/// `attributes` (0: none) (#530, #452). Its owner is its descriptor's
/// if the token may make it so (its user; anyone, for an elevated
/// administrator, who holds SeRestorePrivilege), else the token's
/// default owner. A descriptor with a DACL gives it that
/// DACL and nothing inherited (the windows-latest runner, #452:
/// CreateFile and CreateDirectory with a descriptor inherit nothing); a
/// mandatory label in its SACL, if no higher than the process's own
/// level, is its label. Without one it inherits what the folders above
/// it hand down.
pub fn secure_new_file(ctx: &ApiContext, memory: &mut dyn GuestMemory, guest: &[u8], attributes: u32) {
    let Some(object) = super::object_acl::file(&String::from_utf8_lossy(&crate::win32::crt::absolute(ctx, guest))) else {
        return;
    };
    secure_new(ctx, memory, object, attributes);
}

/// A registry key at `path` (its root spelled out) that RegCreateKeyEx
/// just made, with the SECURITY_ATTRIBUTES at `attributes` (#538, #452):
/// as [`secure_new_file`], its descriptor's DACL (nothing inherited),
/// owner and label are kept.
pub fn secure_new_key(ctx: &ApiContext, memory: &mut dyn GuestMemory, path: &[String], attributes: u32) {
    secure_new(ctx, memory, super::object_acl::key(path), attributes);
}

fn secure_new(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: super::object_acl::Object, attributes: u32) {
    use super::object_acl;
    let token = token(ctx);
    let ptr = crate::win32::ptr_size(ctx);
    let descriptor = if attributes == 0 { 0 } else { memory.read_ptr(attributes + ptr).unwrap_or(0) as u32 };
    let parts = descriptor_parts(ctx, memory, descriptor);
    let owner = parts
        .as_ref()
        .and_then(|parts| read_sid(memory, parts.owner as u32))
        .filter(|owner| token.is_admin() || (*owner == token.user.sid && !token.user_deny_only()))
        .unwrap_or_else(|| object_acl::default_owner(&token));
    if let Some(parts) = parts {
        if parts.control & descriptor::SE_DACL_PRESENT != 0 {
            // Inherits nothing; shown as its descriptor has it (#452).
            let _ = store_dacl(memory, object.clone(), true, parts.control, parts.dacl as u32);
            object_acl::set_owner(object.clone(), owner.clone());
        }
        if parts.control & descriptor::SE_SACL_PRESENT != 0 && parts.sacl != 0 {
            let label = read_acl(memory, parts.sacl as u32).as_deref().and_then(object_acl::label_of);
            if let Some(label) = label.filter(|label| label.rid <= token.integrity_rid()) {
                object_acl::set_label(object.clone(), label);
            }
        }
    }
    object_acl::created(object, owner);
}

/// A program's descriptor at `at` taken apart (None for no pointer;
/// ERROR_INVALID_SECURITY_DESCR for one that is not a descriptor).
fn private_descriptor(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32) -> Result<Option<super::private::Descriptor>, u32> {
    if at == 0 {
        return Ok(None);
    }
    copy_descriptor(ctx, memory, at).and_then(|bytes| super::private::Descriptor::parse(&bytes)).map(Some).ok_or(INVALID_SECURITY_DESCR)
}

/// A GENERIC_MAPPING a program passes.
fn generic_mapping(memory: &mut dyn GuestMemory, at: u32) -> Result<super::object_acl::Mapping, u32> {
    let words = memory.read_bytes(at, 16).filter(|_| at != 0).ok_or(NOACCESS)?;
    let word = |i: usize| u32::from_le_bytes([words[i * 4], words[i * 4 + 1], words[i * 4 + 2], words[i * 4 + 3]]);
    Ok(super::object_acl::Mapping { read: word(0), write: word(1), execute: word(2), all: word(3) })
}

/// The token a private-security call names: none, the calling thread's
/// effective one; else the handle's.
fn private_token(ctx: &ApiContext, handle: u32) -> Result<Token, u32> {
    if handle == 0 {
        return Ok(super::handles::effective(ctx));
    }
    token_of(ctx, handle).ok_or(INVALID_HANDLE)
}

/// A descriptor made for the program, in a block of the process heap
/// (DestroyPrivateObjectSecurity frees it), its address put at `out`.
fn give_descriptor(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u32, descriptor: &super::private::Descriptor) -> Result<(), u32> {
    let bytes = descriptor.to_bytes();
    let block = alloc(ctx, bytes.len() as u32);
    if block == 0 {
        return Err(8); // ERROR_NOT_ENOUGH_MEMORY
    }
    let _ = memory.write_bytes(block, &bytes);
    memory.write_ptr(out, u64::from(block)).ok_or(NOACCESS)
}

/// CreatePrivateObjectSecurity, ...Ex, ...WithMultipleInheritance,
/// SetPrivateObjectSecurity(Ex), GetPrivateObjectSecurity,
/// DestroyPrivateObjectSecurity, ConvertToAutoInheritPrivateObject
/// Security: descriptors a program keeps for objects of its own,
/// worked out as Windows does (`private`). Firefox asks
/// CreatePrivateObjectSecurityEx after moving a file, to see whether
/// the file's inherited entries are what its new folder hands down.
fn private_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Result<(), u32> {
    use super::private;
    let ptr = crate::win32::ptr_size(ctx);
    match name {
        // (parent, creator, &new, [object type(s), count,] container,
        // [flags,] token, &GENERIC_MAPPING)
        "CreatePrivateObjectSecurity" | "CreatePrivateObjectSecurityEx" | "CreatePrivateObjectSecurityWithMultipleInheritance" => {
            let (types, container, flags, token, mapping) = match name {
                "CreatePrivateObjectSecurity" => (Vec::new(), args[3], 0, args[4], args[5]),
                "CreatePrivateObjectSecurityEx" => {
                    let types = if args[3] == 0 { Vec::new() } else { vec![memory.read_bytes(args[3], 16).ok_or(NOACCESS)?] };
                    (types, args[4], args[5], args[6], args[7])
                }
                _ => {
                    let mut types = Vec::new();
                    for i in 0..args[4].min(256) {
                        let at = memory.read_ptr(args[3] + i * ptr).unwrap_or(0) as u32;
                        types.push(memory.read_bytes(at, 16).filter(|_| at != 0).ok_or(NOACCESS)?);
                    }
                    (types, args[5], args[6], args[7], args[8])
                }
            };
            let types: Vec<private::Guid> = types.into_iter().map(|g| g.try_into().unwrap_or([0; 16])).collect();
            if args[2] == 0 {
                return Err(NOACCESS);
            }
            let parent = private_descriptor(ctx, memory, args[0])?;
            let creator = private_descriptor(ctx, memory, args[1])?;
            let mapping = generic_mapping(memory, mapping)?;
            let token = private_token(ctx, token)?;
            let request = private::NewObject { parent: parent.as_ref(), creator: creator.as_ref(), types: &types, container: container & 0xFF != 0, flags, mapping };
            let new = private::create(&request, &private::Subject { token: &token })?;
            give_descriptor(ctx, memory, args[2], &new)
        }
        // (information, modification, &object's descriptor, [flags,]
        // &GENERIC_MAPPING, token): the object's descriptor replaced.
        "SetPrivateObjectSecurity" | "SetPrivateObjectSecurityEx" => {
            let (flags, mapping, token) = if name.ends_with("Ex") { (args[3], args[4], args[5]) } else { (0, args[3], args[4]) };
            let object_at = memory.read_ptr(args[2]).filter(|_| args[2] != 0).ok_or(NOACCESS)? as u32;
            let object = private_descriptor(ctx, memory, object_at)?.ok_or(INVALID_SECURITY_DESCR)?;
            let modification = private_descriptor(ctx, memory, args[1])?.ok_or(INVALID_SECURITY_DESCR)?;
            let mapping = generic_mapping(memory, mapping)?;
            let token = private_token(ctx, token)?;
            let new = private::set(&object, args[0], &modification, flags, mapping, &private::Subject { token: &token })?;
            give_descriptor(ctx, memory, args[2], &new)?;
            ctx.shared.borrow_mut().heap.free(object_at);
            Ok(())
        }
        // (descriptor, information, buffer, its length, &needed)
        "GetPrivateObjectSecurity" => {
            let object = private_descriptor(ctx, memory, args[0])?.ok_or(INVALID_SECURITY_DESCR)?;
            let bytes = object.select(args[1]).to_bytes();
            if args[4] != 0 {
                let _ = memory.write_u32(args[4], bytes.len() as u32);
            }
            if args[3] < bytes.len() as u32 || args[2] == 0 {
                return Err(INSUFFICIENT_BUFFER);
            }
            memory.write_bytes(args[2], &bytes).ok_or(NOACCESS)
        }
        // (&descriptor)
        "DestroyPrivateObjectSecurity" => {
            let at = memory.read_ptr(args[0]).filter(|_| args[0] != 0).unwrap_or(0) as u32;
            if at != 0 {
                ctx.shared.borrow_mut().heap.free(at);
            }
            Ok(())
        }
        // (parent, current, &new, object type, is a directory (BOOLEAN),
        // &GENERIC_MAPPING)
        "ConvertToAutoInheritPrivateObjectSecurity" => {
            let parent = private_descriptor(ctx, memory, args[0])?;
            let current = private_descriptor(ctx, memory, args[1])?.ok_or(INVALID_SECURITY_DESCR)?;
            let types: Vec<private::Guid> = if args[3] == 0 { Vec::new() } else { vec![memory.read_bytes(args[3], 16).ok_or(NOACCESS)?.try_into().unwrap_or([0; 16])] };
            let mapping = generic_mapping(memory, args[5])?;
            let new = private::convert_to_auto_inherit(parent.as_ref(), &current, &types, args[4] & 0xFF != 0, mapping);
            give_descriptor(ctx, memory, args[2], &new)
        }
        _ => Err(CALL_NOT_IMPLEMENTED),
    }
}

/// SetEntriesInAcl's work: the trustees read, the entries applied to the
/// old ACL, the result in a LocalAlloc'd block.
/// A TRUSTEE at `at`: no multiple trustee, form `form` (0 a SID, 1 a
/// name), of unknown type, naming `name`.
fn build_trustee(memory: &mut dyn GuestMemory, at: u32, ptr: u32, form: u32, name: u32) {
    let _ = memory.write_ptr(at, 0);
    let _ = memory.write_u32(at + ptr, 0); // NO_MULTIPLE_TRUSTEE
    let _ = memory.write_u32(at + ptr + 4, form);
    let _ = memory.write_u32(at + ptr + 8, 0); // TRUSTEE_IS_UNKNOWN
    let _ = memory.write_ptr(at + ptr + 12 + if ptr == 8 { 4 } else { 0 }, u64::from(name));
}

fn set_entries_in_acl(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], wide: bool) -> Result<u32, u32> {
    use super::acl;
    let ptr = crate::win32::ptr_size(ctx);
    // EXPLICIT_ACCESS: permissions, mode, inheritance, then the TRUSTEE
    // (multiple trustee, its operation, form, type, name).
    let (entry_size, trustee) = if ptr == 8 { (48, 16) } else { (32, 12) };
    let token = token(ctx);
    let mut entries = Vec::new();
    for index in 0..args[0].min(1024) {
        let at = args[1] + index * entry_size;
        let read = |memory: &mut dyn GuestMemory, offset: u32| memory.read_u32(at + offset).unwrap_or(0);
        let (permissions, mode, inheritance) = (read(memory, 0), read(memory, 4), read(memory, 8));
        let multiple = memory.read_ptr(at + trustee).unwrap_or(0);
        let form = read(memory, trustee + ptr + 4);
        let name = memory.read_ptr(at + trustee + ptr + 12 + if ptr == 8 { 4 } else { 0 }).unwrap_or(0) as u32;
        if multiple != 0 {
            return Err(INVALID_PARAMETER);
        }
        let sid = match form {
            // TRUSTEE_IS_SID
            0 => read_sid(memory, name),
            // TRUSTEE_IS_NAME: an account, or CURRENT_USER.
            1 => {
                let text = read_text(memory, name, wide);
                if text.eq_ignore_ascii_case("CURRENT_USER") {
                    Some(token.user.sid.clone())
                } else {
                    sid_of_name(&token, &text).map(|(sid, _, _)| sid)
                }
                .ok_or(NONE_MAPPED)
                .map(Some)?
            }
            // TRUSTEE_IS_OBJECTS_AND_SID: the SID after the two GUIDs.
            3 => {
                let sid = memory.read_ptr(name + if ptr == 8 { 40 } else { 36 }).unwrap_or(0) as u32;
                read_sid(memory, sid)
            }
            _ => None,
        };
        let Some(trustee_sid) = sid else {
            return Err(INVALID_PARAMETER);
        };
        entries.push(acl::Entry { permissions, mode, inheritance, trustee: trustee_sid });
    }
    let old = if args[2] != 0 {
        let size = memory.read_bytes(args[2] + 2, 2).map_or(8, |b| u16::from_le_bytes([b[0], b[1]]) as usize);
        let bytes = memory.read_bytes(args[2], size.max(8)).unwrap_or_default();
        acl::parse(&bytes)?
    } else {
        Vec::new()
    };
    let bytes = acl::build(&acl::set_entries(&old, &entries)?);
    let block = crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("LocalAlloc".into()), &[0, bytes.len() as u32], 0)
        .map_or(0, |o| o.value);
    if block == 0 {
        return Err(8); // ERROR_NOT_ENOUGH_MEMORY
    }
    let _ = memory.write_bytes(block, &bytes);
    Ok(block)
}

/// A WELL_KNOWN_SID_TYPE (winnt.h) that needs no domain: its SID.
fn well_known_sid(kind: u32) -> Option<&'static str> {
    Some(match kind {
        0 => sid::NULL,
        1 => sid::EVERYONE,
        2 => "S-1-2-0",           // WinLocalSid
        3 => "S-1-3-0",           // WinCreatorOwnerSid
        4 => "S-1-3-1",           // WinCreatorGroupSid
        7 => "S-1-5",             // WinNtAuthoritySid
        9 => "S-1-5-2",           // WinNetworkSid
        10 => "S-1-5-3",          // WinBatchSid
        11 => sid::INTERACTIVE,   // WinInteractiveSid
        12 => "S-1-5-6",          // WinServiceSid
        13 => "S-1-5-7",          // WinAnonymousSid
        17 => sid::AUTHENTICATED_USERS,
        18 => sid::RESTRICTED,    // WinRestrictedCodeSid
        22 => sid::LOCAL_SYSTEM,
        23 => "S-1-5-19",         // WinLocalServiceSid
        24 => "S-1-5-20",         // WinNetworkServiceSid
        25 => "S-1-5-32",         // WinBuiltinDomainSid
        26 => sid::ADMINISTRATORS,
        27 => sid::USERS,
        28 => "S-1-5-32-546",     // WinBuiltinGuestsSid
        65 => sid::UNTRUSTED_INTEGRITY,
        66 => sid::LOW_INTEGRITY,
        67 => sid::MEDIUM_INTEGRITY,
        68 => sid::HIGH_INTEGRITY,
        69 => sid::SYSTEM_INTEGRITY,
        84 => "S-1-15-2-1",       // WinBuiltinAnyPackageSid
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    /// WELL_KNOWN_SID_TYPE numbers as winnt.h has them (Mozilla's
    /// maintenance service asks for WinInteractiveSid, 11, and Firefox for
    /// WinMediumLabelSid, 67).
    #[test]
    fn well_known_sid_types_follow_winnt_h() {
        use super::{sid, well_known_sid};
        assert_eq!(well_known_sid(11), Some(sid::INTERACTIVE));
        assert_eq!(well_known_sid(13), Some("S-1-5-7"));
        assert_eq!(well_known_sid(27), Some(sid::USERS));
        assert_eq!(well_known_sid(66), Some(sid::LOW_INTEGRITY));
        assert_eq!(well_known_sid(67), Some(sid::MEDIUM_INTEGRITY));
        assert_eq!(well_known_sid(68), Some(sid::HIGH_INTEGRITY));
        assert_eq!(well_known_sid(84), Some("S-1-15-2-1"));
        assert_eq!(well_known_sid(1000), None);
        assert!((0..100).filter_map(well_known_sid).all(|text| super::Sid::parse(text).is_some()));
    }

    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn alice(elevated: bool) -> Token {
        Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), true, "C:\\Users\\Alice", elevated)
    }

    #[derive(Default)]
    struct Sparse(std::collections::BTreeMap<u32, u8>);
    impl GuestMemory for Sparse {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.0.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.0.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
    }

    #[test]
    fn files_grant_access_as_firefoxs_installer_does() {
        // The NSIS AccessControl plug-in (GrantOnFile): the folder's DACL,
        // an entry built by name, merged, set back.
        let drive = crate::win32::crt::TestDir::drive("fx-grant-452");
        std::fs::create_dir_all(drive.join("Otw452Fx")).unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = alice(true);
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        // The folder, and the trustee: the user running the installer.
        wide_at(&mut m, 0x3400, "C:\\Otw452Fx");
        wide_at(&mut m, 0x3000, "CURRENT_USER");
        // (path, SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, .., &DACL, .., &descriptor)
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3400, 1, 4, 0, 0, 0x1000, 0, 0x1004]), 0);
        let dacl = m.read_u32(0x1000).unwrap();
        assert_ne!(m.read_u32(0x1004), Some(0), "a descriptor to free");
        // GENERIC_READ | GENERIC_EXECUTE, GRANT_ACCESS, inherited by
        // folders and files.
        call(&mut m, "BuildExplicitAccessWithNameW", &[0x2000, 0x3000, 0xA000_0000, 1, 3]);
        assert_eq!((m.read_u32(0x2000), m.read_u32(0x2004), m.read_u32(0x2008)), (Some(0xA000_0000), Some(1), Some(3)));
        assert_eq!((m.read_u32(0x200C), m.read_u32(0x2014), m.read_u32(0x201C)), (Some(0), Some(1), Some(0x3000)), "a trustee by name");
        assert_eq!(call(&mut m, "SetEntriesInAclW", &[1, 0x2000, dacl, 0x1008]), 0);
        let acl = m.read_u32(0x1008).unwrap();
        let entries = super::super::acl::parse(&m.read_bytes(acl, 512).unwrap()).unwrap();
        // The new entry, then what the folder had (#452: what C:\ hands
        // down, not a NULL DACL).
        assert_eq!((entries[0].mask, entries[0].flags), (0xA000_0000, 3));
        assert!(entries.len() > 1 && entries[1..].iter().all(|e| e.flags & super::super::acl::INHERITED != 0), "{entries:?}");
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3400, 1, 4, 0, 0, acl, 0]), 0, "ERROR_SUCCESS");
        // (name, information, the descriptor GetNamedSecurityInfo gave).
        let descriptor = m.read_u32(0x1004).unwrap();
        assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3400, 4, descriptor]), 1);
        // Not a descriptor: ERROR_INVALID_SECURITY_DESCR.
        assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3000, 4, 0x1004]), 0);
        assert_eq!(ctx.shared.borrow().last_error, INVALID_SECURITY_DESCR);
        // A trustee by SID.
        call(&mut m, "BuildTrusteeWithSidW", &[0x4000, 0x5000]);
        assert_eq!((m.read_u32(0x4008), m.read_u32(0x4010)), (Some(0), Some(0x5000)));
    }

    #[test]
    fn a_broker_grants_its_app_container_a_folder_and_a_key() {
        // #421: GrantAppContainerAccess as Chromium's sandbox does it: the
        // object's DACL (GetNamedSecurityInfo), an entry for the package's
        // SID merged in (SetEntriesInAcl), set back (SetNamedSecurityInfo).
        // The AppContainer's process then reads there; GetNamedSecurityInfo
        // gives the list back.
        use super::super::access::{self, Decision, FileOp, RegOp};
        use super::super::token::AppContainer;
        let drive = crate::win32::crt::TestDir::drive("broker-grant-452");
        std::fs::create_dir_all(drive.join("Otw421Api/Cdm")).unwrap();
        std::fs::write(drive.join("Otw421Api/Cdm/manifest.json"), b"{}").unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = alice(false);
        let package = sid::app_container("fx.sb.cdm.otw421api");
        let cdm = alice(false).lowbox(AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        let folder = "C:\\Otw421Api\\Cdm";
        let file = format!("{folder}\\manifest.json");
        assert_eq!(access::file(&cdm, FileOp::Read, &file, &|_| false), Decision::Deny);
        wide_at(&mut m, 0x3000, folder);
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x1000, 0, 0x1004]), 0);
        let old = m.read_u32(0x1000).unwrap();
        // EXPLICIT_ACCESS: GENERIC_READ|GENERIC_EXECUTE, GRANT_ACCESS,
        // SUB_CONTAINERS_AND_OBJECTS_INHERIT, a trustee by SID.
        m.write_bytes(0x5000, &package.to_bytes()).unwrap();
        for (at, value) in [(0x2000, 0xA000_0000), (0x2004, 1), (0x2008, 3)] {
            m.write_u32(at, value).unwrap();
        }
        call(&mut m, "BuildTrusteeWithSidW", &[0x200C, 0x5000]);
        assert_eq!(call(&mut m, "SetEntriesInAclW", &[1, 0x2000, old, 0x1008]), 0);
        let acl = m.read_u32(0x1008).unwrap();
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, acl, 0]), 0);
        assert_eq!(access::file(&cdm, FileOp::Read, &file, &|_| false), Decision::Allow);
        assert_eq!(access::file(&cdm, FileOp::Write, &file, &|_| false), Decision::Deny);
        // Given back as set.
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x1000, 0, 0x1004]), 0);
        let given = m.read_u32(0x1000).unwrap();
        let aces = super::super::acl::parse(&read_acl(&mut m, given).unwrap()).unwrap();
        // Its own entry (generic rights made the file's), then what C:\
        // hands down to a folder (#452).
        assert_eq!((aces[0].mask, aces[0].flags, aces[0].sid.clone()), (0x0012_00A9, 3, Some(package.clone())));
        assert!(aces.len() > 1 && aces[1..].iter().all(|e| e.flags & super::super::acl::INHERITED != 0), "{aces:?}");
        // Set again, protected and empty: nothing for the package.
        m.write_bytes(0x6000, &super::super::acl::build(&[])).unwrap();
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x8000_0004, 0, 0, 0x6000, 0]), 0);
        assert_eq!(access::file(&cdm, FileOp::Read, &file, &|_| false), Decision::Deny);
        // SetFileSecurity, from a descriptor: the file itself (with the
        // folder protected and empty, the file's own entries are all
        // there is: its user's too, #449).
        let everyone = Sid::parse(sid::EVERYONE).unwrap();
        let descriptor = descriptor::self_relative(
            None,
            None,
            Some(&super::super::acl::build(&[super::super::acl::Ace::new(0, 0, 0x8000_0000, everyone), super::super::acl::Ace::new(0, 0, 0x8000_0000, package.clone())])),
        );
        m.write_bytes(0x7000, &descriptor).unwrap();
        wide_at(&mut m, 0x3400, &file);
        // Under a protected, empty DACL only the file's owner may change
        // its DACL (#530): Alice made it.
        assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3400, 4, 0x7000]), 0, "not known to be hers");
        assert_eq!(ctx.shared.borrow().last_error, 5);
        super::super::object_acl::set_owner(super::super::object_acl::file(&file).unwrap(), alice(false).user.sid.clone());
        assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3400, 4, 0x7000]), 1);
        assert_eq!(access::file(&cdm, FileOp::Read, &file, &|_| false), Decision::Allow);
        // Information without the DACL, or a bad ACL.
        m.write_bytes(0x6100, &[9, 0, 8, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 2, 0, 0, 0x6100, 0]), 0);
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x6100, 0]), INVALID_ACL);

        // A key of the user's, by SetNamedSecurityInfo's name for it.
        wide_at(&mut m, 0x3800, "CURRENT_USER\\Software\\Otw421Api");
        let key = |path: &str| path.split('\\').map(String::from).collect::<Vec<_>>();
        let below = key("HKEY_USERS\\S-1-5-21-7-8-9-1000\\Software\\Otw421Api\\Cdm");
        assert_eq!(access::registry(&cdm, RegOp::Read, &below), Decision::Deny);
        let key_acl = super::super::acl::build(&[super::super::acl::Ace::new(0, 2, 0x2_0019, package.clone())]);
        m.write_bytes(0x6200, &key_acl).unwrap();
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3800, SE_REGISTRY_KEY, 4, 0, 0, 0x6200, 0]), 0);
        assert_eq!(access::registry(&cdm, RegOp::Read, &below), Decision::Allow);
        for object in [super::super::object_acl::file(folder).unwrap(), super::super::object_acl::file(&file).unwrap(), super::super::object_acl::key(&below[..4])] {
            super::super::object_acl::forget(&object);
        }
    }

    fn wide_at(m: &mut Sparse, at: u32, text: &str) {
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        m.write_bytes(at, &units).unwrap();
    }

    fn sid_at(m: &mut Sparse, at: u32) -> Sid {
        read_sid(m, at).expect("a SID")
    }

    #[test]
    fn app_container_sids_are_derived_from_their_names() {
        // #76: Firefox's broker derives its media-engine CDM's AppContainer
        // SID from its name; Chromium's sandbox registers it with
        // KERNELBASE's AppContainerRegisterSid (a missing export is a
        // CHECK failure) and looks its moniker up again.
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        wide_at(&mut m, 0x3000, "fx.sb.cdm.Test");
        assert_eq!(call(&mut m, "DeriveAppContainerSidFromAppContainerName", &[0x3000, 0x1000]), 0);
        let package = m.read_u32(0x1000).unwrap();
        assert_eq!(sid_at(&mut m, package), sid::app_container("fx.sb.cdm.Test"));
        assert_eq!(sid_at(&mut m, package), sid::app_container("FX.SB.CDM.TEST"), "case does not matter");
        assert_eq!(call(&mut m, "DeriveAppContainerSidFromAppContainerName", &[0x3000, 0]), E_INVALIDARG);
        // Registered, its moniker found again.
        wide_at(&mut m, 0x3400, "fx.sb.cdm.Test");
        assert_eq!(call(&mut m, "AppContainerRegisterSid", &[package, 0x3400, 0x3400]), 0);
        assert_eq!(call(&mut m, "AppContainerLookupMoniker", &[package, 0x1100]), 0);
        let moniker = m.read_u32(0x1100).unwrap();
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut m, moniker)), "fx.sb.cdm.Test");
        assert_eq!(call(&mut m, "AppContainerFreeMemory", &[moniker]), 1);
        assert_eq!(call(&mut m, "AppContainerUnregisterSid", &[package]), 0);
        assert_eq!(call(&mut m, "AppContainerLookupMoniker", &[package, 0x1100]), 0x8007_0490, "ERROR_NOT_FOUND");
        // CreateAppContainerProfile: made once, then "already exists".
        wide_at(&mut m, 0x3800, "otw.test.profile");
        assert_eq!(call(&mut m, "CreateAppContainerProfile", &[0x3800, 0x3800, 0x3800, 0, 0, 0x1200]), 0);
        assert_eq!({ let at = m.read_u32(0x1200).unwrap(); sid_at(&mut m, at) }, sid::app_container("otw.test.profile"));
        assert_eq!(call(&mut m, "CreateAppContainerProfile", &[0x3800, 0x3800, 0x3800, 0, 0, 0x1200]), 0x8007_00B7);
        assert_eq!(call(&mut m, "DeleteAppContainerProfile", &[0x3800]), 0);
        assert_eq!(call(&mut m, "CreateAppContainerProfile", &[0x3800, 0x3800, 0x3800, 0, 0, 0x1200]), 0);
        call(&mut m, "DeleteAppContainerProfile", &[0x3800]);
    }

    #[test]
    fn an_app_container_profile_has_its_folders() {
        // #396: what Firefox's broker registers for its CDM gets the
        // folders Windows makes, in the caller's profile; the AC folder is
        // what GetAppContainerFolderPath gives; DeleteAppContainerProfile
        // removes them.
        let drive = crate::win32::crt::TestDir::drive("app-container-profile");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = alice(false);
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        let moniker = "fx.sb.cdm.otw396";
        let folder = drive.join("Users/Alice/AppData/Local/Packages").join(moniker);
        // AppContainerRegisterSid (Chromium's way).
        let package = sid::app_container(moniker);
        m.write_bytes(0x2000, &package.to_bytes()).unwrap();
        wide_at(&mut m, 0x3000, moniker);
        assert_eq!(call(&mut m, "AppContainerRegisterSid", &[0x2000, 0x3000, 0x3000]), 0);
        for sub in ["AC/Temp", "AC/INetCache", "LocalState", "TempState"] {
            assert!(folder.join(sub).is_dir(), "{sub}");
        }
        // GetAppContainerFolderPath(SID as text, &path).
        wide_at(&mut m, 0x3400, &package.to_string());
        assert_eq!(call(&mut m, "GetAppContainerFolderPath", &[0x3400, 0x1000]), 0);
        let path = { let at = m.read_u32(0x1000).unwrap(); String::from_utf16_lossy(&unicode::read_wstr(&mut m, at)) };
        assert_eq!(path, format!("C:\\Users\\Alice\\AppData\\Local\\Packages\\{moniker}\\AC"));
        call(&mut m, "AppContainerUnregisterSid", &[0x2000]);
        assert_eq!(call(&mut m, "GetAppContainerFolderPath", &[0x3400, 0x1000]), 0x8007_0490, "not registered");
        assert_eq!(call(&mut m, "GetAppContainerFolderPath", &[0x3400, 0]), E_INVALIDARG);
        let _ = std::fs::remove_dir_all(&folder);
        // CreateAppContainerProfile, then DeleteAppContainerProfile.
        assert_eq!(call(&mut m, "CreateAppContainerProfile", &[0x3000, 0x3000, 0x3000, 0, 0, 0x1200]), 0);
        assert!(folder.join("AC/Temp").is_dir());
        assert_eq!(call(&mut m, "DeleteAppContainerProfile", &[0x3000]), 0);
        assert!(!folder.exists());
    }

    #[test]
    fn an_app_containers_named_object_path_is_its_directory() {
        // #396: GetAppContainerNamedObjectPath(token, SID, length, buffer,
        // &length): the directory the AppContainer's `Local\` names are
        // in, for the given SID or the token's AppContainer.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = alice(false);
        ctx.shared.borrow_mut().needs_nt = true;
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        let package = sid::app_container("fx.sb.cdm.otw396");
        let expected = format!("AppContainerNamedObjects\\{package}");
        m.write_bytes(0x2000, &package.to_bytes()).unwrap();
        // Too small: the length it needs (with the terminator).
        assert_eq!(call(&mut m, "GetAppContainerNamedObjectPath", &[0, 0x2000, 4, 0x3000, 0x1000]), 0);
        assert_eq!(ctx.shared.borrow().last_error, INSUFFICIENT_BUFFER);
        assert_eq!(m.read_u32(0x1000), Some(expected.len() as u32 + 1));
        assert_eq!(call(&mut m, "GetAppContainerNamedObjectPath", &[0, 0x2000, 0x100, 0x3000, 0x1000]), 1);
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut m, 0x3000)), expected);
        // No SID: the token's AppContainer's; none for a token in none.
        let lowbox = alice(false).lowbox(super::super::token::AppContainer { package: package.clone(), capabilities: Vec::new(), lpac: true });
        let handle = super::super::handles::new_handle(&ctx, lowbox);
        assert_eq!(call(&mut m, "GetAppContainerNamedObjectPath", &[handle, 0, 0x100, 0x3800, 0x1000]), 1);
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut m, 0x3800)), expected);
        assert_eq!(call(&mut m, "GetAppContainerNamedObjectPath", &[0, 0, 0x100, 0x3800, 0x1000]), 0);
        assert_eq!(ctx.shared.borrow().last_error, INVALID_PARAMETER);
    }

    #[test]
    fn a_named_capability_has_a_sid_and_a_group_sid() {
        let ctx = ApiContext::default();
        let mut m = Sparse::default();
        wide_at(&mut m, 0x3000, "lpacCom");
        // (name, &group SIDs, &count, &SIDs, &count)
        assert_eq!(dispatch(&ctx, &mut m, "DeriveCapabilitySidsFromName", &[0x3000, 0x1000, 0x1004, 0x1008, 0x100C]).unwrap().value, 1);
        assert_eq!((m.read_u32(0x1004), m.read_u32(0x100C)), (Some(1), Some(1)));
        let group = { let at = m.read_u32(0x1000).unwrap(); m.read_u32(at) }.unwrap();
        let capability = { let at = m.read_u32(0x1008).unwrap(); m.read_u32(at) }.unwrap();
        let (expected, expected_group) = sid::capability("lpacCom");
        assert_eq!(sid_at(&mut m, capability), expected);
        assert_eq!(sid_at(&mut m, group), expected_group);
        assert!(expected.to_string().starts_with("S-1-15-3-1024-"));
        assert!(expected_group.to_string().starts_with("S-1-5-32-"));
        assert_eq!(expected.sub.len(), 10);
        assert_eq!(sid::capability("LPACCOM"), sid::capability("lpacCom"));
    }

    #[test]
    fn chromiums_capability_and_app_container_token_calls() {
        // What Firefox 161's broker calls on the way to its CDM's token
        // (#76): NTDLL's RtlDeriveCapabilitySidsFromName into its own
        // buffers, then KERNELBASE's CreateAppContainerToken, with the
        // NOALLAPPPKG capability for a less privileged AppContainer.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = alice(false);
        ctx.shared.borrow_mut().needs_nt = true;
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        // UNICODE_STRING (4-byte pointers): length, maximum, buffer.
        wide_at(&mut m, 0x3000, "lpacCom");
        m.write_u32(0x2000, 14 | (16 << 16)).unwrap();
        m.write_u32(0x2004, 0x3000).unwrap();
        assert_eq!(call(&mut m, "RtlDeriveCapabilitySidsFromName", &[0x2000, 0x5000, 0x5100]), 0);
        let (capability, group) = sid::capability("lpacCom");
        assert_eq!((sid_at(&mut m, 0x5000), sid_at(&mut m, 0x5100)), (group, capability.clone()));
        // SECURITY_CAPABILITIES: package, capabilities, count, reserved.
        let package = sid::app_container("fx.sb.cdm.Test");
        let opt_out = sid::capability(LPAC_CAPABILITY).0;
        m.write_bytes(0x5200, &package.to_bytes()).unwrap();
        m.write_bytes(0x5300, &opt_out.to_bytes()).unwrap();
        for (i, at) in [0x5100u32, 0x5300].into_iter().enumerate() {
            m.write_u32(0x5400 + 8 * i as u32, at).unwrap();
            m.write_u32(0x5404 + 8 * i as u32, 4).unwrap();
        }
        m.write_u32(0x5500, 0x5200).unwrap();
        m.write_u32(0x5504, 0x5400).unwrap();
        m.write_u32(0x5508, 2).unwrap();
        assert_eq!(call(&mut m, "CreateAppContainerToken", &[0, 0x5500, 0x1000]), 1);
        let token = token_of(&ctx, m.read_u32(0x1000).unwrap()).unwrap();
        let app_container = token.limits.app_container.expect("an AppContainer's");
        assert_eq!((app_container.package, app_container.capabilities, app_container.lpac), (package, vec![capability], true));
    }

    #[test]
    fn chromiums_app_container_functions_are_found() {
        // Chromium's sandbox binds these with GetProcAddress and CHECKs
        // each (a missing one stops Firefox's parent), then calls them
        // with the arguments counted here.
        use crate::kernel::pe::ImportName;
        let ctx = ApiContext::default();
        for (dll, name, count) in [
            ("KERNELBASE.dll", "AppContainerRegisterSid", 3),
            ("KERNELBASE.dll", "AppContainerUnregisterSid", 1),
            ("KERNELBASE.dll", "AppContainerLookupMoniker", 2),
            ("KERNELBASE.dll", "AppContainerFreeMemory", 1),
            ("KERNELBASE.dll", "CreateAppContainerToken", 3),
            ("KERNELBASE.dll", "GetAppContainerNamedObjectPath", 5),
            ("USERENV.dll", "GetAppContainerFolderPath", 2),
            ("KERNELBASE.dll", "DeriveCapabilitySidsFromName", 5),
            ("USERENV.dll", "DeriveAppContainerSidFromAppContainerName", 2),
            ("USERENV.dll", "CreateAppContainerProfile", 6),
            ("USERENV.dll", "DeleteAppContainerProfile", 1),
            ("ntdll.dll", "NtCreateLowBoxToken", 9),
            ("ntdll.dll", "RtlDeriveCapabilitySidsFromName", 3),
        ] {
            let import = ImportName::ByName(name.into());
            assert_eq!(crate::win32::arg_count(dll, &import), Some(count), "{dll}!{name}");
            assert_eq!(crate::win32::x64::arg_count(&ctx, dll, &import), Some(count), "{dll}!{name} (64-bit)");
        }
        for name in ["NtCreateLowBoxToken", "RtlDeriveCapabilitySidsFromName"] {
            assert!(crate::win32::nt::NTDLL_EXPORTS.contains(&name), "{name} in NTDLL's image");
        }
    }

    #[test]
    fn a_lowbox_token_is_an_app_containers() {
        // NtCreateLowBoxToken: Chromium's AccessToken::CreateAppContainer
        // makes the CDM's token so; GetTokenInformation tells it from
        // others by TokenIsAppContainer and gives its package and
        // capabilities.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = alice(false);
        ctx.shared.borrow_mut().needs_nt = true;
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        let package = sid::app_container("fx.sb.cdm.Test");
        let (capability, _) = sid::capability("lpacCom");
        m.write_bytes(0x3000, &package.to_bytes()).unwrap();
        m.write_bytes(0x3100, &capability.to_bytes()).unwrap();
        // One SID_AND_ATTRIBUTES (4-byte pointers): the capability, enabled.
        m.write_u32(0x3200, 0x3100).unwrap();
        m.write_u32(0x3204, 4).unwrap();
        let process = super::super::handles::CURRENT_PROCESS_TOKEN;
        assert_eq!(call(&mut m, "NtCreateLowBoxToken", &[0x1000, process, 0x02000000, 0, 0x3000, 1, 0x3200, 0, 0]), 0);
        let lowbox = m.read_u32(0x1000).unwrap();
        let token = token_of(&ctx, lowbox).unwrap();
        let app_container = token.limits.app_container.clone().expect("an AppContainer's");
        assert_eq!((app_container.package, app_container.capabilities), (package.clone(), vec![capability.clone()]));
        assert_eq!(token.integrity_rid(), super::super::token::LOW);
        // TokenIsAppContainer, TokenAppContainerSid, TokenCapabilities.
        assert_eq!(call(&mut m, "GetTokenInformation", &[lowbox, 29, 0x4000, 4, 0x4100]), 1);
        assert_eq!(m.read_u32(0x4000), Some(1));
        assert_eq!(call(&mut m, "GetTokenInformation", &[lowbox, 31, 0x4000, 0x100, 0x4100]), 1);
        assert_eq!({ let at = m.read_u32(0x4000).unwrap(); sid_at(&mut m, at) }, package);
        assert_eq!(call(&mut m, "GetTokenInformation", &[lowbox, 30, 0x4000, 0x100, 0x4100]), 1);
        assert_eq!(m.read_u32(0x4000), Some(1));
        assert_eq!({ let at = m.read_u32(0x4004).unwrap(); sid_at(&mut m, at) }, capability);
        // The user's own token is no AppContainer's.
        assert_eq!(call(&mut m, "GetTokenInformation", &[process, 29, 0x4000, 4, 0x4100]), 1);
        assert_eq!(m.read_u32(0x4000), Some(0));
        assert_eq!(call(&mut m, "GetTokenInformation", &[process, 31, 0x4000, 0x100, 0x4100]), 1);
        assert_eq!(m.read_u32(0x4000), Some(0));
    }

    #[test]
    fn token_user_points_at_its_sid() {
        let token = alice(false);
        for ptr in [4u32, 8] {
            let bytes = token_information(&token, 1, 0x1000, ptr).unwrap();
            let entry = 2 * ptr as usize;
            assert_eq!(bytes.len(), entry + Sid::length(5));
            let mut address = [0u8; 8];
            address[..ptr as usize].copy_from_slice(&bytes[..ptr as usize]);
            assert_eq!(u64::from_le_bytes(address), 0x1000 + entry as u64);
            assert_eq!(Sid::from_bytes(&bytes[entry..]).unwrap(), token.user.sid);
        }
    }

    #[test]
    fn token_logon_sid_is_the_sessions_logon_sid_and_one_of_its_groups() {
        // #441: Chromium's sandbox adds what TokenLogonSid gives to its
        // restricting SIDs (USER_LIMITED and the like); the session's
        // named objects grant it. A TOKEN_GROUPS of one, SE_GROUP_LOGON_ID.
        for elevated in [false, true] {
            let token = alice(elevated);
            for ptr in [4u32, 8] {
                let bytes = token_information(&token, 28, 0x3000, ptr).unwrap();
                assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), 1);
                let entry = &bytes[ptr as usize..];
                let mut address = [0u8; 8];
                address[..ptr as usize].copy_from_slice(&entry[..ptr as usize]);
                let sid_at = (u64::from_le_bytes(address) - 0x3000) as usize;
                assert_eq!(u32::from_le_bytes(entry[ptr as usize..ptr as usize + 4].try_into().unwrap()), 0xC000_0007);
                assert_eq!(Sid::from_bytes(&bytes[sid_at..]).unwrap(), super::super::object_acl::logon_sid());
            }
            assert!(token.groups().contains(&(super::super::object_acl::logon_sid(), 0xC000_0007)));
        }
        // A logon of its own (an administrator elevated over the shoulder):
        // another logon SID.
        let mut other = alice(true);
        other.separate_logon = true;
        assert_ne!(other.logon_sid(), super::super::object_acl::logon_sid());
    }

    #[test]
    fn token_groups_list_administrators_deny_only_when_not_elevated() {
        for (elevated, attributes) in [(false, super::super::token::GROUP_USE_FOR_DENY_ONLY), (true, 0xF)] {
            let token = alice(elevated);
            let bytes = token_information(&token, 2, 0x2000, 4).unwrap();
            let count = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
            assert_eq!(count, token.groups().len());
            // The second entry is Administrators.
            let entry = &bytes[4 + 8..4 + 16];
            let sid_at = u32::from_le_bytes(entry[..4].try_into().unwrap()) - 0x2000;
            assert_eq!(u32::from_le_bytes(entry[4..8].try_into().unwrap()), attributes);
            assert_eq!(Sid::from_bytes(&bytes[sid_at as usize..]).unwrap().to_string(), sid::ADMINISTRATORS);
        }
    }

    #[test]
    fn elevation_is_reported() {
        let dword = |token: &Token, class| u32::from_le_bytes(token_information(token, class, 0, 4).unwrap()[..4].try_into().unwrap());
        assert_eq!(dword(&alice(false), 20), 0);
        assert_eq!(dword(&alice(true), 20), 1);
        assert_eq!(dword(&alice(false), 18), 3);
        assert_eq!(dword(&alice(true), 18), 2);
        let mut virtualized = alice(false);
        virtualized.virtualized = true;
        assert_eq!(dword(&virtualized, 24), 1);
        assert_eq!(dword(&alice(false), 24), 0);
        assert!(token_information(&alice(false), 99, 0, 4).is_none());
        let label = token_information(&alice(true), 25, 0, 8).unwrap();
        assert_eq!(Sid::from_bytes(&label[16..]).unwrap().to_string(), sid::HIGH_INTEGRITY);
    }

    #[test]
    fn access_check_as_libreoffice_makes_it() {
        // #482: LibreOffice duplicates its process token and asks
        // AccessCheck, with the file mapping, whether it may write.
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().token = alice(false);
        let mut memory = Sparse::new(8);
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
        assert_eq!(call(&ctx, &mut memory, "OpenProcessToken", &[0xFFFF_FFFF, 0xA, 0x100]), 1);
        let process = memory.read_u32(0x100).unwrap();
        assert_eq!(call(&ctx, &mut memory, "DuplicateToken", &[process, 2, 0x108]), 1);
        let token = memory.read_u32(0x108).unwrap();
        // GENERIC_MAPPING for files; a privilege set of 20 bytes.
        for (i, word) in [0x0012_0089u32, 0x0012_0116, 0x0012_00A0, 0x001F_01FF].into_iter().enumerate() {
            memory.write_u32(0x200 + 4 * i as u32, word).unwrap();
        }
        memory.write_u32(0x220, 20).unwrap();
        let check = |memory: &mut Sparse, descriptor: &[u8], desired: u32| {
            memory.write_bytes(0x400, descriptor).unwrap();
            let result = call(&ctx, memory, "AccessCheck", &[0x400, token, desired, 0x200, 0x240, 0x220, 0x230, 0x234]);
            (result, memory.read_u32(0x230).unwrap(), memory.read_u32(0x234).unwrap())
        };
        // A NULL DACL, as OTW gives a file's: FILE_GENERIC_WRITE granted.
        let open = descriptor::self_relative(None, None, Some(&[]));
        assert_eq!(check(&mut memory, &open, 0x4000_0000), (1, 0x0012_0116, 1));
        // A DACL that grants someone else only: denied, and said so.
        let other = super::super::acl::build(&[super::super::acl::Ace::new(0, 0, 0x1000_0000, Sid::parse("S-1-5-21-1-1-1-500").unwrap())]);
        let closed = descriptor::self_relative(None, None, Some(&other));
        assert_eq!(check(&mut memory, &closed, 0x4000_0000), (1, 0, 0));
        assert_eq!(ctx.shared.borrow().last_error, 5);
        // Too small a privilege set: how big it must be.
        memory.write_u32(0x220, 4).unwrap();
        assert_eq!(check(&mut memory, &open, 0x4000_0000).0, 0);
        assert_eq!(memory.read_u32(0x220), Some(20));
        assert_eq!(call(&ctx, &mut memory, "AccessCheck", &[0x400, 0x1234, 1, 0x200, 0x240, 0x220, 0x230, 0x234]), 0, "not a token");
    }

    #[test]
    fn a_duplicated_token_names_the_same_user_and_profile() {
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().token = alice(false);
        let mut memory = Sparse::new(8);
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
        assert_eq!(call(&ctx, &mut memory, "OpenProcessToken", &[0xFFFF_FFFF, 8, 0x100]), 1);
        let process = memory.read_u32(0x100).unwrap();
        // Qt duplicates its token for access checks (SecurityImpersonation).
        assert_eq!(call(&ctx, &mut memory, "DuplicateToken", &[process, 2, 0x108]), 1);
        let copy = memory.read_u32(0x108).unwrap();
        assert!(is_token(&ctx, copy) && copy != process);
        assert_eq!(call(&ctx, &mut memory, "DuplicateTokenEx", &[copy, 0, 0, 2, 2, 0x110]), 1);
        // Its user's profile folder; too small a buffer says how big.
        memory.write_u32(0x200, 4).unwrap();
        assert_eq!(call(&ctx, &mut memory, "GetUserProfileDirectoryW", &[copy, 0x300, 0x200]), 0);
        assert_eq!(memory.read_u32(0x200), Some(15));
        assert_eq!(call(&ctx, &mut memory, "GetUserProfileDirectoryW", &[copy, 0x300, 0x200]), 1);
        let text: Vec<u16> = memory.read_bytes(0x300, 28).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(String::from_utf16(&text).unwrap(), "C:\\Users\\Alice");
        assert_eq!(call(&ctx, &mut memory, "DuplicateToken", &[0x1234, 2, 0x108]), 0);
    }

    #[test]
    fn a_users_profile_folder_is_whole_to_w_callers_and_a_best_fit_to_a_ones() {
        // #716: "Łukasz Żółw" is "Lukasz Zólw" in 1252, in characters of
        // the code page: its length too.
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().token = Token::user("Łukasz Żółw", Sid::new(5, &[21, 1, 2, 3, 1001]), false, "C:\\Users\\Łukasz Żółw", false);
        let mut memory = Sparse::new(8);
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
        assert_eq!(call(&ctx, &mut memory, "OpenProcessToken", &[0xFFFF_FFFF, 8, 0x100]), 1);
        let token = memory.read_u32(0x100).unwrap();
        memory.write_u32(0x200, 4).unwrap();
        assert_eq!(call(&ctx, &mut memory, "GetUserProfileDirectoryA", &[token, 0x300, 0x200]), 0);
        assert_eq!(memory.read_u32(0x200), Some(21));
        assert_eq!(call(&ctx, &mut memory, "GetUserProfileDirectoryA", &[token, 0x300, 0x200]), 1);
        assert_eq!(crate::win32::read_cstr(&mut memory, 0x300), b"C:\\Users\\Lukasz Z\xf3lw");
        memory.write_u32(0x200, 64).unwrap();
        assert_eq!(call(&ctx, &mut memory, "GetUserProfileDirectoryW", &[token, 0x300, 0x200]), 1);
        assert_eq!(String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut memory, 0x300)), "C:\\Users\\Łukasz Żółw");
    }

    #[test]
    fn an_administrators_tokens_are_linked_a_standard_users_are_not() {
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut memory = Sparse::new(8);
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
        let dword = |memory: &mut Sparse, va: u32| memory.read_u32(va).unwrap();
        // Alice, not elevated: her linked token is her elevated one.
        ctx.shared.borrow_mut().token = alice(false);
        assert_eq!(call(&ctx, &mut memory, "OpenProcessToken", &[0xFFFF_FFFF, 8, 0x100]), 1);
        let process = dword(&mut memory, 0x100);
        assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[process, 19, 0x200, 8, 0x300]), 1);
        assert_eq!(dword(&mut memory, 0x300), 8);
        let linked = dword(&mut memory, 0x200);
        assert_ne!(linked, process);
        assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[linked, 20, 0x400, 4, 0x300]), 1);
        assert_eq!(dword(&mut memory, 0x400), 1, "the linked token is elevated");
        assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[linked, 18, 0x400, 4, 0x300]), 1);
        assert_eq!(dword(&mut memory, 0x400), 2);
        // So a program can tell she is an administrator: through the linked
        // token she is in Administrators; through hers, not (deny only).
        let admins = Sid::parse(sid::ADMINISTRATORS).unwrap().to_bytes();
        memory.write_bytes(0x500, &admins);
        assert_eq!(call(&ctx, &mut memory, "CheckTokenMembership", &[linked, 0x500, 0x600]), 1);
        assert_eq!(dword(&mut memory, 0x600), 1);
        assert_eq!(call(&ctx, &mut memory, "CheckTokenMembership", &[0, 0x500, 0x600]), 1);
        assert_eq!(dword(&mut memory, 0x600), 0);
        // The linked token's own linked token is the limited one again.
        assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[linked, 19, 0x200, 8, 0x300]), 1);
        let back = dword(&mut memory, 0x200);
        assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[back, 20, 0x400, 4, 0x300]), 1);
        assert_eq!(dword(&mut memory, 0x400), 0);
        // A standard user has none: ERROR_NO_SUCH_LOGON_SESSION.
        ctx.shared.borrow_mut().token = Token::user("Bob", Sid::parse("S-1-5-21-7-8-9-1001").unwrap(), false, "C:\\Users\\Bob", false);
        assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[process, 19, 0x200, 8, 0x300]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 1312);
        assert!(linked_token_of_legacy_is_none());
    }

    fn linked_token_of_legacy_is_none() -> bool {
        linked(&Token::legacy()).is_none()
    }

    #[test]
    fn a_sandbox_makes_a_restricted_low_token_and_impersonates_it() {
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = 0x7101;
        ctx.shared.borrow_mut().token = alice(false);
        let mut memory = Sparse::new(8);
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
        assert_eq!(call(&ctx, &mut memory, "OpenProcessToken", &[0xFFFF_FFFF, 0xF01FF, 0x100]), 1);
        let process = memory.read_u32(0x100).unwrap();
        // CreateRestrictedToken(process, DISABLE_MAX_PRIVILEGE, Users
        // deny-only, no privileges, RESTRICTED restricting).
        memory.write_bytes(0x400, &Sid::parse(sid::USERS).unwrap().to_bytes());
        memory.write_bytes(0x440, &Sid::parse(sid::RESTRICTED).unwrap().to_bytes());
        memory.write_u64(0x300, 0x400);
        memory.write_u64(0x310, 0x440);
        assert_eq!(call(&ctx, &mut memory, "CreateRestrictedToken", &[process, 1, 1, 0x300, 0, 0, 1, 0x310, 0x108]), 1);
        let restricted = memory.read_u32(0x108).unwrap();
        assert_eq!(call(&ctx, &mut memory, "IsTokenRestricted", &[restricted]), 1);
        assert_eq!(call(&ctx, &mut memory, "IsTokenRestricted", &[process]), 0);
        // TokenRestrictedSids: one, RESTRICTED.
        assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[restricted, 11, 0x800, 0x100, 0x200]), 1);
        assert_eq!(memory.read_u32(0x800), Some(1));
        let at = memory.read_u64(0x808).unwrap() as u32;
        assert_eq!(read_sid(&mut memory, at).unwrap().to_string(), sid::RESTRICTED);
        // Its integrity level lowered to low; raising it again is refused.
        let label = |memory: &mut Sparse, text: &str| {
            memory.write_bytes(0x500, &Sid::parse(text).unwrap().to_bytes());
            memory.write_u64(0x600, 0x500);
            memory.write_u32(0x608, 0x20);
        };
        label(&mut memory, sid::LOW_INTEGRITY);
        assert_eq!(call(&ctx, &mut memory, "SetTokenInformation", &[restricted, 25, 0x600, 16]), 1);
        label(&mut memory, sid::HIGH_INTEGRITY);
        assert_eq!(call(&ctx, &mut memory, "SetTokenInformation", &[restricted, 25, 0x600, 16]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 1314);
        let token = super::super::handles::read(&ctx, restricted).unwrap();
        assert_eq!(token.integrity_rid(), super::super::token::LOW);
        assert!(!token.is_member(&Sid::parse(sid::USERS).unwrap()));
        // The process's own token is untouched.
        assert_eq!(ctx.shared.borrow().token, alice(false));
        // A primary token cannot be impersonated; its impersonation copy can.
        assert_eq!(call(&ctx, &mut memory, "SetThreadToken", &[0, restricted]), 0);
        assert_eq!(call(&ctx, &mut memory, "DuplicateTokenEx", &[restricted, 0, 0, 2, 2, 0x110]), 1);
        let impersonation = memory.read_u32(0x110).unwrap();
        assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[impersonation, 8, 0x800, 4, 0x200]), 1);
        assert_eq!(memory.read_u32(0x800), Some(2), "TokenImpersonation");
        assert_eq!(call(&ctx, &mut memory, "OpenThreadToken", &[0xFFFF_FFFE, 8, 1, 0x118]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 1008);
        assert_eq!(call(&ctx, &mut memory, "SetThreadToken", &[0, impersonation]), 1);
        assert_eq!(super::super::handles::effective(&ctx).integrity_rid(), super::super::token::LOW);
        assert_eq!(call(&ctx, &mut memory, "OpenThreadToken", &[0xFFFF_FFFE, 8, 1, 0x118]), 1);
        assert_eq!(call(&ctx, &mut memory, "RevertToSelf", &[]), 1);
        assert_eq!(super::super::handles::effective(&ctx), alice(false));
        // The process lowers its own token (as a sandboxed process does).
        label(&mut memory, sid::UNTRUSTED_INTEGRITY);
        assert_eq!(call(&ctx, &mut memory, "SetTokenInformation", &[process, 25, 0x600, 16]), 1);
        assert_eq!(ctx.shared.borrow().token.integrity_rid(), super::super::token::UNTRUSTED);
        super::super::handles::process_ended(0x7101);
    }

    #[test]
    fn acls_are_checked_and_trustees_built() {
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        let mut memory = Sparse::new(8);
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
        let acl = super::super::acl::build(&[super::super::acl::Ace::new(0, 0, 0x1000_0000, Sid::parse(sid::USERS).unwrap())]);
        memory.write_bytes(0x100, &acl);
        assert_eq!(call(&ctx, &mut memory, "IsValidAcl", &[0x100]), 1);
        memory.write_bytes(0x200, &[9, 0, 8, 0, 0, 0, 0, 0]);
        assert_eq!(call(&ctx, &mut memory, "IsValidAcl", &[0x200]), 0);
        assert_eq!(ctx.shared.borrow().last_error, 1336);
        // TRUSTEE_IS_SID: the SID's address in ptstrName.
        assert_eq!(call(&ctx, &mut memory, "BuildTrusteeWithSidW", &[0x300, 0x1234]), 0);
        assert_eq!(memory.read_u64(0x300 + 24), Some(0x1234));
        assert_eq!(memory.read_u32(0x300 + 12), Some(0), "TRUSTEE_IS_SID");
    }

    #[test]
    fn a_parent_sets_its_suspended_childs_first_thread_token() {
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = 0x7201;
        ctx.shared.borrow_mut().token = alice(false);
        let mut memory = Sparse::new(8);
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
        assert_eq!(call(&ctx, &mut memory, "DuplicateTokenEx", &[super::super::handles::CURRENT_PROCESS_TOKEN, 0, 0, 2, 2, 0x110]), 1);
        let impersonation = memory.read_u32(0x110).unwrap();
        // CreateProcess's thread handle: the child's first thread.
        let thread = crate::win32::sync::open_process(&ctx, 0x7202);
        memory.write_u64(0x120, u64::from(thread));
        assert_eq!(call(&ctx, &mut memory, "SetThreadToken", &[0x120, impersonation]), 1);
        assert!(super::super::handles::thread_token(0x7202, super::super::handles::main_thread(0x7202)).is_some());
        // The parent's own thread is not impersonating.
        assert_eq!(super::super::handles::effective(&ctx), alice(false));
        super::super::handles::process_ended(0x7202);
        assert!(super::super::handles::thread_token(0x7202, super::super::handles::main_thread(0x7202)).is_none());
    }

    /// A 64-bit program's calls reach these, not a stub elsewhere: a
    /// broker gives its suspended child's thread a token and reads it back
    /// (Chromium's CheckImpersonationToken).
    #[test]
    fn a_64_bit_broker_sets_and_reads_its_childs_thread_token() {
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().pid = 0x7401;
        ctx.shared.borrow_mut().token = alice(false);
        let mut memory = Sparse::new(8);
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u64]| {
            let args = crate::kernel::syscall::Args::new(args.to_vec(), true);
            crate::win32::x64::call(ctx, memory, "ADVAPI32.dll", &crate::kernel::pe::ImportName::ByName(name.into()), &args, 0).unwrap().value
        };
        assert_eq!(call(&ctx, &mut memory, "DuplicateTokenEx", &[u64::from(super::super::handles::CURRENT_PROCESS_TOKEN), 0, 0, 2, 2, 0x110]), 1);
        let token = memory.read_u64(0x110).unwrap();
        let thread = crate::win32::sync::open_process(&ctx, 0x7402);
        memory.write_u64(0x120, u64::from(thread));
        assert_eq!(call(&ctx, &mut memory, "SetThreadToken", &[0x120, token]), 1);
        assert_eq!(call(&ctx, &mut memory, "OpenThreadToken", &[u64::from(thread), 8, 1, 0x128]), 1);
        let read = memory.read_u64(0x128).unwrap();
        assert_eq!(call(&ctx, &mut memory, "GetTokenInformation", &[read, 9, 0x200, 4, 0x208]), 1);
        assert_eq!(memory.read_u32(0x200), Some(2), "SecurityImpersonation");
        // The calling thread's own impersonation comes and goes.
        assert_eq!(call(&ctx, &mut memory, "SetThreadToken", &[0, token]), 1);
        assert_eq!(super::super::handles::effective(&ctx).limits.impersonation, Some(2));
        assert_eq!(call(&ctx, &mut memory, "RevertToSelf", &[]), 1);
        assert_eq!(super::super::handles::effective(&ctx), alice(false));
        super::super::handles::process_ended(0x7402);
    }

    /// Chromium's USER_LOCKDOWN: CreateRestrictedToken(DISABLE_MAX_PRIVILEGE)
    /// leaves SeChangeNotifyPrivilege, which it then removes with
    /// AdjustTokenPrivileges (AccessToken::RemoveAllPrivileges needs a
    /// whole TOKEN_PRIVILEGES to read, and no ERROR_NOT_ALL_ASSIGNED).
    #[test]
    fn a_lockdown_token_has_its_last_privilege_removed() {
        use crate::win32::nt6::testing::Sparse;
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        ctx.shared.borrow_mut().token = alice(false);
        let mut memory = Sparse::new(8);
        let call = |ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]| dispatch(ctx, memory, name, args).unwrap().value;
        let count = |ctx: &ApiContext, memory: &mut Sparse, token: u32| {
            assert_eq!(call(ctx, memory, "GetTokenInformation", &[token, 3, 0x800, 0x200, 0x200]), 1);
            memory.read_u32(0x800).unwrap()
        };
        assert!(count(&ctx, &mut memory, super::super::handles::CURRENT_PROCESS_TOKEN) > 1);
        assert_eq!(call(&ctx, &mut memory, "CreateRestrictedToken", &[super::super::handles::CURRENT_PROCESS_TOKEN, 1, 0, 0, 0, 0, 0, 0, 0x108]), 1);
        let lockdown = memory.read_u32(0x108).unwrap();
        assert_eq!(count(&ctx, &mut memory, lockdown), 1, "SeChangeNotifyPrivilege only");
        // Its LUID and attributes, read back and removed.
        let luid = memory.read_u32(0x804).unwrap();
        assert_eq!(luid, privilege_luid("SeChangeNotifyPrivilege"));
        memory.write_u32(0x900, 1);
        memory.write_u64(0x904, u64::from(luid));
        memory.write_u32(0x90C, SE_PRIVILEGE_REMOVED);
        assert_eq!(call(&ctx, &mut memory, "AdjustTokenPrivileges", &[lockdown, 0, 0x900, 16, 0, 0]), 1);
        assert_eq!(ctx.shared.borrow().last_error, 0);
        assert_eq!(count(&ctx, &mut memory, lockdown), 0);
        // The process's own token keeps its privileges; enabling one
        // unelevated is not all assigned.
        assert!(count(&ctx, &mut memory, super::super::handles::CURRENT_PROCESS_TOKEN) > 1);
        memory.write_u32(0x90C, SE_PRIVILEGE_ENABLED);
        assert_eq!(call(&ctx, &mut memory, "AdjustTokenPrivileges", &[super::super::handles::CURRENT_PROCESS_TOKEN, 0, 0x900, 16, 0, 0]), 1);
        assert_eq!(ctx.shared.borrow().last_error, NOT_ALL_ASSIGNED);
    }

    #[test]
    fn names_and_sids_are_looked_up() {
        let token = alice(false);
        assert_eq!(account_of_sid(&token, &token.user.sid), Some(("OTW".into(), "Alice".into(), 1)));
        assert_eq!(account_of_sid(&token, &Sid::parse(sid::ADMINISTRATORS).unwrap()), Some(("BUILTIN".into(), "Administrators".into(), 4)));
        assert_eq!(sid_of_name(&token, "OTW\\alice").unwrap().0, token.user.sid);
        assert_eq!(sid_of_name(&token, "Alice").unwrap().0, token.user.sid);
        assert_eq!(sid_of_name(&token, "BUILTIN\\Users").unwrap().0.to_string(), sid::USERS);
        assert!(sid_of_name(&token, "ELSEWHERE\\Alice").is_none());
    }

    /// The Get…SecurityInfo descriptor whose pointer is at `at`, as SDDL
    /// (the parts `information` names).
    fn shown_at(m: &mut Sparse, at: u32, information: u32) -> String {
        let block = m.read_u32(at).unwrap();
        descriptor::to_sddl(&m.read_bytes(block, 4096).unwrap(), information).unwrap()
    }

    /// A SECURITY_ATTRIBUTES at 0x7F00 (32-bit layout) for the descriptor
    /// `sddl` (at 0x8000).
    fn attributes_at(m: &mut Sparse, sddl: &str) -> u32 {
        let bytes = descriptor::from_sddl(sddl).unwrap_or_else(|| panic!("{sddl}"));
        m.write_bytes(0x8000, &bytes).unwrap();
        for (at, value) in [(0x7F00, 12), (0x7F04, 0x8000), (0x7F08, 0)] {
            m.write_u32(at, value).unwrap();
        }
        0x7F00
    }

    #[test]
    fn files_and_keys_made_with_descriptors_show_what_windows_showed() {
        // #452: namedsec.exe appcontainer-objects (#449) on the
        // windows-latest runner made C:\otw449 and the files and keys
        // below it, with descriptors and without, as its elevated built-in
        // Administrator, and printed GetNamedSecurityInfo's DACL and label
        // for each. OTW, made the same way, must show the same: a DACL as
        // it was made (generic rights the kind's, protected only if it
        // was), what one without inherits from its folder or key (unmarked:
        // they were made with descriptors), labels.
        const ORACLE: &str = include_str!("testdata/namedsec-appcontainer-objects-windows.txt");
        let field = |head: &str| ORACLE.lines().find_map(|l| l.strip_prefix(head)).unwrap().split(' ').nth(1).unwrap().to_string();
        let (package, capability) = (field("package "), field("capability "));
        let user = Sid::parse("S-1-5-21-305700462-3032579219-2959144209-500").unwrap();
        let expected = |what: &str| -> String {
            let line = ORACLE.lines().find_map(|l| l.strip_prefix(&format!("  {what}: "))).unwrap_or_else(|| panic!("{what} in the oracle"));
            line.replace(";LA)", &format!(";{user})"))
        };
        let expand = |sddl: &str, protect: bool| {
            let text = sddl.replace("%P", &package).replace("%C", &capability);
            if protect && text.starts_with("D:(") { format!("D:P{}", &text[2..]) } else { text }
        };
        // namedsec.c's descriptors: ac_vars (each file and key made with
        // its DACL protected), inh_files, inh_keys.
        let vars: &[(&str, Option<&str>)] = &[
            ("nosa", None),
            ("everyone", Some("D:(A;;GA;;;WD)")),
            ("everyone-low", Some("D:(A;;GA;;;WD)S:(ML;;NW;;;LW)")),
            ("acp", Some("D:(A;;GA;;;WD)(A;;GA;;;AC)")),
            ("acp-low", Some("D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)")),
            ("acp-medium", Some("D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;ME)")),
            ("acp-medium-nr", Some("D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NWNR;;;ME)")),
            ("acp-high", Some("D:(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NWNR;;;HI)")),
            ("acp-read-low", Some("D:(A;;GA;;;WD)(A;;GR;;;AC)S:(ML;;NW;;;LW)")),
            ("acp-no-user-low", Some("D:(A;;GA;;;BA)(A;;GA;;;SY)(A;;GA;;;AC)S:(ML;;NW;;;LW)")),
            ("arap-low", Some("D:(A;;GA;;;WD)(A;;GA;;;S-1-15-2-2)S:(ML;;NW;;;LW)")),
            ("package-low", Some("D:(A;;GA;;;WD)(A;;GA;;;%P)S:(ML;;NW;;;LW)")),
            ("package-read", Some("D:(A;;GA;;;WD)(A;;GR;;;%P)")),
            ("capability-low", Some("D:(A;;GA;;;WD)(A;;GA;;;%C)S:(ML;;NW;;;LW)")),
            ("deny-package-low", Some("D:(D;;GW;;;%P)(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)")),
            ("deny-acp-low", Some("D:(D;;GW;;;AC)(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)")),
            ("deny-capability-low", Some("D:(D;;GW;;;%C)(A;;GA;;;WD)(A;;GA;;;%P)S:(ML;;NW;;;LW)")),
            ("deny-package-all-low", Some("D:(D;;GA;;;%P)(A;;GA;;;WD)(A;;GA;;;AC)S:(ML;;NW;;;LW)")),
            ("package-then-deny-low", Some("D:(A;;GA;;;WD)(A;;GA;;;%P)(D;;GW;;;%P)S:(ML;;NW;;;LW)")),
            ("nulldacl", Some("D:NO_ACCESS_CONTROL")),
            ("nulldacl-low", Some("D:NO_ACCESS_CONTROLS:(ML;;NW;;;LW)")),
        ];
        let inh_files: &[(&str, Option<&str>)] = &[
            ("inh", Some("D:P(A;OICI;FA;;;WD)(A;OICI;FA;;;%P)")),
            ("inh\\inherited", None),
            ("inh\\protected", Some("D:P(A;;FA;;;WD)")),
            ("inh\\explicit", Some("D:(A;;FA;;;WD)")),
            ("inh-acp-read", Some("D:P(A;OICI;FA;;;WD)(A;OICI;FR;;;AC)")),
            ("inh-acp-read\\inherited", None),
            ("inh-acp-read\\explicit-package", Some("D:(A;;FA;;;%P)")),
            ("inh-acp-read\\deny-package", Some("D:(D;;FW;;;%P)")),
        ];
        let inh_keys: &[(&str, Option<&str>)] = &[
            ("inh", Some("D:P(A;CI;GA;;;WD)(A;CI;GA;;;%P)")),
            ("inh\\inherited", None),
            ("inh\\protected", Some("D:P(A;;GA;;;WD)")),
            ("inh\\explicit", Some("D:(A;;GA;;;WD)")),
            ("inh-acp-read", Some("D:P(A;CI;GA;;;WD)(A;CI;GR;;;AC)")),
            ("inh-acp-read\\inherited", None),
            ("inh-acp-read\\explicit-package", Some("D:(A;;GA;;;%P)")),
            ("inh-acp-read\\deny-package", Some("D:(D;;GW;;;%P)")),
        ];
        let drive = crate::win32::crt::TestDir::drive("namedsec-objects-452");
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = Token::user("Administrator", user.clone(), true, "C:\\Users\\Administrator", true);
        let mut m = Sparse::default();
        let information = descriptor::DACL_SECURITY_INFORMATION | descriptor::LABEL_SECURITY_INFORMATION;
        let make_file = |m: &mut Sparse, name: &str, sddl: Option<String>, folder: bool| {
            let host = drive.join(name.replace('\\', "/"));
            if folder {
                std::fs::create_dir_all(&host).unwrap();
            } else {
                std::fs::write(&host, b"otw449").unwrap();
            }
            let attributes = sddl.map_or(0, |sddl| attributes_at(m, &sddl));
            let path = format!("C:\\{name}");
            secure_new_file(&ctx, m, path.as_bytes(), attributes);
            wide_at(m, 0x3000, &path);
            assert_eq!(dispatch(&ctx, m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, information, 0, 0, 0, 0, 0x1004]).unwrap().value, 0);
            assert_eq!(shown_at(m, 0x1004, information), expected(&path), "{path}");
        };
        make_file(&mut m, "otw449", Some("D:(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)(A;OICI;GRGX;;;WD)(A;OICI;GRGX;;;AC)(A;OICI;GRGX;;;S-1-15-2-2)".into()), true);
        for (tag, sddl) in vars {
            make_file(&mut m, &format!("otw449\\f_{tag}"), sddl.map(|s| expand(s, true)), false);
        }
        for (name, sddl) in inh_files {
            make_file(&mut m, &format!("otw449\\{name}"), sddl.map(|s| expand(s, false)), !name.contains('\\'));
        }
        let make_key = |m: &mut Sparse, sub: &str, sddl: Option<String>| {
            let mut path: Vec<String> = ["HKEY_USERS", &user.to_string(), "Software", "otw449"].map(String::from).to_vec();
            path.extend(sub.split('\\').filter(|p| !p.is_empty()).map(String::from));
            let attributes = sddl.map_or(0, |sddl| attributes_at(m, &sddl));
            secure_new_key(&ctx, m, &path, attributes);
            let name = format!("CURRENT_USER\\Software\\otw449{}{sub}", if sub.is_empty() { "" } else { "\\" });
            wide_at(m, 0x3000, &name);
            assert_eq!(dispatch(&ctx, m, "GetNamedSecurityInfoW", &[0x3000, SE_REGISTRY_KEY, information, 0, 0, 0, 0, 0x1004]).unwrap().value, 0);
            let shown = format!("HKCU\\Software\\otw449{}{sub}", if sub.is_empty() { "" } else { "\\" });
            assert_eq!(shown_at(m, 0x1004, information), expected(&shown), "{shown}");
        };
        make_key(&mut m, "", None);
        for (tag, sddl) in vars {
            make_key(&mut m, tag, sddl.map(|s| expand(s, true)));
        }
        for (name, sddl) in inh_keys {
            make_key(&mut m, name, sddl.map(|s| expand(s, false)));
        }
        super::super::object_acl::forget_tree(&super::super::object_acl::key(&["HKEY_USERS".to_string(), user.to_string(), "Software".into(), "otw449".into()]));
    }

    #[test]
    fn a_dacl_read_changed_and_set_back_keeps_the_places_entries() {
        // #452: GetNamedSecurityInfo gives what Windows would show for a
        // place (a file in a profile inherits its user's, SYSTEM's and
        // Administrators' full control, marked INHERITED), so an
        // installer's read-modify-write (GetNamedSecurityInfo,
        // SetEntriesInAcl, SetNamedSecurityInfo) keeps them; the INHERITED
        // ones are worked out again from above, a protected DACL keeps
        // them as its own, and a grant it adds counts.
        use super::super::access::{self, Decision, FileOp};
        let drive = crate::win32::crt::TestDir::drive("read-modify-write-452");
        std::fs::create_dir_all(drive.join("Users/Bob/Documents")).unwrap();
        std::fs::write(drive.join("Users/Bob/Documents/notes.txt"), b"x").unwrap();
        std::fs::create_dir_all(drive.join("Program Files/Otw452App")).unwrap();
        std::fs::write(drive.join("Program Files/Otw452App/app.exe"), b"MZ").unwrap();
        let bob_sid = Sid::parse("S-1-5-21-7-8-9-1001").unwrap();
        let bob = Token::user("Bob", bob_sid.clone(), false, "C:\\Users\\Bob", false);
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = bob.clone();
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        let all = descriptor::OWNER_SECURITY_INFORMATION | descriptor::DACL_SECURITY_INFORMATION;
        wide_at(&mut m, 0x3000, "C:\\Users\\Bob\\Documents\\notes.txt");
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, all, 0, 0, 0, 0, 0x1004]), 0);
        assert_eq!(shown_at(&mut m, 0x1004, all), format!("O:{bob_sid}D:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;FA;;;{bob_sid})"));
        // A file that is not there: ERROR_FILE_NOT_FOUND.
        wide_at(&mut m, 0x3000, "C:\\Users\\Bob\\Documents\\gone.txt");
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, all, 0, 0, 0, 0, 0x1004]), 2);
        // A program under C:\Program Files, as an elevated installer put it.
        wide_at(&mut m, 0x3000, "C:\\Program Files\\Otw452App\\app.exe");
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, all, 0, 0, 0, 0, 0x1004]), 0);
        assert_eq!(shown_at(&mut m, 0x1004, all), "O:BAD:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;0x1200a9;;;BU)(A;ID;FA;;;BA)(A;ID;0x1200a9;;;AC)(A;ID;0x1200a9;;;S-1-15-2-2)");

        // The installer, elevated, gives Users its folder: the folder's
        // DACL, Users' modify right merged in, set back.
        ctx.shared.borrow_mut().token = Token::user("Bob", bob_sid.clone(), true, "C:\\Users\\Bob", true);
        let folder = "C:\\Program Files\\Otw452App";
        wide_at(&mut m, 0x3000, folder);
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x1000, 0, 0x1004]), 0);
        let old = m.read_u32(0x1000).unwrap();
        let inherited = super::super::acl::parse(&read_acl(&mut m, old).unwrap()).unwrap();
        assert!(!inherited.is_empty() && inherited.iter().all(|a| a.flags & super::super::acl::INHERITED != 0));
        wide_at(&mut m, 0x3400, "BUILTIN\\Users");
        call(&mut m, "BuildExplicitAccessWithNameW", &[0x2000, 0x3400, 0x0013_01BF, 1, 3]);
        assert_eq!(call(&mut m, "SetEntriesInAclW", &[1, 0x2000, old, 0x1008]), 0);
        let acl = m.read_u32(0x1008).unwrap();
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, acl, 0]), 0);
        // Kept: its own entry; the inherited ones are worked out again.
        let object = super::super::object_acl::file(folder).unwrap();
        let kept = super::super::acl::parse(&super::super::object_acl::dacl(&object).unwrap().unwrap()).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0, 0, 0x1004]), 0);
        let shown = shown_at(&mut m, 0x1004, 4);
        // TrustedInstaller's `(A;CIIO;GA;;;TI)` above, split as Windows
        // splits it (icacls: `(I)(F)`, `(I)(CI)(IO)(F)`).
        assert!(shown.starts_with("D:AI(A;OICI;0x1301bf;;;BU)(A;ID;FA;;;S-1-5-80-"), "{shown}");
        assert!(shown.contains("(A;CIIOID;GA;;;S-1-5-80-"), "{shown}");
        assert_eq!(shown.matches("ID;").count(), inherited.len(), "{shown}");
        // So Bob's unelevated program may write its settings there now.
        let settings = "C:\\Program Files\\Otw452App\\settings.ini";
        assert_eq!(access::file(&bob, FileOp::Write, settings, &|_| false), Decision::Allow);
        assert_eq!(access::file(&bob, FileOp::Write, "C:\\Program Files\\Otw452Other\\settings.ini", &|_| false), Decision::Deny);

        // Protected, with what it inherited: kept as its own.
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x1000, 0, 0x1004]), 0);
        let whole = m.read_u32(0x1000).unwrap();
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x8000_0004, 0, 0, whole, 0]), 0);
        let kept = super::super::acl::parse(&super::super::object_acl::dacl(&object).unwrap().unwrap()).unwrap();
        assert_eq!(kept.len(), inherited.len() + 1);
        assert!(kept.iter().all(|a| a.flags & super::super::acl::INHERITED == 0));
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0, 0, 0x1004]), 0);
        let shown = shown_at(&mut m, 0x1004, 4);
        assert!(shown.starts_with("D:PAI(A;OICI;0x1301bf;;;BU)") && !shown.contains("ID;"), "{shown}");
        // Set again without saying: it stays protected; UNPROTECTED_DACL
        // lets it inherit again.
        m.write_bytes(0x6000, &super::super::acl::build(&[])).unwrap();
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0x6000, 0]), 0);
        assert!(super::super::object_acl::protected(&object));
        assert_eq!(access::file(&bob, FileOp::Read, "C:\\Program Files\\Otw452App\\app.exe", &|_| true), Decision::Deny, "protected and empty");
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x2000_0004, 0, 0, 0x6000, 0]), 0);
        assert!(!super::super::object_acl::protected(&object));
        assert_eq!(access::file(&bob, FileOp::Read, "C:\\Program Files\\Otw452App\\app.exe", &|_| true), Decision::Allow);

        // The owner: the elevated installer's folder is the
        // administrators'; it may give it to Bob, Bob may not take it.
        let owner_of = |m: &mut Sparse| {
            assert_eq!(call(m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 1, 0x1010, 0, 0, 0, 0x1004]), 0);
            shown_at(m, 0x1004, 1)
        };
        assert_eq!(owner_of(&mut m), "O:BA");
        m.write_bytes(0x5000, &bob_sid.to_bytes()).unwrap();
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 1, 0x5000, 0, 0, 0]), 0);
        assert_eq!(owner_of(&mut m), format!("O:{bob_sid}"));
        ctx.shared.borrow_mut().token = bob.clone();
        m.write_bytes(0x5000, &Sid::parse(sid::LOCAL_SYSTEM).unwrap().to_bytes()).unwrap();
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 1, 0x5000, 0, 0, 0]), INVALID_OWNER);
        super::super::object_acl::forget_tree(&object);
    }

    #[test]
    fn labels_set_by_name_or_from_a_descriptor_are_kept_and_handed_down() {
        // #452: LABEL_SECURITY_INFORMATION by name (SetNamedSecurityInfo)
        // and from a descriptor (SetFileSecurity): a folder labelled Low,
        // handing it down (OICI), lets a Low process write what is in it;
        // GetNamedSecurityInfo shows the label, inherited below; a label
        // above the setter's own level is refused; one taken away is gone.
        use super::super::access::{self, Decision, FileOp};
        use super::super::object_acl::{self, Label};
        let drive = crate::win32::crt::TestDir::drive("labels-452");
        std::fs::create_dir_all(drive.join("Users/Bob/AppData/Local/Otw452Low/Cache")).unwrap();
        std::fs::write(drive.join("Users/Bob/AppData/Local/Otw452Low/Cache/a.bin"), b"x").unwrap();
        std::fs::create_dir_all(drive.join("Users/Bob/AppData/Local/Otw452Medium")).unwrap();
        let bob = Token::user("Bob", Sid::parse("S-1-5-21-7-8-9-1001").unwrap(), false, "C:\\Users\\Bob", false);
        let mut low = bob.clone();
        assert!(low.set_integrity(super::super::token::LOW));
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = bob.clone();
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        let folder = "C:\\Users\\Bob\\AppData\\Local\\Otw452Low";
        let file = format!("{folder}\\Cache\\a.bin");
        assert_eq!(access::file(&low, FileOp::Write, &file, &|_| true), Decision::Deny, "Medium, as the place is");
        let sacl = |m: &mut Sparse, label: Label, flags: u8| m.write_bytes(0x6000, &super::super::acl::build(&[label.ace(flags)])).unwrap();
        sacl(&mut m, Label { rid: super::super::token::LOW, policy: object_acl::NO_WRITE_UP }, 3);
        wide_at(&mut m, 0x3000, folder);
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0x6000]), 0);
        assert_eq!(access::file(&low, FileOp::Write, &file, &|_| true), Decision::Allow, "handed down");
        assert_eq!(access::file(&low, FileOp::Write, "C:\\Users\\Bob\\AppData\\Local\\Otw452Medium\\b.bin", &|_| false), Decision::Deny);
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0x1000, 0x1004]), 0);
        assert_ne!(m.read_u32(0x1000), Some(0), "the SACL");
        assert_eq!(shown_at(&mut m, 0x1004, 0x10), "S:AI(ML;OICI;NW;;;LW)");
        wide_at(&mut m, 0x3000, &file);
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0, 0x1004]), 0);
        assert_eq!(shown_at(&mut m, 0x1004, 0x10), "S:AI(ML;ID;NW;;;LW)");
        wide_at(&mut m, 0x3000, &format!("{folder}\\Cache"));
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0, 0x1004]), 0);
        assert_eq!(shown_at(&mut m, 0x1004, 0x10), "S:AI(ML;OICIID;NW;;;LW)");
        // Above Bob's Medium level: ERROR_INVALID_LABEL, nothing changed.
        sacl(&mut m, Label { rid: super::super::token::HIGH, policy: object_acl::NO_WRITE_UP }, 3);
        wide_at(&mut m, 0x3000, folder);
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0x6000]), INVALID_LABEL);
        assert_eq!(object_acl::label(&object_acl::file(&file).unwrap()).map(|l| l.rid), Some(super::super::token::LOW));
        // Taken away (no SACL): Medium again.
        assert_eq!(call(&mut m, "SetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 0x10, 0, 0, 0, 0]), 0);
        assert_eq!(access::file(&low, FileOp::Write, &file, &|_| true), Decision::Deny);
        // From a descriptor: SetFileSecurity with a label in its SACL, on
        // the file alone.
        let bytes = descriptor::from_sddl("S:(ML;;NW;;;LW)").unwrap();
        m.write_bytes(0x7000, &bytes).unwrap();
        wide_at(&mut m, 0x3000, &file);
        assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3000, 0x10, 0x7000]), 1);
        assert_eq!(access::file(&low, FileOp::Write, &file, &|_| true), Decision::Allow);
        let needed = |m: &mut Sparse, length: u32| {
            m.write_u32(0x1010, 0).unwrap();
            let ok = call(m, "GetFileSecurityW", &[0x3000, 0x14, 0x9000, length, 0x1010]);
            (ok, m.read_u32(0x1010).unwrap())
        };
        // GetFileSecurity: too small a buffer says how big; then the
        // descriptor, the DACL (inherited from the profile) and the label.
        let (ok, size) = needed(&mut m, 8);
        assert_eq!((ok, ctx.shared.borrow().last_error), (0, 122));
        assert_eq!(needed(&mut m, size), (1, size));
        let text = descriptor::to_sddl(&m.read_bytes(0x9000, size as usize).unwrap(), 0x14).unwrap();
        assert_eq!(text, "D:AI(A;ID;FA;;;SY)(A;ID;FA;;;BA)(A;ID;FA;;;S-1-5-21-7-8-9-1001)S:AI(ML;;NW;;;LW)");
        for path in [folder, &file] {
            object_acl::forget_tree(&object_acl::file(path).unwrap());
        }
    }

    #[test]
    fn set_file_security_keeps_a_dacl_as_it_is() {
        // #452: SetFileSecurity (a low-level call, as RegSetKeySecurity
        // and SetKernelObjectSecurity) keeps the DACL as given: it
        // inherits nothing from the folder above, is shown protected only
        // if its descriptor was; one asking for inheritance
        // (SE_DACL_AUTO_INHERIT_REQ) inherits as SetNamedSecurityInfo's.
        use super::super::object_acl;
        let drive = crate::win32::crt::TestDir::drive("set-file-security-452");
        std::fs::create_dir_all(drive.join("Otw452Low")).unwrap();
        std::fs::write(drive.join("Otw452Low/a.txt"), b"x").unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = alice(true);
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        wide_at(&mut m, 0x3000, "C:\\Otw452Low\\a.txt");
        m.write_bytes(0x7000, &descriptor::from_sddl("D:(A;;FA;;;WD)").unwrap()).unwrap();
        assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3000, 4, 0x7000]), 1);
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0, 0, 0x1004]), 0);
        assert_eq!(shown_at(&mut m, 0x1004, 4), "D:(A;;FA;;;WD)");
        let object = object_acl::file("C:\\Otw452Low\\a.txt").unwrap();
        assert!(object_acl::protected(&object) && !object_acl::shown_protected(&object));
        m.write_bytes(0x7000, &descriptor::from_sddl("D:AR(A;;FA;;;WD)").unwrap()).unwrap();
        assert_eq!(call(&mut m, "SetFileSecurityW", &[0x3000, 4, 0x7000]), 1);
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 4, 0, 0, 0, 0, 0x1004]), 0);
        let shown = shown_at(&mut m, 0x1004, 4);
        assert!(shown.starts_with("D:AI(A;;FA;;;WD)(A;ID;FA;;;BA)"), "{shown}");
        // ConvertSecurityDescriptorToStringSecurityDescriptor, as icacls
        // -like programs print one.
        let block = m.read_u32(0x1004).unwrap();
        assert_eq!(call(&mut m, "ConvertSecurityDescriptorToStringSecurityDescriptorW", &[block, 1, 4, 0x1100, 0x1104]), 1);
        let string = m.read_u32(0x1100).unwrap();
        let text = String::from_utf16_lossy(&crate::win32::unicode::read_wstr(&mut m, string));
        assert_eq!(text, shown);
        assert_eq!(m.read_u32(0x1104), Some(text.len() as u32 + 1));
        object_acl::forget_tree(&object);
    }

    #[test]
    fn firefox_checks_a_moved_files_inherited_entries_as_on_windows() {
        // xul.dll's nsLocalFile::MoveTo after MoveFileExW: the file's
        // owner, group and DACL; its new folder's DACL; then
        // CreatePrivateObjectSecurityEx(folder, file, &new, NULL, FALSE,
        // 0x19, NULL, &FILE mapping), GetSecurityDescriptorDacl, and
        // DestroyPrivateObjectSecurity. Before #452 the DACLs were NULL
        // and it never got that far; OTW lacked the function after it.
        use super::super::object_acl;
        let drive = crate::win32::crt::TestDir::drive("fx-move-452");
        std::fs::create_dir_all(drive.join("Otw452Move/profile")).unwrap();
        std::fs::write(drive.join("Otw452Move/profile/prefs.js"), b"").unwrap();
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().token = alice(false);
        let mut m = Sparse::default();
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap().value;
        wide_at(&mut m, 0x3000, "C:\\Otw452Move\\profile\\prefs.js");
        wide_at(&mut m, 0x3400, "C:\\Otw452Move\\profile");
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3000, SE_FILE_OBJECT, 7, 0, 0, 0x1000, 0, 0x1004]), 0);
        assert_eq!(call(&mut m, "GetNamedSecurityInfoW", &[0x3400, SE_FILE_OBJECT, 4, 0, 0, 0x1010, 0, 0x1014]), 0);
        let file = shown_at(&mut m, 0x1004, 7);
        // FILE_GENERIC_READ, _WRITE, _EXECUTE, FILE_ALL_ACCESS.
        for (i, word) in [0x0012_0089u32, 0x0012_0116, 0x0012_00A0, 0x001F_01FF].into_iter().enumerate() {
            m.write_u32(0x2000 + 4 * i as u32, word).unwrap();
        }
        let (parent, creator) = (m.read_u32(0x1014).unwrap(), m.read_u32(0x1004).unwrap());
        assert_eq!(call(&mut m, "CreatePrivateObjectSecurityEx", &[parent, creator, 0x1020, 0, 0, 0x19, 0, 0x2000]), 1);
        let new = shown_at(&mut m, 0x1020, 7);
        assert_eq!(new, file, "what the folder hands down is what the file has: Firefox leaves it alone");
        assert!(file.matches("ID;").count() > 0, "{file}");
        let block = m.read_u32(0x1020).unwrap();
        assert_eq!(call(&mut m, "GetSecurityDescriptorDacl", &[block, 0x1030, 0x1034, 0x1038]), 1);
        assert_eq!(m.read_u32(0x1030), Some(1));
        assert_eq!(call(&mut m, "DestroyPrivateObjectSecurity", &[0x1020]), 1);

        // GetPrivateObjectSecurity: too small a buffer gives the size.
        assert_eq!(call(&mut m, "CreatePrivateObjectSecurity", &[parent, 0, 0x1040, 1, 0, 0x2000]), 1);
        let object = m.read_u32(0x1040).unwrap();
        assert_eq!(call(&mut m, "GetPrivateObjectSecurity", &[object, 4, 0x5000, 8, 0x1044]), 0);
        assert_eq!(ctx.shared.borrow().last_error, INSUFFICIENT_BUFFER);
        let needed = m.read_u32(0x1044).unwrap();
        assert_eq!(call(&mut m, "GetPrivateObjectSecurity", &[object, 4, 0x5000, needed, 0x1044]), 1);
        assert!(descriptor::to_sddl(&m.read_bytes(0x5000, needed as usize).unwrap(), 4).unwrap().starts_with("D:("), "a folder, not auto-inherited");
        // SetPrivateObjectSecurityEx puts a new descriptor in its place.
        let modification = descriptor::from_sddl("D:(A;;GA;;;WD)").unwrap();
        m.write_bytes(0x6000, &modification).unwrap();
        assert_eq!(call(&mut m, "SetPrivateObjectSecurityEx", &[4, 0x6000, 0x1040, 0, 0x2000, 0]), 1);
        assert_eq!(shown_at(&mut m, 0x1040, 4), "D:(A;;FA;;;WD)");
        // Another's owner: ERROR_INVALID_OWNER (no SEF_AVOID_OWNER_CHECK).
        let other = descriptor::from_sddl("O:SYD:(A;;FA;;;SY)").unwrap();
        m.write_bytes(0x6100, &other).unwrap();
        assert_eq!(call(&mut m, "CreatePrivateObjectSecurityEx", &[0, 0x6100, 0x1050, 0, 0, 0, 0, 0x2000]), 0);
        assert_eq!(ctx.shared.borrow().last_error, super::super::private::INVALID_OWNER);
        // ConvertToAutoInheritPrivateObjectSecurity of what the file shows.
        assert_eq!(call(&mut m, "ConvertToAutoInheritPrivateObjectSecurity", &[parent, creator, 0x1060, 0, 0, 0x2000]), 1);
        assert_eq!(shown_at(&mut m, 0x1060, 7), file);
        object_acl::forget_tree(&object_acl::file("C:\\Otw452Move").unwrap());
    }
}
