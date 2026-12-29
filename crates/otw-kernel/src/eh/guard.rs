//! A callback of the system's that takes every exception raised in it
//! (#2625), in a 32-bit process.
//!
//! DispatchMessage calls a timer's procedure inside an `__except` of its
//! own: the vectored handlers and the frames inside the procedure are asked
//! first, then those frames are unwound and the call answers 0
//! (`timer2625.c`). Here that `__except` is a registration record of the
//! system's on the `FS:[0]` chain while the callback runs. The dispatch
//! knows it by its handler and never calls it: it takes the exception
//! there. The 64-bit one is `win32::seh64`'s.

use super::*;

/// The handler of the system's record: no code, an address no program has.
pub(super) const GUARD_FRAME_HANDLER: u32 = 0xFFFF_FFE0;

/// Call `func(args...)`; an exception it does not handle itself ends it
/// with 0. (On a memory that runs no exception dispatcher, a plain call.)
pub fn call_guarded(memory: &mut dyn GuestMemory, func: u32, args: &[u64]) -> Option<u64> {
    let Some(registers) = memory.exception_dispatcher().and_then(|_| memory.registers()) else {
        return memory.call_guest_wide(func, args);
    };
    let tib = memory.current_tib();
    // Below the stack pointer, above where the callback's own frame goes
    // (as `call_handler`'s).
    let own = registers.esp.wrapping_sub(0x10) & !3;
    let head = rd(memory, tib);
    wr(memory, own, head);
    wr(memory, own + 4, GUARD_FRAME_HANDLER);
    wr(memory, tib, own);
    let result = memory.call_guest_wide(func, args);
    if !memory.resume_pending() && !memory.stopping() {
        wr(memory, tib, head);
    }
    result
}

/// The dispatch of `record` reached the system's record at `guard`: the
/// frames inside the callback are unwound and the callback returns 0. The
/// unwind's record is one of its own (STATUS_UNWIND) as after the
/// top-level filter: Windows' 32-bit unwind here skips the destructors of
/// a C++ frame built with /EHsc (`timer2625.c` cxx), which run for a
/// record of a C++ exception.
pub(super) fn leave(memory: &mut dyn GuestMemory, guard: u32, record: u32, context: u32, check: &Handlers) -> ApiOutcome {
    if trace() {
        eprintln!("[eh] {:#010x} taken by the system's frame {guard:#010x}: its callback returns 0", rd(memory, record));
    }
    if let Some(outcome) = unwind_own(memory, guard, record, context, check) {
        return outcome;
    }
    // On at the callback's return, its stack pointer still below the call
    // that made it: the runner ends that level alone.
    let ebp = rd(memory, context + CTX_EBP);
    memory.request_resume(Resume { eip: crate::layout::SENTINEL_BASE, esp: guard, ebp, regs: Some([0; 6]), eflags: None });
    ApiOutcome::new(0, 2)
}
