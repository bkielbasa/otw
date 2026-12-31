//! A thread that ends inside a callback (#2655): ExitThread and what ends
//! in it (`_endthreadex`, FreeLibraryAndExitThread, RtlExitUserThread), and
//! TerminateThread, called by a window procedure, an enumeration's or a
//! thread pool's function, an APC, a DllMain.
//!
//! On Windows (`scripts/windows-oracle/leave2655.c`) the thread is gone
//! there and then, from under every call of the system's it was in. Those
//! calls are OTW's own code here, on the thread's host stack, and hold
//! things: a hook marked as running, a message being carried out, a
//! structure copied for the callback. So the thread is marked
//! (`kernel::terminate`) and its runner takes it out of its callbacks one
//! after the other, none of the program's code running any more: each call
//! gets no answer from its callback, lets go of what it holds and returns
//! into the next. At its top level the thread ends as any other.
//!
//! What a call does for *others* once its callback has returned, it must
//! not do for one that never returned: [`leaving`] says so (a message's
//! sender is let go by the thread's end, an INIT_ONCE stays begun).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Whether the running thread is on its way out of its callbacks: the one
/// just made did not return and never will.
pub fn leaving(memory: &dyn GuestMemory) -> bool {
    crate::kernel::terminate::code_of(memory.current_thread()).is_some()
}

/// ExitThread(`code`) by the running thread, the DLLs told: if it is
/// inside a callback it leaves all of them and ends, once this call
/// returns. False when it is in none, or is the process's last thread and
/// its first: the process then ends here.
pub(super) fn leave_callbacks(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) -> bool {
    let thread = memory.current_thread();
    let first = is_main_thread(ctx, thread);
    if memory.callback_levels().is_empty() || (first && alone(memory)) {
        return false;
    }
    if first {
        ctx.shared.borrow_mut().sync.first_leaves = true;
    }
    crate::kernel::terminate::mark(thread, code);
    true
}

/// The process's first thread ends at its top level, with `code`, its
/// runner says: it was ended by TerminateThread, or left its callbacks
/// ([`leave_callbacks`]). The process's exit code, once no thread is left.
pub fn first_thread_ended(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32) -> u32 {
    // (It waits here for the others: it is not on its way out any more.)
    crate::kernel::terminate::forget(memory.current_thread());
    let left = core::mem::take(&mut ctx.shared.borrow_mut().sync.first_leaves);
    let last = first_thread_ends(ctx, memory, code);
    if left {
        last_thread_left(ctx, memory);
    }
    last
}

/// The last thread's ExitThread ends the process as ExitProcess does: the C
/// run-time's buffers are written (Windows: the stream's and stdout's text
/// after the worker that ended last, probe999.c `end1019`, #1019). Not when
/// it was ended from outside meanwhile.
pub(super) fn last_thread_left(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    if !memory.stopping() {
        crate::win32::dlls::registry::crt().flush_streams(ctx, memory);
        crate::win32::crt_base::flush_stderr();
        crate::win32::mapped_file::process_exiting(ctx, memory);
    }
}
