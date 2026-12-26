//! AUTHZ.dll's access checks, the ones the MSYS2 (Cygwin) runtime makes
//! to learn a user's rights on a file (#2210; its `authz_ctx`): a
//! resource manager, a client context from a token or from a SID,
//! AuthzAccessCheck, and freeing them. As Windows answered `authz2210.c`
//! (Server 2025 and 2022, x64 and x86 alike; testdata/authz2210-windows.txt):
//!
//! - AuthzInitializeResourceManager: AUTHZ_RM_FLAG_NO_AUDIT, with or
//!   without a name, gives a manager; auditing (no flag) needs
//!   SeAuditPrivilege (ERROR_PRIVILEGE_NOT_HELD), another flag or a NULL
//!   out ERROR_INVALID_PARAMETER.
//! - A context from a token holds the token's user and groups as they
//!   are (deny-only ones deny only); from a SID, an account of the
//!   computer's holds Everyone, Authenticated Users, the domain's None
//!   (enabled only), its local groups (Administrators for an
//!   administrator, Users) and no INTERACTIVE; another well-known SID only
//!   itself; an account SID nobody has ERROR_NONE_MAPPED.
//! - AuthzAccessCheck maps no generic rights: one asked for is
//!   ERROR_GENERIC_NOT_MAPPED, one in an entry grants nothing. The owner
//!   holds READ_CONTROL and WRITE_DAC whatever its entries deny, unless an
//!   OWNER RIGHTS entry is there (it then grants the owner instead). A
//!   NULL DACL grants STANDARD_RIGHTS_ALL | SPECIFIC_RIGHTS_ALL. Asked for
//!   rights, the reply is them all or nothing (ERROR_ACCESS_DENIED in its
//!   Error, the call still TRUE); MAXIMUM_ALLOWED, all the entries grant
//!   (none: denied). Nothing asked for is denied. A descriptor without an
//!   owner, or no descriptor, ERROR_INVALID_PARAMETER.
//!
//! What OTW does not do: object type lists (one result), SACLs and
//! mandatory labels, restricting SIDs and AppContainers, auditing. A
//! context handle that is none of these is refused with
//! ERROR_INVALID_PARAMETER (a 32-bit process's answer; a 64-bit one got
//! an access violation), a NULL request or reply too (both got one).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::acl;
use super::super::token::{GROUP_ENABLED, GROUP_INTEGRITY, GROUP_USE_FOR_DENY_ONLY};
use super::*;

const AUTHZ_RM_FLAG_NO_AUDIT: u32 = 0x1;
/// AUTHZ_RM_FLAG_INITIALIZE_UNDER_IMPERSONATION and
/// AUTHZ_RM_FLAG_NO_CENTRAL_ACCESS_POLICIES: the other flags there are.
const AUTHZ_RM_FLAGS: u32 = 0x7;
const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
const GENERIC_RIGHTS: u32 = 0xF000_0000;
const OWNER_IMPLICIT: u32 = 0x0006_0000;
const AUTHZ_SKIP_TOKEN_GROUPS: u32 = 0x2;
/// STANDARD_RIGHTS_ALL | SPECIFIC_RIGHTS_ALL: what a NULL DACL grants.
const ALL_RIGHTS: u32 = 0x001F_FFFF;
const TOKEN_QUERY: u32 = 0x8;
const ACCESS_ALLOWED: u8 = 0;
const ACCESS_DENIED_ACE: u8 = 1;
const INHERIT_ONLY: u8 = 0x08;
const OWNER_RIGHTS: &str = "S-1-3-4";
/// The account domain's None group (DOMAIN_GROUP_RID_USERS).
const NONE_RID: u32 = 513;
const INVALID_HANDLE: u32 = 6;
const PRIVILEGE_NOT_HELD: u32 = 1314;
const GENERIC_NOT_MAPPED: u32 = 1360;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "AuthzFreeContext" | "AuthzFreeResourceManager" => 1,
        "AuthzInitializeResourceManager" => 6,
        // The LUID by value takes two stack dwords (one x64 argument:
        // `x64::split_args`).
        "AuthzInitializeContextFromToken" | "AuthzInitializeContextFromSid" => 8,
        "AuthzAccessCheck" => 9,
        _ => return None,
    })
}

/// What a client context holds: its user and groups with their
/// SE_GROUP_* attributes (the user's 0, or deny-only).
#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    pub user: Sid,
    pub user_deny_only: bool,
    pub groups: Vec<(Sid, u32)>,
}

impl Context {
    /// A context of `token`: its user and groups as they are.
    pub fn of_token(token: &Token) -> Self {
        let groups = token.groups().into_iter().filter(|(_, attributes)| attributes & GROUP_INTEGRITY == 0).collect();
        Self { user: token.user.sid.clone(), user_deny_only: token.user_deny_only(), groups }
    }

    /// A context of `sid` as the computer `token` runs on knows it; Err
    /// ERROR_NONE_MAPPED for an account SID it has no account of.
    pub fn of_sid(token: &Token, sid: &Sid) -> Result<Self, u32> {
        let alone = Self { user: sid.clone(), user_deny_only: false, groups: Vec::new() };
        if !(sid.authority == 5 && sid.sub.first() == Some(&21)) {
            return Ok(alone);
        }
        let user = super::super::netapi::users_of(token).into_iter().find(|u| u.sid == *sid).ok_or(NONE_MAPPED)?;
        let on = super::super::token::GROUP_MANDATORY | super::super::token::GROUP_ENABLED_BY_DEFAULT | GROUP_ENABLED;
        let parse = |text: &str| Sid::parse(text).expect("well-known SIDs parse");
        let mut none = Sid::new(5, &sid.sub[..sid.sub.len() - 1]);
        none.sub.push(NONE_RID);
        let mut groups = vec![(parse(sid::EVERYONE), on), (parse(sid::AUTHENTICATED_USERS), on), (none, GROUP_ENABLED)];
        // USER_PRIV_ADMIN.
        if user.privilege == 2 {
            groups.push((parse(sid::ADMINISTRATORS), on));
        }
        groups.push((parse(sid::USERS), on));
        Ok(Self { groups, ..alone })
    }

    /// Whether an allowing entry for `sid` grants to this context.
    fn grants(&self, sid: &Sid) -> bool {
        (*sid == self.user && !self.user_deny_only) || self.groups.iter().any(|(g, a)| g == sid && a & GROUP_ENABLED != 0)
    }

    /// Whether a denying entry for `sid` denies this context.
    fn denies(&self, sid: &Sid) -> bool {
        *sid == self.user || self.groups.iter().any(|(g, a)| g == sid && a & (GROUP_ENABLED | GROUP_USE_FOR_DENY_ONLY) != 0)
    }
}

/// AuthzAccessCheck's answer for `context` asking for `desired` of an
/// object owned by `owner` with `dacl` (None: a NULL DACL or none): (the
/// rights granted, the reply's Error).
pub fn check(context: &Context, owner: &Sid, dacl: Option<&[u8]>, desired: u32) -> (u32, u32) {
    let maximum = desired & MAXIMUM_ALLOWED != 0;
    let wanted = desired & !MAXIMUM_ALLOWED;
    let available = match dacl {
        None => ALL_RIGHTS,
        Some(dacl) => {
            let aces = acl::parse(dacl).unwrap_or_default();
            let owner_rights = Sid::parse(OWNER_RIGHTS).expect("a well-known SID");
            let owns = context.grants(owner);
            let applies = |ace: &acl::Ace| ace.flags & INHERIT_ONLY == 0;
            let overridden = aces.iter().any(|ace| applies(ace) && ace.sid.as_ref() == Some(&owner_rights));
            let mut granted = if owns && !overridden { OWNER_IMPLICIT } else { 0 };
            let mut denied = 0;
            for ace in aces.iter().filter(|ace| applies(ace)) {
                let Some(sid) = &ace.sid else { continue };
                let as_owner = owns && *sid == owner_rights;
                // (Generic rights are not mapped: they grant nothing.)
                let mask = ace.mask & !(GENERIC_RIGHTS | MAXIMUM_ALLOWED);
                match ace.kind {
                    ACCESS_DENIED_ACE if as_owner || context.denies(sid) => denied |= mask & !granted,
                    ACCESS_ALLOWED if as_owner || context.grants(sid) => granted |= mask & !denied,
                    _ => {}
                }
            }
            granted
        }
    };
    if maximum {
        if available == 0 || wanted & !available != 0 {
            return (0, ACCESS_DENIED);
        }
        return (available, 0);
    }
    if wanted == 0 || wanted & !available != 0 {
        return (0, ACCESS_DENIED);
    }
    (wanted, 0)
}

/// A process's Authz handles: resource managers and client contexts.
#[derive(Clone, Debug)]
enum Kept {
    Manager,
    Client(Context),
}

/// Every process's handles, by (process, handle). A handle is a block of
/// the process's heap, as Windows' are.
static HANDLES: std::sync::Mutex<std::collections::BTreeMap<(u32, u32), Kept>> = std::sync::Mutex::new(std::collections::BTreeMap::new());

fn handles() -> std::sync::MutexGuard<'static, std::collections::BTreeMap<(u32, u32), Kept>> {
    HANDLES.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

/// What `handle` (whole) of the calling process is.
fn kept(ctx: &ApiContext, handle: u64) -> Option<Kept> {
    let handle = u32::try_from(handle).ok().filter(|&h| h != 0)?;
    handles().get(&(pid(ctx), handle)).cloned()
}

/// A new handle standing for `what`, written at `out` (whole).
fn keep(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, what: Kept) -> bool {
    let block = alloc(ctx, 16);
    if block == 0 {
        return false;
    }
    handles().insert((pid(ctx), block), what);
    let _ = memory.write_ptr_at(out, u64::from(block));
    true
}

fn release(ctx: &ApiContext, handle: u64, manager: bool) -> bool {
    let Ok(handle) = u32::try_from(handle) else { return false };
    let key = (pid(ctx), handle);
    let mut all = handles();
    match all.get(&key) {
        Some(Kept::Manager) if manager => {}
        Some(Kept::Client(_)) if !manager => {}
        _ => return false,
    }
    all.remove(&key);
    drop(all);
    ctx.shared.borrow_mut().heap.free(handle);
    true
}

/// Whether the token handle `handle` may be read (TOKEN_QUERY), as far as
/// OTW keeps what a handle was opened for.
fn may_query(ctx: &ApiContext, handle: u32) -> bool {
    let me = pid(ctx);
    crate::win32::kobj::with(|k| k.access(me, handle)).map_or(true, |(_, access)| access & TOKEN_QUERY != 0)
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    // The pointers whole: a 64-bit program's may be above 4 GiB.
    let whole: Vec<u64> = (0..args.len()).map(|i| crate::win32::x64::whole_arg(ctx, args, i)).collect();
    let w = |i: usize| whole.get(i).copied().unwrap_or(0);
    let ptr = crate::win32::ptr_size(ctx) as u64;
    let value = match name {
        // (flags, access check callback, dynamic groups callback, free
        // callback, name, &manager)
        "AuthzInitializeResourceManager" => {
            if args[0] & !AUTHZ_RM_FLAGS != 0 || w(5) == 0 {
                fail(ctx, INVALID_PARAMETER)
            } else if args[0] & AUTHZ_RM_FLAG_NO_AUDIT == 0 {
                fail(ctx, PRIVILEGE_NOT_HELD)
            } else if keep(ctx, memory, w(5), Kept::Manager) {
                1
            } else {
                fail(ctx, 8)
            }
        }
        // (flags, token, manager, &expiration, LUID (two dwords),
        // dynamic groups argument, &context)
        "AuthzInitializeContextFromToken" => {
            if w(7) == 0 || w(1) == 0 || !matches!(kept(ctx, w(2)), Some(Kept::Manager)) {
                fail(ctx, INVALID_PARAMETER)
            } else {
                let _ = memory.write_ptr_at(w(7), 0);
                match token_of(ctx, args[1]) {
                    None => fail(ctx, INVALID_HANDLE),
                    Some(_) if !may_query(ctx, args[1]) => fail(ctx, ACCESS_DENIED),
                    Some(token) => {
                        if keep(ctx, memory, w(7), Kept::Client(Context::of_token(&token))) {
                            1
                        } else {
                            fail(ctx, 8)
                        }
                    }
                }
            }
        }
        // (flags, SID, manager, &expiration, LUID (two dwords), dynamic
        // groups argument, &context)
        "AuthzInitializeContextFromSid" => {
            if w(7) == 0 {
                fail(ctx, INVALID_PARAMETER)
            } else {
                let _ = memory.write_ptr_at(w(7), 0);
                // (A SID's revision is 1: anything else is no SID.)
                let valid = w(1) != 0 && memory.read_bytes_at(w(1), 1).is_some_and(|b| b[0] == 1);
                let sid = if valid { read_sid(memory, w(1)) } else { None };
                match (sid, kept(ctx, w(2))) {
                    (Some(sid), Some(Kept::Manager)) => match Context::of_sid(&token(ctx), &sid) {
                        Ok(mut context) => {
                            // AUTHZ_SKIP_TOKEN_GROUPS: the SID alone.
                            if args[0] & AUTHZ_SKIP_TOKEN_GROUPS != 0 {
                                context.groups.clear();
                            }
                            if keep(ctx, memory, w(7), Kept::Client(context)) {
                                1
                            } else {
                                fail(ctx, 8)
                            }
                        }
                        Err(code) => fail(ctx, code),
                    },
                    _ => fail(ctx, INVALID_PARAMETER),
                }
            }
        }
        // (flags, context, &request, audit event, descriptor, more
        // descriptors, their count, &reply, &results handle)
        "AuthzAccessCheck" => 'check: {
            if w(1) == 0 {
                break 'check fail(ctx, INVALID_PARAMETER);
            }
            // (Another handle: what a 32-bit process got, ERROR_INVALID_PARAMETER;
            // a 64-bit one raised an access violation.)
            let Some(Kept::Client(context)) = kept(ctx, w(1)) else {
                break 'check fail(ctx, INVALID_PARAMETER);
            };
            if w(2) == 0 || w(7) == 0 {
                break 'check fail(ctx, INVALID_PARAMETER);
            }
            let desired = memory.read_u32_at(w(2)).unwrap_or(0);
            let Some(parts) = descriptor_parts(ctx, memory, w(4)) else {
                break 'check fail(ctx, INVALID_PARAMETER);
            };
            let Some(owner) = read_sid(memory, parts.owner) else {
                break 'check fail(ctx, INVALID_PARAMETER);
            };
            // (After the descriptor: one without an owner is the error.)
            if desired & GENERIC_RIGHTS != 0 {
                break 'check fail(ctx, GENERIC_NOT_MAPPED);
            }
            let dacl = (parts.control & descriptor::SE_DACL_PRESENT != 0 && parts.dacl != 0).then(|| acl_bytes(memory, parts.dacl));
            let (granted, error) = check(&context, &owner, dacl.as_deref(), desired);
            // AUTHZ_ACCESS_REPLY: ResultListLength, then the pointers to
            // the granted rights, the SACL's results and the errors.
            if memory.read_u32_at(w(7)).unwrap_or(0) > 0 {
                let mask_at = memory.read_ptr_at(w(7) + ptr).unwrap_or(0);
                let error_at = memory.read_ptr_at(w(7) + 3 * ptr).unwrap_or(0);
                if mask_at != 0 {
                    let _ = memory.write_u32_at(mask_at, granted);
                }
                if error_at != 0 {
                    let _ = memory.write_u32_at(error_at, error);
                }
            }
            set_error(ctx, 0);
            1
        }
        "AuthzFreeContext" | "AuthzFreeResourceManager" => {
            if release(ctx, w(0), name == "AuthzFreeResourceManager") {
                1
            } else {
                fail(ctx, INVALID_PARAMETER)
            }
        }
        _ => return None,
    };
    Some(ApiOutcome::new(value, count))
}
