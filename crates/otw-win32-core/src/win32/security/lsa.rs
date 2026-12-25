//! ADVAPI32's LSA policy calls a program makes to give an account a
//! right (7-Zip's file manager grants itself SeLockMemoryPrivilege for
//! large pages, #1852): LsaOpenPolicy, LsaClose, LsaAddAccountRights,
//! LsaRemoveAccountRights, LsaEnumerateAccountRights, LsaFreeMemory and
//! LsaNtStatusToWinError, for 32-bit and 64-bit programs, as measured
//! (`api1852.c`, Server 2025 and 2022, x64 and x86 alike); and
//! LsaQueryInformationPolicy, with which the MSYS2 runtime learns the
//! computer's domain at start (#1944, `lsa1944.c`). LsaLookupSids and
//! LsaLookupSids2 are `lsa_lookup`'s (#2079).
//!
//! The rights of each SID are OTW's own data in the registry's SECURITY
//! area (`HKLM\SECURITY\Policy\OTW Account Rights\<SID>`, one value per
//! right; a key with none: the account was removed). A SID never given
//! any has Windows' defaults (Everyone's SeChangeNotifyPrivilege and
//! SeNetworkLogonRight, as measured).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::sid::{self, Sid};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const STATUS_SUCCESS: u32 = 0;
const STATUS_ACCESS_DENIED: u32 = 0xC000_0022;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_OBJECT_NAME_NOT_FOUND: u32 = 0xC000_0034;
const STATUS_NO_SUCH_PRIVILEGE: u32 = 0xC000_0060;
const STATUS_NO_MEMORY: u32 = 0xC000_0017;

const POLICY_VIEW_LOCAL_INFORMATION: u32 = 0x1;
const POLICY_CREATE_ACCOUNT: u32 = 0x10;
const POLICY_LOOKUP_NAMES: u32 = 0x800;
const POLICY_ALL_ACCESS: u32 = 0x000F_0FFF;
const READ_CONTROL: u32 = 0x0002_0000;
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
const GENERIC_READ: u32 = 0x8000_0000;
const GENERIC_WRITE: u32 = 0x4000_0000;
const GENERIC_EXECUTE: u32 = 0x2000_0000;
const GENERIC_ALL: u32 = 0x1000_0000;

/// What a token that is no elevated administrator may open the policy
/// for: as measured with Administrators deny-only, POLICY_LOOKUP_NAMES,
/// POLICY_VIEW_LOCAL_INFORMATION, nothing and MAXIMUM_ALLOWED, not
/// POLICY_CREATE_ACCOUNT or POLICY_ALL_ACCESS.
const USER_ACCESS: u32 = POLICY_VIEW_LOCAL_INFORMATION | POLICY_LOOKUP_NAMES | READ_CONTROL;

/// Where the rights are kept.
pub const RIGHTS_KEY: &str = "HKEY_LOCAL_MACHINE\\SECURITY\\Policy\\OTW Account Rights";

/// The privileges an account may be given (Microsoft Learn's "Privilege
/// Constants"), in their documented spelling.
const PRIVILEGES: &[&str] = &[
    "SeAssignPrimaryTokenPrivilege", "SeAuditPrivilege", "SeBackupPrivilege", "SeChangeNotifyPrivilege",
    "SeCreateGlobalPrivilege", "SeCreatePagefilePrivilege", "SeCreatePermanentPrivilege", "SeCreateSymbolicLinkPrivilege",
    "SeCreateTokenPrivilege", "SeDebugPrivilege", "SeDelegateSessionUserImpersonatePrivilege", "SeEnableDelegationPrivilege",
    "SeImpersonatePrivilege", "SeIncreaseBasePriorityPrivilege", "SeIncreaseQuotaPrivilege", "SeIncreaseWorkingSetPrivilege",
    "SeLoadDriverPrivilege", "SeLockMemoryPrivilege", "SeMachineAccountPrivilege", "SeManageVolumePrivilege",
    "SeProfileSingleProcessPrivilege", "SeRelabelPrivilege", "SeRemoteShutdownPrivilege", "SeRestorePrivilege",
    "SeSecurityPrivilege", "SeShutdownPrivilege", "SeSyncAgentPrivilege", "SeSystemEnvironmentPrivilege",
    "SeSystemProfilePrivilege", "SeSystemtimePrivilege", "SeTakeOwnershipPrivilege", "SeTcbPrivilege",
    "SeTimeZonePrivilege", "SeTrustedCredManAccessPrivilege", "SeUndockPrivilege", "SeUnsolicitedInputPrivilege",
];

/// The logon rights ("Account Rights Constants").
const LOGON_RIGHTS: &[&str] = &[
    "SeBatchLogonRight", "SeDenyBatchLogonRight", "SeDenyInteractiveLogonRight", "SeDenyNetworkLogonRight",
    "SeDenyRemoteInteractiveLogonRight", "SeDenyServiceLogonRight", "SeInteractiveLogonRight", "SeNetworkLogonRight",
    "SeRemoteInteractiveLogonRight", "SeServiceLogonRight",
];

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "LsaClose" | "LsaFreeMemory" | "LsaNtStatusToWinError" => 1,
        "LsaQueryInformationPolicy" => 3,
        "LsaOpenPolicy" | "LsaAddAccountRights" | "LsaEnumerateAccountRights" => 4,
        "LsaRemoveAccountRights" | "LsaLookupSids" => 5,
        "LsaLookupSids2" => 6,
        _ => return None,
    })
}

/// The policy handles this process has open, with what each was opened for.
#[derive(Default)]
struct Handles(std::collections::BTreeMap<u32, u32>);

/// A right's documented spelling (the names are not case-sensitive), or
/// None: no such right.
fn canonical(name: &str) -> Option<&'static str> {
    PRIVILEGES.iter().chain(LOGON_RIGHTS).copied().find(|known| known.eq_ignore_ascii_case(name))
}

/// The rights Windows gives a SID no one changed (as measured).
fn defaults(sid: &str) -> Vec<String> {
    match sid {
        sid::EVERYONE => vec!["SeChangeNotifyPrivilege".into(), "SeNetworkLogonRight".into()],
        _ => Vec::new(),
    }
}

/// `sid`'s rights: privileges first, then logon rights, each by name.
pub fn rights_of(sid: &str) -> Vec<String> {
    let key = format!("{RIGHTS_KEY}\\{sid}");
    let mut rights: Vec<String> = if crate::win32::registry::key_exists(&key) {
        crate::win32::registry::values(&key).into_iter().map(|(name, _, _)| name).collect()
    } else {
        defaults(sid)
    };
    rights.sort_by_key(|r| (r.ends_with("Right"), r.clone()));
    rights
}

fn keep(sid: &str, rights: &[String]) {
    let key = format!("{RIGHTS_KEY}\\{sid}");
    crate::win32::registry::delete_key(&key);
    crate::win32::registry::create_key(&key);
    for right in rights {
        crate::win32::registry::set(&key, right, 4, &1u32.to_le_bytes());
    }
}

/// A SID at `va`, whole: a 64-bit program's may be above 4 GiB (#2028).
pub(super) fn read_sid(memory: &mut dyn GuestMemory, va: u64) -> Option<Sid> {
    if va == 0 {
        return None;
    }
    let head = memory.read_bytes_at(va, 8)?;
    let bytes = memory.read_bytes_at(va, Sid::length(head[1].min(15) as usize))?;
    Sid::from_bytes(&bytes)
}

/// An array of `count` LSA_UNICODE_STRINGs at `va` (Length, MaximumLength,
/// Buffer at the pointer's size), the array and each Buffer whole (#2028).
fn read_strings(memory: &mut dyn GuestMemory, va: u64, count: u32) -> Option<Vec<String>> {
    let ptr = memory.ptr_size();
    let entry = 2 * ptr;
    (0..count)
        .map(|i| {
            let at = va.checked_add(u64::from(i) * u64::from(entry))?;
            let head = memory.read_bytes_at(at, 2)?;
            let length = u16::from_le_bytes([head[0], head[1]]) as usize;
            let buffer = memory.read_ptr_at(at + u64::from(ptr))?;
            let bytes = memory.read_bytes_at(buffer, length)?;
            let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            Some(String::from_utf16_lossy(&units))
        })
        .collect()
}

/// Whether the caller's token is an elevated administrator's.
fn administrator(ctx: &ApiContext) -> bool {
    let token = super::handles::effective(ctx);
    token.is_admin() && token.is_member(&Sid::parse(sid::ADMINISTRATORS).expect("well-known SIDs parse"))
}

/// The access LsaOpenPolicy grants for `desired`, or None: refused.
fn granted(desired: u32, admin: bool) -> Option<u32> {
    let all = if admin { POLICY_ALL_ACCESS } else { USER_ACCESS };
    let mut wanted = desired & !(MAXIMUM_ALLOWED | GENERIC_READ | GENERIC_WRITE | GENERIC_EXECUTE | GENERIC_ALL);
    if desired & (GENERIC_ALL | GENERIC_WRITE) != 0 {
        wanted |= POLICY_ALL_ACCESS;
    }
    if desired & (GENERIC_READ | GENERIC_EXECUTE) != 0 {
        wanted |= USER_ACCESS;
    }
    if wanted & !all != 0 {
        return None;
    }
    Some(if desired & MAXIMUM_ALLOWED != 0 { all } else { wanted })
}

/// The workgroup OTW's computer is in (no domain).
const WORKGROUP: &str = "WORKGROUP";

/// A class LsaQueryInformationPolicy answers: what it is laid out of.
enum Policy {
    /// PolicyLsaServerRoleInformation: the role, a DWORD.
    Role(u32),
    /// PolicyPdAccountInformation: an LSA_UNICODE_STRING the runner gave
    /// as Length 3, MaximumLength 0, Buffer NULL.
    PdAccount,
    /// Strings (LSA_UNICODE_STRINGs; None: empty, Buffer NULL), then
    /// `guid` (16 zero bytes, PolicyDnsDomainInformation's DomainGuid)
    /// when set, then a PSID (None: NULL).
    Info { strings: Vec<Option<String>>, guid: bool, sid: Option<Sid> },
}

/// What the runner (`lsa1944.c`, run 51598792086; Server 2025, a
/// workgroup machine, x64 and x86 alike) answered for each class OTW
/// knows, on a handle with `access` (#1944): PolicyPrimaryDomainInformation
/// (3) and PolicyDnsDomainInformation (12) name the workgroup and give no
/// SID, no DNS names, a zero GUID; PolicyAccountDomainInformation (5) is
/// the computer and its SID, the one the local accounts' SIDs start
/// with; PolicyLsaServerRoleInformation (2) was 1, on a handle opened
/// with every right (one opened for POLICY_VIEW_LOCAL_INFORMATION or
/// POLICY_LOOKUP_NAMES alone: STATUS_ACCESS_DENIED; which right it takes
/// was not measured). 3, 5, 6 and 12 take POLICY_VIEW_LOCAL_INFORMATION.
/// Err: the status; `true` with it when the out pointer is set to NULL
/// (every class but 13, as measured).
fn policy(ctx: &ApiContext, class: u32, access: u32) -> Result<Policy, (u32, bool)> {
    let view = |p: Policy| if access & POLICY_VIEW_LOCAL_INFORMATION != 0 { Ok(p) } else { Err((STATUS_ACCESS_DENIED, true)) };
    match class {
        2 if access & POLICY_ALL_ACCESS == POLICY_ALL_ACCESS => Ok(Policy::Role(1)),
        // (PolicyAuditLogInformation, PolicyAuditEventsInformation:
        // answered on an all-rights handle, not by OTW.)
        1 | 2 | 4 => Err((STATUS_ACCESS_DENIED, true)),
        6 => view(Policy::PdAccount),
        3 => view(Policy::Info { strings: vec![Some(WORKGROUP.into())], guid: false, sid: None }),
        5 => view(Policy::Info { strings: vec![Some(super::token::COMPUTER.into())], guid: false, sid: Some(account_domain(ctx)) }),
        12 => view(Policy::Info { strings: vec![Some(WORKGROUP.into()), None, None], guid: true, sid: None }),
        13 => Err((STATUS_INVALID_PARAMETER, false)),
        _ => Err((STATUS_INVALID_PARAMETER, true)),
    }
}

/// The computer's account domain SID: the one the caller's own SID
/// starts with when it is a local account's (`S-1-5-21-a-b-c-rid`, the
/// accounts store's machine id, or the runner's built-in user's when
/// drive C: has no store), else the store's.
pub(super) fn account_domain(ctx: &ApiContext) -> Sid {
    domain_of(&super::handles::effective(ctx))
}

/// [`account_domain`] for `token`'s user.
pub(super) fn domain_of(token: &super::token::Token) -> Sid {
    let user = &token.user.sid;
    let machine = if user.authority == 5 && user.sub.len() == 5 && user.sub[0] == 21 {
        [user.sub[1], user.sub[2], user.sub[3]]
    } else {
        super::store::load().machine
    };
    Sid::new(5, &[21, machine[0], machine[1], machine[2]])
}

/// `policy` laid out in one block at `base` for `ptr`-byte pointers: the
/// structure, then each string's text with its terminator (MaximumLength
/// counts it), then the SID.
fn policy_bytes(policy: &Policy, base: u32, ptr: u32) -> Vec<u8> {
    let (strings, guid, sid) = match policy {
        Policy::Role(role) => return role.to_le_bytes().to_vec(),
        Policy::PdAccount => {
            let mut out = vec![3, 0, 0, 0];
            out.resize(2 * ptr as usize, 0);
            return out;
        }
        Policy::Info { strings, guid, sid } => (strings, guid, sid),
    };
    let head = strings.len() as u32 * 2 * ptr + if *guid { 16 } else { 0 } + ptr;
    let mut out = Vec::new();
    let mut tail = Vec::new();
    let pointer = |out: &mut Vec<u8>, at: u32| out.extend_from_slice(&if ptr == 8 { u64::from(at).to_le_bytes().to_vec() } else { at.to_le_bytes().to_vec() });
    for text in strings {
        let Some(text) = text else {
            out.resize(out.len() + 2 * ptr as usize, 0);
            continue;
        };
        let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let length = (units.len() - 2) as u16;
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&(length + 2).to_le_bytes());
        out.resize(out.len() + ptr as usize - 4, 0);
        pointer(&mut out, base + head + tail.len() as u32);
        tail.extend_from_slice(&units);
    }
    if *guid {
        out.extend_from_slice(&[0; 16]);
    }
    match sid {
        Some(sid) => {
            tail.resize(tail.len().next_multiple_of(4), 0);
            pointer(&mut out, base + head + tail.len() as u32);
            tail.extend_from_slice(&sid.to_bytes());
        }
        None => pointer(&mut out, 0),
    }
    out.extend_from_slice(&tail);
    out
}

pub(super) fn handle_access(ctx: &ApiContext, handle: u32) -> Option<u32> {
    ctx.shared.borrow().ext.find::<Handles>().and_then(|h| h.0.get(&handle).copied())
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let done = |status: u32| Some(ApiOutcome::new(status, count));
    // An argument whole: a 64-bit program's pointers may be above 4 GiB
    // (#2028).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    match name {
        "LsaNtStatusToWinError" => done(crate::win32::nt::dos_error(args[0])),
        // The names of SIDs (`lsa_lookup`, #2079).
        "LsaLookupSids" => super::lsa_lookup::lookup(ctx, memory, args, 1, count),
        "LsaLookupSids2" => super::lsa_lookup::lookup(ctx, memory, args, 2, count),
        // (system name, &object attributes, access, &handle): the local
        // policy; a handle of OTW's own (a block of the heap, as
        // Windows' is memory of the process).
        "LsaOpenPolicy" => {
            if arg(1) == 0 || arg(3) == 0 {
                return done(STATUS_INVALID_PARAMETER);
            }
            let Some(access) = granted(args[2], administrator(ctx)) else {
                let _ = memory.write_ptr_at(arg(3), 0);
                return done(STATUS_ACCESS_DENIED);
            };
            let block = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
            if block == 0 {
                return done(STATUS_NO_MEMORY);
            }
            ctx.shared.borrow_mut().ext.get_mut::<Handles>().0.insert(block, access);
            let _ = memory.write_ptr_at(arg(3), u64::from(block));
            done(STATUS_SUCCESS)
        }
        "LsaClose" => {
            let closed = ctx.shared.borrow_mut().ext.get_mut::<Handles>().0.remove(&args[0]).is_some();
            if !closed {
                return done(STATUS_INVALID_HANDLE);
            }
            ctx.shared.borrow_mut().heap.free(args[0]);
            done(STATUS_SUCCESS)
        }
        // (OTW's blocks are below 4 GiB: one above is none of them,
        // though its low half may be another, #2028.)
        "LsaFreeMemory" => {
            if let Ok(block @ 1..) = u32::try_from(crate::win32::x64::whole_arg(ctx, args, 0)) {
                ctx.shared.borrow_mut().heap.free(block);
            }
            done(STATUS_SUCCESS)
        }
        // (policy, class, &buffer): a block LsaFreeMemory frees (`policy`).
        // A handle that is none: STATUS_INVALID_HANDLE, the buffer untouched.
        "LsaQueryInformationPolicy" => {
            let Some(access) = handle_access(ctx, args[0]) else { return done(STATUS_INVALID_HANDLE) };
            let answer = match policy(ctx, args[1], access) {
                Ok(answer) => answer,
                Err((status, cleared)) => {
                    if cleared && arg(2) != 0 {
                        let _ = memory.write_ptr_at(arg(2), 0);
                    }
                    return done(status);
                }
            };
            let size = policy_bytes(&answer, 0, memory.ptr_size()).len() as u32;
            let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
            if block == 0 {
                return done(STATUS_NO_MEMORY);
            }
            let _ = memory.write_bytes(block, &policy_bytes(&answer, block, memory.ptr_size()));
            let _ = memory.write_ptr_at(arg(2), u64::from(block));
            done(STATUS_SUCCESS)
        }
        // (policy, sid, rights, count): all given or none (a name that is
        // no right: STATUS_NO_SUCH_PRIVILEGE, nothing added); a right held
        // already, or none given, is no error.
        "LsaAddAccountRights" => {
            let Some(access) = handle_access(ctx, args[0]) else { return done(STATUS_INVALID_HANDLE) };
            let Some(sid) = read_sid(memory, arg(1)) else { return done(STATUS_INVALID_PARAMETER) };
            let Some(names) = read_strings(memory, arg(2), args[3]) else { return done(STATUS_INVALID_PARAMETER) };
            if access & POLICY_CREATE_ACCOUNT == 0 {
                return done(STATUS_ACCESS_DENIED);
            }
            let Some(given) = names.iter().map(|n| canonical(n)).collect::<Option<Vec<_>>>() else {
                return done(STATUS_NO_SUCH_PRIVILEGE);
            };
            let sid = sid.to_string();
            let mut rights = rights_of(&sid);
            for right in given {
                if !rights.iter().any(|r| r == right) {
                    rights.push(right.to_string());
                }
            }
            keep(&sid, &rights);
            done(STATUS_SUCCESS)
        }
        // (policy, sid, all rights, rights, count): an account with none
        // left is removed; one that has none: STATUS_OBJECT_NAME_NOT_FOUND;
        // a right it does not hold is no error.
        "LsaRemoveAccountRights" => {
            let Some(access) = handle_access(ctx, args[0]) else { return done(STATUS_INVALID_HANDLE) };
            let Some(sid) = read_sid(memory, arg(1)) else { return done(STATUS_INVALID_PARAMETER) };
            // (An account's rights are an administrator's to change: the
            // handle of one that may make accounts.)
            if access & POLICY_CREATE_ACCOUNT == 0 {
                return done(STATUS_ACCESS_DENIED);
            }
            let sid = sid.to_string();
            let mut rights = rights_of(&sid);
            if rights.is_empty() {
                return done(STATUS_OBJECT_NAME_NOT_FOUND);
            }
            if args[2] != 0 {
                rights.clear();
            } else {
                let Some(names) = read_strings(memory, arg(3), args[4]) else { return done(STATUS_INVALID_PARAMETER) };
                let Some(taken) = names.iter().map(|n| canonical(n)).collect::<Option<Vec<_>>>() else {
                    return done(STATUS_NO_SUCH_PRIVILEGE);
                };
                rights.retain(|r| !taken.contains(&r.as_str()));
            }
            keep(&sid, &rights);
            done(STATUS_SUCCESS)
        }
        // (policy, sid, &rights, &count): an array of LSA_UNICODE_STRINGs
        // and their text in one block (LsaFreeMemory frees it); none:
        // STATUS_OBJECT_NAME_NOT_FOUND, the count 0, the array NULL (no
        // handle: both untouched).
        "LsaEnumerateAccountRights" => {
            if handle_access(ctx, args[0]).is_none() {
                return done(STATUS_INVALID_HANDLE);
            }
            let Some(sid) = read_sid(memory, arg(1)) else { return done(STATUS_INVALID_PARAMETER) };
            let rights = rights_of(&sid.to_string());
            if rights.is_empty() {
                let _ = memory.write_u32_at(arg(3), 0);
                return done(STATUS_OBJECT_NAME_NOT_FOUND);
            }
            let ptr = memory.ptr_size();
            let entry = 2 * ptr;
            let texts: Vec<Vec<u8>> = rights.iter().map(|r| r.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()).collect();
            let size = entry * rights.len() as u32 + texts.iter().map(|t| t.len() as u32).sum::<u32>();
            let block = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
            if block == 0 {
                return done(STATUS_NO_MEMORY);
            }
            let mut text_at = block + entry * rights.len() as u32;
            for (i, text) in texts.iter().enumerate() {
                let at = block + i as u32 * entry;
                let length = (text.len() - 2) as u16;
                let mut head = length.to_le_bytes().to_vec();
                head.extend_from_slice(&(length + 2).to_le_bytes());
                head.resize(ptr as usize, 0);
                let _ = memory.write_bytes(at, &head);
                let _ = memory.write_ptr(at + ptr, u64::from(text_at));
                let _ = memory.write_bytes(text_at, text);
                text_at += text.len() as u32;
            }
            let _ = memory.write_ptr_at(arg(2), u64::from(block));
            let _ = memory.write_u32_at(arg(3), rights.len() as u32);
            done(STATUS_SUCCESS)
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "lsa_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "lsa_query_tests.rs"]
mod query_tests;

#[cfg(test)]
#[path = "lsa_high_tests.rs"]
mod high_tests;
