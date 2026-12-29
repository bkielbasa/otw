//! NETAPI32's lists of this computer's shares, users and global groups
//! (#2646; Qt lists a server's shares, KDE's libraries the users and
//! groups): NetShareEnum, NetUserEnum, NetGroupEnum, NetGroupGetInfo. The
//! answers are Windows' on a machine in no domain (measured,
//! `scripts/windows-oracle/rm1866.c`, `testdata/lists2646-windows.txt`):
//!
//! - NetShareEnum with no share at all (OTW shares nothing): success, 0
//!   read of 0, a NULL buffer, whatever the room. A level there is none
//!   of is ERROR_INVALID_LEVEL, asked before the server; a server that is
//!   not there ERROR_BAD_NETPATH.
//! - NetUserEnum: the accounts by name, those the filter asks for (0: all;
//!   FILTER_NORMAL_ACCOUNT the users; the machine and trust accounts there
//!   are none of). Levels 0 to 3, 10, 11 and 20; none found: success and a
//!   NULL buffer.
//! - NetGroupEnum: the one global group "None" (513), levels 0 to 2;
//!   NERR_BufTooSmall for too little room.
//! - NetGroupGetInfo: levels 0 to 3, a name in any case;
//!   NERR_GroupNotFound (before the level is looked at) for any other, a
//!   local group's too, NERR_BadUsername for no name; the out pointer is
//!   untouched on failure, NULL for the other three.
//! - A server that is not there is RPC_S_SERVER_UNAVAILABLE to the users'
//!   and groups' functions, before anything else.
//!
//! What another computer shares is not asked for (OTW has no RPC to ask
//! by): it answers as one that is not there.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{
    give, lay_out, local, read_text, user_fields, users, Field, User, ERROR_INVALID_LEVEL, FLAGS_USER, MAX_PREFERRED_LENGTH, NERR_BAD_USERNAME,
    NERR_BUF_TOO_SMALL, NERR_GROUP_NOT_FOUND, NERR_SUCCESS, NONE_ATTRIBUTES, PRIMARY_GROUP, RPC_S_SERVER_UNAVAILABLE,
};
use crate::win32::{ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_BAD_NETPATH: u32 = 53;
const ERROR_MORE_DATA: u32 = 234;

/// FILTER_NORMAL_ACCOUNT, and every FILTER_* there is (temporary
/// duplicates, normal, interdomain, workstation and server trusts).
const FILTER_NORMAL_ACCOUNT: u32 = 2;
const FILTERS: u32 = 0x3B;
/// UF_NORMAL_ACCOUNT.
const NORMAL_ACCOUNT: u32 = 0x200;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "NetGroupGetInfo" => 4,
        "NetShareEnum" | "NetGroupEnum" => 7,
        "NetUserEnum" => 8,
        _ => return None,
    })
}

/// The fields of GROUP_INFO_`level` of the group "None"; None: no such
/// level.
fn none_group(ctx: &ApiContext, level: u32) -> Option<Vec<Field>> {
    let mut fields = vec![Field::Text("None".into())];
    if level >= 1 {
        // (OTW's own words.)
        fields.push(Field::Text("Everyone with an account on this computer.".into()));
    }
    match level {
        0 | 1 => {}
        2 => fields.push(Field::Dword(PRIMARY_GROUP)),
        3 => {
            let token = crate::win32::security::handles::effective(ctx);
            let mut sid = crate::win32::security::lsa::domain_of(&token);
            sid.sub.push(PRIMARY_GROUP);
            fields.push(Field::Psid(sid));
        }
        _ => return None,
    }
    if level >= 2 {
        fields.push(Field::Dword(NONE_ATTRIBUTES));
    }
    Some(fields)
}

/// The accounts `filter` asks for, by name.
fn filtered(mut users: Vec<User>, filter: u32) -> Vec<User> {
    debug_assert!(FLAGS_USER & NORMAL_ACCOUNT != 0);
    let filter = filter & FILTERS;
    users.retain(|user| filter == 0 || (filter & FILTER_NORMAL_ACCOUNT != 0 && user.flags & NORMAL_ACCOUNT != 0));
    users.sort_by_key(|user| user.name.to_lowercase());
    users
}

/// Where a list goes: its buffer, its two counts and where to go on.
struct Out {
    buffer: u64,
    read: u64,
    total: u64,
    resume: u64,
}

impl Out {
    /// The arguments of a list from `&buffer` on: (&buffer, room, &read,
    /// &total, &resume).
    fn of(w: &dyn Fn(usize) -> u64, first: usize) -> (Self, u32) {
        (Self { buffer: w(first), read: w(first + 2), total: w(first + 3), resume: w(first + 4) }, w(first + 1) as u32)
    }

    fn counts(&self, memory: &mut dyn GuestMemory, read: u32, total: u32) {
        let _ = memory.write_u32_at(self.read, read);
        let _ = memory.write_u32_at(self.total, total);
    }

    /// Nothing listed: a NULL buffer and no counts.
    fn nothing(&self, memory: &mut dyn GuestMemory, status: u32) -> u32 {
        let _ = memory.write_ptr_at(self.buffer, 0);
        self.counts(memory, 0, 0);
        status
    }

    /// `records`, `total` of them left to list with these.
    fn list(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, records: &[Vec<Field>], total: u32) -> u32 {
        if records.is_empty() {
            return self.nothing(memory, NERR_SUCCESS);
        }
        let status = give(ctx, memory, records, self.buffer);
        if status != NERR_SUCCESS {
            return self.nothing(memory, status);
        }
        self.counts(memory, records.len() as u32, total);
        status
    }
}

/// (server, level, &buffer, room, &read, &total, &resume): OTW shares
/// nothing.
fn shares(memory: &mut dyn GuestMemory, w: &dyn Fn(usize) -> u64) -> u32 {
    let (out, _) = Out::of(w, 2);
    let server = read_text(memory, w(0));
    let status = if !matches!(w(1) as u32, 0 | 1 | 2 | 501 | 502 | 503) {
        ERROR_INVALID_LEVEL
    } else if !local(server.as_deref()) {
        ERROR_BAD_NETPATH
    } else {
        if out.resume != 0 {
            let _ = memory.write_u32_at(out.resume, 0);
        }
        NERR_SUCCESS
    };
    out.nothing(memory, status)
}

/// (server, level, filter, &buffer, room, &read, &total, &resume). With
/// room for 0 or 1 bytes one account comes at a time, ERROR_MORE_DATA with
/// each, the last too, then none and success; from 8 on they came all at
/// once, however large. The number to go on by is how many came, 0 after
/// all at once.
fn list_users(ctx: &ApiContext, memory: &mut dyn GuestMemory, w: &dyn Fn(usize) -> u64) -> u32 {
    let (out, room) = Out::of(w, 3);
    let server = read_text(memory, w(0));
    if !local(server.as_deref()) {
        return out.nothing(memory, RPC_S_SERVER_UNAVAILABLE);
    }
    let level = w(1) as u32;
    if !matches!(level, 0..=3 | 10 | 11 | 20) {
        return out.nothing(memory, ERROR_INVALID_LEVEL);
    }
    let all = filtered(users(ctx), w(2) as u32);
    let from = if out.resume == 0 { 0 } else { (memory.read_u32_at(out.resume).unwrap_or(0) as usize).min(all.len()) };
    let left = &all[from..];
    let one = room < 8;
    let now = if one { left.len().min(1) } else { left.len() };
    let records: Vec<Vec<Field>> = left[..now].iter().filter_map(|user| user_fields(user, level)).collect();
    let status = out.list(ctx, memory, &records, left.len() as u32);
    if status != NERR_SUCCESS {
        return status;
    }
    if out.resume != 0 {
        let _ = memory.write_u32_at(out.resume, if one { (from + now) as u32 } else { 0 });
    }
    if one && now == 1 { ERROR_MORE_DATA } else { NERR_SUCCESS }
}

/// (server, level, &buffer, room, &read, &total, &resume): the resume
/// handle is as wide as a pointer.
fn list_groups(ctx: &ApiContext, memory: &mut dyn GuestMemory, w: &dyn Fn(usize) -> u64) -> u32 {
    let (out, room) = Out::of(w, 2);
    let server = read_text(memory, w(0));
    if !local(server.as_deref()) {
        return out.nothing(memory, RPC_S_SERVER_UNAVAILABLE);
    }
    let level = w(1) as u32;
    let Some(group) = (level <= 2).then(|| none_group(ctx, level)).flatten() else {
        return out.nothing(memory, ERROR_INVALID_LEVEL);
    };
    let records = [group];
    if room != MAX_PREFERRED_LENGTH && lay_out(&records, 0, memory.ptr_size()).len() as u64 > u64::from(room) {
        return out.nothing(memory, NERR_BUF_TOO_SMALL);
    }
    if out.resume != 0 {
        let _ = memory.write_ptr_at(out.resume, 0);
    }
    out.list(ctx, memory, &records, 1)
}

/// (server, group, level, &buffer).
fn group_info(ctx: &ApiContext, memory: &mut dyn GuestMemory, w: &dyn Fn(usize) -> u64) -> u32 {
    let server = read_text(memory, w(0));
    if !local(server.as_deref()) {
        return RPC_S_SERVER_UNAVAILABLE;
    }
    let Some(name) = read_text(memory, w(1)) else { return NERR_BAD_USERNAME };
    if !name.eq_ignore_ascii_case("None") {
        return NERR_GROUP_NOT_FOUND;
    }
    match none_group(ctx, w(2) as u32) {
        Some(fields) => give(ctx, memory, &[fields], w(3)),
        None => ERROR_INVALID_LEVEL,
    }
}

/// `w`: the call's arguments, whole.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, w: &dyn Fn(usize) -> u64) -> Option<u32> {
    Some(match name {
        "NetShareEnum" => shares(memory, w),
        "NetUserEnum" => list_users(ctx, memory, w),
        "NetGroupEnum" => list_groups(ctx, memory, w),
        "NetGroupGetInfo" => group_info(ctx, memory, w),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "lists_tests.rs"]
mod tests;
