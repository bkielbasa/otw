//! Virtual unwinding: a frame's unwind codes and epilog undone, one step of a walk and the dispatcher context a handler gets.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Unwinding one frame ──────────────────────────────────────────────────

fn opcode_slots(op: u8, info: u8) -> u32 {
    match op {
        1 => if info == 0 { 2 } else { 3 },
        4 | 8 => 2,
        5 | 9 => 3,
        _ => 1,
    }
}

/// Undo an epilog the instruction pointer is in, if it is in one: `add
/// rsp`/`lea rsp`, pops of nonvolatile registers, then `ret` or a jump.
fn unwind_epilog(memory: &mut dyn GuestMemory, regs: &mut FullRegisters, begin: u64, end: u64, saved: &mut Saved) -> bool {
    let code = rd_bytes(memory, regs.rip, 64).unwrap_or_default();
    let at = |k: usize| code.get(k).copied().unwrap_or(0);
    let mut k = 0usize;
    let mut rsp = regs.gpr[4];
    // add rsp, imm8 / imm32
    if at(k) == 0x48 && at(k + 1) == 0x83 && at(k + 2) == 0xC4 {
        rsp = rsp.wrapping_add(at(k + 3) as i8 as i64 as u64);
        k += 4;
    } else if at(k) == 0x48 && at(k + 1) == 0x81 && at(k + 2) == 0xC4 {
        let imm = i32::from_le_bytes([at(k + 3), at(k + 4), at(k + 5), at(k + 6)]);
        rsp = rsp.wrapping_add(imm as i64 as u64);
        k += 7;
    } else if (at(k) & 0xFE) == 0x48 && at(k + 1) == 0x8D && (at(k + 2) & 0x38) == 0x20 && (at(k + 2) >> 6) != 3 {
        // lea rsp, [reg + disp]
        let modrm = at(k + 2);
        let reg = ((modrm & 7) | if at(k) & 1 != 0 { 8 } else { 0 }) as usize;
        if modrm & 7 == 4 {
            return false; // SIB form: not an epilog we know
        }
        let (disp, length) = match modrm >> 6 {
            1 => (at(k + 3) as i8 as i64, 4),
            2 => (i32::from_le_bytes([at(k + 3), at(k + 4), at(k + 5), at(k + 6)]) as i64, 7),
            _ => (0, 3),
        };
        rsp = regs.gpr[reg].wrapping_add(disp as u64);
        k += length;
    }
    let mut pops: Vec<usize> = Vec::new();
    loop {
        if (0x58..=0x5F).contains(&at(k)) {
            pops.push((at(k) - 0x58) as usize);
            k += 1;
        } else if at(k) == 0x41 && (0x58..=0x5F).contains(&at(k + 1)) {
            pops.push((at(k + 1) - 0x58 + 8) as usize);
            k += 2;
        } else {
            break;
        }
    }
    let ends = match at(k) {
        0xC3 => true,
        0xF3 if at(k + 1) == 0xC3 => true,
        0xC2 => true,
        0xE9 => {
            let target = (regs.rip + k as u64 + 5).wrapping_add(i32::from_le_bytes([at(k + 1), at(k + 2), at(k + 3), at(k + 4)]) as i64 as u64);
            target < begin || target >= end
        }
        0xEB => {
            let target = (regs.rip + k as u64 + 2).wrapping_add(at(k + 1) as i8 as i64 as u64);
            target < begin || target >= end
        }
        0xFF if at(k + 1) == 0x25 => true,
        0x48 if at(k + 1) == 0xFF && at(k + 2) == 0x25 => true,
        _ => false,
    };
    // A bare jump is not an epilog.
    if !ends || (k == 0 && !matches!(at(0), 0xC3 | 0xF3 | 0xC2)) {
        return false;
    }
    for reg in pops {
        regs.gpr[reg] = rd64(memory, rsp);
        saved.gpr[reg] = Some(rsp);
        rsp += 8;
    }
    regs.rip = rd64(memory, rsp);
    regs.gpr[4] = rsp + 8;
    true
}

/// Where an unwind found the nonvolatile registers it restored: the
/// stack addresses RtlVirtualUnwind gives in its KNONVOLATILE_CONTEXT_POINTERS
/// (x64: Xmm0..15 then Rax..R15, each a pointer). Registers the frame did
/// not save stay None: the caller's pointers for them are left as they
/// were, as on Windows.
///
/// CoreCLR finds the nonvolatile registers of the frame it resumes after
/// a catch by walking the stack with these pointers (FixNonvolatileRegisters):
/// without them it put back the registers of the frame that threw, and
/// the method went on with another frame's locals (#450, #451).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    pub gpr: [Option<u64>; 16],
    pub xmm: [Option<u64>; 16],
    /// An ARM64 frame's.
    pub arm64: unwind_arm64::SavedArm64,
}

impl Saved {
    /// Write the addresses found into a KNONVOLATILE_CONTEXT_POINTERS
    /// (ARM64: KNONVOLATILE_CONTEXT_POINTERS_ARM64) at `va`, whole: a
    /// 64-bit program's may be above 4 GiB (#1963).
    pub fn write_pointers(&self, memory: &mut dyn GuestMemory, va: u64, arm64: bool) {
        if arm64 {
            for (offset, at) in self.arm64.pointers() {
                let _ = memory.write_u64_at(va + u64::from(offset), at);
            }
            return;
        }
        for (index, at) in self.xmm.iter().enumerate() {
            if let Some(at) = at {
                let _ = memory.write_u64_at(va + index as u64 * 8, *at);
            }
        }
        for (index, at) in self.gpr.iter().enumerate() {
            if let Some(at) = at {
                let _ = memory.write_u64_at(va + 0x80 + index as u64 * 8, *at);
            }
        }
    }
}

/// RtlVirtualUnwind: undo one frame of `regs`. Returns the frame's
/// language handler of the wanted kind (0 when none), its data, and the
/// establisher frame.
pub fn virtual_unwind(
    memory: &mut dyn GuestMemory,
    kind: u32,
    base: u64,
    entry: u64,
    regs: &mut FullRegisters,
) -> (u64, u64, u64) {
    virtual_unwind_saved(memory, kind, base, entry, regs, &mut Saved::default())
}

/// `virtual_unwind`, noting in `saved` where each nonvolatile register it
/// restored was.
pub fn virtual_unwind_saved(
    memory: &mut dyn GuestMemory,
    kind: u32,
    base: u64,
    entry: u64,
    regs: &mut FullRegisters,
    saved: &mut Saved,
) -> (u64, u64, u64) {
    if is_arm64_base(memory, base) {
        let pentry = if entry != 0 {
            unwind_arm64::PdataEntry {
                begin_rva: rd32(memory, entry),
                unwind_data: rd32(memory, entry + 4),
            }
        } else {
            unwind_arm64::PdataEntry::default()
        };
        let res = unwind_arm64::virtual_unwind_saved(memory, kind, base, pentry, regs, &mut saved.arm64);
        let handler = res.handler_rva.map(|rva| base + rva as u64).unwrap_or(0);
        return (handler, res.handler_data_va, res.establisher_frame);
    }
    let pc = regs.rip;
    // The entry RtlLookupFunctionEntry gave: a piece's own entry (bit 0
    // of its UnwindData set) is not followed here, as Windows does not
    // (its "unwind data" is then the function's RUNTIME_FUNCTION).
    let mut function = entry;
    let mut frame = regs.gpr[4];
    let mut machine_frame = false;
    let mut flags;
    let mut handler_at;
    let mut prolog_offset;
    let mut first = true;
    loop {
        let begin = rd32(memory, function) as u64;
        let end = rd32(memory, function + 4) as u64;
        let unwind = rd32(memory, function + 8) as u64;
        let info = base + unwind;
        let header = rd8(memory, info);
        flags = (header >> 3) as u32;
        let prolog = rd8(memory, info + 1) as u64;
        let count = rd8(memory, info + 2) as u32;
        let frame_byte = rd8(memory, info + 3);
        let (frame_reg, frame_offset) = ((frame_byte & 0xF) as usize, (frame_byte >> 4) as u64);
        if frame_reg != 0 {
            frame = regs.gpr[frame_reg].wrapping_sub(frame_offset * 16);
        }
        if first && pc >= base + begin && pc < base + begin + prolog {
            prolog_offset = pc - base - begin;
        } else {
            prolog_offset = u64::MAX;
            if first && count != 0 && pc >= base + begin && pc < base + end && unwind_epilog(memory, regs, base + begin, base + end, saved) {
                return (0, 0, frame);
            }
        }
        first = false;
        let mut i = 0u32;
        while i < count {
            let code_offset = rd8(memory, info + 4 + i as u64 * 2) as u64;
            let op_byte = rd8(memory, info + 5 + i as u64 * 2);
            let (op, op_info) = (op_byte & 0xF, op_byte >> 4);
            let slots = opcode_slots(op, op_info);
            let slot = |memory: &mut dyn GuestMemory, n: u32| {
                rd_bytes(memory, info + 4 + (i + n) as u64 * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0)
            };
            if prolog_offset >= code_offset {
                match op {
                    0 => {
                        regs.gpr[op_info as usize] = rd64(memory, regs.gpr[4]);
                        saved.gpr[op_info as usize] = Some(regs.gpr[4]);
                        regs.gpr[4] += 8;
                    }
                    1 => {
                        let size = if op_info == 0 {
                            slot(memory, 1) as u64 * 8
                        } else {
                            slot(memory, 1) as u64 | (slot(memory, 2) as u64) << 16
                        };
                        regs.gpr[4] += size;
                    }
                    2 => regs.gpr[4] += op_info as u64 * 8 + 8,
                    3 => regs.gpr[4] = frame,
                    4 => {
                        let at = frame + slot(memory, 1) as u64 * 8;
                        regs.gpr[op_info as usize] = rd64(memory, at);
                        saved.gpr[op_info as usize] = Some(at);
                    }
                    5 => {
                        let at = frame + (slot(memory, 1) as u64 | (slot(memory, 2) as u64) << 16);
                        regs.gpr[op_info as usize] = rd64(memory, at);
                        saved.gpr[op_info as usize] = Some(at);
                    }
                    8 | 9 => {
                        let at = if op == 8 {
                            frame + slot(memory, 1) as u64 * 16
                        } else {
                            frame + (slot(memory, 1) as u64 | (slot(memory, 2) as u64) << 16)
                        };
                        // (The whole address: a stack above 4 GiB, #2006.)
                        let bytes = rd_bytes(memory, at, 16).unwrap_or_else(|| vec![0; 16]);
                        regs.xmm[op_info as usize].copy_from_slice(&bytes);
                        saved.xmm[op_info as usize] = Some(at);
                    }
                    10 => {
                        if op_info != 0 {
                            regs.gpr[4] += 8;
                        }
                        regs.rip = rd64(memory, regs.gpr[4]);
                        regs.eflags = rd64(memory, regs.gpr[4] + 16);
                        regs.gpr[4] = rd64(memory, regs.gpr[4] + 24);
                        machine_frame = true;
                    }
                    _ => {}
                }
            }
            i += slots;
        }
        handler_at = info + 4 + ((count + 1) & !1) as u64 * 2;
        if flags & UNW_FLAG_CHAININFO == 0 {
            break;
        }
        function = handler_at;
    }
    if !machine_frame {
        regs.rip = rd64(memory, regs.gpr[4]);
        regs.gpr[4] += 8;
    }
    if flags & kind == 0 || prolog_offset != u64::MAX {
        return (0, 0, frame);
    }
    let handler = rd32(memory, handler_at) as u64;
    (base + handler, handler_at + 4, frame)
}

/// One step of a stack walk: unwind `regs` past its frame. Returns the
/// handler, its data, the establisher frame, the image base and the
/// function entry; None at the end of the stack.
pub(super) struct Step {
    pub(super) control_pc: u64,
    pub(super) unwound: bool,
    pub(super) handler: u64,
    pub(super) data: u64,
    pub(super) frame: u64,
    pub(super) base: u64,
    pub(super) entry: u64,
    /// (In a box: a walk that calls the frame's handler holds it, #2748.)
    pub(super) next: Box<FullRegisters>,
    pub(super) next_unwound: bool,
}

pub(super) fn step(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    kind: u32,
    regs: &FullRegisters,
    unwound_to_call: bool,
    levels: &mut Vec<u64>,
) -> Option<Step> {
    let arm64 = memory.is_arm64();
    let mut regs = registers::copy(regs);
    let mut unwound = unwound_to_call;
    // Through a callback from the subsystem: on from its caller.
    // (Callers settle first: a collided unwind is theirs to see.)
    if !settle(ctx, memory, &mut regs, &mut unwound, levels, &mut None) {
        return None;
    }
    let raw_pc = reg_pc(arm64, &regs);
    // A return address of 0 ends the stack. A fault at 0 (a call through a
    // function pointer of 0, #543) is a leaf frame, as RtlVirtualUnwind
    // takes any code with no function entry: its return address at the
    // stack pointer (or in LR). The walk goes on to the caller, through
    // OTW's callback level when the system made the call (#541).
    if raw_pc == 0 && unwound {
        return None;
    }
    if raw_pc == 0 {
        let frame = reg_sp(arm64, &regs);
        let mut next = registers::copy(&regs);
        if arm64 {
            let lr = regs.arm64_x[30];
            if lr == 0 {
                return None;
            }
            next.arm64_pc = lr;
        } else {
            next.rip = rd64(memory, frame);
            next.gpr[4] = frame + 8;
        }
        return Some(Step { control_pc: 0, unwound, handler: 0, data: 0, frame, base: 0, entry: 0, next, next_unwound: true });
    }
    let control_pc = if arm64 && unwound { raw_pc.saturating_sub(2) } else { raw_pc };
    let mut next = registers::copy(&regs);
    match lookup(ctx, memory, control_pc) {
        Some((base, entry)) => {
            if arm64 {
                next.arm64_pc = control_pc;
            }
            let (handler, data, frame) = virtual_unwind(memory, kind, base, entry, &mut next);
            Some(Step { control_pc, unwound, handler, data, frame, base, entry, next, next_unwound: true })
        }
        None => {
            // A leaf function (inside a module, or OTW's machine code
            // placed in the program: strlen, memcpy..., #262), or the end
            // of the stack. (KERNELBASE's code RaiseException's context
            // is at is a leaf too, #1591.)
            let kernelbase_raise = !arm64 && control_pc == u64::from(crate::kernel::memory::RAISE_SITE64);
            if !kernelbase_raise && !crate::win32::native::is_leaf(ctx, control_pc) {
                module_of(ctx, memory, control_pc)?;
            }
            if arm64 {
                if !unwound && regs.arm64_x[30] != 0 && regs.arm64_x[30] != raw_pc {
                    let frame = regs.arm64_sp;
                    next.arm64_pc = regs.arm64_x[30];
                    Some(Step { control_pc, unwound, handler: 0, data: 0, frame, base: 0, entry: 0, next, next_unwound: true })
                } else {
                    None
                }
            } else {
                let frame = regs.gpr[4];
                next.rip = rd64(memory, frame);
                next.gpr[4] = frame + 8;
                Some(Step { control_pc, unwound, handler: 0, data: 0, frame, base: 0, entry: 0, next, next_unwound: true })
            }
        }
    }
}

/// The current frame's registers, as `step` will see them: `regs` after
/// following callback boundaries. The dispatcher context and the context
/// at their whole addresses (a stack above 4 GiB, #2006).
pub(super) fn fill_dispatcher_context(
    memory: &mut dyn GuestMemory,
    dc: u64,
    regs: &FullRegisters,
    step: &Step,
    target_ip: u64,
    context: u64,
) {
    if memory.is_arm64() {
        let mut bytes = vec![0u8; DISPATCHER_CONTEXT_ARM64_ALLOC as usize];
        let nonvol_va = dc + u64::from(DISPATCHER_CONTEXT_ARM64_SIZE);
        for (index, value) in [
            step.control_pc,
            step.base,
            step.entry,
            step.frame,
            target_ip,
            context,
            step.handler,
            step.data,
            0,
        ]
        .into_iter()
        .enumerate()
        {
            bytes[index * 8..index * 8 + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes[0x4C] = u8::from(step.unwound);
        bytes[0x50..0x58].copy_from_slice(&nonvol_va.to_le_bytes());
        let nv = DISPATCHER_CONTEXT_ARM64_SIZE as usize;
        for i in 0..12 {
            bytes[nv + i * 8..nv + (i + 1) * 8].copy_from_slice(&regs.arm64_x[19 + i].to_le_bytes());
        }
        for i in 0..8 {
            bytes[nv + 96 + i * 8..nv + 96 + (i + 1) * 8].copy_from_slice(&regs.v[8 + i][..8]);
        }
        let _ = memory.write_bytes_at(dc, &bytes);
        return;
    }
    let mut bytes = vec![0u8; DISPATCHER_CONTEXT_SIZE as usize];
    for (index, value) in [regs.rip, step.base, step.entry, step.frame, target_ip, context, step.handler, step.data, 0]
        .into_iter()
        .enumerate()
    {
        bytes[index * 8..index * 8 + 8].copy_from_slice(&value.to_le_bytes());
    }
    let _ = memory.write_bytes_at(dc, &bytes);
}

/// Follow callback boundaries so `regs` is a real guest frame (the
/// handler sees that frame's instruction pointer as ControlPc).
///
/// A level where an unwind called a language handler is a collided
/// unwind: the walk goes on at the frame being unwound, and `collided`
/// says so (the caller calls that frame's handler with the unwind's
/// ScopeIndex).
pub(super) fn settle(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    regs: &mut FullRegisters,
    unwound_to_call: &mut bool,
    levels: &mut Vec<u64>,
    collided: &mut Option<Collided>,
) -> bool {
    settle_to(ctx, memory, regs, unwound_to_call, levels, collided, false) == Settled::Frame
}

/// Where [`settle_to`] left the walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Settled {
    /// At a guest frame.
    Frame,
    /// At a guarded callback's return ([`guard`]).
    Guard,
    /// Past the stack's end.
    End,
}

/// [`settle`], stopping at the callback of the system's that takes every
/// exception when `guards`.
#[inline(never)]
pub(super) fn settle_to(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    regs: &mut FullRegisters,
    unwound_to_call: &mut bool,
    levels: &mut Vec<u64>,
    collided: &mut Option<Collided>,
    guards: bool,
) -> Settled {
    let arm64 = memory.is_arm64();
    loop {
        // The return from a handler run in guest code: on beyond it.
        if !arm64 {
            if let Some((beyond, unwound)) = beyond_handler(ctx, memory.current_thread(), regs) {
                if trace() {
                    eprintln!("[eh64] past a handler's call: on at {:#x} sp {:#x}", beyond.rip, beyond.gpr[4]);
                }
                *regs = *beyond;
                *unwound_to_call = unwound;
                continue;
            }
        }
        if reg_pc(arm64, regs) != SENTINEL_BASE as u64 {
            break;
        }
        let Some(level) = levels.pop() else { return Settled::End };
        if guards && guard::guarded(ctx, memory, level) {
            return Settled::Guard;
        }
        let unwinding = ctx.shared.borrow().seh.collided.iter().rev().find(|(at, _)| *at == level).map(|(_, c)| c.clone());
        if let Some(unwinding) = unwinding {
            *regs = *ctx_read_at(memory, unwinding.context);
            if trace() {
                eprintln!("[eh64] collided unwind: on at {:#x} sp {:#x}", reg_pc(arm64, regs), reg_sp(arm64, regs));
            }
            *unwound_to_call = unwinding.unwound;
            *levels = unwinding.levels.clone();
            *collided = Some(unwinding);
            continue;
        }
        let consolidation =
            ctx.shared.borrow().seh.boundaries.iter().rev().find(|(at, _)| *at == level).map(|(_, target)| target.clone());
        match consolidation {
            Some((target, unwound)) => {
                *regs = *target;
                *unwound_to_call = unwound;
            }
            None => {
                if arm64 {
                    // On at the API's caller: its return address from the
                    // frame record the runner left under the level, its
                    // stack pointer the level; X19-X29 as the callback,
                    // which started with the caller's, gave them back
                    // (#560). It used to end the walk here: no frame above
                    // a callback was asked.
                    let record = crate::kernel::levels::arm64_level_record(level);
                    regs.arm64_pc = rd64(memory, record + 8);
                    regs.arm64_x[30] = regs.arm64_pc;
                    regs.arm64_sp = level;
                } else {
                    regs.rip = rd64(memory, level);
                    regs.gpr[4] = level + 8;
                }
            }
        }
    }
    Settled::Frame
}
