//! NETAPI32's calls on this computer's accounts and groups that the
//! MSYS2 (Cygwin) runtime makes for the current user (#1988; MinGit's
//! `msys-2.0.dll` takes a function its autoloader cannot find as fatal):
//! NetUserGetInfo, NetLocalGroupGetInfo, NetUserGetLocalGroups,
//! NetUserGetGroups, the lists of shares, users and groups ([`lists`]),
//! the NetApiBuffer* calls, and the domain calls a computer in a workgroup
//! answers with an error (DsGetDcName, NetGetDCName, NetGetAnyDCName,
//! DsEnumerateDomainTrusts). As measured
//! (`scripts/windows-oracle/netapi1988.c`, Server 2025, a workgroup
//! machine, 32- and 64-bit alike):
//!
//! - an answer is one block (NetApiBufferFree frees it): the structures,
//!   then their strings and SIDs; every string field is a string (empty
//!   ones too) but the password's, which is NULL;
//! - the server may be NULL, empty, the computer's name (with or without
//!   `\\`), `\\localhost` or `\\127.0.0.1`; another is
//!   RPC_S_SERVER_UNAVAILABLE;
//! - a user is found in any case and named as the computer spells it;
//!   none NERR_UserNotFound (before the level is looked at), a NULL name
//!   NERR_BadUsername, a level there is none of ERROR_INVALID_LEVEL; the
//!   out pointer is then NULL;
//! - a local group not found NERR_GroupNotFound, a user's name
//!   ERROR_NO_SUCH_ALIAS, the out pointer untouched.
//!
//! The accounts are OTW's: the token's user, the accounts store's, and
//! the disabled Guest (relative id 501). The comments are OTW's own words.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::sid::Sid;
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

mod lists;

const NERR_SUCCESS: u32 = 0;
const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INVALID_LEVEL: u32 = 124;
const ERROR_NO_SUCH_DOMAIN: u32 = 1355;
const ERROR_NO_SUCH_ALIAS: u32 = 1376;
const RPC_S_SERVER_UNAVAILABLE: u32 = 1722;
const NERR_BUF_TOO_SMALL: u32 = 2123;
const NERR_BAD_USERNAME: u32 = 2202;
const NERR_GROUP_NOT_FOUND: u32 = 2220;
const NERR_USER_NOT_FOUND: u32 = 2221;
const NERR_DC_NOT_FOUND: u32 = 2453;
const MAX_PREFERRED_LENGTH: u32 = u32::MAX;

/// USER_PRIV_GUEST, USER_PRIV_USER, USER_PRIV_ADMIN.
const PRIV_GUEST: u32 = 0;
const PRIV_USER: u32 = 1;
const PRIV_ADMIN: u32 = 2;
/// UF_SCRIPT | UF_NORMAL_ACCOUNT: a user's flags, as measured.
const FLAGS_USER: u32 = 0x201;
/// Guest's: UF_SCRIPT | UF_ACCOUNTDISABLE | UF_PASSWD_NOTREQD |
/// UF_PASSWD_CANT_CHANGE | UF_NORMAL_ACCOUNT | UF_DONT_EXPIRE_PASSWD.
const FLAGS_GUEST: u32 = 0x10263;
/// DOMAIN_GROUP_RID_USERS ("None" on a workstation): every user's
/// primary group.
const PRIMARY_GROUP: u32 = 513;
const GUEST_RID: u32 = 501;
/// SE_GROUP_MANDATORY | SE_GROUP_ENABLED_BY_DEFAULT | SE_GROUP_ENABLED:
/// NetUserGetGroups' "None", as measured.
const NONE_ATTRIBUTES: u32 = 7;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NetApiBufferFree" => 1,
        "NetApiBufferAllocate" | "NetApiBufferSize" => 2,
        "NetApiBufferReallocate" | "NetGetDCName" | "NetGetAnyDCName" => 3,
        "NetUserGetInfo" | "NetLocalGroupGetInfo" | "DsEnumerateDomainTrustsW" | "DsEnumerateDomainTrustsA" => 4,
        "DsGetDcNameW" | "DsGetDcNameA" => 6,
        "NetUserGetGroups" => 7,
        "NetUserGetLocalGroups" => 8,
        _ => return lists::arg_count(name),
    })
}

/// An account of this computer as NETAPI32 describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct User {
    pub name: String,
    pub sid: Sid,
    pub privilege: u32,
    pub flags: u32,
    pub comment: String,
}

impl User {
    fn rid(&self) -> u32 {
        self.sid.sub.last().copied().unwrap_or(0)
    }
}

/// A local group: its name, its words, whether `user` is in it.
struct Group {
    name: &'static str,
    comment: &'static str,
    member: fn(&User) -> bool,
}

const GROUPS: &[Group] = &[
    Group { name: "Administrators", comment: "Members may change everything on this computer.", member: |u| u.privilege == PRIV_ADMIN },
    Group { name: "Users", comment: "Members may run programs but not change the computer's own settings.", member: |u| u.privilege == PRIV_USER },
    Group { name: "Guests", comment: "Members have the use of this computer as guests.", member: |u| u.privilege == PRIV_GUEST },
];

/// The local groups `user` is a member of, by SID.
pub(super) fn local_group_sids(user: &User) -> impl Iterator<Item = Sid> + '_ {
    GROUPS.iter().filter(|g| (g.member)(user)).filter_map(|g| super::sid::well_known_named(g.name).map(|known| known.0))
}

/// The computer's accounts: the token's user (when theirs is one of the
/// computer's SIDs), the accounts store's, then Guest.
pub fn users(ctx: &ApiContext) -> Vec<User> {
    users_of(&super::handles::effective(ctx))
}

/// [`users`] as `token`'s user sees them.
pub(super) fn users_of(token: &super::token::Token) -> Vec<User> {
    let domain = super::lsa::domain_of(token);
    let in_domain = |sid: &Sid| sid.authority == 5 && sid.sub.len() == 5 && sid.sub[..4] == domain.sub[..];
    let mut users = Vec::new();
    if in_domain(&token.user.sid) {
        let privilege = if token.user.admin { PRIV_ADMIN } else { PRIV_USER };
        users.push(User { name: token.user.name.clone(), sid: token.user.sid.clone(), privilege, flags: FLAGS_USER, comment: String::new() });
    }
    let accounts = super::store::load();
    for account in accounts.list() {
        let sid = accounts.sid(account);
        if users.iter().any(|u: &User| u.sid == sid || u.name.eq_ignore_ascii_case(&account.name)) {
            continue;
        }
        let privilege = if account.is_admin() { PRIV_ADMIN } else { PRIV_USER };
        users.push(User { name: account.name.clone(), sid, privilege, flags: FLAGS_USER, comment: String::new() });
    }
    if !users.iter().any(|u| u.rid() == GUEST_RID || u.name.eq_ignore_ascii_case("Guest")) {
        let mut sid = domain.clone();
        sid.sub.push(GUEST_RID);
        let comment = "The account for a guest's use of this computer.".to_string();
        users.push(User { name: "Guest".into(), sid, privilege: PRIV_GUEST, flags: FLAGS_GUEST, comment });
    }
    users
}

/// A field of a structure NETAPI32 answers with.
enum Field {
    /// A string (in the block's tail).
    Text(String),
    /// A NULL pointer.
    Null,
    Dword(u32),
    /// A PSID (the SID in the block's tail).
    Psid(Sid),
    /// A logon hours pointer: 21 bytes, every hour allowed.
    Hours,
}

/// Where each of a record's fields lies for `ptr`-byte pointers (at its
/// natural alignment), and the record's size (a multiple of a pointer's).
fn offsets(fields: &[Field], ptr: u32) -> (Vec<usize>, usize) {
    let ptr = ptr as usize;
    let mut at = 0usize;
    let mut offsets = Vec::new();
    for field in fields {
        let size = if matches!(field, Field::Dword(_)) { 4 } else { ptr };
        at = at.next_multiple_of(size);
        offsets.push(at);
        at += size;
    }
    (offsets, at.next_multiple_of(ptr))
}

/// `records` laid out in one block at `base` for `ptr`-byte pointers:
/// each record's fields at their natural alignment (the record's size a
/// multiple of a pointer's), the records one after the other, then each
/// string (with its terminator), SID and logon hours in turn.
fn lay_out(records: &[Vec<Field>], base: u32, ptr: u32) -> Vec<u8> {
    let offsets = |fields: &[Field]| offsets(fields, ptr);
    let ptr = ptr as usize;
    let head: usize = records.iter().map(|r| offsets(r).1).sum();
    let mut out = vec![0u8; head];
    let mut start = 0;
    for record in records {
        let (at, size) = offsets(record);
        for (field, at) in record.iter().zip(at) {
            let at = start + at;
            let pointer = match field {
                Field::Dword(value) => {
                    out[at..at + 4].copy_from_slice(&value.to_le_bytes());
                    continue;
                }
                Field::Null => continue,
                Field::Text(text) => {
                    out.resize(out.len().next_multiple_of(2), 0);
                    let place = out.len();
                    out.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
                    place
                }
                Field::Psid(sid) => {
                    out.resize(out.len().next_multiple_of(4), 0);
                    let place = out.len();
                    out.extend_from_slice(&sid.to_bytes());
                    place
                }
                Field::Hours => {
                    let place = out.len();
                    out.extend_from_slice(&[0xFF; 21]);
                    place
                }
            };
            let address = u64::from(base) + pointer as u64;
            out[at..at + ptr].copy_from_slice(&address.to_le_bytes()[..ptr]);
        }
        start += size;
    }
    out
}

/// The fields of USER_INFO_`level` for `user`; None: no such level.
fn user_fields(user: &User, level: u32) -> Option<Vec<Field>> {
    use Field::*;
    let text = |t: &str| Text(t.to_string());
    let name = || text(&user.name);
    // USER_INFO_2's fields, which 3 and 4 begin with.
    let two = || {
        vec![
            name(), Null, Dword(0), Dword(user.privilege), text(""), text(&user.comment), Dword(user.flags), text(""),
            Dword(0), text(""), text(""), text(""), text(""), Dword(0), Dword(0), Dword(u32::MAX), Dword(u32::MAX),
            Dword(168), Hours, Dword(0), Dword(0), text("\\\\*"), Dword(0), Dword(0),
        ]
    };
    Some(match level {
        0 => vec![name()],
        1 => two().into_iter().take(8).collect(),
        2 => two(),
        3 => {
            let mut fields = two();
            fields.extend([Dword(user.rid()), Dword(PRIMARY_GROUP), text(""), text(""), Dword(0)]);
            fields
        }
        4 => {
            let mut fields = two();
            fields.extend([Psid(user.sid.clone()), Dword(PRIMARY_GROUP), text(""), text(""), Dword(0)]);
            fields
        }
        10 => vec![name(), text(&user.comment), text(""), text("")],
        11 => vec![
            name(), text(&user.comment), text(""), text(""), Dword(user.privilege), Dword(0), Dword(0), text(""), text(""),
            Dword(0), Dword(0), Dword(0), Dword(0), text("\\\\*"), Dword(0), text(""), Dword(u32::MAX), Dword(168), Hours,
            Dword(0),
        ],
        20 => vec![name(), text(""), text(&user.comment), Dword(user.flags), Dword(user.rid())],
        23 => vec![name(), text(""), text(&user.comment), Dword(user.flags), Psid(user.sid.clone())],
        24 => vec![Dword(0), Dword(0), text(""), text(""), Psid(user.sid.clone())],
        _ => return None,
    })
}

fn group_fields(group: &Group, level: u32) -> Option<Vec<Field>> {
    Some(match level {
        0 => vec![Field::Text(group.name.into())],
        1 => vec![Field::Text(group.name.into()), Field::Text(group.comment.into())],
        1002 => vec![Field::Text(group.comment.into())],
        _ => return None,
    })
}

/// A NUL-terminated UTF-16 string at `at`; None for a NULL pointer.
fn read_text(memory: &mut dyn GuestMemory, at: u64) -> Option<String> {
    if at == 0 {
        return None;
    }
    let mut units = Vec::new();
    while units.len() < 1024 {
        let unit = memory.read_u16_at(at + 2 * units.len() as u64).unwrap_or(0);
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    Some(String::from_utf16_lossy(&units))
}

/// Whether `server` names this computer.
fn local(server: Option<&str>) -> bool {
    let Some(server) = server else { return true };
    let name = server.trim_start_matches('\\');
    name.is_empty() || name.eq_ignore_ascii_case(super::token::COMPUTER) || name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1"
}

/// `records` in a new block, its address at `out`: the status.
fn give(ctx: &ApiContext, memory: &mut dyn GuestMemory, records: &[Vec<Field>], out: u64) -> u32 {
    let ptr = memory.ptr_size();
    let size = lay_out(records, 0, ptr).len() as u32;
    let Some(block) = ctx.shared.borrow_mut().heap.alloc(size) else { return ERROR_NOT_ENOUGH_MEMORY };
    let _ = memory.write_bytes_at(u64::from(block), &lay_out(records, block, ptr));
    let _ = memory.write_ptr_at(out, u64::from(block));
    NERR_SUCCESS
}

fn find_user(ctx: &ApiContext, name: &str) -> Option<User> {
    users(ctx).into_iter().find(|u| u.name.eq_ignore_ascii_case(name))
}

/// NetUserGetLocalGroups and NetUserGetGroups (whose `flags` is None):
/// (server, user, level, [flags,] &buffer, preferred length, &read,
/// &total).
fn user_groups(ctx: &ApiContext, memory: &mut dyn GuestMemory, w: &dyn Fn(usize) -> u64, local_groups: bool) -> u32 {
    let shift = usize::from(local_groups);
    let (out, preferred, read, total) = (w(3 + shift), w(4 + shift) as u32, w(5 + shift), w(6 + shift));
    let answer = |memory: &mut dyn GuestMemory, count: u32| {
        let _ = memory.write_u32_at(read, count);
        let _ = memory.write_u32_at(total, count);
    };
    let fail = |memory: &mut dyn GuestMemory, status: u32| {
        let _ = memory.write_ptr_at(out, 0);
        answer(memory, 0);
        status
    };
    let server = read_text(memory, w(0));
    if !local(server.as_deref()) {
        return fail(memory, RPC_S_SERVER_UNAVAILABLE);
    }
    let Some(name) = read_text(memory, w(1)) else { return fail(memory, NERR_BAD_USERNAME) };
    let Some(user) = find_user(ctx, &name) else { return fail(memory, NERR_USER_NOT_FOUND) };
    let level = w(2) as u32;
    let records: Vec<Vec<Field>> = match (local_groups, level) {
        (true, 0) => GROUPS.iter().filter(|g| (g.member)(&user)).map(|g| vec![Field::Text(g.name.into())]).collect(),
        (false, 0) => vec![vec![Field::Text("None".into())]],
        (false, 1) => vec![vec![Field::Text("None".into()), Field::Dword(NONE_ATTRIBUTES)]],
        _ => return fail(memory, ERROR_INVALID_LEVEL),
    };
    if preferred != MAX_PREFERRED_LENGTH && lay_out(&records, 0, memory.ptr_size()).len() as u64 > u64::from(preferred) {
        return fail(memory, NERR_BUF_TOO_SMALL);
    }
    let status = give(ctx, memory, &records, out);
    if status == NERR_SUCCESS {
        answer(memory, records.len() as u32);
    }
    status
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // The pointers whole: a 64-bit program's may be above 4 GiB.
    let whole: Vec<u64> = (0..args.len()).map(|i| crate::win32::x64::whole_arg(ctx, args, i)).collect();
    let w = |i: usize| whole.get(i).copied().unwrap_or(0);
    // One of OTW's buffers, all below 4 GiB.
    let own = |i: usize| u32::try_from(w(i)).ok();
    let status = match name {
        // (size, &buffer): a block of its own, 0 bytes too.
        "NetApiBufferAllocate" => match ctx.shared.borrow_mut().heap.alloc(args[0]) {
            Some(block) => {
                let _ = memory.write_ptr_at(w(1), u64::from(block));
                NERR_SUCCESS
            }
            None => ERROR_NOT_ENOUGH_MEMORY,
        },
        // A NULL buffer is no error. (OTW's buffers are below 4 GiB: one
        // above is none of them, though its low half may be one, #2028.)
        "NetApiBufferFree" => {
            if let Some(block @ 1..) = own(0) {
                ctx.shared.borrow_mut().heap.free(block);
            }
            NERR_SUCCESS
        }
        // (buffer, &size): the size it was asked for; no buffer
        // ERROR_INVALID_PARAMETER, the size untouched.
        "NetApiBufferSize" => match own(0).and_then(|block| ctx.shared.borrow().heap.size_of(block)) {
            Some(size) => {
                let _ = memory.write_u32_at(w(1), size);
                NERR_SUCCESS
            }
            None => ERROR_INVALID_PARAMETER,
        },
        // (buffer, new size, &new buffer).
        "NetApiBufferReallocate" => {
            let heap = ctx.shared.borrow().heap.same();
            // (A buffer above 4 GiB is none of OTW's: refused, OTW's
            // choice, where Windows' heap would be corrupted, rather than
            // moving the block at its low half.)
            let (Some(old), size) = (own(0), args[1]) else {
                return Some(ApiOutcome::new(ERROR_INVALID_PARAMETER, count));
            };
            if old != 0 && heap.resize_in_place(old, size) {
                let _ = memory.write_ptr_at(w(2), u64::from(old));
                NERR_SUCCESS
            } else if let Some(block) = heap.alloc(size) {
                if let Some(had) = (old != 0).then(|| heap.size_of(old)).flatten() {
                    let bytes = memory.read_bytes(old, had.min(size) as usize).unwrap_or_default();
                    let _ = memory.write_bytes(block, &bytes);
                    heap.free(old);
                }
                let _ = memory.write_ptr_at(w(2), u64::from(block));
                NERR_SUCCESS
            } else {
                ERROR_NOT_ENOUGH_MEMORY
            }
        }
        // (server, user, level, &buffer).
        "NetUserGetInfo" => {
            let out = w(3);
            if out == 0 {
                // (Windows raises an access violation.)
                return Some(ApiOutcome::new(ERROR_INVALID_PARAMETER, count));
            }
            let server = read_text(memory, w(0));
            let user = read_text(memory, w(1));
            let fields = if !local(server.as_deref()) {
                Err(RPC_S_SERVER_UNAVAILABLE)
            } else {
                match user.map(|name| find_user(ctx, &name)) {
                    None => Err(NERR_BAD_USERNAME),
                    Some(None) => Err(NERR_USER_NOT_FOUND),
                    Some(Some(user)) => user_fields(&user, args[2]).ok_or(ERROR_INVALID_LEVEL),
                }
            };
            match fields {
                Ok(fields) => give(ctx, memory, &[fields], out),
                Err(status) => {
                    let _ = memory.write_ptr_at(out, 0);
                    status
                }
            }
        }
        // (server, group, level, &buffer): a failure leaves the buffer.
        "NetLocalGroupGetInfo" => {
            let server = read_text(memory, w(0));
            let name = read_text(memory, w(1)).unwrap_or_default();
            if !local(server.as_deref()) {
                RPC_S_SERVER_UNAVAILABLE
            } else if let Some(group) = GROUPS.iter().find(|g| g.name.eq_ignore_ascii_case(&name)) {
                match group_fields(group, args[2]) {
                    Some(fields) => give(ctx, memory, &[fields], w(3)),
                    None => ERROR_INVALID_LEVEL,
                }
            } else if find_user(ctx, &name).is_some() {
                ERROR_NO_SUCH_ALIAS
            } else {
                NERR_GROUP_NOT_FOUND
            }
        }
        "NetUserGetLocalGroups" => user_groups(ctx, memory, &w, true),
        "NetUserGetGroups" => user_groups(ctx, memory, &w, false),
        // A computer in a workgroup has no domain controller: the out
        // pointer NULL.
        "DsGetDcNameW" | "DsGetDcNameA" | "NetGetDCName" | "NetGetAnyDCName" => {
            let out = if name.starts_with("Ds") { w(5) } else { w(2) };
            let _ = memory.write_ptr_at(out, 0);
            match name {
                "NetGetDCName" => NERR_DC_NOT_FOUND,
                "NetGetAnyDCName" => RPC_S_SERVER_UNAVAILABLE,
                _ => ERROR_NO_SUCH_DOMAIN,
            }
        }
        // (server, flags, &domains, &count): no trusts to ask for.
        "DsEnumerateDomainTrustsW" | "DsEnumerateDomainTrustsA" => {
            let _ = memory.write_ptr_at(w(2), 0);
            let _ = memory.write_u32_at(w(3), 0);
            RPC_S_SERVER_UNAVAILABLE
        }
        _ => lists::call(ctx, memory, name, &w)?,
    };
    Some(ApiOutcome::new(status, count))
}

#[cfg(test)]
#[path = "netapi_tests.rs"]
mod tests;
