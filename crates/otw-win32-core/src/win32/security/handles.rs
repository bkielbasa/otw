//! Token handles and impersonation: which token a handle stands for, and
//! which token a thread acts as.
//!
//! - `OpenProcessToken` gives a handle to the process's own token: what is
//!   changed through it (a sandboxed process lowering its integrity
//!   level) changes what the process runs as.
//! - `CreateRestrictedToken`, `DuplicateToken(Ex)` and `OpenThreadToken`
//!   give tokens of their own, kept with the other shared objects
//!   (`kobj`), so a handle duplicated into another process names the same
//!   token there.
//! - A thread may impersonate a token (`SetThreadToken`,
//!   `ImpersonateLoggedOnUser`); access checks then use that token
//!   ([`effective`]). The tokens are kept by (process, thread), so a
//!   sandbox's broker gives its suspended child's first thread one
//!   before the child runs, and the child drops it with `RevertToSelf`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::sync::atomic::{AtomicUsize, Ordering};

use super::token::Token;
use crate::win32::{kobj, ApiContext};

/// The pseudo-handles of the process's token, the thread's and the
/// thread's effective token (GetCurrentProcessToken and its kin).
pub const CURRENT_PROCESS_TOKEN: u32 = 0xFFFF_FFFC;
pub const CURRENT_THREAD_TOKEN: u32 = 0xFFFF_FFFB;
pub const CURRENT_THREAD_EFFECTIVE_TOKEN: u32 = 0xFFFF_FFFA;

/// The first thread of process `pid` (thread ids are system-wide: `tid`).
pub fn main_thread(pid: u32) -> u32 {
    crate::win32::tid::first_thread(pid)
}

/// Threads impersonating anywhere: while none do, access checks need not
/// look.
static IMPERSONATING: AtomicUsize = AtomicUsize::new(0);

/// What a token handle names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A process's own token.
    Process(u32),
    /// A token object of its own (its owner's handle to it).
    Object(u32),
}

fn pid(ctx: &ApiContext) -> u32 {
    ctx.shared.borrow().pid
}

/// What `handle` (in the calling process) names, if it is a token.
pub fn target(ctx: &ApiContext, handle: u32) -> Option<Target> {
    let me = pid(ctx);
    match handle {
        CURRENT_PROCESS_TOKEN => return Some(Target::Process(me)),
        CURRENT_THREAD_TOKEN | CURRENT_THREAD_EFFECTIVE_TOKEN => return Some(Target::Process(me)),
        _ => {}
    }
    kobj::with(|k| match k.get(me, handle) {
        Some(kobj::Object::ProcessToken { pid }) => Some(Target::Process(*pid)),
        Some(kobj::Object::Token { .. }) => Some(Target::Object(handle)),
        _ => None,
    })
}

/// The token `handle` names now.
pub fn read(ctx: &ApiContext, handle: u32) -> Option<Token> {
    if handle == CURRENT_THREAD_EFFECTIVE_TOKEN {
        return Some(effective(ctx));
    }
    if handle == CURRENT_THREAD_TOKEN {
        let me = pid(ctx);
        let thread = ctx.shared.borrow().current_thread;
        return thread_token(me, thread);
    }
    match target(ctx, handle)? {
        Target::Process(pid) => Some(process_token(ctx, pid)),
        Target::Object(handle) => {
            let me = self::pid(ctx);
            kobj::with(|k| match k.get(me, handle) {
                Some(kobj::Object::Token { token }) => Some((**token).clone()),
                _ => None,
            })
        }
    }
}

/// Change the token `handle` names (`false`: not a token, or `change`
/// refused).
pub fn modify(ctx: &ApiContext, handle: u32, change: impl FnOnce(&mut Token) -> bool) -> bool {
    let Some(target) = target(ctx, handle) else {
        return false;
    };
    let me = pid(ctx);
    match target {
        Target::Process(pid) if pid == me => {
            let mut token = ctx.shared.borrow().token.clone();
            if !change(&mut token) {
                return false;
            }
            kobj::with(|k| k.process_tokens.insert(me, token.clone()));
            ctx.shared.borrow_mut().token = token;
            true
        }
        Target::Process(pid) => {
            let mut token = process_token(ctx, pid);
            if !change(&mut token) {
                return false;
            }
            kobj::with(|k| k.process_tokens.insert(pid, token));
            true
        }
        Target::Object(handle) => kobj::with(|k| match k.get_mut(me, handle) {
            Some(kobj::Object::Token { token }) => change(token),
            _ => false,
        }),
    }
}

/// What process `pid` runs as.
pub fn process_token(ctx: &ApiContext, pid: u32) -> Token {
    if pid == self::pid(ctx) {
        return ctx.shared.borrow().token.clone();
    }
    kobj::with(|k| k.process_tokens.get(&pid).cloned())
        .or_else(|| crate::win32::procs::find(pid).map(|info| info.token))
        .unwrap_or_default()
}

/// Note what a new process runs as, for others to look at.
pub fn register_process(pid: u32, token: &Token) {
    kobj::with(|k| k.process_tokens.insert(pid, token.clone()));
}

/// A handle in the calling process to a token of its own (None: no value
/// left for it, ERROR_NO_SYSTEM_RESOURCES, #1479).
pub fn new_handle(ctx: &ApiContext, token: Token) -> Option<u32> {
    let me = pid(ctx);
    kobj::with(|k| k.create(me, kobj::Object::Token { token: Box::new(token) }))
}

/// A handle in the calling process to process `pid`'s own token (None:
/// as [`new_handle`]).
pub fn process_handle(ctx: &ApiContext, pid: u32) -> Option<u32> {
    let me = self::pid(ctx);
    kobj::with(|k| k.create(me, kobj::Object::ProcessToken { pid }))
}

/// The token thread `thread` of process `pid` impersonates, if any.
pub fn thread_token(pid: u32, thread: u32) -> Option<Token> {
    if IMPERSONATING.load(Ordering::Relaxed) == 0 {
        return None;
    }
    kobj::with(|k| k.thread_tokens.get(&(pid, thread)).cloned())
}

/// Make thread `thread` of process `pid` impersonate `token` (`None`:
/// stop, as RevertToSelf).
pub fn set_thread_token(pid: u32, thread: u32, token: Option<Token>) {
    kobj::with(|k| {
        let had = match token {
            Some(token) => k.thread_tokens.insert((pid, thread), token).is_some(),
            None => {
                let had = k.thread_tokens.remove(&(pid, thread)).is_some();
                if had {
                    IMPERSONATING.fetch_sub(1, Ordering::Relaxed);
                }
                return;
            }
        };
        if !had {
            IMPERSONATING.fetch_add(1, Ordering::Relaxed);
        }
    });
}

/// Forget the impersonation of a process that ended.
pub fn process_ended(pid: u32) {
    kobj::with(|k| {
        let before = k.thread_tokens.len();
        k.thread_tokens.retain(|&(p, _), _| p != pid);
        IMPERSONATING.fetch_sub(before - k.thread_tokens.len(), Ordering::Relaxed);
        k.process_tokens.remove(&pid);
    });
}

/// The token the calling thread acts as: the one it impersonates, else
/// the process's.
pub fn effective(ctx: &ApiContext) -> Token {
    let (me, thread) = {
        let shared = ctx.shared.borrow();
        (shared.pid, shared.current_thread)
    };
    thread_token(me, thread).unwrap_or_else(|| ctx.shared.borrow().token.clone())
}
