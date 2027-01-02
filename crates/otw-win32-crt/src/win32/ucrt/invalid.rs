//! The C runtime's invalid-parameter handler (#2424), as Windows
//! answered `inv2424.c` (testdata/inv2424-windows.txt and the two
//! widths' own lines): the one path every function of the runtime takes
//! when it finds an argument it refuses.
//!
//! What Windows does:
//!
//! - The UCRT sets errno first (EINVAL, ERANGE or EBADF, as the function
//!   says), then calls the handler: the thread's
//!   (`_set_thread_local_invalid_parameter_handler`) when the thread has
//!   one, else the process's (`_set_invalid_parameter_handler`). The
//!   handler gets `(NULL, NULL, NULL, 0, 0)`: the expression, function,
//!   file and line are a debug runtime's. When it returns, the function
//!   answers its failure (errno as the handler left it).
//! - A program with no handler ends there: a fast fail
//!   (`__fastfail(FAST_FAIL_INVALID_ARG)`, code 5), exit code 0xC0000409,
//!   which no exception handler, vectored handler or unhandled-exception
//!   filter of the program sees.
//! - Most functions set errno before the handler runs; strtol and its
//!   kin, the streams' character functions and a few more set it after
//!   (the handler reads 0).
//! - `_invalid_parameter_noinfo()` is that path, called by a program's
//!   own code (the inline parts of the C++ library); a release UCRT
//!   does not export `_invalid_parameter`.
//!   `_invalid_parameter_noinfo_noreturn()` and `_invoke_watson(...)`
//!   end the program with the same fast fail, handler or not: the first
//!   after it called the handler, the second with none called.
//! - Each `set` answers the handler before; a new thread has none of its
//!   own.
//! - MSVCRT.DLL has no handler to set: its functions answer the failure
//!   and errno with nothing called and the program going on.
//!
//! Only the cases measured to call the handler come here: a function
//! Windows lets answer EINVAL quietly (`strtol("99999999999")`'s ERANGE,
//! `_strdup(NULL)`, `fopen` of a file that is not there, ...) sets errno
//! itself.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashSet;

use super::*;

/// The exit code of a program the runtime ended for an invalid parameter
/// (STATUS_STACK_BUFFER_OVERRUN, what a fast fail leaves).
pub(crate) const FAST_FAIL: u32 = 0xC000_0409;

pub(super) fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "_get_invalid_parameter_handler" | "_get_thread_local_invalid_parameter_handler" | "_invalid_parameter_noinfo"
        | "_invalid_parameter_noinfo_noreturn" => 0,
        "_set_invalid_parameter_handler" | "_set_thread_local_invalid_parameter_handler" => 1,
        "_invoke_watson" => 5,
        _ => return None,
    })
}

/// Whose call the thread is in, said until this is dropped, then what was
/// said before it: MSVCRT.DLL's functions ([`msvcrt`]) have no handler.
/// The mark is the calling thread's, and each call of the program's own
/// ([`program_call`]) starts without it: one made from a callback of an
/// MSVCRT function (`qsort`'s comparison) is not MSVCRT's (#2481).
pub(crate) struct Mark<'a> {
    ctx: &'a ApiContext,
    thread: u32,
    before: bool,
}

impl Drop for Mark<'_> {
    fn drop(&mut self) {
        set(self.ctx, self.thread, self.before);
    }
}

/// Say whether `thread`'s call is MSVCRT's; what was said before. (Not
/// through `state`: every call of the program comes here, and the runtime's
/// first look at its state, which takes the descriptors its parent gave,
/// is not to be made by one that is none of the runtime's.)
pub(crate) fn set(ctx: &ApiContext, thread: u32, msvcrt: bool) -> bool {
    let mut shared = ctx.shared.borrow_mut();
    if msvcrt {
        !shared.ext.get_mut::<hooks::CrtProcessState>().ucrt.invalid.msvcrt.insert(thread)
    } else {
        shared.ext.find_mut::<hooks::CrtProcessState>().is_some_and(|c| c.ucrt.invalid.msvcrt.remove(&thread))
    }
}

/// `thread`'s calls made while the answer lives are MSVCRT.DLL's.
pub(crate) fn msvcrt(ctx: &ApiContext, thread: u32) -> Mark<'_> {
    let before = set(ctx, thread, true);
    state(ctx, |_| ());
    Mark { ctx, thread, before }
}

/// The program's own call on `thread`, from whatever call of OTW's.
#[cfg(test)]
pub(crate) fn program_call(ctx: &ApiContext, thread: u32) -> Mark<'_> {
    Mark { ctx, thread, before: set(ctx, thread, false) }
}

/// Whether the call being served is MSVCRT.DLL's.
pub(crate) fn is_msvcrt(ctx: &ApiContext, memory: &dyn GuestMemory) -> bool {
    let thread = memory.current_thread();
    ctx.shared.borrow().ext.find::<hooks::CrtProcessState>().is_some_and(|c| c.ucrt.invalid.msvcrt.contains(&thread))
}

/// The handlers and what became of the process.
#[derive(Debug, Default)]
pub(super) struct Invalid {
    /// `_set_invalid_parameter_handler`'s handler, the process's (#2003:
    /// GLib pushes and pops one and checks what it gets back).
    process: u64,
    /// `_set_thread_local_invalid_parameter_handler`'s, by thread.
    threads: HashMap<u32, u64>,
    /// An invalid parameter with no handler: the process ends when the
    /// call returns ([`ended`]).
    ending: bool,
    /// The UCRT's start-up refused `lpReserved2` before `main` (#2907).
    start_up: bool,
    /// That end has been said on the diagnostic output.
    reported: bool,
    /// The threads whose call being served is MSVCRT.DLL's.
    msvcrt: HashSet<u32>,
}

impl Invalid {
    /// A thread has ended: its handler goes.
    pub(super) fn thread_exited(&mut self, thread: u32) {
        self.threads.remove(&thread);
    }

    pub(super) fn in_ucrt(&self) -> bool {
        self.msvcrt.is_empty()
    }

    pub(super) fn end_start_up(&mut self) {
        self.ending = true;
        self.start_up = true;
    }

    pub(super) fn take_reported(&mut self) -> bool {
        core::mem::replace(&mut self.reported, true)
    }
}

/// The handler of the calling thread: its own, else the process's; 0 for
/// none.
fn handler(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u64 {
    let thread = memory.current_thread();
    state(ctx, |s| s.invalid.threads.get(&thread).copied().filter(|&own| own != 0).unwrap_or(s.invalid.process))
}

/// The handler called (a release runtime gives it three NULLs and two
/// zeros), or the process marked to end. Not for MSVCRT.DLL, which has
/// none.
pub(crate) fn report(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if is_msvcrt(ctx, memory) || state(ctx, |s| s.invalid.start_up) {
        return;
    }
    match handler(ctx, memory) {
        0 => state(ctx, |s| s.invalid.ending = true),
        handler => {
            memory.call_guest_at(handler, &[0; 5]);
        }
    }
}

/// A function refuses an argument: errno is `errno`, then the handler
/// runs (or the process is marked to end, [`ended`]). The caller goes on
/// to answer its failure.
pub(crate) fn parameter(ctx: &ApiContext, memory: &mut dyn GuestMemory, errno: u32) {
    set_errno(ctx, memory, errno);
    report(ctx, memory);
}

/// [`parameter`] for the functions that call the handler before they
/// set errno (the probe's `eih=0`: strtol and its kin, the streams'
/// character functions).
pub(crate) fn parameter_first(ctx: &ApiContext, memory: &mut dyn GuestMemory, errno: u32) {
    report(ctx, memory);
    set_errno(ctx, memory, errno);
}

/// [`parameter`] for a function that answers the error it sets.
pub(crate) fn refused(ctx: &ApiContext, memory: &mut dyn GuestMemory, errno: u32) -> u64 {
    parameter(ctx, memory, errno);
    u64::from(errno)
}

/// The answer of a bounded copy (`secure_copy` and its kin): EINVAL and
/// ERANGE went through the handler, 0 and STRUNCATE did not.
pub(crate) fn copied(ctx: &ApiContext, memory: &mut dyn GuestMemory, answer: u32) -> u64 {
    if answer == EINVAL || answer == ERANGE {
        parameter(ctx, memory, answer);
    }
    u64::from(answer)
}

/// `outcome` of a runtime call, or the process's end when an invalid
/// parameter had no handler to go to.
pub(crate) fn ended(ctx: &ApiContext, name: &str, outcome: Option<ApiOutcome>) -> Option<ApiOutcome> {
    let outcome = outcome?;
    let (ending, start_up) = state(ctx, |s| {
        if !s.invalid.in_ucrt() {
            (false, false)
        } else {
            (s.invalid.ending, s.invalid.start_up)
        }
    });
    if !start_up && (outcome.exit_code.is_some() || !ending) {
        return Some(outcome);
    }
    if !state(ctx, |s| s.invalid.take_reported()) {
        if start_up {
            eprintln!("{}", crate::win32::sync::startup_note(ctx));
        }
        eprintln!("[ucrt] {name}: an invalid parameter and no handler set: the program ends ({FAST_FAIL:#x})");
    }
    Some(ApiOutcome { exit_code: Some(FAST_FAIL), ..outcome })
}

pub(super) fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let value = match name {
        "_set_invalid_parameter_handler" => state(ctx, |s| core::mem::replace(&mut s.invalid.process, arg(0))),
        "_get_invalid_parameter_handler" => state(ctx, |s| s.invalid.process),
        "_set_thread_local_invalid_parameter_handler" => {
            let thread = memory.current_thread();
            state(ctx, |s| s.invalid.threads.insert(thread, arg(0)).unwrap_or(0))
        }
        "_get_thread_local_invalid_parameter_handler" => {
            let thread = memory.current_thread();
            state(ctx, |s| s.invalid.threads.get(&thread).copied().unwrap_or(0))
        }
        "_invalid_parameter_noinfo" => {
            report(ctx, memory);
            0
        }
        _ => {
            // (The first calls the handler before it ends the program;
            // `_invoke_watson` calls none.)
            if name == "_invalid_parameter_noinfo_noreturn" {
                let handler = handler(ctx, memory);
                if handler != 0 && !is_msvcrt(ctx, memory) {
                    memory.call_guest_at(handler, &[0; 5]);
                }
            }
            eprintln!("[ucrt] {name}(): the program ends ({FAST_FAIL:#x})");
            return Some(ApiOutcome { exit_code: Some(FAST_FAIL), ..ApiOutcome::wide(0, count) });
        }
    };
    Some(ApiOutcome::wide(value, count))
}
