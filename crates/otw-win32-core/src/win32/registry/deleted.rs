//! The open handles of a deleted key (#2209): they stay open, and answer
//! ERROR_KEY_DELETED (STATUS_KEY_DELETED) from then on, also once a key
//! of the same name is made again.
//!
//! As measured on Windows (windows-oracle `key2209.c`, run 51837844598,
//! Server 2025 and 2022, x86 and x64 alike; replayed by `deleted_tests`
//! from testdata/key2209-windows.txt):
//!
//! - After RegDeleteKey (through the parent or the key's own handle),
//!   NtDeleteKey, RegDeleteTree, a committed transaction's delete or
//!   another process's, every handle of the key (the one it was deleted
//!   through, another, a duplicate made before or after, one another
//!   process inherited) answers ERROR_KEY_DELETED (1018) to each call:
//!   querying, setting, deleting and enumerating values, enumerating,
//!   opening, making and deleting subkeys (an empty name too),
//!   RegQueryInfoKey, RegGetKeySecurity, RegFlushKey, RegDeleteTree and
//!   RegNotifyChangeKeyValue (its event is not set). What a call checks
//!   before its key comes first: a filter RegNotifyChangeKeyValue does
//!   not have, or no event for an asynchronous request,
//!   ERROR_INVALID_PARAMETER (also for a handle that is none).
//!   RegOpenKey without a name gives its key back as it is (a handle that
//!   is none too). RegCloseKey closes the handle (0; again
//!   ERROR_INVALID_HANDLE).
//! - RegDeleteTree without a name leaves the key (its handles live on)
//!   and kills the handles of what was under it.
//! - A key made again under the name is another key: the old handles stay
//!   dead, a new handle sees none of what they are asked to write.
//! - A transaction's delete kills the handles opened in it at once, the
//!   others when it commits (not when it is rolled back); a key deleted
//!   outside kills the handles a transaction has of it.
//! - A handle HKEY_CLASSES_ROOT gave of a key of the user's classes
//!   answers the same, but for what names a subkey (RegOpenKeyEx with any
//!   name, RegOpenKey and RegQueryValue with one): ERROR_FILE_NOT_FOUND.
//! - A key of the 32-bit view deleted leaves the 64-bit view's handles as
//!   they are, and the other way round.
//! - NTDLL: STATUS_KEY_DELETED, but NtQueryKey's KeyHandleTagsInformation
//!   (answered from the handle) and a class it does not have
//!   (STATUS_INVALID_PARAMETER).
//!
//! OTW's handles name their key by its path, so a deleted key's are
//! marked when the key goes (`keys_gone`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicUsize, Ordering};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::*;

pub(super) const KEY_DELETED: u32 = 1018;

/// The dead handles, by registry (its file).
static DEAD: Mutex<Vec<(PathBuf, u32)>> = Mutex::new(Vec::new());
/// How many there are (none: a call looks no further).
static COUNT: AtomicUsize = AtomicUsize::new(0);

fn dead() -> std::sync::MutexGuard<'static, Vec<(PathBuf, u32)>> {
    DEAD.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn is_dead(file: &Path, handle: u32) -> bool {
    COUNT.load(Ordering::Relaxed) != 0 && dead().iter().any(|(f, h)| *h == handle && f.as_path() == file)
}

fn under(path: &[String], top: &[String]) -> bool {
    path.len() >= top.len() && path.iter().zip(top).all(|(a, b)| same_name(a, b))
}

/// Where else than at its own path a handle's key may be: the user's and
/// the machine's classes for one of `HKEY_CLASSES_ROOT`'s, and the 64-bit
/// view's key a 32-bit program's reads fall back on.
fn other_places(path: &[String]) -> Vec<Vec<String>> {
    let mut places = Vec::new();
    if path.first().is_some_and(|root| root.eq_ignore_ascii_case(CLASSES_ROOT)) {
        let mut user = current_user();
        user.extend(["Software", "Classes"].map(String::from));
        let mut machine = split(MACHINE_CLASSES);
        user.extend(path[1..].iter().cloned());
        machine.extend(path[1..].iter().cloned());
        places.push(user);
        places.push(machine);
    }
    let natives: Vec<Vec<String>> = places.iter().map(Vec::as_slice).chain([path]).filter_map(wow64_fallback).collect();
    places.extend(natives);
    places
}

impl Registry {
    /// Whether `handle`'s key was deleted.
    pub(super) fn dead(&self, handle: u32) -> bool {
        is_dead(&self.file, handle)
    }

    /// The key at `gone` or keys under it were removed from the tree: the
    /// handles of keys that are no longer there are dead. In a
    /// transaction, its own handles only (the others see the tree as it
    /// is until it commits).
    pub(super) fn keys_gone(&mut self, gone: &[String]) {
        let only = if self.transactions.swapped { IN_TRANSACTION.with(std::cell::Cell::get) } else { None };
        let mut killed = Vec::new();
        for (&handle, path) in &self.handles {
            if only.is_some() && self.transactions.keys.get(&handle).copied() != only {
                continue;
            }
            let there = |path: &[String]| self.root.find(path).is_some();
            let dies = if under(path, gone) {
                !there(path)
            } else {
                let places = other_places(path);
                places.iter().any(|p| under(p, gone)) && !there(path) && !places.iter().any(|p| there(p))
            };
            if dies && !self.dead(handle) {
                killed.push(handle);
            }
        }
        if killed.is_empty() {
            return;
        }
        let mut all = dead();
        all.extend(killed.into_iter().map(|handle| (self.file.clone(), handle)));
        COUNT.store(all.len(), Ordering::Relaxed);
    }

    /// `handle` was closed.
    pub(super) fn handle_closed(&mut self, handle: u32) {
        if COUNT.load(Ordering::Relaxed) == 0 {
            return;
        }
        let mut all = dead();
        all.retain(|(f, h)| !(*h == handle && f.as_path() == self.file.as_path()));
        COUNT.store(all.len(), Ordering::Relaxed);
    }

    /// `copy` is a duplicate of `handle`: of a deleted key if that is one.
    pub(super) fn handle_copied(&mut self, handle: u32, copy: u32) {
        if self.dead(handle) {
            let mut all = dead();
            all.push((self.file.clone(), copy));
            COUNT.store(all.len(), Ordering::Relaxed);
        }
    }
}

/// Whether `handle` is an open handle of a deleted key.
pub fn is_deleted(handle: u32) -> bool {
    COUNT.load(Ordering::Relaxed) != 0 && may_be_key(handle) && with(|r| r.dead(handle))
}

/// What a call with no key answers: ERROR_KEY_DELETED for a deleted key's
/// handle, else ERROR_INVALID_HANDLE.
pub fn no_key(handle: u32) -> u32 {
    if is_deleted(handle) { KEY_DELETED } else { BAD_HANDLE }
}

/// What registry function `base` (its name without A or W) answers when
/// its key (`args[0]`) is a deleted key's handle; None for another
/// handle, and for the calls a deleted key's handle is good for
/// (RegCloseKey, RegOpenKey without a name).
pub(super) fn answer(base: &str, args: &[u32], name_at: u64, named: impl FnOnce() -> bool) -> Option<u32> {
    let handle = *args.first()?;
    if COUNT.load(Ordering::Relaxed) == 0 || !may_be_key(handle) {
        return None;
    }
    let (dead, classes) = with(|r| (r.dead(handle), r.handles.get(&handle).is_some_and(|p| p.first().is_some_and(|root| root.eq_ignore_ascii_case(CLASSES_ROOT)))));
    if !dead {
        return None;
    }
    match base {
        "RegCloseKey" => None,
        "RegOpenKey" if name_at == 0 => None,
        // Through HKEY_CLASSES_ROOT's handle a subkey is looked for (and
        // not found).
        "RegOpenKey" | "RegOpenKeyEx" | "RegOpenKeyTransacted" if classes => Some(NOT_FOUND),
        "RegQueryValue" if classes && named() => Some(NOT_FOUND),
        _ => Some(KEY_DELETED),
    }
}

#[cfg(test)]
#[path = "deleted_tests.rs"]
mod tests;
