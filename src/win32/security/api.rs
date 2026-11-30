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
/// Token handles handed out (any of them is the process's token).
const TOKEN_HANDLE: u32 = 0x7E00_0000;
/// Handles to the process's linked token (TokenLinkedToken): an
/// administrator's other token, elevated if the process's is not and the
/// other way round.
const LINKED_TOKEN: u32 = 0x7E01_0000;
/// ERROR_NO_SUCH_LOGON_SESSION: a token with no linked token.
const NO_SUCH_LOGON_SESSION: u32 = 1312;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "IsUserAnAdmin" => 0,
        "FreeSid" | "GetSidSubAuthorityCount" | "GetSidIdentifierAuthority" | "GetSecurityDescriptorLength" => 1,
        "GetUserNameA" | "GetUserNameW" | "EqualSid" | "GetSidSubAuthority" | "ConvertSidToStringSidA" | "ConvertSidToStringSidW"
        | "ConvertStringSidToSidA" | "ConvertStringSidToSidW" => 2,
        "OpenProcessToken" | "CheckTokenMembership" | "GetUserNameExA" | "GetUserNameExW" | "LookupPrivilegeValueA" | "LookupPrivilegeValueW"
        | "GetSecurityDescriptorOwner" | "GetSecurityDescriptorGroup" => 3,
        "OpenThreadToken" | "CreateWellKnownSid" | "GetSecurityDescriptorDacl" | "GetSecurityDescriptorSacl" => 4,
        "GetTokenInformation" => 5,
        "SetEntriesInAclW" | "SetEntriesInAclA" => 4,
        "CreateRestrictedToken" => 9,
        "DuplicateToken" | "GetUserProfileDirectoryW" | "GetUserProfileDirectoryA" => 3,
        "DuplicateTokenEx" => 6,
        "AdjustTokenPrivileges" => 6,
        "LookupAccountSidA" | "LookupAccountSidW" | "LookupAccountNameA" | "LookupAccountNameW" => 7,
        "AllocateAndInitializeSid" => 11,
        _ => return None,
    })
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

/// The token a handle stands for: the process's, or its linked token.
fn token_of(ctx: &ApiContext, handle: u32) -> Token {
    let token = token(ctx);
    if handle & 0xFFFF_0000 == LINKED_TOKEN {
        return linked(&token).unwrap_or(token);
    }
    token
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

/// Where a program's security descriptor keeps its parts.
fn descriptor_parts<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, va: u32) -> Option<descriptor::Parts> {
    if va == 0 {
        return None;
    }
    let head = memory.read_bytes(va, 40).or_else(|| memory.read_bytes(va, 20))?;
    descriptor::parts(&head, va as u64, crate::win32::ptr_size(ctx) == 8)
}

fn read_sid<M: GuestMemory + ?Sized>(memory: &mut M, va: u32) -> Option<Sid> {
    if va == 0 {
        return None;
    }
    let head = memory.read_bytes(va, 8)?;
    let bytes = memory.read_bytes(va, Sid::length(head[1].min(15) as usize))?;
    Sid::from_bytes(&bytes)
}

fn read_text<M: GuestMemory + ?Sized>(memory: &mut M, va: u32, wide: bool) -> String {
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
fn write_text<M: GuestMemory + ?Sized>(memory: &mut M, va: u32, text: &str, wide: bool) {
    if wide {
        let units: Vec<u16> = text.encode_utf16().collect();
        unicode::write_wide(memory, va, &units, true);
    } else {
        let mut bytes = unicode::string_to_ansi(text);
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

/// What GetTokenInformation returns for an information class, laid out
/// at `base`; `None` for a class it does not answer.
pub fn token_information(token: &Token, class: u32, base: u32, ptr: u32) -> Option<Vec<u8>> {
    let dword = |value: u32| Some(value.to_le_bytes().to_vec());
    match class {
        // TokenUser: one SID_AND_ATTRIBUTES.
        1 => Some(sid_table(base, ptr, Vec::new(), &[(token.user.sid.clone(), 0)])),
        // TokenGroups: the count (padded to a pointer), the entries.
        2 => {
            let groups = token.groups();
            let mut head = (groups.len() as u32).to_le_bytes().to_vec();
            head.resize(ptr as usize, 0);
            Some(sid_table(base, ptr, head, &groups))
        }
        // TokenPrivileges: none to speak of.
        3 => dword(0),
        // TokenOwner, TokenPrimaryGroup: a pointer to a SID.
        4 | 5 => {
            let mut out = u64::from(base + ptr).to_le_bytes()[..ptr as usize].to_vec();
            out.extend_from_slice(&token.user.sid.to_bytes());
            Some(out)
        }
        // TokenType: a primary token.
        8 => dword(1),
        // TokenSessionId.
        12 => dword(1),
        18 => dword(token.elevation_type() as u32),
        20 => dword(u32::from(token.elevated)),
        // TokenVirtualizationAllowed, TokenVirtualizationEnabled.
        23 => dword(u32::from(!token.elevated && !token.is_legacy())),
        24 => dword(u32::from(token.virtualized)),
        // TokenIntegrityLevel: a TOKEN_MANDATORY_LABEL.
        25 => Some(sid_table(base, ptr, Vec::new(), &[(token.integrity(), super::token::GROUP_INTEGRITY)])),
        // TokenUIAccess; TokenMandatoryPolicy (no write up); TokenIsAppContainer.
        26 | 29 => dword(0),
        27 => dword(1),
        _ => None,
    }
}

/// IsUserAnAdmin: an administrator, elevated.
pub fn is_user_an_admin(ctx: &ApiContext) -> u32 {
    u32::from(ctx.shared.borrow().token.is_admin())
}

pub fn dispatch<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, name: &str, args: &[u32]) -> Option<ApiOutcome> {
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
            let handle = TOKEN_HANDLE | (ctx.shared.borrow_mut().alloc_handle() & 0xFFFF);
            let _ = memory.write_ptr(args[2], u64::from(handle));
            1
        }
        // OpenThreadToken(thread, access, as self, &token): the thread
        // impersonates no one (callers then take the process's token).
        "OpenThreadToken" => fail(ctx, NO_TOKEN),
        // GetTokenInformation(token, class, buffer, length, &needed).
        "GetTokenInformation" => {
            let token = token_of(ctx, args[0]);
            // TokenLinkedToken: a new handle to the other token.
            let linked_handle = if args[1] == 19 {
                if linked(&token).is_none() {
                    return Some(ApiOutcome::new(fail(ctx, NO_SUCH_LOGON_SESSION), count));
                }
                let kind = if args[0] & 0xFFFF_0000 == LINKED_TOKEN { TOKEN_HANDLE } else { LINKED_TOKEN };
                Some(kind | (ctx.shared.borrow_mut().alloc_handle() & 0xFFFF))
            } else {
                None
            };
            let found = match linked_handle {
                Some(handle) => Some(u64::from(handle).to_le_bytes()[..ptr as usize].to_vec()),
                None => token_information(&token, args[1], args[2], ptr),
            };
            let Some(bytes) = found else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            if args[4] != 0 {
                let _ = memory.write_u32(args[4], bytes.len() as u32);
            }
            if args[2] == 0 || (args[3] as usize) < bytes.len() {
                fail(ctx, INSUFFICIENT_BUFFER)
            } else {
                let _ = memory.write_bytes(args[2], &bytes);
                1
            }
        }
        // CheckTokenMembership(token or 0, sid, &is member).
        "CheckTokenMembership" => {
            let Some(sid) = read_sid(memory, args[1]) else {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            };
            let member = if args[0] == 0 { token(ctx) } else { token_of(ctx, args[0]) }.is_member(&sid);
            let _ = memory.write_u32(args[2], u32::from(member));
            1
        }
        "IsUserAnAdmin" => is_user_an_admin(ctx),
        // AdjustTokenPrivileges: granted only to an elevated process (the
        // call succeeds either way; ERROR_NOT_ALL_ASSIGNED says which).
        "AdjustTokenPrivileges" => {
            if args[5] != 0 {
                let _ = memory.write_u32(args[5], 4);
            }
            if args[4] != 0 && args[3] >= 4 {
                let _ = memory.write_u32(args[4], 0);
            }
            set_error(ctx, if token(ctx).elevated { 0 } else { NOT_ALL_ASSIGNED });
            1
        }
        // LookupPrivilegeValue(system, name, &luid): a LUID per name.
        "LookupPrivilegeValueA" | "LookupPrivilegeValueW" => {
            let text = read_text(memory, args[1], wide);
            let luid = 2 + text.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b.to_ascii_lowercase()))) % 30;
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
        "EqualSid" => u32::from(matches!((read_sid(memory, args[0]), read_sid(memory, args[1])), (Some(a), Some(b)) if a == b)),
        // Pointers into the SID itself.
        "GetSidSubAuthority" => args[0] + 8 + 4 * args[1],
        "GetSidSubAuthorityCount" => args[0] + 1,
        "GetSidIdentifierAuthority" => args[0] + 2,
        // CreateWellKnownSid(type, domain, sid, &size): the WELL_KNOWN_SID_TYPEs
        // programs use.
        "CreateWellKnownSid" => {
            let text = match args[0] {
                1 => sid::EVERYONE,
                13 => sid::INTERACTIVE,
                17 => sid::AUTHENTICATED_USERS,
                22 => sid::LOCAL_SYSTEM,
                26 => sid::ADMINISTRATORS,
                27 => sid::USERS,
                // Network service, local service.
                23 => "S-1-5-19",
                24 => "S-1-5-20",
                66 => "S-1-16-8192",
                68 => "S-1-16-12288",
                _ => return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count)),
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
        // (count, EXPLICIT_ACCESS entries, old ACL, &new ACL): the error
        // is the value. The new ACL is LocalAlloc'd, for the program to free.
        "SetEntriesInAclW" | "SetEntriesInAclA" => match set_entries_in_acl(ctx, memory, args, wide) {
            Ok(acl) => {
                let _ = memory.write_ptr(args[3], u64::from(acl));
                0
            }
            Err(code) => code,
        },
        // (token, flags, disable count, SIDs, delete count, privileges,
        // restrict count, SIDs, &new token). OTW enforces no access lists,
        // so a restricted token can do what the user can; it is a token of
        // its own all the same.
        "CreateRestrictedToken" => {
            if !is_token(args[0]) || args[8] == 0 {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            }
            // DISABLE_MAX_PRIVILEGE, SANDBOX_INERT, LUA_TOKEN, WRITE_RESTRICTED.
            if args[1] & !0xF != 0 {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            let handle = TOKEN_HANDLE | (ctx.shared.borrow_mut().alloc_handle() & 0xFFFF);
            let _ = memory.write_ptr(args[8], u64::from(handle));
            1
        }
        // DuplicateToken(token, level, &new) and DuplicateTokenEx(token,
        // access, attributes, level, type, &new): a new handle to the same
        // token (the linked one stays the linked one).
        "DuplicateToken" | "DuplicateTokenEx" => {
            let out = if name == "DuplicateToken" { args[2] } else { args[5] };
            if !is_token(args[0]) && args[0] & 0xFFFF_0000 != LINKED_TOKEN {
                return Some(ApiOutcome::new(fail(ctx, INVALID_HANDLE), count));
            }
            if out == 0 {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            let kind = if args[0] & 0xFFFF_0000 == LINKED_TOKEN { LINKED_TOKEN } else { TOKEN_HANDLE };
            let handle = kind | (ctx.shared.borrow_mut().alloc_handle() & 0xFFFF);
            let _ = memory.write_ptr(out, u64::from(handle));
            1
        }
        // GetUserProfileDirectory(token, buffer, &size in characters): the
        // token's user's profile folder (C:\Users\<name>).
        "GetUserProfileDirectoryW" | "GetUserProfileDirectoryA" => {
            if args[2] == 0 {
                return Some(ApiOutcome::new(fail(ctx, INVALID_PARAMETER), count));
            }
            let profile = super::profile::Folders::of(&token_of(ctx, args[0])).profile;
            let units: Vec<u16> = profile.encode_utf16().collect();
            let needed = if wide { units.len() } else { profile.len() } as u32 + 1;
            let room = memory.read_u32(args[2]).unwrap_or(0);
            let _ = memory.write_u32(args[2], needed);
            if args[1] == 0 || room < needed {
                return Some(ApiOutcome::new(fail(ctx, INSUFFICIENT_BUFFER), count));
            }
            let bytes: Vec<u8> = if wide {
                units.iter().chain([&0]).flat_map(|u| u.to_le_bytes()).collect()
            } else {
                profile.bytes().chain([0]).collect()
            };
            let _ = memory.write_bytes(args[1], &bytes);
            1
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}

const INVALID_HANDLE: u32 = 6;

/// A token handle: one OpenProcessToken gave, or the pseudo-handles of
/// the process's, thread's and effective tokens.
fn is_token(handle: u32) -> bool {
    handle & 0xFFFE_0000 == TOKEN_HANDLE || (0xFFFF_FFFA..=0xFFFF_FFFC).contains(&handle)
}

/// SetEntriesInAcl's work: the trustees read, the entries applied to the
/// old ACL, the result in a LocalAlloc'd block.
fn set_entries_in_acl<M: GuestMemory + ?Sized>(ctx: &ApiContext, memory: &mut M, args: &[u32], wide: bool) -> Result<u32, u32> {
    use super::acl;
    let ptr = crate::win32::ptr_size(ctx);
    // EXPLICIT_ACCESS: permissions, mode, inheritance, then the TRUSTEE
    // (multiple trustee, its operation, form, type, name).
    let (entry_size, trustee) = if ptr == 8 { (48, 16) } else { (32, 12) };
    let token = token(ctx);
    let mut entries = Vec::new();
    for index in 0..args[0].min(1024) {
        let at = args[1] + index * entry_size;
        let read = |memory: &mut M, offset: u32| memory.read_u32(at + offset).unwrap_or(0);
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

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn alice(elevated: bool) -> Token {
        Token::user("Alice", Sid::parse("S-1-5-21-7-8-9-1000").unwrap(), true, "C:\\Users\\Alice", elevated)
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
        assert!(is_token(copy) && copy != process);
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
    fn names_and_sids_are_looked_up() {
        let token = alice(false);
        assert_eq!(account_of_sid(&token, &token.user.sid), Some(("OTW".into(), "Alice".into(), 1)));
        assert_eq!(account_of_sid(&token, &Sid::parse(sid::ADMINISTRATORS).unwrap()), Some(("BUILTIN".into(), "Administrators".into(), 4)));
        assert_eq!(sid_of_name(&token, "OTW\\alice").unwrap().0, token.user.sid);
        assert_eq!(sid_of_name(&token, "Alice").unwrap().0, token.user.sid);
        assert_eq!(sid_of_name(&token, "BUILTIN\\Users").unwrap().0.to_string(), sid::USERS);
        assert!(sid_of_name(&token, "ELSEWHERE\\Alice").is_none());
    }
}
