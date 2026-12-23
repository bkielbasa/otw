//! WaitNamedPipe (#1577). As measured on Windows (`pipe1518.c` round
//! w1577, Server 2025 and 2022, x64 and x86 alike):
//!
//! - A name no instance has: ERROR_FILE_NOT_FOUND (2) at once.
//! - An instance listening: TRUE at once.
//! - All instances busy (a client connected), disconnected
//!   (DisconnectNamedPipe, no ConnectNamedPipe yet) or closing (their
//!   client closed, not yet disconnected): it waits for one to listen, a
//!   new instance (CreateNamedPipe) or a ConnectNamedPipe, and is then
//!   TRUE; else, its timeout out, FALSE with ERROR_SEM_TIMEOUT (121).
//!   NMPWAIT_USE_DEFAULT_WAIT (0) waits the default timeout the pipe was
//!   made with (300 ms if given so, 50 ms for 0), NMPWAIT_WAIT_FOREVER
//!   for good. Every instance closing meanwhile ends it with 2 at once.
//!
//! The waiting thread comes off the CPU until an instance listens or the
//! name goes (`over`, looked at when a pipe changes: `kobj::notify`), or
//! waits where it stands, woken by the same change, never by napping.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const ERROR_SEM_TIMEOUT: u32 = 121;
const NMPWAIT_WAIT_FOREVER: u32 = u32::MAX;
const NMPWAIT_USE_DEFAULT_WAIT: u32 = 0;
/// What a pipe made with a default timeout of 0 waits.
const DEFAULT_TIMEOUT_MS: u32 = 50;

/// The waits under way: process, thread, the name, when they time out
/// (none: never). A call made again after its thread came off the CPU
/// finds its own.
type Waiting = (u32, u32, String, Option<std::time::Instant>);

static WAITING: std::sync::Mutex<Vec<Waiting>> = std::sync::Mutex::new(Vec::new());

fn waits() -> std::sync::MutexGuard<'static, Vec<Waiting>> {
    WAITING.lock().unwrap_or_else(|p| p.into_inner())
}

/// What a wait for `name` ends with now: TRUE when an instance listens,
/// ERROR_FILE_NOT_FOUND when none is there; None while it waits.
fn now(name: &str) -> Option<Result<(), u32>> {
    kobj::with(|k| {
        if k.listening_pipe(name).is_some() {
            Some(Ok(()))
        } else if !k.pipe_exists(name) {
            Some(Err(ERROR_FILE_NOT_FOUND))
        } else {
            None
        }
    })
}

/// The default timeout of `name`'s first instance.
fn default_timeout(name: &str) -> u32 {
    let ms = kobj::with(|k| k.pipes.iter().filter(|(_, p)| p.name == name && !p.closed[0]).min_by_key(|(&id, _)| id).map_or(0, |(_, p)| p.timeout));
    if ms == 0 { DEFAULT_TIMEOUT_MS } else { ms }
}

/// WaitNamedPipe of `name` (its key), `timeout` ms: Some(result), or None
/// when its thread came off the CPU (the call is made again).
pub(super) fn wait(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, timeout: u32) -> Option<Result<(), u32>> {
    let (pid, thread) = (pid(ctx), memory.current_thread());
    let name = name.to_ascii_lowercase();
    let deadline = {
        let w = waits();
        match w.iter().position(|(p, t, n, _)| *p == pid && *t == thread && *n == name) {
            Some(at) => w[at].3,
            None => {
                drop(w);
                if let Some(result) = now(&name) {
                    return Some(result);
                }
                let ms = match timeout {
                    NMPWAIT_USE_DEFAULT_WAIT => default_timeout(&name),
                    ms => ms,
                };
                let deadline = (ms != NMPWAIT_WAIT_FOREVER).then(|| std::time::Instant::now() + std::time::Duration::from_millis(u64::from(ms)));
                let mut w = waits();
                w.retain(|(p, t, _, _)| *p != pid || *t != thread);
                w.push((pid, thread, name.clone(), deadline));
                deadline
            }
        }
    };
    let done = |result| {
        waits().retain(|(p, t, _, _)| *p != pid || *t != thread);
        Some(result)
    };
    if let Some(result) = now(&name) {
        return done(result);
    }
    let left = deadline.map(|d| d.saturating_duration_since(std::time::Instant::now()));
    if left.is_some_and(|left| left.is_zero()) {
        return done(Err(ERROR_SEM_TIMEOUT));
    }
    let ms = left.map_or(u32::MAX, |left| left.as_millis().clamp(1, u128::from(u32::MAX - 1)) as u32);
    if sync::off_cpu_for_pipe(ctx, memory, ms) {
        return None;
    }
    match turn::wait_in_place(ctx, memory, deadline, || now(&name).is_some()) {
        Some(true) => done(now(&name).unwrap_or(Err(ERROR_SEM_TIMEOUT))),
        Some(false) => done(Err(ERROR_SEM_TIMEOUT)),
        None => done(Err(ERROR_OPERATION_ABORTED)),
    }
}

/// Whether thread `thread` of `pid`, off the CPU in a WaitNamedPipe, may
/// go on: an instance listens, or none is there.
pub(super) fn over(pid: u32, thread: u32) -> bool {
    let name = waits().iter().find(|(p, t, _, _)| *p == pid && *t == thread).map(|(_, _, n, _)| n.clone());
    name.is_some_and(|name| now(&name).is_some())
}

/// Whether thread `thread` of `pid` waits in WaitNamedPipe (a test's look).
#[cfg(test)]
pub(super) fn is_waiting(pid: u32, thread: u32) -> bool {
    waits().iter().any(|(p, t, _, _)| *p == pid && *t == thread)
}

/// Whether a thread of `pid` waits in WaitNamedPipe.
pub(super) fn waiting(pid: u32) -> bool {
    waits().iter().any(|(p, _, _, _)| *p == pid)
}
