//! A C library call that reads the console or a pipe several times (#2633,
//! #2678): `scanf` of numbers on two lines, `fgets` a character at a time,
//! `_cgets_s`.
//!
//! When its thread comes off the CPU in one of the reads, the whole call
//! is made again. What the reads before gave is kept here, and the call
//! made again gets it from here, read by read, before it reads on. The
//! caller puts back what else it changed (the stream's buffer) when
//! [`whole`] says the thread is off the CPU.

use crate::kernel::syscall::SystemCalls;
#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use crate::win32::{ApiContext, GuestMemory};
use crate::win32::sync::limits;


pub const INFINITE: u32 = 0xFFFF_FFFF;

/// What one read gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Got {
    /// The standard input's bytes (none: its end); None: cancelled.
    Bytes(Option<Vec<u8>>),
    /// A key's character; None: there is no more.
    Char(Option<u16>),
}

/// A call under way, and what its reads gave.
#[derive(Debug, Default)]
pub struct Call {
    pub got: Vec<Got>,
    /// How many of them the call has had since it was made (again).
    pub next: usize,
    /// It runs now (it is not off the CPU).
    pub running: bool,
}

/// Where [`whole`] left the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Left {
    Done,
    /// Off the CPU: it is made again.
    OffCpu,
}

fn calls() -> &'static Mutex<HashMap<(u32, u32), Call>> {
    static CALLS: OnceLock<Mutex<HashMap<(u32, u32), Call>>> = OnceLock::new();
    CALLS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn with<R>(f: impl FnOnce(&mut HashMap<(u32, u32), Call>) -> R) -> R {
    let mut map = calls().lock().unwrap_or_else(|p| p.into_inner());
    f(&mut map)
}

/// Carry out `work`, the C library's `name(args)`, whose reads of the
/// console are one: `work` is told whether this is the call made again.
/// (Within another such call it is that one's.)
pub fn whole<R>(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64], work: impl FnOnce(&mut dyn GuestMemory, bool) -> R) -> (R, Left) {
    let key = (ctx.process_id(), memory.current_thread());
    if with(|calls| calls.get(&key).is_some_and(|call| call.running)) {
        return (work(memory, false), Left::Done);
    }
    let mut told: Vec<u64> = args.to_vec();
    told.extend(name.bytes().map(u64::from));
    limits::limited(ctx, memory, "a C library read", &told, |_| INFINITE, |memory, limit| {
        let again = with(|calls| {
            let call = calls.entry(key).or_default();
            if !limit.again() {
                call.got.clear();
            }
            (call.next, call.running) = (0, true);
            limit.again()
        });
        let result = work(memory, again);
        let off = ctx.shared.borrow().sync.waits_for_thread(key.1);
        with(|calls| match calls.get_mut(&key) {
            Some(call) if off => call.running = false,
            _ => {
                calls.remove(&key);
            }
        });
        if !off {
            crate::win32::dlls::registry::console().end_read(key.0, key.1);
        }
        (result, if off { Left::OffCpu } else { Left::Done })
    })
}

/// Whether the calling thread is inside a [`whole`] call right now.
pub fn is_running(ctx: &ApiContext, thread: u32) -> bool {
    with(|calls| calls.get(&(ctx.process_id(), thread)).is_some_and(|call| call.running))
}

/// What the next read of the calling thread's call gave when the call was
/// made before, if it did.
pub fn again(ctx: &ApiContext, thread: u32) -> Option<Got> {
    with(|calls| {
        let call = calls.get_mut(&(ctx.process_id(), thread)).filter(|call| call.running)?;
        let got = call.got.get(call.next)?.clone();
        call.next += 1;
        Some(got)
    })
}

/// Whether the next read of the calling thread's call is one it made
/// before ([`again`] has it).
pub fn made_before(ctx: &ApiContext, thread: u32) -> bool {
    with(|calls| calls.get(&(ctx.process_id(), thread)).is_some_and(|call| call.running && call.next < call.got.len()))
}

/// A read of the calling thread's call gave `got`: kept in case the call
/// is made again.
pub fn took(ctx: &ApiContext, thread: u32, got: Got) {
    with(|calls| {
        if let Some(call) = calls.get_mut(&(ctx.process_id(), thread)).filter(|call| call.running) {
            call.got.push(got);
            call.next = call.got.len();
        }
    });
}

pub fn has(pid: u32, thread: u32) -> bool {
    with(|calls| calls.contains_key(&(pid, thread)))
}

pub fn clear_thread(pid: u32, thread: u32) {
    with(|calls| { calls.remove(&(pid, thread)); });
}

pub fn clear_process(pid: u32) {
    with(|calls| { calls.retain(|k, _| k.0 != pid); });
}
