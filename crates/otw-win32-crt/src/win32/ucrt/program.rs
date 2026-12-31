//! The program's path through a pointer, and the error mode (#2480), as
//! Windows answered `inv2424.c` and `crt2480.c`
//! (testdata/inv2424-windows.txt, crt2480-windows.txt):
//!
//! - `_get_pgmptr(&path)` and `_get_wpgmptr(&path)` put `_pgmptr` and
//!   `_wpgmptr` where they are told and answer 0; a NULL pointer is
//!   EINVAL through the invalid-parameter handler.
//! - `_set_error_mode(mode)`: 0 (the default), 1 (to stderr) and 2 (a
//!   message box) become the mode and the one before is the answer; 3
//!   only reports it. Any other is EINVAL through the handler and -1.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_get_pgmptr" | "_get_wpgmptr" | "_set_error_mode" | "_configthreadlocale" => 1,
        _ => return None,
    })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        // Whether setlocale changes this thread's locale alone (#2390,
        // `threadlocale`; the modes there are, `invalid_rules` saw to).
        "_configthreadlocale" => {
            let thread = memory.current_thread();
            u64::from(state(ctx, |s| s.locales.configure(thread, arg(0) as i32)))
        }
        "_set_error_mode" => {
            let block = static_block(ctx, memory, "error mode", 4);
            let before = u64::from(memory.read_u32(block).unwrap_or(0));
            match arg(0) as u32 {
                mode @ 0..=2 => {
                    let _ = memory.write_u32(block, mode);
                    before
                }
                3 => before,
                _ => {
                    invalid::parameter(ctx, memory, EINVAL);
                    u64::from(u32::MAX)
                }
            }
        }
        _ => {
            if arg(0) == 0 {
                invalid::refused(ctx, memory, EINVAL)
            } else {
                let variable = if name == "_get_pgmptr" { "__p__pgmptr" } else { "__p__wpgmptr" };
                let slot = answer(ctx, memory, variable, &[]);
                let path = memory.read_ptr_at(slot).unwrap_or(0);
                let _ = memory.write_ptr_at(arg(0), path);
                0
            }
        }
    };
    Some(ApiOutcome::wide(value, count))
}
