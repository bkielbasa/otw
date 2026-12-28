//! `_beginthread`, `quick_exit` and the exception state the UCRT keeps
//! for the C++ runtime (#2257), as Windows answered `conf2256.c`
//! (testdata/conf2256-windows-x64.txt and -x86, `threads`) and as
//! documented:
//!
//! - `_beginthread(start, stack size, argument)`: a thread running
//!   `start(argument)`; its handle, or -1 with errno EINVAL for a NULL
//!   start. `_endthread()` ends the calling thread.
//! - `quick_exit(code)` ends the process without running the `atexit`
//!   functions; `_crt_at_quick_exit(function)` registers one for it (0).
//!   OTW keeps the registration but does not call the function.
//! - `_set_se_translator(function)` gives the translator set before
//!   (NULL at first). OTW keeps it; structured exceptions are not
//!   translated through it.
//! - `__current_exception`, `__current_exception_context` and
//!   `__processing_throw` give the address of the thread's exception
//!   record pointer, context pointer and count of throws in progress,
//!   which the C++ runtime (vcruntime140) reads and writes: zero until
//!   something is thrown.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_endthread" | "__current_exception" | "__current_exception_context" | "__processing_throw" => 0,
        "quick_exit" | "_crt_at_quick_exit" | "_set_se_translator" => 1,
        "_beginthread" => 3,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let pointer = memory.ptr_size();
    let value: u64 = match name {
        "_beginthread" => {
            if arg(0) == 0 {
                invalid::parameter(ctx, memory, EINVAL);
                u64::MAX >> (64 - 8 * pointer)
            } else {
                // (security, stack, start, argument, flags, &id)
                super::call(ctx, memory, "_beginthreadex", &[0, arg(1), arg(0), arg(2), 0, 0]).and_then(|o| o.wide).filter(|&handle| handle != 0).unwrap_or(u64::MAX >> (64 - 8 * pointer))
            }
        }
        "_endthread" => {
            return super::call(ctx, memory, "_endthreadex", &[0]).map(|o| ApiOutcome { arg_count: count, ..o });
        }
        "quick_exit" => {
            return super::call(ctx, memory, "_exit", &[arg(0)]).map(|o| ApiOutcome { arg_count: count, ..o });
        }
        "_crt_at_quick_exit" => {
            let slot = static_block(ctx, memory, "at_quick_exit", 8);
            let _ = memory.write_ptr(slot, arg(0));
            0
        }
        "_set_se_translator" => {
            let slot = static_block(ctx, memory, "se_translator", 8);
            let before = memory.read_ptr(slot).unwrap_or(0);
            let _ = memory.write_ptr(slot, arg(0));
            before
        }
        "__current_exception" | "__current_exception_context" | "__processing_throw" => {
            // (One per thread.)
            let key = format!("{name}:{}", memory.current_thread());
            u64::from(static_block(ctx, memory, &key, 8))
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}
