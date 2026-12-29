//! The thread pool's I/O objects (#2705, ImageGlass 10): CreateThreadpoolIo,
//! StartThreadpoolIo, CancelThreadpoolIo, WaitForThreadpoolIoCallbacks and
//! CloseThreadpoolIo, as measured by `scripts/windows-oracle/tpio2705.c`:
//!
//! - CreateThreadpoolIo binds the file, pipe end or socket to the pool as
//!   BindIoCompletionCallback does, once, and is refused the handles that
//!   is. A NULL handle or callback raises STATUS_INVALID_PARAMETER in the
//!   caller.
//! - Each I/O is announced (StartThreadpoolIo); its packet takes one
//!   announcement and calls `callback(instance, context, OVERLAPPED,
//!   Win32 error, bytes, io)` on a thread of the pool's. A packet with no
//!   announcement left calls nothing.
//! - An I/O that posts no packet (it failed at once, or was done at once
//!   with FILE_SKIP_COMPLETION_PORT_ON_SUCCESS) keeps its announcement
//!   until CancelThreadpoolIo takes it back.
//! - WaitForThreadpoolIoCallbacks waits for the announcements left and the
//!   callbacks under way; with fCancelPendingCallbacks it takes the
//!   announcements back, whose I/O then calls nothing, and waits for the
//!   callbacks under way alone.
//! - CloseThreadpoolIo comes back at once; the I/O announced before it
//!   still calls back.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::{bind, busy, cancel_pending, close, done, new_object, pools, set_error, submit_as, wait_idle};
use super::{ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory};

const STATUS_INVALID_PARAMETER: u32 = 0xC000_000D;

/// What marks a key of the pool's port as an I/O object's: no address of a
/// program's, which BindIoCompletionCallback's keys are.
const IO_KEY: u64 = 1 << 63;

/// The I/O objects not yet forgotten, by the keys of their files (never
/// given twice: a file stays bound after its object is gone).
#[derive(Debug, Default)]
pub(super) struct Ios {
    objects: HashMap<u64, Io>,
    last: u64,
}

#[derive(Clone, Copy, Debug)]
struct Io {
    /// The TP_IO, a thread-pool object (`Pool::objects`).
    at: u32,
    /// The I/O announced whose packets have not come.
    announced: u32,
}

impl Ios {
    /// The object at `at` is gone.
    pub(super) fn forget(&mut self, at: u32) {
        self.objects.retain(|_, io| io.at != at);
    }

    /// Whether the object at `at` is an I/O object.
    pub(super) fn contains(&self, at: u32) -> bool {
        self.objects.values().any(|io| io.at == at)
    }
}

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "StartThreadpoolIo" | "CancelThreadpoolIo" | "CloseThreadpoolIo" => 1,
        "WaitForThreadpoolIoCallbacks" => 2,
        "CreateThreadpoolIo" => 4,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let io = arg(0) as u32;
    match name {
        // (file, callback, context, environment)
        "CreateThreadpoolIo" => {
            if io == 0 || arg(1) == 0 {
                return Some(crate::win32::waits::raise_code_in_call(ctx, memory, STATUS_INVALID_PARAMETER, 0, &[], 0, count));
            }
            let env = pools::environment(ctx, memory, arg(3));
            let made = match env {
                Some(env) => create(ctx, memory, io, arg(1), arg(2), env),
                None => {
                    set_error(ctx, ERROR_INVALID_PARAMETER);
                    0
                }
            };
            return Some(ApiOutcome::wide(u64::from(made), count));
        }
        "StartThreadpoolIo" => {
            if with(ctx, io, |io| io.announced += 1).is_some() {
                busy(ctx, memory, io); // guard: values (OTW's own block, under 4 GiB)
            }
        }
        "CancelThreadpoolIo" => take_back(ctx, memory, io, false),
        // (io, fCancelPendingCallbacks)
        "WaitForThreadpoolIoCallbacks" => {
            if arg(1) as u32 != 0 {
                take_back(ctx, memory, io, true);
                cancel_pending(ctx, memory, io); // guard: values (OTW's own block, under 4 GiB)
            }
            wait_idle(ctx, memory, io);
        }
        _ => close(ctx, memory, io), // guard: values (OTW's own block, under 4 GiB)
    }
    Some(ApiOutcome::wide(0, count))
}

/// The I/O object at `at`, if there is one.
fn with<R>(ctx: &ApiContext, at: u32, change: impl FnOnce(&mut Io) -> R) -> Option<R> {
    ctx.shared.borrow_mut().timer_queues.ios.objects.values_mut().find(|io| io.at == at).map(change)
}

/// An I/O object for `file`, or 0 and the last error.
fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, file: u32, callback: u64, context: u64, env: pools::Env) -> u32 {
    let key = {
        let ios = &mut ctx.shared.borrow_mut().timer_queues.ios;
        ios.last += 1;
        IO_KEY | ios.last
    };
    let Some(at) = ctx.shared.borrow_mut().heap.alloc(16) else {
        set_error(ctx, ERROR_NOT_ENOUGH_MEMORY);
        return 0;
    };
    if !bind(ctx, memory, file, key) {
        ctx.shared.borrow_mut().heap.free(at);
        return 0;
    }
    let before = ctx.shared.borrow().last_error;
    let _ = memory.write_bytes(at, &[0; 16]);
    new_object(ctx, memory, at, callback, context, true, env);
    ctx.shared.borrow_mut().timer_queues.ios.objects.insert(key, Io { at, announced: 0 });
    set_error(ctx, before);
    at
}

/// The last I/O announced (or `all`) is none after all.
pub(super) fn take_back(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u32, all: bool) {
    let taken = with(ctx, at, |io| {
        let taken = if all { io.announced } else { io.announced.min(1) };
        io.announced -= taken;
        taken
    });
    for _ in 0..taken.unwrap_or(0) {
        done(ctx, memory, at); // guard: values (OTW's own block, under 4 GiB)
    }
}

/// A packet of the pool's port: whether `key` is an I/O object's, whose
/// callback it then calls for the I/O that ended with the NTSTATUS
/// `status`.
pub(super) fn completed(ctx: &ApiContext, memory: &mut dyn GuestMemory, key: u64, status: u32, bytes: u32, overlapped: u64) -> bool {
    if key & IO_KEY == 0 {
        return false;
    }
    let found = {
        let mut shared = ctx.shared.borrow_mut();
        let queues = &mut shared.timer_queues;
        let announced = queues.ios.objects.get_mut(&key).filter(|io| io.announced != 0).map(|io| {
            io.announced -= 1;
            io.at
        });
        // (Closed or not.)
        announced.and_then(|at| queues.pool.objects.get(&at).map(|object| (at, object.callback, object.context)))
    };
    if let Some((at, callback, context)) = found {
        let error = if status == 0 { 0 } else { crate::win32::nt::dos_error(status) };
        // (The callback counts as under way before the I/O no longer does.)
        submit_as(ctx, memory, callback, &[0, context, overlapped, u64::from(error), u64::from(bytes), u64::from(at)], at, false);
        done(ctx, memory, at); // guard: values (OTW's own block, under 4 GiB)
    }
    true
}
