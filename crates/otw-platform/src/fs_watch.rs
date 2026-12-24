//! Folder change notifications (#1831): one registry for the whole
//! system of the folders watched (FindFirstChangeNotification,
//! ReadDirectoryChangesW), fed by the file layer itself at each change it
//! makes (`bare::fs` on the bare-metal kernel, `host_fs` on a host), so
//! that a change made by any process, through any call, reaches every
//! watch of that folder.
//!
//! A watch is a folder (the path the file layer is given, compared without
//! case and with either slash), whether its subtree counts, and a filter
//! of FILE_NOTIFY_CHANGE_* bits. Each change that matches is kept for the
//! watch as a record (its FILE_ACTION_* and its name relative to the
//! folder, `\`-separated), as Windows keeps them for a handle between two
//! calls, up to the size of the buffer of the first call (`limit`); past
//! that the watch is in overflow: its records go, and the next call is
//! told to look at the folder again (TRUE with 0 bytes). A watch that
//! keeps no records (FindFirstChangeNotification's) is only marked
//! changed. The folder itself deleted marks the watch gone.
//!
//! The registry knows no handles or processes: what the system does with
//! a watch that changed (signal an event, finish a call) is the hook's
//! ([`set_hook`]), called with the watches that changed, outside the
//! registry's lock, from whatever made the change.

#[allow(unused_imports)]
use crate as std;
#[allow(unused_imports)]
use crate::prelude::*;

use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::collections::VecDeque;
use std::sync::Mutex;

pub const FILE_NAME: u32 = 0x1;
pub const DIR_NAME: u32 = 0x2;
pub const ATTRIBUTES: u32 = 0x4;
pub const SIZE: u32 = 0x8;
pub const LAST_WRITE: u32 = 0x10;
pub const LAST_ACCESS: u32 = 0x20;
pub const CREATION: u32 = 0x40;
pub const SECURITY: u32 = 0x100;
/// Every FILE_NOTIFY_CHANGE_* bit.
pub const ALL: u32 = 0x17F;

pub const ADDED: u32 = 1;
pub const REMOVED: u32 = 2;
pub const MODIFIED: u32 = 3;
pub const RENAMED_OLD_NAME: u32 = 4;
pub const RENAMED_NEW_NAME: u32 = 5;

/// One change a watch keeps: FILE_ACTION_*, the name relative to its
/// folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub action: u32,
    pub name: String,
}

impl Record {
    /// Its size as a FILE_NOTIFY_INFORMATION: three DWORDs and the name in
    /// UTF-16, the next record starting at a DWORD boundary.
    pub fn size(&self) -> usize {
        (12 + 2 * self.name.encode_utf16().count()).next_multiple_of(4)
    }
}

/// What a watch has for its next call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Taken {
    pub records: Vec<Record>,
    /// More changed than it could keep: look at the folder again.
    pub overflow: bool,
    /// The folder was deleted.
    pub gone: bool,
    /// Whether anything changed since the last take (also for a watch
    /// that keeps no records).
    pub changed: bool,
}

struct Watch {
    id: u64,
    /// `key` of its folder.
    folder: String,
    subtree: bool,
    filter: u32,
    /// None: it keeps no records, only whether something changed.
    limit: Option<usize>,
    records: VecDeque<Record>,
    bytes: usize,
    overflow: bool,
    gone: bool,
    changed: bool,
}

static WATCHES: Mutex<Vec<Watch>> = Mutex::new(Vec::new());
static COUNT: AtomicUsize = AtomicUsize::new(0);
static NEXT: AtomicU64 = AtomicU64::new(1);
static HOOK: Mutex<Option<fn(&[u64])>> = Mutex::new(None);

fn watches() -> std::sync::MutexGuard<'static, Vec<Watch>> {
    WATCHES.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What is told of the watches that changed (the system's waits and
/// calls). One hook for the system: a second call replaces it.
pub fn set_hook(hook: fn(&[u64])) {
    *HOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(hook);
}

/// Whether any folder is watched: the file layer tells nothing else.
pub fn any() -> bool {
    COUNT.load(Ordering::Relaxed) != 0
}

/// A path as watches compare it: `/`-separated, lower case, no trailing
/// or doubled separators.
pub fn key(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        let c = if c == '\\' { '/' } else { c };
        if c == '/' && out.ends_with('/') {
            continue;
        }
        out.extend(c.to_lowercase());
    }
    while out.len() > 1 && out.ends_with('/') && !out.ends_with(":/") {
        out.pop();
    }
    out
}

/// Watch `folder` (and its subtree, `subtree`) for the changes `filter`
/// names; `limit`: the bytes of records it keeps (None: none, only that
/// something changed). Its id.
pub fn watch(folder: &str, subtree: bool, filter: u32, limit: Option<usize>) -> u64 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let watch = Watch { id, folder: key(folder), subtree, filter, limit, records: VecDeque::new(), bytes: 0, overflow: false, gone: false, changed: false };
    watches().push(watch);
    COUNT.fetch_add(1, Ordering::Relaxed);
    id
}

/// The watch goes (its handle closed).
pub fn unwatch(id: u64) {
    let mut w = watches();
    let before = w.len();
    w.retain(|watch| watch.id != id);
    COUNT.fetch_sub(before - w.len(), Ordering::Relaxed);
}

/// What watch `id` has kept since it was last taken, up to `room` bytes
/// of records (None: all): records that do not fit all go, as an
/// overflow. Taken, it starts again.
pub fn take(id: u64, room: Option<usize>) -> Option<Taken> {
    let mut w = watches();
    let watch = w.iter_mut().find(|watch| watch.id == id)?;
    let mut taken = Taken { records: watch.records.drain(..).collect(), overflow: watch.overflow, gone: watch.gone, changed: watch.changed };
    if room.is_some_and(|room| watch.bytes > room) {
        taken.records.clear();
        taken.overflow = true;
    }
    watch.bytes = 0;
    watch.overflow = false;
    watch.changed = false;
    Some(taken)
}

/// Whether watch `id` has something for a call now (a record, an
/// overflow, its folder gone; or for a watch that keeps none, a change).
pub fn ready(id: u64) -> bool {
    watches().iter().find(|watch| watch.id == id).is_some_and(|watch| watch.changed || watch.gone)
}

/// The buffer of a watch's first call sets how much it keeps (Windows
/// sizes its own buffer by it).
pub fn set_limit(id: u64, limit: usize) {
    if let Some(watch) = watches().iter_mut().find(|watch| watch.id == id) {
        watch.limit = Some(limit);
    }
}

/// `path`'s folder and name.
fn split(path: &str) -> (&str, &str) {
    match path.rfind(['/', '\\']) {
        Some(at) => (&path[..at], &path[at + 1..]),
        None => ("", path),
    }
}

/// The name `path` (not lowered) has relative to the watched folder
/// `folder` (a key), if the watch sees changes there.
fn relative(watch: &Watch, path: &str) -> Option<String> {
    let lowered = key(path);
    let (parent, _) = split(&lowered);
    let inside = if parent == watch.folder {
        true
    } else {
        watch.subtree && parent.len() > watch.folder.len() && parent.starts_with(watch.folder.as_str()) && (watch.folder.ends_with('/') || parent.as_bytes()[watch.folder.len()] == b'/')
    };
    if !inside {
        return None;
    }
    // (The same characters as the key up to the folder: what follows is
    // the name as the program spelt it.)
    let skip = watch.folder.chars().count() + usize::from(!watch.folder.ends_with('/'));
    let spelt: String = normalised(path).chars().skip(skip).collect();
    Some(spelt.replace('/', "\\"))
}

/// `path` with `key`'s separators but its own case.
fn normalised(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        let c = if c == '\\' { '/' } else { c };
        if c == '/' && out.ends_with('/') {
            continue;
        }
        out.push(c);
    }
    out
}

/// Tell every watch that sees `path` of a change: `what` the filter bits
/// it counts as, `action` FILE_ACTION_*.
fn tell(changes: &[(&str, u32, u32)]) {
    if !any() {
        return;
    }
    let mut changed = Vec::new();
    {
        let mut w = watches();
        for watch in w.iter_mut() {
            let mut hit = false;
            for &(path, what, action) in changes {
                if watch.filter & what & ALL == 0 || (what & SUBTREE_ONLY != 0 && !watch.subtree) {
                    continue;
                }
                let Some(name) = relative(watch, path) else { continue };
                hit = true;
                let Some(limit) = watch.limit else { continue };
                if watch.overflow {
                    continue;
                }
                let record = Record { action, name };
                watch.bytes += record.size();
                if watch.bytes > limit {
                    watch.records.clear();
                    watch.overflow = true;
                } else {
                    watch.records.push_back(record);
                }
            }
            if hit {
                watch.changed = true;
                changed.push(watch.id);
            }
        }
    }
    hooked(&changed);
}

/// Mark the watches of `path` and below gone (the folder deleted).
fn gone(path: &str) {
    if !any() {
        return;
    }
    let lowered = key(path);
    let mut changed = Vec::new();
    for watch in watches().iter_mut() {
        if watch.folder == lowered || (watch.folder.starts_with(lowered.as_str()) && watch.folder.as_bytes().get(lowered.len()) == Some(&b'/')) {
            watch.gone = true;
            changed.push(watch.id);
        }
    }
    hooked(&changed);
}

fn hooked(changed: &[u64]) {
    if changed.is_empty() {
        return;
    }
    let hook = *HOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(hook) = hook {
        hook(changed);
    }
}

fn name_bit(directory: bool) -> u32 {
    if directory { DIR_NAME } else { FILE_NAME }
}

/// Not a FILE_NOTIFY_CHANGE_* bit: a change only watches of a subtree
/// see.
const SUBTREE_ONLY: u32 = 0x8000_0000;

/// The folder a name changed in, as a subtree's watch sees it: MODIFIED
/// (its last write). A watch of the folder above without its subtree is
/// not told (`dir1831.c c-sub-notree`: nothing; `c-sub-tree`: MODIFIED of
/// `sub` first for a file made in it).
fn folder_written(path: &str) -> (&str, u32, u32) {
    (split(path).0, SUBTREE_ONLY | LAST_WRITE, MODIFIED)
}

/// A file or folder made at `path`.
pub fn added(path: &str, directory: bool) {
    tell(&[folder_written(path), (path, name_bit(directory), ADDED)]);
}

/// The file or folder at `path` deleted.
pub fn removed(path: &str, directory: bool) {
    tell(&[(path, name_bit(directory), REMOVED), folder_written(path)]);
    if directory {
        gone(path);
    }
}

/// `from` renamed or moved to `to`: in one folder the pair
/// RENAMED_OLD_NAME, RENAMED_NEW_NAME (together, in one call's buffer);
/// across folders REMOVED where it was and ADDED where it went. A file
/// `to` replaced (`replaced`) is REMOVED first (`dir1831.c
/// c-rename-replace`: REMOVED of the name, then the pair).
pub fn renamed(from: &str, to: &str, directory: bool, replaced: bool) {
    let bit = name_bit(directory);
    if replaced {
        tell(&[(to, FILE_NAME, REMOVED)]);
    }
    if key(split(from).0) == key(split(to).0) {
        tell(&[(from, bit, RENAMED_OLD_NAME), (to, bit, RENAMED_NEW_NAME), folder_written(to)]);
    } else {
        // (`c-move-out`: REMOVED where it was, first.)
        tell(&[(from, bit, REMOVED), folder_written(from), folder_written(to), (to, bit, ADDED)]);
    }
}

/// Whether watch `id`'s folder was deleted.
pub fn is_gone(id: u64) -> bool {
    watches().iter().find(|watch| watch.id == id).is_some_and(|watch| watch.gone)
}

/// What the file or folder at `path` has changed: `what` FILE_NOTIFY_CHANGE
/// bits (SIZE and LAST_WRITE for a write, ATTRIBUTES, the times').
pub fn modified(path: &str, what: u32) {
    tell(&[(path, what, MODIFIED)]);
}

#[cfg(test)]
#[path = "fs_watch/tests.rs"]
mod tests;
