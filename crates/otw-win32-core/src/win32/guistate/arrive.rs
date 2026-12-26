//! What comes for a thread's message loop wakes the threads that sleep
//! waiting for messages (#2319).
//!
//! A thread waiting for messages (GetMessage, MsgWaitForMultipleObjects,
//! WaitMessage) sleeps without its process's lock until a wake of
//! `kobj::KEY_MESSAGES`. Most of what it waits for was queued with such a
//! wake by the function that queued it, some was not (a message a
//! control posts to itself from another thread, a socket's message, a
//! timer set for another thread's window, a quit, a window another
//! thread invalidated), and the sleep looked again every 10 ms for those.
//!
//! Now the queues themselves wake: [`Arriving`] wraps each queue of the
//! window system's state a message loop takes from, and its additions
//! tell [`MessageWake`], which the state's other changes that a loop
//! hears of tell too (`GuiState::arrived`). Nothing is woken, and nothing
//! is asked of the registry of sleeping threads, while no thread of the
//! process sleeps for messages.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::kobj;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// The key a thread asleep in GetMessage is woken by for what is its
/// alone (a window of its own to paint): `kobj::KEY_MESSAGES` wakes
/// every thread of the process that waits for messages.
pub fn key_of(thread: u32) -> u64 {
    kobj::KEY_MESSAGES | u64::from(thread)
}

#[derive(Default)]
struct Sleepers {
    /// The process, as its sleeping threads registered (`kobj::interest`).
    pid: AtomicU32,
    /// How many of its host threads sleep, or are about to, in a wait a
    /// message ends (their own, or one of a thread they run).
    asleep: AtomicU32,
    /// The threads among them in GetMessage, and how many they are.
    getting: Mutex<Vec<u32>>,
    getters: AtomicU32,
}

/// Who sleeps for a process's messages, shared by the queues of its
/// window system's state.
#[derive(Clone, Default)]
pub struct MessageWake(Arc<Sleepers>);

impl core::fmt::Debug for MessageWake {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "MessageWake({} asleep)", self.asleep())
    }
}

impl MessageWake {
    /// A host thread of process `pid` is about to look for messages and
    /// sleep if there are none, until the guard goes. Taken with its
    /// interest in `kobj::KEY_MESSAGES`, before the look: what comes
    /// after it wakes.
    pub fn sleeping(&self, pid: u32) -> Asleep {
        self.0.pid.store(pid, Ordering::Relaxed);
        self.0.asleep.fetch_add(1, Ordering::Relaxed);
        Asleep { wake: self.clone(), getting: None }
    }

    /// `thread` of process `pid` is about to sleep in GetMessage, until
    /// the guard goes: a change to a window of its own wakes it
    /// ([`MessageWake::touched`], by [`key_of`]).
    pub fn getting(&self, pid: u32, thread: u32) -> Asleep {
        self.0.pid.store(pid, Ordering::Relaxed);
        self.0.getting.lock().unwrap_or_else(|p| p.into_inner()).push(thread);
        self.0.getters.fetch_add(1, Ordering::Relaxed);
        Asleep { wake: self.clone(), getting: Some(thread) }
    }

    /// How many host threads sleep for the process's messages.
    pub fn asleep(&self) -> u32 {
        self.0.asleep.load(Ordering::Relaxed)
    }

    /// Something came that a message loop takes: the threads that sleep
    /// for messages look again.
    pub fn arrived(&self) {
        if self.asleep() != 0 {
            kobj::wake(self.0.pid.load(Ordering::Relaxed), kobj::KEY_MESSAGES);
        }
    }

    /// A window of `thread` may have changed (it may need painting): if
    /// that thread sleeps in GetMessage, it looks again. (Its own changes
    /// wake nobody: it does not sleep while it makes them.)
    pub fn touched(&self, thread: u32) {
        if self.0.getters.load(Ordering::Relaxed) == 0 {
            return;
        }
        if self.0.getting.lock().unwrap_or_else(|p| p.into_inner()).contains(&thread) {
            kobj::wake(self.0.pid.load(Ordering::Relaxed), key_of(thread));
        }
    }
}

/// A thread counted as asleep for messages until this goes.
pub struct Asleep {
    wake: MessageWake,
    getting: Option<u32>,
}

impl Drop for Asleep {
    fn drop(&mut self) {
        match self.getting {
            None => {
                self.wake.0.asleep.fetch_sub(1, Ordering::Relaxed);
            }
            Some(thread) => {
                let mut getting = self.wake.0.getting.lock().unwrap_or_else(|p| p.into_inner());
                if let Some(at) = getting.iter().position(|&t| t == thread) {
                    getting.swap_remove(at);
                    self.wake.0.getters.fetch_sub(1, Ordering::Relaxed);
                }
            }
        }
    }
}

/// A queue of the window system's state that a message loop takes from:
/// the collection itself for everything but additions, which wake the
/// threads that sleep for messages.
#[derive(Clone, Debug, Default)]
pub struct Arriving<C> {
    items: C,
    wake: MessageWake,
}

impl<C: Default> Arriving<C> {
    /// An empty queue whose additions tell `wake`.
    pub fn waking(wake: &MessageWake) -> Self {
        Self { items: C::default(), wake: wake.clone() }
    }
}

impl<C> core::ops::Deref for Arriving<C> {
    type Target = C;
    fn deref(&self) -> &C {
        &self.items
    }
}

impl<C> core::ops::DerefMut for Arriving<C> {
    fn deref_mut(&mut self) -> &mut C {
        &mut self.items
    }
}

/// (Compared as the collection is.)
impl<C: PartialEq<R>, R> PartialEq<R> for Arriving<C> {
    fn eq(&self, other: &R) -> bool {
        self.items == *other
    }
}

impl<T> Arriving<VecDeque<T>> {
    pub fn push_back(&mut self, item: T) {
        self.items.push_back(item);
        self.wake.arrived();
    }

    pub fn push_front(&mut self, item: T) {
        self.items.push_front(item);
        self.wake.arrived();
    }

    pub fn extend(&mut self, items: impl IntoIterator<Item = T>) {
        self.items.extend(items);
        self.wake.arrived();
    }
}

impl<T> Arriving<Vec<T>> {
    pub fn push(&mut self, item: T) {
        self.items.push(item);
        self.wake.arrived();
    }

    pub fn extend(&mut self, items: impl IntoIterator<Item = T>) {
        self.items.extend(items);
        self.wake.arrived();
    }
}

impl<'a, C> IntoIterator for &'a Arriving<C>
where
    &'a C: IntoIterator,
{
    type Item = <&'a C as IntoIterator>::Item;
    type IntoIter = <&'a C as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        (&self.items).into_iter()
    }
}

impl<'a, C> IntoIterator for &'a mut Arriving<C>
where
    &'a mut C: IntoIterator,
{
    type Item = <&'a mut C as IntoIterator>::Item;
    type IntoIter = <&'a mut C as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        (&mut self.items).into_iter()
    }
}

#[cfg(test)]
#[path = "arrive_tests.rs"]
mod tests;
