//! Thread ids, system-wide (#86).
//!
//! On Windows, process and thread ids come from one namespace: every id
//! is a multiple of 4 and names at most one live process or thread in the
//! whole system. Programs rely on it: Firefox's `requestProcInfo` lists a
//! child process's threads from `NtQuerySystemInformation` and opens each
//! with `OpenThread(id)`. When OTW numbered threads per process (each
//! process's first thread 1, then 2...), a child's thread 3 opened the
//! caller's own thread 3.
//!
//! Here both runners take every thread id (and `kobj` every process id)
//! from one counter, and note which process each thread belongs to, so
//! that `OpenThread` of another process's thread finds that thread.
//!
//! The registry has a lock of its own and calls nothing else while it
//! holds it (`kobj` calls in here with its own lock held).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU32, Ordering},
        Mutex, MutexGuard, OnceLock,
    },
};

/// Ids start above this (as `kobj`'s process ids always did).
const FIRST_ID: u32 = 0x1000;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A new process or thread id: unique in the system, a multiple of 4.
pub fn next_id() -> u32 {
    FIRST_ID + NEXT.fetch_add(4, Ordering::SeqCst) + 4
}

#[derive(Default)]
struct Registry {
    /// Each live thread's process.
    threads: HashMap<u32, u32>,
    /// Each process's first thread.
    first: HashMap<u32, u32>,
}

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Registry::default())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A new thread of process `pid`: its id.
pub fn new_thread(pid: u32) -> u32 {
    let id = next_id();
    registry().threads.insert(id, pid);
    id
}

/// A first thread of its own for process `pid`, given out now (the id
/// `first_thread` gives from here on). For the headless runner's first
/// program: every program a host process runs at the top is process 1,
/// several of them at once when tests run side by side. With one first
/// thread id for them all, TerminateThread on one's first thread (a mark
/// by thread id, `kernel::terminate`) ended another's (THREADS64 left its
/// WaitForMultipleObjects before its workers had ended as SPAWN.EXE m
/// ended its own first thread), and once one's first thread had ended
/// as a thread (#594) the next one's was no thread (OpenThread on it
/// failed). The id a program before it was given stays its own until its
/// thread ends.
pub fn first_thread_anew(pid: u32) -> u32 {
    let id = next_id();
    let mut registry = registry();
    registry.first.insert(pid, id);
    registry.threads.insert(id, pid);
    id
}

/// The id of process `pid`'s first thread, given out the first time
/// anyone asks: the process itself as it starts, or its parent before
/// that (SetThreadToken on the thread handle CreateProcess gave).
pub fn first_thread(pid: u32) -> u32 {
    let mut registry = registry();
    if let Some(&id) = registry.first.get(&pid) {
        return id;
    }
    let id = next_id();
    registry.first.insert(pid, id);
    registry.threads.insert(id, pid);
    id
}

/// The process thread `id` belongs to, while the thread has not ended.
pub fn process_of(id: u32) -> Option<u32> {
    registry().threads.get(&id).copied()
}

/// Whether thread `id` exists and has not ended.
pub fn alive(id: u32) -> bool {
    process_of(id).is_some()
}

/// Thread `id` ended.
pub fn thread_ended(id: u32) {
    registry().threads.remove(&id);
}

/// Process `pid` ended: so did its threads.
pub fn process_ended(pid: u32) {
    let mut registry = registry();
    registry.threads.retain(|_, owner| *owner != pid);
    registry.first.remove(&pid);
}

/// The live threads of process `pid`, in the order they were made.
pub fn threads_of(pid: u32) -> Vec<u32> {
    let mut threads: Vec<u32> = registry().threads.iter().filter(|(_, &owner)| owner == pid).map(|(&id, _)| id).collect();
    threads.sort_unstable();
    threads
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn ids_are_multiples_of_four_and_never_repeat() {
        let ids: Vec<u32> = (0..100).map(|_| next_id()).collect();
        assert!(ids.iter().all(|id| id % 4 == 0 && *id > FIRST_ID));
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len());
    }

    #[test]
    fn two_processes_threads_never_share_an_id() {
        let (a, b) = (next_id(), next_id());
        let a_threads = [first_thread(a), new_thread(a), new_thread(a)];
        let b_threads = [first_thread(b), new_thread(b), new_thread(b)];
        for id in a_threads {
            assert!(!b_threads.contains(&id));
            assert_ne!(id, a);
            assert_ne!(id, b);
            assert_eq!(process_of(id), Some(a));
        }
        for id in b_threads {
            assert_eq!(process_of(id), Some(b));
        }
        assert_eq!(threads_of(a), a_threads.to_vec());
    }

    #[test]
    fn a_process_first_thread_is_the_same_whoever_asks_first() {
        let pid = next_id();
        let asked_by_parent = first_thread(pid);
        assert_eq!(first_thread(pid), asked_by_parent);
    }

    #[test]
    fn a_process_started_anew_under_its_id_has_a_first_thread_of_its_own() {
        // #594: two programs run at the top as process 1 side by side.
        let pid = next_id();
        let earlier = first_thread(pid);
        let later = first_thread_anew(pid);
        assert_ne!(earlier, later);
        assert_eq!(first_thread(pid), later);
        assert_eq!(process_of(earlier), Some(pid), "the earlier one's thread runs on");
        assert_eq!(process_of(later), Some(pid));
        process_ended(pid);
    }

    #[test]
    fn ended_threads_and_processes_are_forgotten() {
        let pid = next_id();
        let first = first_thread(pid);
        let other = new_thread(pid);
        thread_ended(other);
        assert!(!alive(other));
        assert!(alive(first));
        process_ended(pid);
        assert!(!alive(first));
        assert!(threads_of(pid).is_empty());
    }
}
