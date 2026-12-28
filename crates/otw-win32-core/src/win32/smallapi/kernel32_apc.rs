//! QueueUserAPC2(routine, thread, data, flags), as Windows did it in
//! `kern2260.c` (section `apc`, #2260):
//!
//! - No flag: QueueUserAPC's call, on the thread's next alertable wait
//!   (NULL for the routine is taken).
//! - QUEUE_USER_APC_FLAGS_SPECIAL_USER_APC (1): in a 64-bit process the
//!   call is made at once, wherever the thread is, before the ones that
//!   wait for an alertable wait; in a 32-bit one it is
//!   ERROR_NOT_SUPPORTED, whatever the handle. OTW makes a thread's call
//!   to itself so; one to another thread, which would have to be stopped
//!   wherever it is, is ERROR_NOT_SUPPORTED too.
//! - QUEUE_USER_APC_CALLBACK_DATA_CONTEXT (0x10000) gives the routine the
//!   thread's registers: not done, ERROR_NOT_SUPPORTED.
//! - Any other flag is ERROR_INVALID_PARAMETER.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{set_error, whole};
use crate::win32::{apc, kobj, sync, ApiContext, GuestMemory};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_GEN_FAILURE: u32 = 31;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;

const SPECIAL: u32 = 0x1;
const WITH_CONTEXT: u32 = 0x1_0000;
const CURRENT_THREAD: u32 = 0xFFFF_FFFE;

pub fn arg_count(name: &str) -> Option<usize> {
    (name == "QueueUserAPC2").then_some(4)
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let (routine, data) = (whole(ctx, args, 0), whole(ctx, args, 2));
    Some(match queue(ctx, memory, routine, args[1], data, args[3]) {
        Ok(()) => 1,
        Err(error) => {
            set_error(ctx, error);
            0
        }
    })
}

fn queue(ctx: &ApiContext, memory: &mut dyn GuestMemory, routine: u64, handle: u32, data: u64, flags: u32) -> Result<(), u32> {
    if flags & !(SPECIAL | WITH_CONTEXT) != 0 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    let special = flags & SPECIAL != 0;
    if special && memory.ptr_size() != 8 {
        return Err(ERROR_NOT_SUPPORTED);
    }
    let own = memory.current_thread();
    let thread = if handle == CURRENT_THREAD { own } else { sync::thread_of_handle(ctx, handle).ok_or(ERROR_INVALID_HANDLE)? };
    if handle != CURRENT_THREAD && sync::thread_handle_ended(ctx, handle) {
        return Err(ERROR_GEN_FAILURE);
    }
    if flags & WITH_CONTEXT != 0 || (special && thread != own) {
        return Err(ERROR_NOT_SUPPORTED);
    }
    if special {
        apc::make_now(ctx, memory, routine, data);
    } else {
        ctx.shared.borrow_mut().sync.apcs.queue(thread, routine, data);
        // (As QueueUserAPC: the thread's alertable wait ends to make it.)
        sync::wake_key(ctx, kobj::KEY_APC | u64::from(thread));
    }
    Ok(())
}

#[cfg(test)]
#[path = "kernel32_apc_tests.rs"]
mod tests;
