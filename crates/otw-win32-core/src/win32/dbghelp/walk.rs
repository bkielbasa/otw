//! Walking a thread's stack: DBGHELP's StackWalk64 and StackWalkEx,
//! SymFunctionTableAccess64, and NTDLL's RtlCaptureStackBackTrace
//! (KERNEL32's CaptureStackBackTrace), as measured on Windows
//! (`dbg1613.c`, the `StackWalk` and `RtlCaptureStackBackTrace` lines).
//!
//! A 64-bit stack is unwound with the modules' unwind data (`seh64`'s
//! lookup and virtual unwind; a function without any is a leaf, its
//! return address on top of its stack); a 32-bit one by its frame
//! pointers, the EBP chain.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{rd32, rd64, set_error, wide_process, wr32, wr64, write};
use crate::kernel::{context64, context_arm64, memory::FullRegisters};
use crate::win32::{ApiContext, GuestMemory};

const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_PARTIAL_COPY: u32 = 299;
const ERROR_INVALID_ADDRESS: u32 = 487;

const MACHINE_I386: u32 = 0x014C;
const MACHINE_AMD64: u32 = 0x8664;
const MACHINE_ARM64: u32 = 0xAA64;

/// STACKFRAME64: the addresses (Offset, then Mode at 12), the function
/// entry, the parameters, Far, Virtual; STACKFRAME_EX adds its size and
/// the inline frame context.
const ADDR_PC: u64 = 0;
const ADDR_RETURN: u64 = 16;
const ADDR_FRAME: u64 = 32;
const ADDR_STACK: u64 = 48;
const FUNC_TABLE_ENTRY: u64 = 80;
const PARAMS: u64 = 88;
const FAR: u64 = 120;
const VIRTUAL: u64 = 124;
const FRAME_EX_SIZE: u64 = 264;
const INLINE_FRAME_CONTEXT: u64 = 268;
/// sizeof(STACKFRAME_EX), the only StackFrameSize StackWalkEx takes.
const STACKFRAME_EX_SIZE: u32 = 272;
/// AddrMode Flat.
const FLAT: u32 = 3;

/// The x86 CONTEXT's Ebp, Eip and Esp.
const X86_EBP: u64 = 0xB4;
const X86_EIP: u64 = 0xB8;
const X86_ESP: u64 = 0xC4;

/// The most frames a walk follows.
const MOST_FRAMES: usize = 1024;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "SymFunctionTableAccess64" => 2,
        "StackWalk64" => 9,
        "StackWalkEx" => 10,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    Some(match name {
        "SymFunctionTableAccess64" => function_table_access(ctx, memory, arg(0), arg(1)),
        "StackWalk64" => stack_walk(ctx, memory, arg(0) as u32, arg(3), arg(4), false),
        "StackWalkEx" => stack_walk(ctx, memory, arg(0) as u32, arg(3), arg(4), true),
        _ => return None,
    })
}

fn arm64(memory: &dyn GuestMemory) -> bool {
    memory.is_arm64()
}

fn pc_of(memory: &dyn GuestMemory, regs: &FullRegisters) -> u64 {
    if arm64(memory) { regs.arm64_pc } else { regs.rip }
}

fn sp_of(memory: &dyn GuestMemory, regs: &FullRegisters) -> u64 {
    if arm64(memory) { regs.arm64_sp } else { regs.gpr[4] }
}

/// One frame of a 64-bit stack undone: `regs` become the caller's. False
/// where it cannot go on (no code there, or no way up the stack).
pub fn unwind_step(ctx: &ApiContext, memory: &mut dyn GuestMemory, regs: &mut FullRegisters) -> bool {
    let pc = pc_of(memory, regs);
    let sp = sp_of(memory, regs);
    if pc == 0 {
        return false;
    }
    match crate::win32::seh64::lookup(ctx, memory, pc) {
        Some((base, entry)) => {
            crate::win32::seh64::virtual_unwind(memory, 0, base, entry, regs);
        }
        None => {
            // A leaf: its return address on top of its stack (inside a
            // module; anywhere else nothing says where the code came from).
            if !in_module(ctx, memory, pc) {
                return false;
            }
            if arm64(memory) {
                regs.arm64_pc = regs.arm64_x[30];
            } else {
                let Some(ret) = rd64(memory, sp) else { return false };
                regs.rip = ret;
                regs.gpr[4] = sp + 8;
            }
        }
    }
    sp_of(memory, regs) > sp || pc_of(memory, regs) == 0
}

fn in_module(ctx: &ApiContext, memory: &mut dyn GuestMemory, pc: u64) -> bool {
    let view = crate::win32::seh64::image_view(ctx, memory, pc);
    ctx.modules.borrow().iter().any(|m| view >= u64::from(m.image_base) && view - u64::from(m.image_base) < u64::from(m.size))
}

/// SymFunctionTableAccess64: a copy of the function's RUNTIME_FUNCTION
/// (64-bit; not the image's own, as measured), or NULL with
/// ERROR_INVALID_ADDRESS (a 32-bit process: no FPO data without a PDB).
fn function_table_access(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u64, address: u64) -> u64 {
    if !super::sym::has_session(ctx, handle) {
        set_error(ctx, ERROR_INVALID_HANDLE);
        return 0;
    }
    if !wide_process(memory) {
        set_error(ctx, ERROR_INVALID_ADDRESS);
        return 0;
    }
    let Some((_, entry)) = crate::win32::seh64::lookup(ctx, memory, address) else {
        set_error(ctx, ERROR_INVALID_ADDRESS);
        return 0;
    };
    let size = if arm64(memory) { 8 } else { 12 };
    let Some(bytes) = super::read(memory, entry, size) else {
        set_error(ctx, ERROR_INVALID_ADDRESS);
        return 0;
    };
    let copy = super::sym::entry_copy(ctx);
    let _ = memory.write_bytes(copy, &bytes);
    set_error(ctx, 0);
    u64::from(copy)
}

/// StackWalk64 / StackWalkEx: the next frame into `frame`. Its first call
/// (Virtual still FALSE) gives the frame the context (64-bit) or the
/// frame's own addresses (32-bit) describe, each next one its caller's,
/// the context following; FALSE once a frame returned to 0.
fn stack_walk(ctx: &ApiContext, memory: &mut dyn GuestMemory, machine: u32, frame: u64, context: u64, ex: bool) -> u64 {
    if frame == 0 {
        set_error(ctx, 0);
        return 0;
    }
    if ex && rd32(memory, frame + FRAME_EX_SIZE) != Some(STACKFRAME_EX_SIZE) {
        set_error(ctx, 0);
        return 0;
    }
    let first = rd32(memory, frame + VIRTUAL).unwrap_or(0) == 0;
    let walked = match machine {
        MACHINE_I386 if !wide_process(memory) => walk_x86(ctx, memory, frame, context, first),
        MACHINE_AMD64 if wide_process(memory) && !arm64(memory) => walk64(ctx, memory, frame, context, first),
        MACHINE_ARM64 if arm64(memory) => walk64(ctx, memory, frame, context, first),
        _ => {
            set_error(ctx, 0);
            false
        }
    };
    if walked && ex {
        // FrameType 1 (the frame's own), the walk's later ones marked.
        wr32(memory, frame + INLINE_FRAME_CONTEXT, if first { 0x0100 } else { 0x8100 });
    }
    walked as u64
}

/// What every frame of a walk says alike.
fn mark(memory: &mut dyn GuestMemory, frame: u64) {
    for at in [ADDR_PC, ADDR_RETURN, ADDR_FRAME, ADDR_STACK] {
        wr32(memory, frame + at + 12, FLAT);
    }
    wr64(memory, frame + FUNC_TABLE_ENTRY, 0);
    wr32(memory, frame + FAR, 0);
    wr32(memory, frame + VIRTUAL, 1);
}

/// A 64-bit frame: AddrPC and AddrStack the context's, AddrReturn where
/// it returns to, AddrFrame 16 below the caller's stack pointer, the
/// parameters the four home slots above the return address (as measured).
fn walk64(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u64, context: u64, first: bool) -> bool {
    let read_context = |memory: &mut dyn GuestMemory| if arm64(memory) { context_arm64::read(memory, context as u32) } else { context64::read(memory, context as u32) };
    let mut regs = read_context(memory);
    if !first {
        if rd64(memory, frame + ADDR_RETURN).unwrap_or(0) == 0 || !unwind_step(ctx, memory, &mut regs) {
            set_error(ctx, 0);
            return false;
        }
        if arm64(memory) {
            context_arm64::write(memory, context as u32, &regs);
        } else {
            context64::write(memory, context as u32, &regs);
        }
    }
    let (pc, sp) = (pc_of(memory, &regs), sp_of(memory, &regs));
    let mut caller = regs.clone();
    let (ret, above) = if unwind_step(ctx, memory, &mut caller) { (pc_of(memory, &caller), sp_of(memory, &caller)) } else { (0, sp + 16) };
    wr64(memory, frame + ADDR_PC, pc);
    wr64(memory, frame + ADDR_RETURN, ret);
    wr64(memory, frame + ADDR_FRAME, above - 16);
    wr64(memory, frame + ADDR_STACK, sp);
    for i in 0..4 {
        let value = rd64(memory, above + i * 8).unwrap_or(0);
        wr64(memory, frame + PARAMS + i * 8, value);
    }
    mark(memory, frame);
    set_error(ctx, 0);
    true
}

/// A 32-bit frame by its frame pointer: the return address above the
/// saved EBP, the parameters above that; the caller's frame the saved
/// EBP, its stack just above the return address. The context follows.
fn walk_x86(ctx: &ApiContext, memory: &mut dyn GuestMemory, frame: u64, context: u64, first: bool) -> bool {
    let (pc, fp, sp) = if first {
        let pc = rd64(memory, frame + ADDR_PC).unwrap_or(0);
        if pc == 0 {
            // Nothing to start from: TRUE, the frame as it was, the
            // read that failed's ERROR_PARTIAL_COPY (as measured).
            wr32(memory, frame + VIRTUAL, 1);
            set_error(ctx, ERROR_PARTIAL_COPY);
            return true;
        }
        (pc, rd64(memory, frame + ADDR_FRAME).unwrap_or(0), rd64(memory, frame + ADDR_STACK).unwrap_or(0))
    } else {
        let ret = rd64(memory, frame + ADDR_RETURN).unwrap_or(0);
        let fp = rd64(memory, frame + ADDR_FRAME).unwrap_or(0);
        if ret == 0 {
            set_error(ctx, 0);
            return false;
        }
        (ret, u64::from(rd32(memory, fp).unwrap_or(0)), fp + 8)
    };
    let ret = if fp != 0 && fp >= sp { u64::from(rd32(memory, fp + 4).unwrap_or(0)) } else { 0 };
    wr64(memory, frame + ADDR_PC, pc);
    wr64(memory, frame + ADDR_RETURN, ret);
    wr64(memory, frame + ADDR_FRAME, fp);
    wr64(memory, frame + ADDR_STACK, sp);
    for i in 0..4 {
        let value = if fp != 0 { rd32(memory, fp + 8 + i * 4).unwrap_or(0) } else { 0 };
        wr64(memory, frame + PARAMS + i * 8, u64::from(value));
    }
    mark(memory, frame);
    if context != 0 {
        wr32(memory, context + X86_EIP, pc as u32);
        wr32(memory, context + X86_EBP, fp as u32);
        wr32(memory, context + X86_ESP, sp as u32);
    }
    set_error(ctx, 0);
    true
}

/// The return addresses of the calling thread's stack, its caller's
/// first: what RtlCaptureStackBackTrace collects.
pub fn back_trace(ctx: &ApiContext, memory: &mut dyn GuestMemory, most: usize) -> Vec<u64> {
    let mut found = Vec::new();
    if wide_process(memory) {
        let mut regs = memory.full_registers().unwrap_or_default();
        if arm64(memory) {
            regs.arm64_pc = regs.arm64_x[30];
        } else {
            let sp = regs.gpr[4];
            regs.rip = rd64(memory, sp).unwrap_or(0);
            regs.gpr[4] = sp + 8;
        }
        while found.len() < most {
            let pc = pc_of(memory, &regs);
            if pc == 0 {
                break;
            }
            found.push(pc);
            if !unwind_step(ctx, memory, &mut regs) {
                break;
            }
        }
    } else {
        let Some(regs) = memory.registers() else { return found };
        let first = rd32(memory, u64::from(regs.esp)).unwrap_or(0);
        if first == 0 {
            return found;
        }
        found.push(u64::from(first));
        let mut fp = u64::from(regs.ebp);
        let mut below = u64::from(regs.esp);
        while found.len() < most && fp != 0 && fp > below {
            let Some(ret) = rd32(memory, fp + 4).filter(|&r| r != 0) else { break };
            found.push(u64::from(ret));
            below = fp;
            fp = u64::from(rd32(memory, fp).unwrap_or(0));
        }
    }
    found
}

/// RtlCaptureStackBackTrace(skip, count, frames, &hash): the frames after
/// the first `skip`, at most `count`, written as pointers; the hash their
/// sum (32-bit); how many.
pub fn capture_back_trace(ctx: &ApiContext, memory: &mut dyn GuestMemory, skip: u32, count: u32, frames: u64, hash: u64) -> u64 {
    let count = count as usize;
    if count == 0 {
        return 0;
    }
    let skip = skip as usize;
    let all = back_trace(ctx, memory, (skip + count).min(MOST_FRAMES));
    let kept: Vec<u64> = all.into_iter().skip(skip).take(count).collect();
    let width = if wide_process(memory) { 8 } else { 4 };
    let mut sum = 0u32;
    for (i, &pc) in kept.iter().enumerate() {
        let at = frames + i as u64 * width;
        if width == 8 {
            wr64(memory, at, pc);
        } else {
            write(memory, at, &(pc as u32).to_le_bytes());
        }
        sum = sum.wrapping_add(pc as u32);
    }
    if hash != 0 {
        wr32(memory, hash, sum);
    }
    kept.len() as u64
}

#[cfg(test)]
#[path = "walk_tests.rs"]
mod tests;
