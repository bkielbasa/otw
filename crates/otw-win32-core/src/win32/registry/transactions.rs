//! Registry transactions (KTM): a private copy of the tree, merged into the real one when it commits.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Transactions: each sees the tree as it was when it first touched it,
/// with its own changes; others see none of them until it commits.
#[derive(Default)]
pub(super) struct Transactions {
    /// By id (`transaction_id`).
    pub(super) active: HashMap<u64, Transaction>,
    /// Committed or rolled back: what is still done through their keys
    /// fails.
    finished: std::collections::HashSet<u64>,
    /// Key handles opened in a transaction (`RegCreateKeyTransacted`, or
    /// under such a key), with it.
    pub(super) keys: HashMap<u32, u64>,
    /// The tree is the running transaction's (saving would write it).
    pub(super) swapped: bool,
    /// Handles DuplicateHandle made to a transaction (`transaction_id` of
    /// the copy), with the transaction's id (its first handle's, #335).
    copies: HashMap<u64, u64>,
    /// Transactions whose first handle was closed while a copy keeps
    /// them: that handle is no longer valid.
    first_closed: std::collections::HashSet<u64>,
}

impl Transactions {
    /// The transaction a process's handle (`transaction_id`) names: its
    /// own, or the one it is a copy of. A closed first handle names none.
    fn resolve(&self, handle: u64) -> u64 {
        if self.first_closed.contains(&handle) {
            return u64::MAX;
        }
        self.copies.get(&handle).copied().unwrap_or(handle)
    }

    pub(super) fn known(&self, id: u64) -> bool {
        self.active.contains_key(&id) || self.finished.contains(&id)
    }
}

#[derive(Default)]
pub(super) struct Transaction {
    /// The tree when the transaction first touched it, and the
    /// transaction's own (its changes made on it).
    pub(super) trees: Option<(Key, Key)>,
}

/// ERROR_TRANSACTION_NOT_ACTIVE.
pub(super) const TRANSACTION_NOT_ACTIVE: u32 = 6707;

/// A process's transaction handle as the registry knows it.
fn transaction_id(pid: u32, handle: u32) -> u64 {
    u64::from(pid) << 32 | u64::from(handle)
}

/// Apply what a transaction changed (`work` against `base`, the tree it
/// started from) to `real`, noting each key changed in `changed`. What
/// others changed meanwhile and the transaction did not stays.
pub(super) fn merge(real: &mut Key, base: Option<&Key>, work: &Key, path: &mut Vec<String>, changed: &mut Vec<Vec<String>>) {
    let mut touched = false;
    for value in &work.values {
        if base.and_then(|b| b.value(&value.name)) != Some(value) {
            real.set_value(&value.name, value.kind, value.data.clone());
            touched = true;
        }
    }
    for value in base.map(|b| b.values.as_slice()).unwrap_or_default() {
        if work.value(&value.name).is_none() {
            real.values.retain(|v| !same_name(&v.name, &value.name));
            touched = true;
        }
    }
    for sub in &work.subkeys {
        let before = base.and_then(|b| b.child(&sub.name));
        if real.child(&sub.name).is_none() {
            real.subkeys.push(Key::named(&sub.name));
            touched = true;
        }
        path.push(sub.name.clone());
        merge(real.child_mut(&sub.name).expect("made"), before, sub, path, changed);
        path.pop();
    }
    for sub in base.map(|b| b.subkeys.as_slice()).unwrap_or_default() {
        if work.child(&sub.name).is_none() {
            real.subkeys.retain(|k| !same_name(&k.name, &sub.name));
            touched = true;
        }
    }
    if touched {
        changed.push(path.clone());
    }
}

/// CreateTransaction: process `pid`'s new transaction `handle`.
/// Whether process `pid`'s `handle` is a transaction's.
pub fn is_transaction(pid: u32, handle: u32) -> bool {
    if TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return false;
    }
    with(|r| {
        let id = r.transactions.resolve(transaction_id(pid, handle));
        r.transactions.known(id)
    })
}

/// DuplicateHandle of process `pid`'s transaction `handle`: `copy` is a
/// handle of its own to it, and the transaction lives on (not rolled
/// back) while either is open (#335). Whether `handle` was one.
pub fn duplicate_transaction(pid: u32, handle: u32, copy: u32) -> bool {
    with(|r| {
        let id = r.transactions.resolve(transaction_id(pid, handle));
        if !r.transactions.known(id) {
            return false;
        }
        r.transactions.copies.insert(transaction_id(pid, copy), id);
        true
    })
}

/// CreateTransaction: process `pid`'s new transaction `handle`.
pub fn create_transaction(pid: u32, handle: u32) {
    TRANSACTIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    with(|r| r.transactions.active.insert(transaction_id(pid, handle), Transaction::default()));
}

/// Transactions made and not closed yet, in any process (CloseHandle
/// looks for them only while there are any).
static TRANSACTIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// CommitTransaction: the transaction's changes go into the registry,
/// all at once. Err is the Win32 error.
pub fn commit_transaction(pid: u32, handle: u32) -> Result<(), u32> {
    with(|r| {
        let id = r.transactions.resolve(transaction_id(pid, handle));
        let Some(transaction) = r.transactions.active.remove(&id) else {
            return Err(if r.transactions.finished.contains(&id) { TRANSACTION_NOT_ACTIVE } else { BAD_HANDLE });
        };
        r.transactions.finished.insert(id);
        if let Some((base, work)) = transaction.trees {
            let mut changed = Vec::new();
            merge(&mut r.root, Some(&base), &work, &mut Vec::new(), &mut changed);
            for path in changed {
                r.changed(&path);
                // (What it deleted: the keys' handles are dead, #2209.)
                r.keys_gone(&path);
            }
        }
        Ok(())
    })
}

/// RollbackTransaction: its changes are let go.
pub fn rollback_transaction(pid: u32, handle: u32) -> Result<(), u32> {
    with(|r| {
        let id = r.transactions.resolve(transaction_id(pid, handle));
        if r.transactions.active.remove(&id).is_none() {
            return Err(if r.transactions.finished.contains(&id) { TRANSACTION_NOT_ACTIVE } else { BAD_HANDLE });
        }
        r.transactions.finished.insert(id);
        Ok(())
    })
}

/// CloseHandle of what may be a transaction: one not committed is rolled
/// back, as when Windows closes a transaction's last handle.
pub fn transaction_closed(pid: u32, handle: u32) {
    if TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return;
    }
    let closed = transaction_id(pid, handle);
    with(|r| {
        let t = &mut r.transactions;
        let id = t.resolve(closed);
        if !t.known(id) {
            return;
        }
        // Only the transaction's last handle ends it (#335).
        t.copies.remove(&closed);
        let first_open = closed != id && !t.first_closed.contains(&id);
        if first_open || t.copies.values().any(|&other| other == id) {
            if closed == id {
                t.first_closed.insert(id);
            }
            return;
        }
        t.first_closed.remove(&id);
        if t.active.remove(&id).is_some() || t.finished.remove(&id) {
            t.keys.retain(|_, k| *k != id);
            TRANSACTIONS.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
}

impl Registry {
    /// Run `f` on transaction `id`'s tree (made from the registry's as it
    /// is now when the transaction first touches it).
    pub(super) fn in_transaction<R>(&mut self, id: u64, f: impl FnOnce(&mut Registry) -> R) -> R {
        let Some(transaction) = self.transactions.active.get_mut(&id) else {
            return f(self);
        };
        let (base, mut tree) = transaction.trees.take().unwrap_or_else(|| (self.root.clone(), self.root.clone()));
        let (dirty, shared_dirty) = (self.dirty, self.shared_dirty);
        std::mem::swap(&mut self.root, &mut tree);
        self.transactions.swapped = true;
        let result = f(self);
        self.transactions.swapped = false;
        std::mem::swap(&mut self.root, &mut tree);
        // Nothing of the registry itself changed (yet).
        (self.dirty, self.shared_dirty) = (dirty, shared_dirty);
        if let Some(transaction) = self.transactions.active.get_mut(&id) {
            transaction.trees = Some((base, tree));
        }
        result
    }
}

/// Run `f` in the transaction `key` was opened in, if any
/// (`Err(TRANSACTION_NOT_ACTIVE)` once that transaction has ended).
pub(super) fn in_key_transaction<R>(key: u32, f: impl FnOnce() -> Result<R, u32>) -> Result<R, u32> {
    if TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return f();
    }
    let Some(id) = with(|r| r.transactions.keys.get(&key).copied()) else {
        return f();
    };
    if !with(|r| r.transactions.active.contains_key(&id)) {
        return Err(TRANSACTION_NOT_ACTIVE);
    }
    let outer = IN_TRANSACTION.with(|t| t.replace(Some(id)));
    let result = f();
    IN_TRANSACTION.with(|t| t.set(outer));
    result
}

/// [`call_transacted_whole`] of arguments that are all the program's own
/// (a test's).
#[cfg(test)]
pub(super) fn call_transacted(memory: &mut dyn GuestMemory, token: &Token, pid: u32, name: &str, wide: bool, args: &[u32]) -> u32 {
    call_transacted_whole(memory, token, pid, name, wide, (args, &[]))
}

/// `whole`: the arguments as the 64-bit program gave them (`api::whole_at`,
/// #1962).
pub(super) fn call_transacted_whole(memory: &mut dyn GuestMemory, token: &Token, pid: u32, name: &str, wide: bool, (args, whole): (&[u32], &[u64])) -> u32 {
    let (name, args, named) = match name {
        "RegCreateKeyTransacted" => ("RegCreateKeyEx", &args[..9], Some(args[9])),
        "RegOpenKeyTransacted" => ("RegOpenKeyEx", &args[..5], Some(args[5])),
        "RegDeleteKeyTransacted" => ("RegDeleteKey", &args[..2], Some(args[4])),
        _ => (name, args, None),
    };
    let run = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| call_whole(memory, token, name, wide, (args, whole));
    let transaction = match named {
        Some(handle) => {
            let id = with(|r| r.transactions.resolve(transaction_id(pid, handle)));
            let known = with(|r| {
                if r.transactions.active.contains_key(&id) {
                    Ok(())
                } else if r.transactions.finished.contains(&id) {
                    Err(TRANSACTION_NOT_ACTIVE)
                } else {
                    Err(BAD_HANDLE)
                }
            });
            if let Err(code) = known {
                return code;
            }
            Some(id)
        }
        None if TRANSACTIONS.load(std::sync::atomic::Ordering::Relaxed) == 0 => None,
        None => args.first().and_then(|key| with(|r| r.transactions.keys.get(key).copied())),
    };
    let Some(id) = transaction else {
        return run(memory, name, args);
    };
    if name == "RegCloseKey" {
        with(|r| r.transactions.keys.remove(&args[0]));
        return run(memory, name, args);
    }
    if !with(|r| r.transactions.active.contains_key(&id)) {
        return TRANSACTION_NOT_ACTIVE;
    }
    let outer = IN_TRANSACTION.with(|t| t.replace(Some(id)));
    let status = run(memory, name, args);
    IN_TRANSACTION.with(|t| t.set(outer));
    let out = match name {
        "RegOpenKey" | "RegCreateKey" => Some(2),
        "RegOpenKeyEx" => Some(4),
        "RegCreateKeyEx" => Some(7),
        _ => None,
    };
    if let Some(index) = out.filter(|_| status == SUCCESS) {
        let key = memory.read_ptr_at(super::api::whole_at(args, whole, index)).unwrap_or(0) as u32;
        with(|r| r.transactions.keys.insert(key, id));
    }
    status
}
