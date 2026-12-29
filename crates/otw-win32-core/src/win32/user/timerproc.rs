//! A timer's procedure, called by DispatchMessage for its WM_TIMER.
//!
//! As on Windows (`msg2392.c` timers, `timer2625.c`, #2625) DispatchMessage
//! takes every exception raised in it: the vectored handlers and the
//! procedure's own frames are asked first, then its frames are unwound and
//! DispatchMessage answers 0. No frame round DispatchMessage, and not the
//! top-level filter, is asked. An access violation, a debug break, a stack
//! overflow and a C++ exception are all taken; one raised in a `__finally`
//! of the procedure too, and one of a window procedure it sent a message
//! to. `SetUserObjectInformation(GetCurrentProcess(),
//! UOI_TIMERPROC_EXCEPTION_SUPPRESSION, FALSE)` turns that off for the
//! process. An exception in a window procedure DispatchMessage calls is
//! not taken.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::GuestMemoryAt;

/// SetUserObjectInformation's index for it (a BOOL).
pub const UOI_TIMERPROC_EXCEPTION_SUPPRESSION: u32 = 7;

const ERROR_INVALID_FUNCTION: u32 = 1;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NOACCESS: u32 = 998;

/// Call the timer's procedure at `procedure`: what DispatchMessage answers.
pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, procedure: u32, args: &[u64]) -> u32 {
    let passes = ctx.shared.borrow().seh.timerproc_exceptions_pass;
    let result = if passes {
        memory.call_guest_wide(procedure, args)
    } else if memory.ptr_size() == 8 {
        crate::win32::seh64::call_guarded(ctx, memory, procedure, args)
    } else {
        crate::kernel::eh::call_guarded(memory, procedure, args)
    };
    result.unwrap_or(0) as u32
}

/// SetUserObjectInformation of [`UOI_TIMERPROC_EXCEPTION_SUPPRESSION`]:
/// only GetCurrentProcess's own handle (not one OpenProcess gave, nor
/// another object's) and only a BOOL. Its last error when it fails.
pub fn set_suppression(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, buffer: u64, size: u32) -> Result<(), u32> {
    if object != u32::MAX || size != 4 {
        return Err(ERROR_INVALID_PARAMETER);
    }
    // (Windows reads the buffer in the program's own call: a NULL one is
    // an access violation there.)
    let value = memory.read_u32_at(buffer).filter(|_| buffer != 0).ok_or(ERROR_NOACCESS)?;
    ctx.shared.borrow_mut().seh.timerproc_exceptions_pass = value == 0;
    Ok(())
}

/// GetUserObjectInformation of it: there is none. FALSE, with this last
/// error in a 64-bit program, which gets a length needed of 0 as well; a
/// 32-bit one has both left as they were (None).
pub fn get_suppression(memory: &mut dyn GuestMemory, object: u32, needed: u64) -> Option<u32> {
    if memory.ptr_size() != 8 {
        return None;
    }
    if needed != 0 {
        let _ = memory.write_u32_at(needed, 0);
    }
    Some(if object == u32::MAX { ERROR_INVALID_FUNCTION } else { ERROR_INVALID_PARAMETER })
}
