//! CRYPT32's CertControlStore (#2132): a store resynchronised with what
//! is kept of it, committed, and an event set when it changes. Chromium's
//! certificate verifier asks for the changes of the user's and the
//! machine's ROOT, CA and MY stores this way, and a store's change is
//! what makes it drop its verified chains.
//!
//! As measured on Windows (windows-oracle `vsc2132.c`, run 51767167001
//! and round b 51767961324, Server 2025 and 2022, x86 and x64 alike;
//! replayed by `certctl_tests`):
//!
//! - A memory store: FALSE, ERROR_CALL_NOT_IMPLEMENTED for every code.
//! - A system store (of any location and provider, read-only too):
//!   CERT_STORE_CTRL_RESYNC (1), NOTIFY_CHANGE (2), COMMIT (3),
//!   AUTO_RESYNC (4) and CANCEL_NOTIFY (5) TRUE, with any flags; other
//!   codes FALSE, ERROR_CALL_NOT_IMPLEMENTED. NOTIFY_CHANGE (and RESYNC)
//!   take a pointer to an event: none (or a NULL event) is nothing to
//!   do; an event that is none FALSE, ERROR_INVALID_HANDLE. An event
//!   taken while the store had none pending leaves the last error
//!   CRYPT_E_NOT_FOUND (TRUE all the same), one taken beside another 0.
//!   The event is not set by being taken; it is set once by the store's
//!   next change made through another handle (or another process), and
//!   by the store's closing; RESYNC takes it again and reads the store
//!   anew (what the other handle added is there after it); CANCEL_NOTIFY
//!   lets it go (an event never given is TRUE too).
//! - A collection: TRUE and 0 when empty, whatever the code; else what
//!   its stores answer: TRUE if any of them did, the last error the last
//!   failure's (a memory store's ERROR_CALL_NOT_IMPLEMENTED beside a
//!   system store's TRUE), else 0. Collections in collections answer
//!   through theirs.
//!
//! What OTW keeps of a store is in the registry (`certreg`): a change is
//! a change of its key, seen by `registry::notify`. The stores OTW keeps
//! no key of (group policy's, the enterprise's) take events that only
//! their closing sets.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::registry::notify;
use crate::win32::{ApiContext, GuestMemory};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_CALL_NOT_IMPLEMENTED: u32 = 0x78;
const CRYPT_E_NOT_FOUND: u32 = 0x8009_2004;
const E_INVALIDARG: u32 = 0x8007_0057;
const RESYNC: u32 = 1;
const NOTIFY_CHANGE: u32 = 2;
const COMMIT: u32 = 3;
const AUTO_RESYNC: u32 = 4;
const CANCEL_NOTIFY: u32 = 5;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CertControlStore" => 4,
        _ => return None,
    })
}

#[derive(Debug)]
enum Kind {
    /// A system store, and the registry key it is kept in (if any).
    System(Option<String>),
    /// A collection, and the stores added to it.
    Collection(Vec<u32>),
}

#[derive(Debug, Default)]
struct Kinds(HashMap<u32, Kind>);

/// A system store was opened, kept in `key`.
pub fn opened_system(ctx: &ApiContext, store: u32, key: Option<String>) {
    ctx.shared.borrow_mut().ext.get_mut::<Kinds>().0.insert(store, Kind::System(key));
}

/// CertOpenStore opened `store` of a provider that has no system store:
/// a collection if it is CERT_STORE_PROV_COLLECTION's. The store.
pub fn opened(ctx: &ApiContext, store: u64, number: Option<u32>, name: &str) -> u64 {
    if number == Some(11) || number.is_none() && name.eq_ignore_ascii_case("collection") {
        ctx.shared.borrow_mut().ext.get_mut::<Kinds>().0.insert(store as u32, Kind::Collection(Vec::new()));
    }
    store
}

/// `sibling` was added to the collection `store`.
pub fn added(ctx: &ApiContext, store: u32, sibling: u32) {
    if let Some(Kind::Collection(stores)) = ctx.shared.borrow_mut().ext.get_mut::<Kinds>().0.get_mut(&store) {
        stores.push(sibling);
    }
}

/// `store` was closed: the events taken for it are set.
pub fn closed(ctx: &ApiContext, store: u32) {
    let pid = ctx.shared.borrow().pid;
    notify::closed(pid, notify::store_owner(store));
    ctx.shared.borrow_mut().ext.get_mut::<Kinds>().0.remove(&store);
}

/// What `store` answers `code`: Ok(the last error a success leaves) or
/// Err(the failure's).
fn control(ctx: &ApiContext, store: u32, code: u32, event: Option<u32>, depth: u32) -> Result<u32, u32> {
    let kind = {
        let shared = ctx.shared.borrow();
        match shared.ext.get::<Kinds>().0.get(&store) {
            Some(Kind::System(key)) => Some(Ok(key.clone())),
            Some(Kind::Collection(stores)) => Some(Err(stores.clone())),
            None => None,
        }
    };
    match kind {
        None if ctx.shared.borrow().nt6.stores.contains(&store) => Err(ERROR_CALL_NOT_IMPLEMENTED),
        None => Err(E_INVALIDARG),
        Some(Err(stores)) => {
            if stores.is_empty() || depth > 8 {
                return Ok(0);
            }
            let answers: Vec<Result<u32, u32>> = stores.iter().map(|&s| control(ctx, s, code, event, depth + 1)).collect();
            let failed = answers.iter().rev().find_map(|a| a.err());
            if answers.iter().any(Result::is_ok) {
                Ok(failed.unwrap_or(0))
            } else {
                Err(failed.unwrap_or(ERROR_CALL_NOT_IMPLEMENTED))
            }
        }
        Some(Ok(key)) => {
            let owner = notify::store_owner(store);
            match code {
                NOTIFY_CHANGE | RESYNC => {
                    if code == RESYNC {
                        super::certstore::resync(ctx, store);
                    }
                    match event {
                        Some(event) if event != 0 => match notify::watch_path(ctx, owner, key.as_deref(), event) {
                            Ok(true) => Ok(if depth == 0 { CRYPT_E_NOT_FOUND } else { 0 }),
                            Ok(false) => Ok(0),
                            Err(_) => Err(ERROR_INVALID_HANDLE),
                        },
                        _ => Ok(0),
                    }
                }
                CANCEL_NOTIFY => {
                    if let Some(event) = event {
                        notify::cancel(ctx, owner, event);
                    }
                    Ok(0)
                }
                COMMIT | AUTO_RESYNC => Ok(0),
                _ => Err(ERROR_CALL_NOT_IMPLEMENTED),
            }
        }
    }
}

/// CertControlStore(store, flags, code, &parameter).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    arg_count(name)?;
    let (store, code, parameter) = (a[0] as u32, a[2] as u32, a[3]);
    // (The parameter is a HANDLE's place for the codes that take an event.)
    let event = if parameter != 0 && matches!(code, RESYNC | NOTIFY_CHANGE | CANCEL_NOTIFY) {
        let bytes = memory.read_bytes_at(parameter, memory.ptr_size() as usize).unwrap_or_default();
        Some(bytes.iter().rev().fold(0u64, |v, &b| v << 8 | u64::from(b)) as u32)
    } else {
        None
    };
    Some(match control(ctx, store, code, event, 0) {
        Ok(error) => {
            super::set_error(ctx, error);
            1
        }
        Err(error) => super::fail(ctx, error),
    })
}

#[cfg(test)]
#[path = "certctl_tests.rs"]
mod tests;
