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
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicU32, Ordering},
        Mutex, MutexGuard, OnceLock,
    },
};

/// Ids start above this (as `kobj`'s process ids always did).
const FIRST_ID: u32 = 0x1000;

/// How far above [`FIRST_ID`] a boot's (or a host process's) ids may
/// start, in steps of 4: up to 0x11000, among the ids a freshly booted
/// Windows gives its programs.
const SPREAD: u32 = 0x4000;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// Where this boot's ids start: [`FIRST_ID`] and a multiple of 4 below
/// `SPREAD` steps, picked once from the clock and the processor's cycle
/// counter. On Windows a program does not get the id it had the boot
/// before; with ids that started at one value every boot (and the
/// headless runner's first program always process 1), a program found
/// the id in its own stale lock file alive (#1931: KeePassXC's QLockFile
/// took it as another instance's and quit).
fn base() -> u32 {
    static BASE: OnceLock<u32> = OnceLock::new();
    *BASE.get_or_init(|| {
        let clock = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
        start_from(clock ^ crate::win32::nt::cpu_counter().rotate_left(23))
    })
}

/// The first id for a seed ([`base`]).
fn start_from(seed: u64) -> u32 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    FIRST_ID + (z % u64::from(SPREAD)) as u32 * 4
}

/// A new process or thread id: unique in the system, a multiple of 4.
pub fn next_id() -> u32 {
    base() + NEXT.fetch_add(4, Ordering::SeqCst) + 4
}

/// The id of the headless runner's first program: every program a host
/// process runs at the top (several at once when tests run side by
/// side), taken from the counter the first time it is asked for, so that
/// it is not the same from run to run either (#1931). No other process
/// or thread gets it.
pub fn first_program() -> u32 {
    static FIRST: OnceLock<u32> = OnceLock::new();
    *FIRST.get_or_init(next_id)
}

#[derive(Default)]
struct Registry {
    /// Each live thread's process.
    threads: HashMap<u32, u32>,
    /// Each process's first thread.
    first: HashMap<u32, u32>,
    /// The live threads that have made no USER or GDI call yet: on
    /// Windows such a thread has no message queue and is no GUI thread,
    /// and the calls that name a thread answer as for one that never was
    /// (#879). A thread is one from when it is made until `became_gui`.
    plain: HashSet<u32>,
}

fn registry() -> MutexGuard<'static, Registry> {
    static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(Registry::default())).lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A new thread of process `pid`: its id.
pub fn new_thread(pid: u32) -> u32 {
    let id = next_id();
    let mut registry = registry();
    registry.threads.insert(id, pid);
    registry.plain.insert(id);
    drop(registry);
    crate::win32::procs::affinity::thread_made(pid, id);
    id
}

/// Thread `id` made a call that gives a thread its message queue (on
/// Windows its first call into win32k: PeekMessage, GetMessage,
/// CreateWindow, IsGUIThread(TRUE), any USER or GDI call that is not
/// plain user-mode code): a GUI thread from here on.
pub fn became_gui(id: u32) {
    registry().plain.remove(&id);
}

/// Whether thread `id` runs and has made no such call yet: a thread
/// without a message queue (#879). Not one that ended or never was, nor
/// one the registry was never told of.
pub fn made_no_user_call(id: u32) -> bool {
    registry().plain.contains(&id)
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
    registry.plain.insert(id);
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
    registry.plain.insert(id);
    drop(registry);
    crate::win32::procs::affinity::thread_made(pid, id);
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
    let mut registry = registry();
    registry.threads.remove(&id);
    registry.plain.remove(&id);
    drop(registry);
    crate::win32::procs::affinity::thread_ended(id);
}

/// Process `pid` ended: so did its threads.
pub fn process_ended(pid: u32) {
    let mut registry = registry();
    let Registry { threads, plain, .. } = &mut *registry;
    plain.retain(|id| threads.get(id) != Some(&pid));
    let ended: Vec<u32> = threads.iter().filter(|(_, &owner)| owner == pid).map(|(&id, _)| id).collect();
    threads.retain(|_, owner| *owner != pid);
    registry.first.remove(&pid);
    drop(registry);
    ended.into_iter().for_each(crate::win32::procs::affinity::thread_ended);
    crate::win32::procs::affinity::process_ended(pid);
}

/// The live threads of process `pid`, in the order they were made.
pub fn threads_of(pid: u32) -> Vec<u32> {
    let mut threads: Vec<u32> = registry().threads.iter().filter(|(_, &owner)| owner == pid).map(|(&id, _)| id).collect();
    threads.sort_unstable();
    threads
}

#[cfg(test)]
#[path = "tid_tests.rs"]
mod start_tests;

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

    /// #879: a thread has made no USER call from when it is made (a
    /// process's first thread too) until it is told it became a GUI
    /// thread; one that ended, one of a process that ended and an id the
    /// registry never had are not such threads.
    #[test]
    fn a_thread_has_made_no_user_call_until_it_becomes_a_gui_thread() {
        let pid = next_id();
        let (first, worker, other) = (first_thread(pid), new_thread(pid), new_thread(pid));
        assert!(made_no_user_call(first) && made_no_user_call(worker) && made_no_user_call(other));
        became_gui(worker);
        became_gui(worker);
        assert!(!made_no_user_call(worker) && alive(worker));
        assert!(made_no_user_call(first) && made_no_user_call(other));
        thread_ended(other);
        assert!(!made_no_user_call(other));
        let anew = first_thread_anew(pid);
        assert!(made_no_user_call(anew));
        process_ended(pid);
        assert!(!made_no_user_call(first) && !made_no_user_call(anew));
        assert!(!made_no_user_call(0x7FFF_0000), "an id that never was");
        became_gui(0x7FFF_0000);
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
