//! A callback of the system's that takes every exception raised in it
//! (#2625), in a 64-bit process.
//!
//! DispatchMessage calls a timer's procedure inside an `__except` of its
//! own (`timer2625.c`). OTW's frames have no unwind data, so the walk
//! knows that frame by the callback level it runs at: a dispatch that
//! comes to it ends there, the frames inside the callback are unwound and
//! the callback returns 0. An unwind to a frame further out (a `longjmp`
//! past DispatchMessage) goes through it. The 32-bit one is
//! `kernel::eh::call_guarded`'s.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Call `func(args...)`; an exception it does not handle itself ends it
/// with 0. (On a memory with no registers, a plain call.)
pub fn call_guarded(ctx: &ApiContext, memory: &mut dyn GuestMemory, func: u32, args: &[u64]) -> Option<u64> {
    let Some(regs) = memory.full_registers() else {
        return memory.call_guest_wide(func, args);
    };
    let guard = (memory.current_thread(), reg_sp(memory.is_arm64(), &regs));
    {
        let guards = &mut ctx.shared.borrow_mut().seh.guards;
        // (Levels of the thread at or under this one are over.)
        guards.retain(|&(thread, level)| thread != guard.0 || level > guard.1);
        guards.push(guard);
    }
    let result = memory.call_guest_wide(func, args);
    ctx.shared.borrow_mut().seh.guards.retain(|&at| at != guard);
    result
}

/// Whether the callback of the running thread at `level` is a guarded one.
pub(super) fn guarded(ctx: &ApiContext, memory: &dyn GuestMemory, level: u64) -> bool {
    ctx.shared.borrow().seh.guards.contains(&(memory.current_thread(), level))
}

/// The dispatch of the exception at `record`, whose context is `from`,
/// came to a guarded callback: the frames inside it are unwound (each
/// frame's language handler with the exception's own record, as after the
/// top-level filter) and the callback returns 0. False when the unwind
/// did not come to that callback again (a stack changed meanwhile).
pub(super) fn leave(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, from: (FullRegisters, bool)) -> bool {
    if trace() {
        eprintln!("[eh64] {:#010x} taken by the system: its callback returns 0", rd32(memory, record));
    }
    let flags = rd32(memory, record + 4);
    let _ = memory.write_u32_at(record + 4, flags | EH_UNWINDING);
    let arm64 = memory.is_arm64();
    // Done: the registers as the callback returns to the sentinel, its
    // stack pointer still below the call that made it, so that the runner
    // ends that level alone. (Otherwise a termination handler went on
    // elsewhere, or raised an exception that was dispatched.)
    let walked = walk_unwinding(ctx, memory, from.0, from.1, Target::Guard, SENTINEL_BASE as u64, record, false);
    let Walked::Done(mut regs, _, reached) = walked else { return true };
    if reached {
        set_reg_ret(arm64, &mut regs, 0);
        regs.eflags &= !u64::from(crate::kernel::memory::EFLAGS_TF);
        forget_left(ctx, memory.current_thread(), reg_sp(arm64, &regs));
        memory.request_resume_full(regs);
    }
    reached
}
