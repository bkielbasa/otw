//! Each process's own handles another process may duplicate out of it
//! (#1429: DuplicateHandle with the other process as the source, what a
//! browser's broker does to its sandboxed children).
//!
//! A process keeps its process, thread, file and file-mapping handles in
//! its own state, which only its own thread reaches (an `Rc<RefCell>`), so
//! another process's DuplicateHandle cannot look there. Instead each
//! process publishes here, as it makes such a handle, what another process
//! needs to give a copy (`ipc::export`): whose process or thread it is, the
//! open file (a handle of the file of its own) or the mapping's file, size
//! and protection, and the handle's granted access, kept up to date as it
//! is set. The puller reads that under this lock alone and makes the copy
//! in `kobj` as a push does; the source process is not asked anything, so a
//! source waiting on the puller (in a WaitForSingleObject, a synchronous
//! pipe call) cannot deadlock it.
//!
//! DUPLICATE_CLOSE_SOURCE on such a pull takes the entry away and notes the
//! handle as closed by another (`revoked`); the source process closes it
//! itself as it next makes a call (`take_revoked`), before the call looks
//! at its handles, as Windows has it closed by then.
//!
//! Not here: an event, mutex, semaphore or timer that was never shared.
//! Its state lives in its process's own state, unlocked (a wait there
//! takes no lock but its process's, #102), and moving it into `kobj`
//! (`sync::share`) is its own process's to do; a pull of one stays refused.
//!
//! Lock order: this lock is the last one taken. `kobj`'s may be held while
//! taking it (`Kernel::close_all`), never the other way round, and nothing
//! is called while it is held: no other lock, no process's state, no guest
//! code, no wait.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
};

/// What another process needs of a process's own handle to give a copy.
#[derive(Clone)]
pub enum Exported {
    /// A handle to process `pid`.
    Process { pid: u32 },
    /// A handle to thread `id` of process `pid`.
    Thread { id: u32, pid: u32 },
    /// An open file: a handle of it of its own, and its name.
    File { file: Arc<std::fs::File>, path: Vec<u8> },
    /// A file's mapping (`xp`), as `kobj::Object::FileMapping` has it.
    FileMapping { file: Arc<std::fs::File>, path: Vec<u8>, size: u32, protect: u32 },
}

impl std::fmt::Debug for Exported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Exported::Process { pid } => write!(f, "Process({pid})"),
            Exported::Thread { id, pid } => write!(f, "Thread({id} of {pid})"),
            Exported::File { path, .. } => write!(f, "File({})", String::from_utf8_lossy(path)),
            Exported::FileMapping { path, size, .. } => write!(f, "FileMapping({}, {size:#x})", String::from_utf8_lossy(path)),
        }
    }
}

struct Entry {
    object: Exported,
    /// The handle's granted access; None: every right.
    access: Option<u32>,
}

#[derive(Default)]
struct Directory {
    /// By (process, handle).
    entries: HashMap<(u32, u32), Entry>,
    /// Handles another process closed (DUPLICATE_CLOSE_SOURCE), by their
    /// process, which closes them at its next call.
    revoked: HashMap<u32, Vec<u32>>,
}

/// How many handles are revoked and not yet closed by their process (a
/// call looks here only while there are any).
static REVOKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn directory() -> MutexGuard<'static, Directory> {
    static DIRECTORY: OnceLock<Mutex<Directory>> = OnceLock::new();
    DIRECTORY.get_or_init(|| Mutex::new(Directory::default())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether process `pid`'s `handle` is published.
pub fn has(pid: u32, handle: u32) -> bool {
    directory().entries.contains_key(&(pid, handle))
}

/// Publish process `pid`'s `handle` to `object`, granted `access`.
pub fn publish(pid: u32, handle: u32, object: Exported, access: Option<u32>) {
    directory().entries.insert((pid, handle), Entry { object, access });
}

/// Process `pid`'s published `handle` was granted `access` (None: every
/// right); whether it is published.
pub fn set_access(pid: u32, handle: u32, access: Option<u32>) -> bool {
    match directory().entries.get_mut(&(pid, handle)) {
        Some(entry) => {
            entry.access = access;
            true
        }
        None => false,
    }
}

/// The other processes whose own handles to process `pid` have `right`
/// (any of its bits), each once (#1465: who could pull an object out of
/// it).
pub fn holders_of(pid: u32, right: u32) -> Vec<u32> {
    let mut holders: Vec<u32> = directory()
        .entries
        .iter()
        .filter(|(&(holder, _), entry)| holder != pid && matches!(entry.object, Exported::Process { pid: target } if target == pid) && entry.access.is_none_or(|granted| granted & right != 0))
        .map(|(&(holder, _), _)| holder)
        .collect();
    holders.sort_unstable();
    holders.dedup();
    holders
}

/// The published handles to a thread (its id, its process's) that `is`
/// says, of the processes other than the thread's own: (process, handle).
fn to_threads(is: impl Fn(u32, u32) -> bool) -> Vec<(u32, u32)> {
    let to = |(&(holder, handle), entry): (&(u32, u32), &Entry)| match entry.object {
        Exported::Thread { id, pid } if holder != pid && is(id, pid) => Some((holder, handle)),
        _ => None,
    };
    directory().entries.iter().filter_map(to).collect()
}

/// Other processes' handles to thread `id` (whose waits end with it, #2323).
pub fn to_thread(id: u32) -> Vec<(u32, u32)> {
    to_threads(|thread, _| thread == id)
}

/// Other processes' handles to the threads of process `pid`.
pub fn to_threads_of(pid: u32) -> Vec<(u32, u32)> {
    to_threads(|_, owner| owner == pid)
}

/// Process `pid` closed its `handle`.
pub fn withdraw(pid: u32, handle: u32) {
    let removed = directory().entries.remove(&(pid, handle));
    drop(removed);
}

/// Process `pid` is gone: its handles with it.
pub fn forget_process(pid: u32) {
    let (removed, revoked) = {
        let mut directory = directory();
        let keys: Vec<(u32, u32)> = directory.entries.keys().filter(|(p, _)| *p == pid).copied().collect();
        let removed: Vec<Entry> = keys.iter().filter_map(|key| directory.entries.remove(key)).collect();
        (removed, directory.revoked.remove(&pid))
    };
    if let Some(revoked) = revoked {
        REVOKED.fetch_sub(revoked.len(), std::sync::atomic::Ordering::Relaxed);
    }
    // (The files' handles let go without the lock.)
    drop(removed);
}

/// What process `pid`'s `handle` is and its access, for a copy another
/// process makes of it; with `close` (DUPLICATE_CLOSE_SOURCE) the handle
/// is taken away and noted closed for `pid` to close (`take_revoked`).
pub fn duplicate_out(pid: u32, handle: u32, close: bool) -> Option<(Exported, Option<u32>)> {
    let mut directory = directory();
    if !close {
        let entry = directory.entries.get(&(pid, handle))?;
        return Some((entry.object.clone(), entry.access));
    }
    let entry = directory.entries.remove(&(pid, handle))?;
    directory.revoked.entry(pid).or_default().push(handle);
    REVOKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Some((entry.object, entry.access))
}

/// The handles of process `pid`'s another process closed, for it to close
/// now (taken: each once).
pub fn take_revoked(pid: u32) -> Vec<u32> {
    if REVOKED.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    let handles = directory().revoked.remove(&pid).unwrap_or_default();
    REVOKED.fetch_sub(handles.len(), std::sync::atomic::Ordering::Relaxed);
    handles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_published_handle_is_read_until_withdrawn_and_closing_it_from_outside_notes_it_once() {
        let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
        publish(pid, 0x40, Exported::Process { pid: 7 }, None);
        publish(pid, 0x44, Exported::Thread { id: 9, pid }, Some(0x800));
        assert!(set_access(pid, 0x40, Some(0x1000)));
        assert!(!set_access(pid, 0x48, Some(0x1000)));
        assert!(matches!(duplicate_out(pid, 0x40, false), Some((Exported::Process { pid: 7 }, Some(0x1000)))));
        assert!(has(pid, 0x40));
        withdraw(pid, 0x40);
        assert!(duplicate_out(pid, 0x40, false).is_none());
        assert!(take_revoked(pid).is_empty());
        assert!(matches!(duplicate_out(pid, 0x44, true), Some((Exported::Thread { id: 9, .. }, Some(0x800)))));
        assert!(!has(pid, 0x44), "taken away");
        assert_eq!(take_revoked(pid), vec![0x44]);
        assert!(take_revoked(pid).is_empty(), "once");
        publish(pid, 0x4C, Exported::Process { pid: 7 }, None);
        forget_process(pid);
        assert!(!has(pid, 0x4C));
    }
}
