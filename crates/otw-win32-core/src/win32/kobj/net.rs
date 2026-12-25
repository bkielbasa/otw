//! Socket activity: what wakes the threads that wait for sockets (#2254).
//!
//! A socket is not one of the objects here: it is the host's (the hosted
//! runner) or the kernel's network stack's (bare metal), and neither told
//! OTW when one became readable or writable, so every wait for a socket
//! looked again every millisecond or two. Now whatever sees a socket
//! change says so here: the hosted runner's watcher of its host sockets
//! (`platform::net_watch`), the bare-metal kernel's network stack, and
//! the network leaf itself where its own call changes what another
//! thread's wait sees (a close, a cancel). It says only that something
//! happened, not to which socket: each waiter looks at its own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{count, unpark_picked, KEY_SOCKET, KEY_SOCKET_WAIT};
use std::sync::atomic::{AtomicU64, Ordering};

/// How many times something happened to a socket.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The count of socket activity now. A wait reads it before it looks at
/// its sockets and sleeps only while it is still the same
/// (`sync::wait_in_place`): what happens between its look and its sleep
/// is not lost.
pub fn socket_generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

/// Something happened to a socket: every thread waiting in a socket call
/// of its own looks again (`KEY_SOCKET_WAIT`), and one waiting thread of
/// each process whose leaf watches sockets (`KEY_SOCKET`) runs the leaf's
/// poll for its process, which wakes by key whoever waits for what it
/// finds.
pub fn socket_activity() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    let n = unpark_picked(|registry, unpark| {
        for ((_, key), parkers) in registry.iter() {
            match *key {
                KEY_SOCKET => {
                    if let Some(parker) = parkers.first() {
                        unpark(parker);
                    }
                }
                KEY_SOCKET_WAIT => parkers.iter().for_each(&mut *unpark),
                _ => {}
            }
        }
    });
    count(2, n as u64);
}
