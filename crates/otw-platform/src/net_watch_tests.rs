//! The host's socket watcher tells when something happens to a socket
//! (#2254): no clock decides a test, a missed call only runs into the
//! bound of its wait.

use super::*;
use std::io::Write;
use std::net::{TcpListener, TcpStream};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

static CALLS: Mutex<u64> = Mutex::new(0);
static CALLED: Condvar = Condvar::new();
/// One test at a time: they count the same hook's calls.
static ONE: Mutex<()> = Mutex::new(());

fn alone() -> std::sync::MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn hook() {
    *CALLS.lock().unwrap() += 1;
    CALLED.notify_all();
}

fn calls() -> u64 {
    *CALLS.lock().unwrap()
}

/// Wait until the hook has been called more than `seen` times; whether
/// it was (false only after a long bound).
fn called_after(seen: u64) -> bool {
    let guard = CALLS.lock().unwrap();
    let (guard, _) = CALLED.wait_timeout_while(guard, Duration::from_secs(20), |calls| *calls <= seen).unwrap();
    *guard > seen
}

/// A connected pair on the loopback.
fn pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let near = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (far, _) = listener.accept().unwrap();
    (near, far)
}

#[test]
fn data_that_comes_for_a_watched_socket_calls_the_hook() {
    if !cfg!(any(target_os = "linux", target_os = "android", target_os = "macos")) {
        return;
    }
    let _alone = alone();
    let (near, mut far) = pair();
    let before = calls();
    watch(&near, hook);
    assert!(told(), "the watcher is up");
    // (A connected socket has room to send: said once as it is added.)
    assert!(called_after(before), "the socket's state as it was added is told");
    let seen = calls();
    far.write_all(b"x").unwrap();
    assert!(called_after(seen), "the byte that came is told");
}

#[test]
fn a_connection_that_comes_for_a_watched_listener_calls_the_hook() {
    if !cfg!(any(target_os = "linux", target_os = "android", target_os = "macos")) {
        return;
    }
    let _alone = alone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    watch(&listener, hook);
    let seen = calls();
    let _client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    assert!(called_after(seen), "the connection waiting to be accepted is told");
}
