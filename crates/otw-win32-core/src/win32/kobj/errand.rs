//! A wake one thread gets for its whole process (#2323).
//!
//! A change of what processes share (`KEY_SHARED`) and socket activity
//! (`KEY_SOCKET`) wake one waiting thread of each process, not all: it
//! takes the change in (pipe data, programs ended, selected sockets) and
//! wakes by key whoever waits for what it found. The thread picked may be
//! on its way out: its own object came, or its time was up, and it had
//! taken its last look when the change came. It returned to its code, and
//! the change was nobody's until another thread's slow look a second
//! later:
//!
//! ```text
//! A: looks at the shared objects ... finds its event set, returns
//! C (another process):        ends, wakes one of the two: A
//! B: asleep, waiting for C's end; nobody tells it
//! ```
//!
//! So the wake is an errand: noted on the thread it is given to, done
//! once that thread begins a look ([`look_begins`]), and passed on to
//! another waiting thread when its wait ends with it undone ([`Errands`]).
//!
//! The other half is that some thread has to be there to be picked: a
//! thread asleep since before the process selected its first socket did
//! not register for socket activity ([`watch`]).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{changed, count, registry, unpark_picked, with, Object, Parker, Registry, KEY_HANDLE, KEY_SHARED, KEY_SOCKET, PARKER};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// The keys whose wakes are errands; an errand is noted as its key's bit.
const KEYS: [u64; 2] = [KEY_SHARED, KEY_SOCKET];

/// Give the errand of `key` to one of process `pid`'s threads that wait
/// for it, if any does.
pub(super) fn give(registry: &Registry, pid: u32, key: u64, unpark: &mut dyn FnMut(&Arc<Parker>)) {
    if let Some(parker) = registry.get(&(pid, key)).and_then(|parkers| parkers.first()) {
        let bit = KEYS.iter().position(|&k| k == key).map_or(0, |at| 1 << at);
        parker.errands.fetch_or(bit, Ordering::SeqCst);
        unpark(parker);
    }
}

/// Data was written for `side` of `pipe`: wake only the process that
/// reads it. When the end is tied to a completion port, the threads
/// waiting on that port: one of them takes the data in and finds its
/// packet at once (rather than another thread taking it in and then
/// waking the port's). Else one of its threads waiting on shared objects.
pub fn notify_pipe(pipe: u64, side: usize) {
    changed();
    let (readers, port) = with(|k| {
        let port = k.pipes.get(&pipe).and_then(|p| p.ports[side]);
        let mut readers: Vec<u32> = k
            .handles
            .iter()
            .filter(|(_, id)| matches!(k.objects.get(*id), Some(Object::PipeEnd { pipe: p, side: s }) if *p == pipe && *s == side))
            .map(|(&(pid, _), _)| pid)
            .collect();
        readers.sort_unstable();
        readers.dedup();
        (readers, port)
    });
    if let Some((pid, port)) = port.filter(|(pid, _)| readers.contains(pid)) {
        let n = unpark_picked(|registry, unpark| registry.get(&(pid, KEY_HANDLE | port as u64)).into_iter().flatten().for_each(unpark));
        if n > 0 {
            count(1, n as u64);
            return;
        }
    }
    if readers.is_empty() {
        wake_shared();
        return;
    }
    give_each(&readers);
}

/// Wake the processes whose write waiting for room a read just ended
/// (`Pipe::wake`, #1542), as `notify_pipe` wakes a pipe's readers: the
/// change count moves (a wait for a change ends) and one waiting thread of
/// each looks again.
pub fn wake_writers(pids: &[u32]) {
    if pids.is_empty() {
        return;
    }
    changed();
    give_each(pids);
}

fn give_each(pids: &[u32]) {
    let n = unpark_picked(|registry, unpark| pids.iter().for_each(|&pid| give(registry, pid, KEY_SHARED, &mut *unpark)));
    count(1, n as u64);
}

/// Have each process waiting on shared objects look at them: one of its
/// waiting threads (which takes in pipe data and notes ended processes for
/// the whole process, waking the threads that wait for them by key).
/// Waking all of them woke a hundred threads of Firefox at each message.
pub(super) fn wake_shared() {
    let n = unpark_picked(|registry, unpark| {
        for &(pid, key) in registry.keys() {
            if key == KEY_SHARED {
                give(registry, pid, key, &mut *unpark);
            }
        }
    });
    count(1, n as u64);
}

/// This thread begins a look at all its process waits for, its interest
/// registered: the errands given to it so far are done by it.
pub fn look_begins() {
    PARKER.with(|parker| {
        parker.errands.store(0, Ordering::SeqCst);
        parker.watches.store(true, Ordering::SeqCst);
        parker.seen.store(parker.sent.load(Ordering::SeqCst), Ordering::SeqCst);
    });
}

/// Whether this thread was given an errand since its last look began.
pub fn has_errand() -> bool {
    PARKER.with(|parker| parker.errands.load(Ordering::SeqCst) != 0)
}

/// This thread looks no more for its process (it is suspended in its
/// wait, or its wait is over), its interest withdrawn: the errands it was
/// given and did not do are another waiting thread's.
pub fn hand_on(pid: u32) {
    let left = PARKER.with(|parker| {
        parker.watches.store(false, Ordering::SeqCst);
        parker.errands.swap(0, Ordering::SeqCst)
    });
    for (at, &key) in KEYS.iter().enumerate() {
        if left & (1 << at) != 0 {
            let n = unpark_picked(|registry, unpark| give(registry, pid, key, unpark));
            count(1, n as u64);
        }
    }
}

/// A thread of process `pid` in a wait: [`hand_on`] as it goes. (Made
/// before the wait registers its interest, so that it goes after it.)
pub struct Errands {
    pid: u32,
}

pub fn errands(pid: u32) -> Errands {
    Errands { pid }
}

impl Drop for Errands {
    fn drop(&mut self) {
        hand_on(self.pid);
    }
}

/// Process `pid` has something under way that a wake of `key` tells of
/// (selected sockets, receives: `KEY_SOCKET`), and one of its waiting
/// threads must be there to be picked for it. If none registered for
/// `key`, asleep since before that began (or the one that had has just
/// left its wait), one of them is woken: it looks, and registers.
pub fn watch(pid: u32, key: u64) {
    let n = unpark_picked(|registry, unpark| {
        if registry.contains_key(&(pid, key)) {
            return;
        }
        let watcher = registry.iter().filter(|((p, _), _)| *p == pid).flat_map(|(_, parkers)| parkers).find(|parker| parker.watches.load(Ordering::SeqCst));
        if let Some(parker) = watcher {
            unpark(parker);
        }
    });
    count(2, n as u64);
}

/// One of process `pid`'s waiting threads other than this one is woken to
/// look, if any waits: the thread that looked at something for the
/// process time after time (its sound playing, #2929) has left its wait.
pub fn wake_watcher(pid: u32) {
    let me = PARKER.with(Arc::clone);
    let n = unpark_picked(|registry, unpark| {
        let watcher = registry
            .iter()
            .filter(|((p, _), _)| *p == pid)
            .flat_map(|(_, parkers)| parkers)
            .find(|parker| !Arc::ptr_eq(parker, &me) && parker.watches.load(Ordering::SeqCst));
        if let Some(parker) = watcher {
            unpark(parker);
        }
    });
    count(2, n as u64);
}

/// Whether a wake has reached this thread since its last sleep ended.
/// After a sleep that ran out: the wake was held up until its maker let
/// the process's lock go (which this thread took back only then), or was
/// made just after the sleep. (Reached, not only sent: one sent and not
/// delivered by then would be a lost one.)
pub fn woken_since_sleep() -> bool {
    PARKER.with(|parker| *parker.woken.lock().unwrap_or_else(|p| p.into_inner()))
}

/// Whether another thread waiting for `key` of process `pid` was woken
/// and has not looked yet.
pub fn another_woken(pid: u32, key: u64) -> bool {
    let me = PARKER.with(Arc::clone);
    let registry = registry();
    let woken = |parker: &Arc<Parker>| !Arc::ptr_eq(parker, &me) && parker.sent.load(Ordering::SeqCst) != parker.seen.load(Ordering::SeqCst);
    registry.get(&(pid, key)).is_some_and(|parkers| parkers.iter().any(woken))
}

/// Whether a thread waits for `key` of process `pid`.
#[cfg(any(test, feature = "testing"))]
pub fn is_waited_for(pid: u32, key: u64) -> bool {
    registry().get(&(pid, key)).is_some_and(|parkers| !parkers.is_empty())
}

#[cfg(test)]
#[path = "errand_tests.rs"]
mod tests;
