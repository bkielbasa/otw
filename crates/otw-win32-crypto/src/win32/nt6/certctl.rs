//! CRYPT32's CertControlStore (#2132, #2220): a store resynchronised with
//! what is kept of it, committed, and an event set when it changes; and
//! how long a store lives (CertDuplicateStore, a collection's stores).
//! Chromium's certificate verifier gathers the system registry stores of
//! five locations for ROOT, CA, TrustedPeople and Disallowed in
//! collections, closes each once it is added, and asks the collections
//! for their changes: a store's change is what makes it drop its verified
//! chains.
//!
//! As measured on Windows (windows-oracle `vsc2132.c`, run 51767167001
//! and round b 51767961324; `cert2220.c`, runs 51837844597 and
//! 51838333016; Server 2025 and 2022, x86 and x64 alike; replayed by
//! `certctl_tests` and `certctl_2220_tests`):
//!
//! - A memory store, and a store made from a file, a file name, a
//!   serialized store or a PKCS #7: FALSE, ERROR_CALL_NOT_IMPLEMENTED for
//!   every code (a file name's opened with
//!   CERT_FILE_STORE_COMMIT_ENABLE_FLAG commits, TRUE; OTW opens none of
//!   those four).
//! - A store kept in the registry (a system store of any location and
//!   provider, read-only too; a system registry store; a physical store
//!   `NAME\.Default`; CERT_STORE_PROV_REG's, kept in a key of the
//!   program's): CERT_STORE_CTRL_RESYNC (1), NOTIFY_CHANGE (2), COMMIT
//!   (3), AUTO_RESYNC (4) and CANCEL_NOTIFY (5) TRUE, with any flags;
//!   other codes FALSE, ERROR_CALL_NOT_IMPLEMENTED. NOTIFY_CHANGE (and
//!   RESYNC) take a pointer to an event: none (or a NULL event) is
//!   nothing to do; an event that is none FALSE, ERROR_INVALID_HANDLE.
//! - The store watches its key from its first event, RESYNC or
//!   AUTO_RESYNC until the key's next change: the call that starts the
//!   watch leaves the last error CRYPT_E_NOT_FOUND (TRUE all the same), a
//!   call while it watches 0 (also after its events were cancelled); a
//!   store that resynchronises itself watches on.
//! - The event is not set by being taken. The key's next change sets
//!   every event taken, once: a certificate or CRL added or deleted
//!   through another handle or by another process, a key made or deleted
//!   or a value set anywhere under the store's key (not a value set to
//!   what it was, nor a key elsewhere), the store deleted. (Whether a
//!   change made through the watching handle sets it differs from run to
//!   run.) RESYNC reads the store anew: what the other handle added is
//!   there after it, not before, unless the store was asked to
//!   AUTO_RESYNC, which reads it anew by itself. CANCEL_NOTIFY lets an
//!   event go (one never given is TRUE too).
//! - A collection: TRUE and 0 when empty, whatever the code; else what
//!   its stores answer: TRUE if any of them did, the last error the last
//!   failure's (a memory store's ERROR_CALL_NOT_IMPLEMENTED beside a
//!   system store's TRUE), else CRYPT_E_NOT_FOUND if one of them started
//!   to watch, else 0. Collections in collections answer through theirs.
//! - A collection keeps its stores open: one closed by the program once
//!   it was added still answers, is watched and is read anew through the
//!   collection. CertDuplicateStore gives the same handle, and the store
//!   lives until each is closed.
//! - A store is freed when the last that holds it lets it go: the
//!   program's close, a collection's close or
//!   CertRemoveStoreFromCollection. That sets at once every event taken
//!   for it and not cancelled, also one a change set before; a close that
//!   leaves the store held sets none (`cert2282.c`, runs 52476962468 and
//!   52480192793, replayed by `certctl_2282_tests`).
//!
//! What OTW keeps of a store is in the registry (`certreg`): a change is
//! a change of its key, seen by `registry::notify`. The stores OTW keeps
//! no key of (group policy's, the enterprise's) take events that only
//! their freeing sets.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::registry::{self, notify};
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
    /// A store kept in the registry: its key (if any), and the registry's
    /// generation it was last read anew by itself at (AUTO_RESYNC).
    System(Option<String>, Option<u64>),
    /// A collection, and the stores added to it.
    Collection(Vec<u32>),
}

#[derive(Debug, Default)]
struct Kinds {
    stores: HashMap<u32, Kind>,
    /// How many more hold a store open than the program's first handle:
    /// its duplicates and the collections it is in.
    held: HashMap<u32, u32>,
    /// Stores that read themselves anew (none: a read looks no further).
    auto: usize,
}

/// A store kept in the registry was opened, kept in `key`.
pub fn opened_system(ctx: &ApiContext, store: u32, key: Option<String>) {
    ctx.shared.borrow_mut().ext.get_mut::<Kinds>().stores.insert(store, Kind::System(key, None));
}

/// CertOpenStore opened `store` of a provider that has no system store:
/// a collection if it is CERT_STORE_PROV_COLLECTION's. The store.
pub fn opened(ctx: &ApiContext, store: u64, number: Option<u32>, name: &str) -> u64 {
    if number == Some(11) || number.is_none() && name.eq_ignore_ascii_case("collection") {
        ctx.shared.borrow_mut().ext.get_mut::<Kinds>().stores.insert(store as u32, Kind::Collection(Vec::new()));
    }
    store
}

/// One more holds `store` open.
fn hold(ctx: &ApiContext, store: u32) {
    *ctx.shared.borrow_mut().ext.get_mut::<Kinds>().held.entry(store).or_default() += 1;
}

/// CertDuplicateStore: the same store, open once more.
pub fn duplicated(ctx: &ApiContext, store: u32) {
    if ctx.shared.borrow().nt6.stores.contains(&store) {
        hold(ctx, store);
    }
}

/// `sibling` was added to the collection `store`, which keeps it open.
pub fn added(ctx: &ApiContext, store: u32, sibling: u32) {
    let recorded = match ctx.shared.borrow_mut().ext.get_mut::<Kinds>().stores.get_mut(&store) {
        Some(Kind::Collection(stores)) => {
            stores.push(sibling);
            true
        }
        _ => false,
    };
    if recorded {
        hold(ctx, sibling);
    }
}

/// `sibling` was taken out of the collection `store`.
pub fn removed(ctx: &ApiContext, store: u32, sibling: u32) {
    let recorded = match ctx.shared.borrow_mut().ext.get_mut::<Kinds>().stores.get_mut(&store) {
        Some(Kind::Collection(stores)) => stores.iter().position(|&s| s == sibling).map(|at| stores.remove(at)).is_some(),
        _ => false,
    };
    if recorded {
        release(ctx, sibling);
    }
}

/// One fewer holds `store` open; the last frees it, which sets the events
/// taken for it, whoever it was: the program's close, a collection's, or
/// CertRemoveStoreFromCollection.
fn release(ctx: &ApiContext, store: u32) {
    {
        let mut shared = ctx.shared.borrow_mut();
        let kinds = shared.ext.get_mut::<Kinds>();
        match kinds.held.get_mut(&store) {
            Some(held) if *held > 0 => {
                *held -= 1;
                return;
            }
            _ => {}
        }
        kinds.held.remove(&store);
    }
    let kind = ctx.shared.borrow_mut().ext.get_mut::<Kinds>().stores.remove(&store);
    ctx.shared.borrow_mut().nt6.stores.remove(&store);
    super::certstore::close(ctx, store);
    let pid = ctx.shared.borrow().pid;
    notify::closed(pid, notify::store_owner(store));
    match kind {
        Some(Kind::System(_, Some(_))) => ctx.shared.borrow_mut().ext.get_mut::<Kinds>().auto -= 1,
        // (The stores it alone kept open are freed with it.)
        Some(Kind::Collection(stores)) => {
            for sibling in stores {
                release(ctx, sibling);
            }
        }
        _ => {}
    }
}

/// CertCloseStore of `store`.
pub fn closed(ctx: &ApiContext, store: u32) {
    release(ctx, store);
}

/// The stores kept in the registry that `store` reads: itself, or a
/// collection's (and theirs).
fn leaves(ctx: &ApiContext, store: u32, depth: u32, out: &mut Vec<u32>) {
    let stores = match ctx.shared.borrow().ext.get::<Kinds>().stores.get(&store) {
        Some(Kind::System(..)) => None,
        Some(Kind::Collection(stores)) if depth <= 8 => Some(stores.clone()),
        _ => return,
    };
    match stores {
        None => out.push(store),
        Some(stores) => {
            for sibling in stores {
                leaves(ctx, sibling, depth + 1, out);
            }
        }
    }
}

/// `store` is about to be read from its start: the stores of it that
/// were asked to AUTO_RESYNC hold what their keys hold now.
pub fn before_read(ctx: &ApiContext, store: u32) {
    if ctx.shared.borrow().ext.get::<Kinds>().auto == 0 {
        return;
    }
    let mut stores = Vec::new();
    leaves(ctx, store, 0, &mut stores);
    let now = registry::generation();
    for store in stores {
        let stale = match ctx.shared.borrow_mut().ext.get_mut::<Kinds>().stores.get_mut(&store) {
            Some(Kind::System(_, Some(read))) if *read != now => {
                *read = now;
                true
            }
            _ => false,
        };
        if stale {
            super::certstore::resync(ctx, store);
        }
    }
}

/// What `store` answers `code`: Ok(the last error a success leaves) or
/// Err(the failure's).
fn control(ctx: &ApiContext, store: u32, code: u32, event: Option<u32>, depth: u32) -> Result<u32, u32> {
    let kind = {
        let shared = ctx.shared.borrow();
        match shared.ext.get::<Kinds>().stores.get(&store) {
            Some(Kind::System(key, auto)) => Some(Ok((key.clone(), auto.is_some()))),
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
                Ok(failed.unwrap_or_else(|| answers.iter().filter_map(|a| a.ok()).find(|&error| error != 0).unwrap_or(0)))
            } else {
                Err(failed.unwrap_or(ERROR_CALL_NOT_IMPLEMENTED))
            }
        }
        Some(Ok((key, auto))) => {
            let owner = notify::store_owner(store);
            // The store's key watched from now, with `event` if any:
            // CRYPT_E_NOT_FOUND when it was not (a store that reads
            // itself anew is).
            let watch = |event: Option<u32>| match notify::watch_path(ctx, owner, key.as_deref(), event) {
                Ok(started) => Ok(if started && !auto { CRYPT_E_NOT_FOUND } else { 0 }),
                Err(_) => Err(ERROR_INVALID_HANDLE),
            };
            match code {
                NOTIFY_CHANGE => match event {
                    Some(event) if event != 0 => watch(Some(event)),
                    _ => Ok(0),
                },
                RESYNC => {
                    super::certstore::resync(ctx, store);
                    watch(event.filter(|&event| event != 0))
                }
                AUTO_RESYNC => {
                    if !auto {
                        let mut shared = ctx.shared.borrow_mut();
                        let kinds = shared.ext.get_mut::<Kinds>();
                        kinds.auto += 1;
                        if let Some(Kind::System(_, read)) = kinds.stores.get_mut(&store) {
                            *read = Some(registry::generation());
                        }
                    }
                    watch(None)
                }
                CANCEL_NOTIFY => {
                    if let Some(event) = event {
                        notify::cancel(ctx, owner, event);
                    }
                    Ok(0)
                }
                COMMIT => Ok(0),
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

#[cfg(test)]
#[path = "certctl_2220_tests.rs"]
mod tests_2220;

#[cfg(test)]
#[path = "certctl_2282_tests.rs"]
mod tests_2282;
