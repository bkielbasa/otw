//! RtlUnwindEx: the second walk calling the termination handlers, then resuming at the target with every register restored.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Resume at `regs` after an unwind; a consolidation (C++ catch) or long
/// jump record changes where.
/// (The record, and a long jump's buffer, at their whole addresses: a
/// 64-bit program's may be on a stack above 4 GiB, #2006.)
pub(super) fn restore(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut regs: Box<FullRegisters>, unwound: bool, record: u64) {
    let arm64 = memory.is_arm64();
    let code = rd32(memory, record);
    let count = rd32(memory, record + 0x18);
    let info = |memory: &mut dyn GuestMemory, i: u64| rd64(memory, record + 0x20 + i * 8);
    if code == STATUS_UNWIND_CONSOLIDATE && count >= 1 {
        // The callback (the C++ runtime's, which runs the catch block)
        // runs with the target frame's nonvolatile registers and returns
        // where to continue; a walk from inside it continues at the target.
        let callback = info(memory, 0);
        let saved = registers::current(memory);
        let mut entry = registers::copy(&saved);
        if arm64 {
            entry.arm64_x[19..=29].copy_from_slice(&regs.arm64_x[19..=29]);
            entry.v[8..16].copy_from_slice(&regs.v[8..16]);
        } else {
            for index in [3usize, 5, 6, 7, 12, 13, 14, 15] {
                entry.gpr[index] = regs.gpr[index];
            }
            entry.xmm[6..].copy_from_slice(&regs.xmm[6..]);
        }
        memory.set_full_registers(&entry);
        drop(entry);
        let at = reg_sp(arm64, &saved);
        ctx.shared.borrow_mut().seh.boundaries.push((at, (registers::copy(&regs), unwound)));
        if trace() {
            eprintln!("[eh64] consolidate: callback {callback:#x}");
        }
        let result = memory.call_guest_at(callback, &[record]);
        {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(index) = shared.seh.boundaries.iter().rposition(|(a, _)| *a == at) {
                shared.seh.boundaries.remove(index);
            }
        }
        if memory.resume_pending() || memory.stopping() {
            return;
        }
        memory.set_full_registers(&saved);
        let Some(continuation) = result else { return };
        set_reg_pc(arm64, &mut regs, continuation);
    } else if code == STATUS_LONGJUMP && count >= 1 {
        let buffer = info(memory, 0);
        let read = |memory: &mut dyn GuestMemory, offset: u64| rd64(memory, buffer + offset);
        if arm64 {
            crate::win32::crt_base::restore_arm64_jump(memory, buffer, &mut regs);
        } else {
            // _JUMP_BUFFER: frame, rbx, rsp, rbp, rsi, rdi, r12-r15, rip,
            // mxcsr, fpcsr, spare, xmm6-15.
            for (index, offset) in [(3usize, 0x08), (4, 0x10), (5, 0x18), (6, 0x20), (7, 0x28), (12, 0x30), (13, 0x38), (14, 0x40), (15, 0x48)] {
                regs.gpr[index] = read(memory, offset);
            }
            regs.rip = read(memory, 0x50);
            for index in 0..10 {
                let bytes = rd_bytes(memory, buffer + 0x60 + index * 16, 16).unwrap_or_else(|| vec![0; 16]);
                regs.xmm[6 + index as usize].copy_from_slice(&bytes);
            }
        }
    }
    if trace() {
        eprintln!("[eh64] resume at {:#x} sp {:#x}", reg_pc(arm64, &regs), reg_sp(arm64, &regs));
    }
    forget_left(ctx, memory.current_thread(), reg_sp(arm64, &regs));
    registers::resume_at(memory, regs);
}

/// RtlUnwindEx: call the termination handlers of every frame up to the
/// target, then resume at `target_ip` in it. The record whole (#2006).
pub(super) fn unwind(ctx: &ApiContext, memory: &mut dyn GuestMemory, target_frame: u64, target_ip: u64, record: u64, value: u64) {
    let arm64 = memory.is_arm64();
    let regs = caller(memory);
    let unwound = arm64;
    let record = if record != 0 {
        record
    } else {
        let block = alloc(ctx, context64::RECORD_SIZE);
        let _ = memory.write_bytes_at(block, &context64::record(STATUS_UNWIND, 0, reg_pc(arm64, &regs), &[]));
        block
    };
    let flags = rd32(memory, record + 4);
    let _ = memory.write_u32_at(record + 4, flags | EH_UNWINDING | if target_frame == 0 { EH_EXIT_UNWIND } else { 0 });
    let Walked::Done(mut regs, unwound, reached) = walk_unwinding(ctx, memory, regs, unwound, Target::Frame(target_frame), target_ip, record, false) else {
        return;
    };
    if !reached && target_frame != 0 {
        eprintln!("[eh64] unwind did not reach its target frame {target_frame:#x}");
    }
    set_reg_ret(arm64, &mut regs, value);
    set_reg_pc(arm64, &mut regs, target_ip);
    // (The target runs with RtlUnwindEx's own flags, not with the trap or
    // direction flag of an exception's context the walk went past, #2301,
    // #2348.)
    regs.eflags = crate::kernel::traps::handler_eflags(regs.eflags);
    restore(ctx, memory, regs, unwound, record);
}

/// An ARM64 program's `longjmp` to a `buffer` of `ucrt::jump_arm64`'s
/// (#2733, `jump2733.c`): the frames up to `frame` unwound with a
/// STATUS_LONGJUMP record, then on at `target` with the buffer's registers
/// and `value`.
pub fn long_jump(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u64, target: u64, buffer: u64, value: u64, count: usize) -> ApiOutcome {
    let record = alloc(ctx, context64::RECORD_SIZE);
    let _ = memory.write_bytes_at(record, &context64::record(STATUS_LONGJUMP, 0, 0, &[buffer]));
    let outcome = long_jump_to_no_frame(ctx, memory, frame, target, record, count).unwrap_or_else(|| {
        unwind(ctx, memory, frame, target, record, value);
        ApiOutcome::wide(value, count)
    });
    release(ctx, record);
    outcome
}

/// An ARM64 program's RtlUnwindEx with a `longjmp`'s record (its own C
/// runtime's, or [`long_jump`]'s) to a `frame` of 0, no frame of the
/// stack's: once every handler has run, STATUS_BAD_FUNCTION_TABLE is
/// raised at the call. `None` for any other unwind.
pub(super) fn long_jump_to_no_frame(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u64, target: u64, record: u64, count: usize) -> Option<ApiOutcome> {
    if frame != 0 || record == 0 || !memory.is_arm64() || rd32(memory, record) != STATUS_LONGJUMP {
        return None;
    }
    let flags = rd32(memory, record + 4);
    let _ = memory.write_u32_at(record + 4, flags | EH_UNWINDING | EH_EXIT_UNWIND);
    let regs = caller(memory);
    Some(match walk_unwinding(ctx, memory, regs, true, Target::Frame(0), target, record, false) {
        Walked::Done(..) => raise_from_call(ctx, memory, STATUS_BAD_FUNCTION_TABLE, EH_NONCONTINUABLE | EH_SOFTWARE_ORIGINATE, &[], 0, count),
        // (A handler went on elsewhere.)
        _ => ApiOutcome::new(0, count),
    })
}

/// How [`walk_unwinding`] ended.
pub(super) enum Walked {
    /// Past the last frame it unwound (the target's, or the stack's end):
    /// its registers, whether unwound to a call, whether it reached the
    /// target.
    Done(Box<FullRegisters>, bool, bool),
    /// A handler took over (went on elsewhere, or the process ends).
    TookOver,
    /// A handler answered this instead of ExceptionContinueSearch (looked
    /// at only when asked, by the exit unwind after the top-level filter).
    Disposition(u32),
}

/// How far [`walk_unwinding`] goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    /// Up to and with this frame (0: to the stack's end), through the
    /// system's guarded callbacks.
    Frame(u64),
    /// Every frame inside the innermost guarded callback ([`guard`]).
    Guard,
}

/// The second walk of RtlUnwindEx from `regs`: each frame's language
/// handler with UNW_FLAG_UHANDLER called with `record` (whose flags the
/// caller set), up to `target`.
/// With `dispositions`, a handler answering other than
/// ExceptionContinueSearch ends the walk (Windows raises
/// STATUS_INVALID_DISPOSITION then, `rtl1445.c` round 4, #1573).
#[allow(clippy::too_many_arguments)]
pub(super) fn walk_unwinding(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    mut regs: Box<FullRegisters>,
    mut unwound: bool,
    target: Target,
    target_ip: u64,
    record: u64,
    dispositions: bool,
) -> Walked {
    let arm64 = memory.is_arm64();
    let target_frame = if let Target::Frame(frame) = target { frame } else { 0 };
    let mut levels = memory.callback_levels();
    let (work, dc) = (alloc(ctx, ctx_size(arm64)), alloc(ctx, dc_alloc_size(arm64)));
    let mut reached = false;
    let mut collided = None;
    for _ in 0..4096 {
        match settle_to(ctx, memory, &mut regs, &mut unwound, &mut levels, &mut collided, target == Target::Guard) {
            Settled::Frame => {}
            Settled::Guard => {
                reached = true;
                break;
            }
            Settled::End => break,
        }
        let levels_here = levels.clone();
        let Some(step) = step(ctx, memory, UNW_FLAG_UHANDLER, &regs, unwound, &mut levels) else { break };
        // Past a collided unwind: the frame the other unwind was in, its
        // handler called again from that unwind's scope index, the record
        // marked EXCEPTION_COLLIDED_UNWIND.
        let scope_index = collided.take().map(|c: Collided| rd32(memory, c.dc + u64::from(DC_SCOPE_INDEX)));
        if target_frame != 0 && step.frame > target_frame && step.base != 0 {
            eprintln!("[eh64] unwind passed its target frame {target_frame:#x} (at {:#x})", step.frame);
            break;
        }
        let at_target = step.frame == target_frame;
        if at_target {
            let flags = rd32(memory, record + 4);
            let _ = memory.write_u32_at(record + 4, flags | EH_TARGET_UNWIND);
        }
        if step.handler != 0 {
            if trace() {
                eprintln!(
                    "[eh64] unwind frame {:#x} at {:#x}: handler {:#x} (sp {:#x} fp {:#x}, scope {scope_index:?})",
                    step.frame,
                    reg_pc(arm64, &regs),
                    step.handler,
                    reg_sp(arm64, &regs),
                    if arm64 { regs.arm64_x[29] } else { regs.gpr[5] }
                );
            }
            ctx_write_at(memory, work, &regs, unwound);
            fill_dispatcher_context(memory, dc, &regs, &step, target_ip, work);
            let _ = memory.write_u32_at(dc + u64::from(DC_SCOPE_INDEX), scope_index.unwrap_or(0));
            if scope_index.is_some() {
                let flags = rd32(memory, record + 4);
                let _ = memory.write_u32_at(record + 4, flags | EH_COLLIDED_UNWIND);
            }
            // A walk that reaches this call (an exception raised in a
            // termination handler) collides with this unwind.
            let at = registers::stack_pointer(memory).unwrap_or(0);
            let unwinding = Collided { context: work, unwound, levels: levels_here, dc };
            ctx.shared.borrow_mut().seh.collided.push((at, unwinding));
            let answer = memory.call_guest_at(step.handler, &[record, step.frame, work, dc]);
            {
                let mut shared = ctx.shared.borrow_mut();
                if let Some(index) = shared.seh.collided.iter().rposition(|(a, _)| *a == at) {
                    shared.seh.collided.remove(index);
                }
            }
            if memory.resume_pending() || memory.stopping() {
                release(ctx, work);
                release(ctx, dc);
                return Walked::TookOver;
            }
            let flags = rd32(memory, record + 4);
            let _ = memory.write_u32_at(record + 4, flags & !EH_COLLIDED_UNWIND);
            // (ExceptionContinueSearch is 1; a call not made answers nothing.)
            match answer.map(|answer| answer as u32) {
                Some(answer) if dispositions && answer != 1 => {
                    release(ctx, work);
                    release(ctx, dc);
                    return Walked::Disposition(answer);
                }
                _ => {}
            }
            // What the target frame's handler wrote into its context is
            // what the target resumes with (Rax aside: the unwind's
            // value), as on Windows (tunwind2196.c, run 51834760550).
            // llvm-mingw's libunwind hands a C++ catch its selector in
            // Rdx that way; without it GIMP 3's catch went round for good
            // (#2196).
            if at_target {
                regs = ctx_read_at(memory, work);
            }
        }
        if at_target {
            reached = true;
            break;
        }
        regs = step.next;
        unwound = step.next_unwound;
    }
    release(ctx, work);
    release(ctx, dc);
    Walked::Done(regs, unwound, reached)
}
