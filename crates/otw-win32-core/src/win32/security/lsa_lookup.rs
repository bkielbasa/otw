//! ADVAPI32's LsaLookupSids and LsaLookupSids2: the names of SIDs, with
//! the domains they are in. The MSYS2 runtime asks it for its token's
//! groups at start (`winsup/cygwin/grp.cc`, internal_getgroups) and stops
//! when the function is missing (MinGit's 64-bit `sh.exe`, #2079). What
//! it answers, as a workgroup Windows Server 2025 did (`lsa2079.c`, run
//! 51713713665, x64 and x86 alike), also names LookupAccountSidW's
//! accounts (`api.rs`).
//!
//! - The computer's accounts (its domain SID and one relative id: the
//!   user, the accounts store's, Guest, the "None" group) and BUILTIN's
//!   aliases come from the account database: their names have no
//!   terminator (MaximumLength is Length). The user looked up alone is
//!   the exception: terminated (answered from the logon session).
//! - Every other name, and every domain's name, is terminated.
//! - A relative id the computer or BUILTIN does not have: SidTypeUnknown
//!   (8) in that domain, named by the id in eight hex digits, or empty
//!   when nothing in the call mapped (STATUS_NONE_MAPPED). A SID of no
//!   domain Windows knows: SidTypeUnknown, the SID as text, DomainIndex
//!   -1. A logon session's SID (`S-1-5-5-X-Y`) is SidTypeLogonSession
//!   (11), `LogonSessionId_X_Y` in NT AUTHORITY: it maps.
//! - Each domain is listed once (by SID; the first name it is given
//!   stays: S-1-5 is "NT AUTHORITY" after a group of it, "NT Pseudo
//!   Domain" alone). Windows' order of the list is its own; OTW's is the
//!   order the names first need them.
//! - STATUS_SUCCESS, STATUS_SOME_NOT_MAPPED or STATUS_NONE_MAPPED, both
//!   blocks given in each case. No SIDs: STATUS_INVALID_PARAMETER, the
//!   names out NULL, the domains out untouched; a handle that is none:
//!   STATUS_INVALID_HANDLE, the same; a handle without
//!   POLICY_LOOKUP_NAMES: 0xC00000DC, both outs NULL.
//! - LsaLookupSids2 answers alike, in LSA_TRANSLATED_NAME entries (x86's
//!   are 16 bytes apart, as LsaLookupSids'; the SDK declares it so).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::sid::{self, Sid};
use super::token::{Token, COMPUTER};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const STATUS_SOME_NOT_MAPPED: u32 = 0x0000_0107;
const STATUS_NONE_MAPPED: u32 = 0xC000_0073;
const STATUS_INVALID_HANDLE: u32 = 0xC000_0008;
const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;
const STATUS_NO_MEMORY: u32 = 0xC000_0017;
/// What a handle without POLICY_LOOKUP_NAMES got (as measured).
const STATUS_INVALID_SERVER_STATE: u32 = 0xC000_00DC;
const POLICY_LOOKUP_NAMES: u32 = 0x800;

const SID_TYPE_USER: u32 = 1;
const SID_TYPE_GROUP: u32 = 2;
const SID_TYPE_DOMAIN: u32 = 3;
const SID_TYPE_UNKNOWN: u32 = 8;
const SID_TYPE_LOGON_SESSION: u32 = 11;
/// DOMAIN_GROUP_RID_USERS: "None" on a computer in no domain.
const NONE_RID: u32 = 513;

/// What a SID is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    /// The domain's name and SID; None: a domain Windows does not know.
    pub domain: Option<(String, Sid)>,
    pub name: String,
    /// SID_NAME_USE.
    pub kind: u32,
    /// Whether the name's text has a terminator after it (MaximumLength
    /// two more than Length).
    pub terminated: bool,
}

impl Account {
    pub fn mapped(&self) -> bool {
        self.kind != SID_TYPE_UNKNOWN
    }
}

fn builtin() -> Sid {
    Sid::new(5, &[32])
}

/// `sid`'s name and domain for a process running as `token`; `alone`:
/// the only SID asked.
pub fn account(token: &Token, sid: &Sid, alone: bool) -> Account {
    let machine = super::lsa::domain_of(token);
    let computer = || Some((COMPUTER.to_string(), machine.clone()));
    let unknown_in = |domain: Option<(String, Sid)>, rid: u32| Account { domain, name: format!("{rid:08X}"), kind: SID_TYPE_UNKNOWN, terminated: true };
    if *sid == machine {
        return Account { domain: computer(), name: String::new(), kind: SID_TYPE_DOMAIN, terminated: false };
    }
    let parent = Sid::new(sid.authority, &sid.sub[..sid.sub.len().saturating_sub(1)]);
    if *sid == token.user.sid {
        return Account { domain: Some((COMPUTER.into(), parent)), name: token.user.name.clone(), kind: SID_TYPE_USER, terminated: alone };
    }
    // The computer's accounts (the store's may be of its own machine id).
    if sid.authority == 5 && sid.sub.first() == Some(&21) {
        if let Some(user) = super::netapi::users_of(token).into_iter().find(|u| u.sid == *sid) {
            return Account { domain: Some((COMPUTER.into(), parent)), name: user.name, kind: SID_TYPE_USER, terminated: false };
        }
    }
    if parent == machine && !sid.sub.is_empty() {
        let rid = sid.rid().unwrap_or(0);
        if rid == NONE_RID {
            return Account { domain: computer(), name: "None".into(), kind: SID_TYPE_GROUP, terminated: false };
        }
        return unknown_in(computer(), rid);
    }
    // A logon session's: S-1-5-5-X-Y.
    if sid.authority == 5 && sid.sub.len() == 3 && sid.sub[0] == 5 {
        let name = format!("LogonSessionId_{}_{}", sid.sub[1], sid.sub[2]);
        return Account { domain: Some(("NT AUTHORITY".into(), Sid::new(5, &[]))), name, kind: SID_TYPE_LOGON_SESSION, terminated: true };
    }
    if let Some((domain, name, kind)) = sid::well_known(sid) {
        let domain_sid = if kind == SID_TYPE_DOMAIN { sid.clone() } else { parent };
        // BUILTIN's aliases are the account database's.
        let terminated = domain != "BUILTIN" || kind == SID_TYPE_DOMAIN;
        return Account { domain: Some((domain.into(), domain_sid)), name: name.into(), kind, terminated };
    }
    if parent == builtin() && !sid.sub.is_empty() {
        return unknown_in(Some(("BUILTIN".into(), builtin())), sid.rid().unwrap_or(0));
    }
    Account { domain: None, name: sid.to_string(), kind: SID_TYPE_UNKNOWN, terminated: true }
}

/// The names of `sids` (`account` each) with the domains they reference
/// (each once, the first name given to its SID), and the status.
pub fn translate(token: &Token, sids: &[Sid]) -> (Vec<(String, Sid)>, Vec<(Account, i32)>, u32) {
    let mut accounts: Vec<Account> = sids.iter().map(|s| account(token, s, sids.len() == 1)).collect();
    let mapped = accounts.iter().filter(|a| a.mapped()).count();
    if mapped == 0 {
        // A relative id of a domain Windows knows, when nothing mapped:
        // an empty name.
        for account in accounts.iter_mut().filter(|a| a.domain.is_some()) {
            account.name.clear();
            account.terminated = false;
        }
    }
    let mut domains: Vec<(String, Sid)> = Vec::new();
    let names = accounts
        .into_iter()
        .map(|account| {
            let index = account.domain.as_ref().map_or(-1, |(name, sid)| match domains.iter().position(|(_, s)| s == sid) {
                Some(i) => i as i32,
                None => {
                    domains.push((name.clone(), sid.clone()));
                    domains.len() as i32 - 1
                }
            });
            (account, index)
        })
        .collect();
    let status = match mapped {
        0 => STATUS_NONE_MAPPED,
        n if n < sids.len() => STATUS_SOME_NOT_MAPPED,
        _ => 0,
    };
    (domains, names, status)
}

/// An LSA_UNICODE_STRING's text: its UTF-16 bytes, Length and
/// MaximumLength.
fn text(name: &str, terminated: bool) -> (Vec<u8>, u16, u16) {
    let mut bytes: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let length = bytes.len() as u16;
    if terminated {
        bytes.extend_from_slice(&[0, 0]);
    }
    (bytes, length, if terminated { length + 2 } else { length })
}

/// A pointer of `ptr` bytes.
fn pointer(out: &mut Vec<u8>, at: u32, ptr: u32) {
    out.extend_from_slice(&u64::from(at).to_le_bytes()[..ptr as usize]);
}

/// An LSA_UNICODE_STRING (2 * `ptr` bytes) whose Buffer is at `buffer`.
fn string(out: &mut Vec<u8>, length: u16, max: u16, buffer: u32, ptr: u32) {
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&max.to_le_bytes());
    out.resize(out.len() + ptr as usize - 4, 0);
    pointer(out, buffer, ptr);
}

/// The LSA_TRANSLATED_NAME array (`4 * ptr` bytes each: Use, Name,
/// DomainIndex) laid out at `base`, then the names' text.
pub fn names_bytes(names: &[(Account, i32)], base: u32, ptr: u32) -> Vec<u8> {
    let entry = 4 * ptr;
    let mut out = Vec::new();
    let mut tail = Vec::new();
    let tail_at = base + entry * names.len() as u32;
    for (account, index) in names {
        let (bytes, length, max) = text(&account.name, account.terminated);
        out.extend_from_slice(&account.kind.to_le_bytes());
        out.resize(out.len() + ptr as usize - 4, 0);
        string(&mut out, length, max, tail_at + tail.len() as u32, ptr);
        out.extend_from_slice(&index.to_le_bytes());
        out.resize(out.len() + ptr as usize - 4, 0);
        tail.extend_from_slice(&bytes);
        // (An empty name still has a Buffer, as Windows' had: two zero
        // bytes of the block, outside MaximumLength.)
        if bytes.is_empty() {
            tail.extend_from_slice(&[0, 0]);
        }
    }
    out.extend_from_slice(&tail);
    out
}

/// The LSA_REFERENCED_DOMAIN_LIST at `base` (Entries, Domains), its
/// LSA_TRUST_INFORMATION array (Name, Sid: `3 * ptr` bytes each), the
/// names' text and the SIDs. No domains: Domains NULL.
pub fn domains_bytes(domains: &[(String, Sid)], base: u32, ptr: u32) -> Vec<u8> {
    let head = 2 * ptr;
    let entry = 3 * ptr;
    let mut out = Vec::new();
    out.extend_from_slice(&(domains.len() as u32).to_le_bytes());
    out.resize(ptr as usize, 0);
    pointer(&mut out, if domains.is_empty() { 0 } else { base + head }, ptr);
    let texts: Vec<(Vec<u8>, u16, u16)> = domains.iter().map(|(name, _)| text(name, true)).collect();
    let text_at = base + head + entry * domains.len() as u32;
    let texts_size: u32 = texts.iter().map(|t| t.0.len() as u32).sum();
    let sids_at = (text_at + texts_size).next_multiple_of(4);
    let mut sid_at = sids_at;
    let mut text_next = text_at;
    for ((_, sid), (bytes, length, max)) in domains.iter().zip(&texts) {
        string(&mut out, *length, *max, text_next, ptr);
        pointer(&mut out, sid_at, ptr);
        text_next += bytes.len() as u32;
        sid_at += sid.to_bytes().len() as u32;
    }
    for (bytes, ..) in &texts {
        out.extend_from_slice(bytes);
    }
    out.resize((sids_at - base) as usize, 0);
    for (_, sid) in domains {
        out.extend_from_slice(&sid.to_bytes());
    }
    out
}

/// A block of the process's heap holding what `bytes` lays out at its
/// address (LsaFreeMemory frees it).
fn give(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: usize, bytes: impl Fn(u32) -> Vec<u8>) -> Option<u32> {
    let block = ctx.shared.borrow_mut().heap.alloc(size.max(1) as u32).filter(|&b| b != 0)?;
    memory.write_bytes(block, &bytes(block))?;
    Some(block)
}

/// LsaLookupSids(policy, count, sids, &domains, &names) and
/// LsaLookupSids2(policy, flags, count, sids, &domains, &names): `first`
/// is the count's argument.
pub fn lookup(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], first: usize, count: usize) -> Option<ApiOutcome> {
    let done = |status: u32| Some(ApiOutcome::new(status, count));
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let (domains_out, names_out) = (arg(first + 2), arg(first + 3));
    let Some(access) = super::lsa::handle_access(ctx, args[0]) else {
        let _ = memory.write_ptr_at(names_out, 0);
        return done(STATUS_INVALID_HANDLE);
    };
    if access & POLICY_LOOKUP_NAMES == 0 {
        let _ = memory.write_ptr_at(names_out, 0);
        let _ = memory.write_ptr_at(domains_out, 0);
        return done(STATUS_INVALID_SERVER_STATE);
    }
    let n = args[first];
    if n == 0 {
        let _ = memory.write_ptr_at(names_out, 0);
        return done(STATUS_INVALID_PARAMETER);
    }
    // The array of PSIDs and each SID, whole (a 64-bit program's may be
    // above 4 GiB).
    let ptr = memory.ptr_size();
    let list = arg(first + 1);
    let mut sids = Vec::new();
    for i in 0..u64::from(n) {
        let at = memory.read_ptr_at(list.checked_add(i * u64::from(ptr))?).filter(|&a| a != 0);
        let Some(sid) = at.and_then(|at| super::lsa::read_sid(memory, at)) else { return done(STATUS_INVALID_PARAMETER) };
        sids.push(sid);
    }
    let token = super::handles::effective(ctx);
    let (domains, names, status) = translate(&token, &sids);
    let Some(names_block) = give(ctx, memory, names_bytes(&names, 0, ptr).len(), |at| names_bytes(&names, at, ptr)) else {
        return done(STATUS_NO_MEMORY);
    };
    let Some(domains_block) = give(ctx, memory, domains_bytes(&domains, 0, ptr).len(), |at| domains_bytes(&domains, at, ptr)) else {
        ctx.shared.borrow_mut().heap.free(names_block);
        return done(STATUS_NO_MEMORY);
    };
    let _ = memory.write_ptr_at(names_out, u64::from(names_block));
    let _ = memory.write_ptr_at(domains_out, u64::from(domains_block));
    done(status)
}

#[cfg(test)]
#[path = "lsa_lookup_tests.rs"]
mod tests;
