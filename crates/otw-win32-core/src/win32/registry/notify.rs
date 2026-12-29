//! RegNotifyChangeKeyValue (#2132): a key's changes set an event.
//! Chromium watches `Tcpip\Parameters`, `Tcpip6\Parameters`,
//! `Dnscache\Parameters` and the DNS client's policy key for its DNS
//! configuration ("DNS registry watch failed to start" when it cannot);
//! CRYPT32's CertControlStore watches a system store's key the same way
//! (`watch_path`).
//!
//! What Windows does (windows-oracle `vsc2132.c`, run 51767167001 and
//! round b 51767961324, Server 2025 and 2022, x86 and x64 alike; replayed
//! by `notify_tests` from testdata/vsc2132-windows.txt and
//! vsc2132b-windows.txt):
//!
//! - A request is answered once: the first change after it sets its
//!   event, later ones nothing until the next request. The first request
//!   on a key handle fixes what the handle watches (its filter and
//!   subtree); later requests on that handle watch the same whatever they
//!   ask, and each pending request's event is set by the same change.
//! - REG_NOTIFY_CHANGE_NAME: a subkey made or deleted (with the subtree,
//!   at any depth), not a value. REG_NOTIFY_CHANGE_LAST_SET: a value set
//!   to something else or deleted (the same data again is no change),
//!   with the subtree also a subkey's, not a subkey made or deleted.
//!   REG_NOTIFY_CHANGE_SECURITY and _ATTRIBUTES: the key's security set.
//!   A filter of 0 is taken and nothing sets it. The key deleted, or its
//!   handle closed, sets the events of the requests pending on it.
//! - A filter bit beyond those four and REG_NOTIFY_THREAD_AGNOSTIC is
//!   ERROR_INVALID_PARAMETER, an asynchronous request without an event
//!   too; an event that is none (a mutex, a made-up handle) or a key that
//!   is none ERROR_INVALID_HANDLE. A predefined key (HKEY_CURRENT_USER)
//!   can be watched.
//!
//! The events are the program's: shared with the system (`kobj`) when
//! asked for, so that a change any process makes sets them, at once when
//! the system's objects can be had, else at the next call of any process
//! (`drain`). A synchronous request (no event) is answered at once, as
//! before: OTW does not block the caller until a change. A handle opened
//! without KEY_NOTIFY can be watched (OTW does not keep a key handle's
//! access; Windows: ERROR_ACCESS_DENIED).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicUsize, Ordering};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::{with, Key};
use crate::win32::ApiContext;

pub const REG_NOTIFY_CHANGE_NAME: u32 = 1;
pub const REG_NOTIFY_CHANGE_ATTRIBUTES: u32 = 2;
pub const REG_NOTIFY_CHANGE_LAST_SET: u32 = 4;
pub const REG_NOTIFY_CHANGE_SECURITY: u32 = 8;
const REG_NOTIFY_THREAD_AGNOSTIC: u32 = 0x1000_0000;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// A key watched for a process: a key handle's, or a certificate store's
/// (`owner`, see `store_owner`).
#[derive(Debug)]
struct Watch {
    /// The registry (its file) the key is in.
    file: PathBuf,
    pid: u32,
    owner: u64,
    path: Vec<String>,
    subtree: bool,
    filter: u32,
    /// The events of the requests pending: set by the next change.
    events: Vec<u32>,
    /// What the key held when they were made: its subkeys' names, its
    /// values (and below it, with the subtree).
    names: u64,
    values: u64,
    /// The key was there then (a key not there yet is not gone).
    existed: bool,
    /// A certificate store's: the key is watched until its next change
    /// whether an event is pending or not (#2220).
    watching: bool,
    /// A certificate store's: every event taken and not cancelled, also
    /// one a change has set since. Freeing the store sets each (#2282).
    taken: Vec<u32>,
}

impl Watch {
    /// The next change answers it.
    fn pending(&self) -> bool {
        self.watching || !self.events.is_empty()
    }
}

static WATCHES: Mutex<Vec<Watch>> = Mutex::new(Vec::new());
/// How many watches have requests pending (none: a change looks no further).
static ARMED: AtomicUsize = AtomicUsize::new(0);
/// Events to set that could not be while the system's objects were locked.
static DUE: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
/// How many events are due and not set yet: in `DUE`, or taken from it by
/// a `drain` that has yet to set them.
static UNSET: AtomicUsize = AtomicUsize::new(0);
/// Held by a `drain` from taking the events due until they are set: a
/// call that finds events due waits for the one setting them (#2195).
static DRAINING: Mutex<()> = Mutex::new(());

fn watches() -> std::sync::MutexGuard<'static, Vec<Watch>> {
    WATCHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The owner a certificate store's watch has: apart from every key handle.
pub fn store_owner(store: u32) -> u64 {
    1 << 32 | u64::from(store)
}

/// FNV-1a, over what a key holds.
#[derive(Clone, Copy)]
struct Hash(u64);

impl Hash {
    fn new() -> Self {
        Hash(0xcbf2_9ce4_8422_2325)
    }

    fn bytes(mut self, bytes: &[u8]) -> Self {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        }
        // (A separator, so that "ab" + "c" is not "a" + "bc".)
        self.0 = (self.0 ^ 0xFF).wrapping_mul(0x100_0000_01b3);
        self
    }
}

/// Its subkeys' names (lower case, sorted), every level's with the subtree.
fn names(key: &Key, subtree: bool) -> u64 {
    fn walk(key: &Key, prefix: &str, subtree: bool, out: &mut Vec<String>) {
        for child in &key.subkeys {
            let name = format!("{prefix}{}", child.name.to_lowercase());
            if subtree {
                walk(child, &format!("{name}\\"), true, out);
            }
            out.push(name);
        }
    }
    let mut all = Vec::new();
    walk(key, "", subtree, &mut all);
    all.sort();
    all.iter().fold(Hash::new(), |h, n| h.bytes(n.as_bytes())).0
}

/// Its values (name in lower case, type, data, by name), and with the
/// subtree each subkey's under its path.
fn values(key: &Key, subtree: bool) -> u64 {
    fn walk(key: &Key, prefix: &str, subtree: bool, out: &mut Vec<(String, u32, Vec<u8>)>) {
        for value in &key.values {
            out.push((format!("{prefix}{}", value.name.to_lowercase()), value.kind, value.data.clone()));
        }
        if subtree {
            for child in &key.subkeys {
                walk(child, &format!("{prefix}{}\\", child.name.to_lowercase()), true, out);
            }
        }
    }
    let mut all = Vec::new();
    walk(key, "", subtree, &mut all);
    all.sort();
    all.iter().fold(Hash::new(), |h, (n, kind, data)| h.bytes(n.as_bytes()).bytes(&kind.to_le_bytes()).bytes(data)).0
}

fn same_path(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.eq_ignore_ascii_case(y))
}

fn under(path: &[String], top: &[String]) -> bool {
    path.len() >= top.len() && same_path(&path[..top.len()], top)
}

/// Take `event` (of the calling process) as a request on `owner`'s watch
/// of `path` in `file` (none: a watch no change answers), made with
/// `subtree` and `filter` if it is the first. Whether no request was
/// pending there, and whether the event was not. A certificate store's
/// (`store`) is watched from now with an event or none.
fn arm(file: &Path, root: &Key, pid: u32, owner: u64, path: Vec<String>, subtree: bool, filter: u32, event: Option<u32>, store: bool) -> (bool, bool) {
    let mut all = watches();
    let index = match all.iter().position(|w| w.pid == pid && w.owner == owner && w.file.as_path() == file) {
        Some(index) => index,
        None => {
            all.push(Watch { file: file.to_path_buf(), pid, owner, path, subtree, filter, events: Vec::new(), names: 0, values: 0, existed: false, watching: false, taken: Vec::new() });
            all.len() - 1
        }
    };
    let watch = &mut all[index];
    let idle = !watch.pending();
    watch.watching |= store;
    let Some(event) = event else {
        if idle && !store {
            return (idle, false);
        }
        return (rearm(watch, root, idle), false);
    };
    rearm(watch, root, idle);
    if store && !watch.taken.contains(&event) {
        watch.taken.push(event);
    }
    if watch.events.contains(&event) {
        return (idle, false);
    }
    watch.events.push(event);
    (idle, true)
}

/// `watch`, if it was `idle`, holds what its key holds now. `idle`.
fn rearm(watch: &mut Watch, root: &Key, idle: bool) -> bool {
    if idle {
        // (What changes from now on.)
        let key = root.find(&watch.path);
        watch.names = key.map_or(0, |k| names(k, watch.subtree));
        watch.values = key.map_or(0, |k| values(k, watch.subtree));
        watch.existed = key.is_some();
        ARMED.fetch_add(1, Ordering::Relaxed);
    }
    idle
}

fn due() -> std::sync::MutexGuard<'static, Vec<(u32, u32)>> {
    DUE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn turn() -> std::sync::MutexGuard<'static, ()> {
    DRAINING.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `due`, taken from `DUE` by the holder of the turn: set, and no more
/// unset.
fn set_due(due: &[(u32, u32)]) {
    crate::win32::kobj::with(|k| {
        for &(pid, event) in due {
            k.set_event(pid, event, true);
        }
    });
    UNSET.fetch_sub(due.len(), Ordering::SeqCst);
    crate::win32::kobj::notify();
}

/// The threads in `drain` waiting for the turn.
#[cfg(test)]
static WAITING: Mutex<Vec<::std::thread::ThreadId>> = Mutex::new(Vec::new());

#[cfg(test)]
pub(super) fn waits_its_turn(thread: ::std::thread::ThreadId) -> bool {
    WAITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&thread)
}

/// A test's drain by hand: the turn taken (`take_turn`), `pid`'s `event`
/// taken out of `DUE`, then set and the turn given back (`set_taken`).
#[cfg(test)]
pub(super) fn take_turn() -> std::sync::MutexGuard<'static, ()> {
    turn()
}

#[cfg(test)]
pub(super) fn take(_turn: &std::sync::MutexGuard<'static, ()>, pid: u32, event: u32) -> bool {
    let mut due = due();
    let before = due.len();
    due.retain(|&e| e != (pid, event));
    due.len() < before
}

#[cfg(test)]
pub(super) fn set_taken(turn: std::sync::MutexGuard<'static, ()>, pid: u32, event: u32) {
    set_due(&[(pid, event)]);
    drop(turn);
}

/// Set `events` of process `pid`, now if the system's objects can be had.
pub(super) fn signal(events: Vec<(u32, u32)>) {
    if events.is_empty() {
        return;
    }
    let set = crate::win32::kobj::try_with(|k| {
        for &(pid, event) in &events {
            k.set_event(pid, event, true);
        }
    });
    if set.is_none() {
        let mut due = due();
        UNSET.fetch_add(events.len(), Ordering::SeqCst);
        due.extend(events);
    }
    crate::win32::kobj::notify();
}

/// The events of changes made while the system's objects were locked: set
/// now (a call of any process, as it starts: it holds no lock of the
/// system's objects, so it waits for another thread's to end and the
/// change is seen by the next call, not by some later one). Events another
/// thread's drain took and has not set yet are waited for: that drain
/// waits for the system's objects too, and a call that went on meanwhile
/// read the event before the change set it (#2195: a change made while
/// another test's thread held the system's objects set the program's
/// event after its next wait looked, and after its reset).
pub fn drain() {
    if UNSET.load(Ordering::SeqCst) == 0 {
        return;
    }
    #[cfg(test)]
    WAITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(::std::thread::current().id());
    let _turn = turn();
    #[cfg(test)]
    WAITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|&t| t != ::std::thread::current().id());
    let due = std::mem::take(&mut *due());
    if !due.is_empty() {
        set_due(&due);
    }
}

/// The requests of `watch` answered: their events, the watch idle.
fn fire(watch: &mut Watch, out: &mut Vec<(u32, u32)>) {
    if !watch.pending() {
        return;
    }
    out.extend(watch.events.drain(..).map(|e| (watch.pid, e)));
    watch.watching = false;
    ARMED.fetch_sub(1, Ordering::Relaxed);
}

/// The tree of `file` (`root`) changed at `path` (a key, or one of its
/// values; a key deleted: its path): the requests it answers are.
pub(super) fn changed(file: &Path, root: &Key, path: &[String]) {
    if ARMED.load(Ordering::Relaxed) == 0 {
        return;
    }
    let mut out = Vec::new();
    for watch in watches().iter_mut().filter(|w| w.pending() && w.file.as_path() == file && !w.path.is_empty()) {
        // A change at the key, below it, or of a key above it.
        if !under(path, &watch.path) && !under(&watch.path, path) {
            continue;
        }
        let Some(key) = root.find(&watch.path) else {
            // The key is gone.
            if watch.existed {
                fire(watch, &mut out);
            }
            continue;
        };
        if !watch.existed {
            // (Made since: what it holds is what changed.)
            watch.existed = true;
            fire(watch, &mut out);
            continue;
        }
        let named = watch.filter & REG_NOTIFY_CHANGE_NAME != 0 && names(key, watch.subtree) != watch.names;
        let set = watch.filter & REG_NOTIFY_CHANGE_LAST_SET != 0 && values(key, watch.subtree) != watch.values;
        if named || set {
            fire(watch, &mut out);
        }
    }
    signal(out);
}

/// RegNotifyChangeKeyValue(key, subtree, filter, event, asynchronous).
pub(super) fn request(ctx: &ApiContext, args: &[u32]) -> u32 {
    let (key, subtree, filter, event, asynchronous) = (args[0], args[1] != 0, args[2], args[3], args[4] != 0);
    if filter & !(REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_ATTRIBUTES | REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_SECURITY | REG_NOTIFY_THREAD_AGNOSTIC) != 0 {
        return ERROR_INVALID_PARAMETER;
    }
    // (Before the key is looked at, also one that is none: `key2209.c`.)
    if asynchronous && event == 0 {
        return ERROR_INVALID_PARAMETER;
    }
    let Some(path) = with(|r| r.path(key)) else {
        return ERROR_INVALID_HANDLE;
    };
    // A deleted key's handle is watched no more (#2209).
    if super::is_deleted(key) {
        return super::deleted::KEY_DELETED;
    }
    if !asynchronous {
        return 0;
    }
    if !matches!(crate::win32::sync::object_kind(ctx, event), Some(crate::win32::sync::ObjectKind::Event)) {
        return ERROR_INVALID_HANDLE;
    }
    // (Set from any process's change: the system's.)
    crate::win32::sync::share(ctx, event);
    let pid = ctx.shared.borrow().pid;
    let filter = filter & !REG_NOTIFY_THREAD_AGNOSTIC;
    with(|r| arm(&r.file, &r.root, pid, u64::from(key), path, subtree, filter, Some(event), false));
    0
}

/// A certificate store's key `path` (`HKEY_CURRENT_USER\...` or
/// `HKEY_LOCAL_MACHINE\...`, and below; none: a store with no key)
/// watched from now until its next change, which sets `event` if one is
/// given (and the store's freeing, `closed`): whether the store was not
/// watched, or ERROR_INVALID_HANDLE for an event that is none.
pub fn watch_path(ctx: &ApiContext, owner: u64, path: Option<&str>, event: Option<u32>) -> Result<bool, u32> {
    if let Some(event) = event {
        if !matches!(crate::win32::sync::object_kind(ctx, event), Some(crate::win32::sync::ObjectKind::Event)) {
            return Err(ERROR_INVALID_HANDLE);
        }
        crate::win32::sync::share(ctx, event);
    }
    let pid = ctx.shared.borrow().pid;
    let path = path.map(super::canonical).unwrap_or_default();
    Ok(with(|r| arm(&r.file, &r.root, pid, owner, path, true, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, event, true)).0)
}

/// `event`'s request on `owner` taken back, unanswered (a store's key
/// stays watched).
pub fn cancel(ctx: &ApiContext, owner: u64, event: u32) {
    let pid = ctx.shared.borrow().pid;
    for watch in watches().iter_mut().filter(|w| w.pid == pid && w.owner == owner) {
        let pending = watch.pending();
        watch.events.retain(|&e| e != event);
        watch.taken.retain(|&e| e != event);
        if pending && !watch.pending() {
            ARMED.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// `owner`'s key handle closed or store freed: its pending requests
/// answered (a store's: every event it has, set before or not), its watch
/// gone.
pub fn closed(pid: u32, owner: u64) {
    let mut out = Vec::new();
    {
        let mut all = watches();
        for watch in all.iter_mut().filter(|w| w.pid == pid && w.owner == owner) {
            fire(watch, &mut out);
            out.extend(watch.taken.iter().map(|&e| (watch.pid, e)));
        }
        all.retain(|w| !(w.pid == pid && w.owner == owner));
    }
    signal(out);
}

/// RegSetKeySecurity of `key` gave `result`: done, it answers the
/// requests watching that key's security or attributes.
pub fn security_set(key: u32, result: u32) -> u32 {
    if result != 0 || ARMED.load(Ordering::Relaxed) == 0 {
        return result;
    }
    let Some(path) = with(|r| r.path(key)) else {
        return result;
    };
    let mut out = Vec::new();
    for watch in watches().iter_mut() {
        if watch.filter & (REG_NOTIFY_CHANGE_SECURITY | REG_NOTIFY_CHANGE_ATTRIBUTES) != 0 && (same_path(&watch.path, &path) || watch.subtree && under(&path, &watch.path)) {
            fire(watch, &mut out);
        }
    }
    signal(out);
    result
}
