//! Callback levels a thread has left without returning from them (#459).
//!
//! When the system calls the program back (a window procedure, an
//! exception handler, an enumeration's callback), the callback runs at a
//! *level* of its thread: below the stack pointer of the system call that
//! called it (the level's boundary), with the system's own frame (the
//! host's, or the kernel's) under it. The level ends when the callback
//! returns to the sentinel return address the system gave it.
//!
//! A program can leave a callback without returning: a `longjmp` out of a
//! window procedure, or CoreCLR going on after a `catch` by restoring the
//! catching frame's registers itself (`ClrRestoreNonvolatileContext`, plain
//! code, no system call), from inside the exception handler the system
//! called. The thread then runs in an outer frame, above the level's
//! boundary, while the system still counts it inside the level. Before,
//! that was noticed only if the program later returned to an outer
//! level's sentinel. A thread that never did (.NET's finalizer thread,
//! which after a caught exception goes on to its final wait for good) was
//! taken to be inside a callback for the rest of its life: it could never
//! come off the CPU, and the threads under it on the host stack (the main
//! thread waiting for the finalizer's answer) never ran again.
//!
//! So each system call looks at where the thread's stack pointer is: at or
//! above the innermost level's boundary, on the same stack, the thread has
//! left that level (the callback runs below the boundary, with a gap; a
//! call made from the very frame that made the system call, after a jump
//! back into it, has the boundary's stack pointer). The call is made again
//! once the levels it left have ended.

/// Whether a thread making a system call with its stack pointer at `sp`
/// has left the callback level whose boundary is `innermost` (the stack
/// pointer of the system call that made the callback), without returning
/// from it. `limit` and `base` are the thread's stack bounds, from its
/// thread block (`StackLimit`, `StackBase`): the boundary and the stack
/// pointer must both be on that stack, so that a callback that runs on a
/// stack of its own (a fiber's, a coroutine's) is not taken to have left.
pub fn left_level(innermost: Option<u64>, sp: u64, limit: u64, base: u64) -> bool {
    let Some(boundary) = innermost else {
        return false;
    };
    limit <= boundary && boundary <= sp && sp <= base
}

/// The general registers a function must give back as it found them
/// (callee-saved), as indices into [`FullRegisters::gpr`]: RBX, RBP, RSI,
/// RDI and R12-R15 in the x64 convention; EBX, EBP, ESI and EDI in the
/// i386 one.
///
/// [`FullRegisters::gpr`]: crate::memory::FullRegisters
pub fn nonvolatile(x64: bool) -> &'static [usize] {
    if x64 {
        &[3, 5, 6, 7, 12, 13, 14, 15]
    } else {
        &[3, 5, 6, 7]
    }
}

/// A callback starts with its caller's nonvolatile registers (`callback`
/// is what it starts with otherwise: its arguments, stack and entry).
///
/// On Windows the program's function is called by the system's code, which
/// left them as the program's frames above had them (it saved and restores
/// any it used, and its unwind data says where). An unwind from inside the
/// callback (an exception it raises, a fault in it) crosses the system's
/// frames to the program's frames above with those registers, and a frame
/// there that addresses its locals through RBP finds its establisher frame
/// by it. OTW's frames have no unwind data: the walk goes on past the
/// callback level with the registers the callback started with. The
/// headless runner calls back with the caller's registers as they are; the
/// bare-metal one started each callback with them zeroed, and a frame
/// above it with a frame pointer was looked for at RBP 0 - offset (an
/// unwind "passed its target frame" and the program ended in terminate(),
/// #541).
pub fn inherit_nonvolatile(callback: &mut crate::memory::FullRegisters, caller: &crate::memory::FullRegisters, x64: bool) {
    for &index in nonvolatile(x64) {
        callback.gpr[index] = caller.gpr[index];
    }
}

/// ARM64: the caller's nonvolatile registers a callback starts with, as
/// [`inherit_nonvolatile`] for x64: X19-X28 and the frame pointer X29
/// (AAPCS64's callee-saved general registers) and D8-D15, the low halves
/// of V8-V15. X18 is the thread's TEB and LR the callback's own return
/// (the sentinel); the caller's LR is in the level's frame record
/// ([`arm64_level_record`]). Bare metal's runner started each callback
/// with X19-X29 zeroed: a frame above it that unwinds through its frame
/// pointer (`mov sp, fp` in its epilogue) was unwound from FP 0 (#560).
pub fn inherit_nonvolatile_arm64(callback: &mut crate::memory::FullRegisters, caller: &crate::memory::FullRegisters) {
    callback.arm64_x[19..=29].copy_from_slice(&caller.arm64_x[19..=29]);
    for index in 8..16 {
        callback.v[index][..8].copy_from_slice(&caller.v[index][..8]);
    }
}

/// ARM64: what a callback that returned leaves its caller of the
/// registers the runners put back: FPCR and FPSR as the callback had them,
/// for they are the thread's, not the call's. On Windows a comparison
/// function of qsort's or a window procedure that sets the rounding has
/// set it for the code after the call, and what its arithmetic raised is
/// raised there (#2426, `fp2426.c`'s `callback` lines).
pub fn callback_left_arm64(caller: &mut crate::memory::FullRegisters, fpcr: u32, fpsr: u32) {
    (caller.fpcr, caller.fpsr) = (fpcr, fpsr);
}

/// ARM64: where the runner leaves the frame record of the call that made
/// a callback, under the level's boundary `level` (the caller's stack
/// pointer at the system call), as AAPCS64's {FP, LR} pair: the caller's
/// X29, then its return address (X30). An x64 call leaves its return
/// address at the boundary itself; an ARM64 one keeps it in LR, which the
/// callback's own return (the sentinel) replaces. An exception walk that
/// comes back to the sentinel goes on at the caller's return address read
/// from here, its stack pointer the boundary (#560). The callback's stack
/// starts below it (the runners leave a gap of 0x80 bytes or more).
pub fn arm64_level_record(level: u64) -> u64 {
    level.wrapping_sub(16)
}

/// The {FP, LR} record [`arm64_level_record`] places for `caller`.
pub fn arm64_level_record_bytes(caller: &crate::memory::FullRegisters) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&caller.arm64_x[29].to_le_bytes());
    bytes[8..].copy_from_slice(&caller.arm64_x[30].to_le_bytes());
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::FullRegisters;

    #[test]
    fn a_callback_starts_with_its_callers_nonvolatile_registers() {
        let mut caller = FullRegisters::default();
        for (index, value) in caller.gpr.iter_mut().enumerate() {
            *value = 0x100 + index as u64;
        }
        // The callback's own: RCX, RDX, R8, R9 the arguments, RSP its stack.
        let mut callback = FullRegisters::default();
        callback.gpr[1] = 0xA1;
        callback.gpr[4] = 0x5000;
        inherit_nonvolatile(&mut callback, &caller, true);
        // RBX, RBP, RSI, RDI, R12-R15 the caller's; the rest its own.
        let expected = [0, 0xA1, 0, 0x103, 0x5000, 0x105, 0x106, 0x107, 0, 0, 0, 0, 0x10C, 0x10D, 0x10E, 0x10F];
        assert_eq!(callback.gpr, expected);
        // A 32-bit callback: EBX, EBP, ESI, EDI.
        let mut callback = FullRegisters::default();
        inherit_nonvolatile(&mut callback, &caller, false);
        assert_eq!(callback.gpr[..8], [0, 0, 0, 0x103, 0, 0x105, 0x106, 0x107]);
        assert_eq!(callback.gpr[12], 0);
    }

    #[test]
    fn an_arm64_callback_starts_with_its_callers_x19_to_fp_and_d8_to_d15() {
        let mut caller = FullRegisters::default();
        for (index, value) in caller.arm64_x.iter_mut().enumerate() {
            *value = 0x100 + index as u64;
        }
        for (index, value) in caller.v.iter_mut().enumerate() {
            *value = [index as u8 | 0x80; 16];
        }
        // The callback's own: X0-X7 its arguments, X18 the TEB, LR the
        // sentinel, SP its stack.
        let mut callback = FullRegisters::default();
        callback.arm64_x[0] = 0xA0;
        callback.arm64_x[18] = 0x7FFD_E000;
        callback.arm64_x[30] = 0x7FFE_0000;
        callback.arm64_sp = 0x5000;
        inherit_nonvolatile_arm64(&mut callback, &caller);
        let mut expected = [0u64; 31];
        expected[0] = 0xA0;
        expected[18] = 0x7FFD_E000;
        for (index, value) in expected.iter_mut().enumerate().take(30).skip(19) {
            *value = 0x100 + index as u64;
        }
        expected[30] = 0x7FFE_0000;
        assert_eq!(callback.arm64_x, expected);
        assert_eq!(callback.arm64_sp, 0x5000);
        for index in 0..32 {
            let low = if (8..16).contains(&index) { [index as u8 | 0x80; 8] } else { [0; 8] };
            assert_eq!(callback.v[index], [low, [0; 8]].concat()[..], "V{index}");
        }
    }

    #[test]
    fn an_arm64_level_keeps_its_callers_frame_record_under_the_boundary() {
        let mut caller = FullRegisters::default();
        caller.arm64_x[29] = 0x7_F000;
        caller.arm64_x[30] = 0x40_1234;
        assert_eq!(arm64_level_record(0x8_0000), 0x7_FFF0);
        let record = arm64_level_record_bytes(&caller);
        assert_eq!(u64::from_le_bytes(record[..8].try_into().unwrap()), 0x7_F000);
        assert_eq!(u64::from_le_bytes(record[8..].try_into().unwrap()), 0x40_1234);
    }

    const LIMIT: u64 = 0x4100_0000;
    const BASE: u64 = 0x4107_0000;

    #[test]
    fn a_thread_inside_its_callback_has_not_left_it() {
        // The callback runs below the boundary.
        assert!(!left_level(Some(0x4106_f0c0), 0x4106_e000, LIMIT, BASE));
        // With no level, there is nothing to leave.
        assert!(!left_level(None, 0x4106_ff00, LIMIT, BASE));
    }

    #[test]
    fn a_thread_above_its_innermost_boundary_has_left_that_level() {
        // .NET's finalizer thread after a catch (the WPF guest, #459): the
        // boundary of the RaiseException that called the handlers was
        // 0x4106f0c0; the catching frame went on at 0x4106fb50 and waited.
        assert!(left_level(Some(0x4106_f0c0), 0x4106_fb50, LIMIT, BASE));
        // Its top: the stack's base.
        assert!(left_level(Some(0x4106_f0c0), BASE, LIMIT, BASE));
    }

    #[test]
    fn a_call_from_the_frame_that_made_the_callback_is_out_of_it() {
        // LEFTCB.EXE (64-bit): SendMessageA at 0x4011fe38 called the
        // window procedure, which jumped back into the function that sent
        // the message; its next call, SetEvent, has the same stack pointer.
        assert!(left_level(Some(0x4011_fe38), 0x4011_fe38, 0x4002_0000, 0x4012_0000));
        // The window procedure itself runs below it, with a gap.
        assert!(!left_level(Some(0x4011_fe38), 0x4011_fe38 - 0x88, 0x4002_0000, 0x4012_0000));
    }

    #[test]
    fn a_callback_on_a_stack_of_its_own_has_not_left_its_level() {
        // A fiber's stack above the thread's: the thread block names the
        // fiber's stack, which the boundary is not on.
        let (fiber_limit, fiber_base) = (0x5000_0000, 0x5010_0000);
        assert!(!left_level(Some(0x4106_f0c0), 0x500f_0000, fiber_limit, fiber_base));
        // A stack pointer past the thread's stack.
        assert!(!left_level(Some(0x4106_f0c0), BASE + 0x1000, LIMIT, BASE));
    }
}
