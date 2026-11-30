//! Structured exception handling for 64-bit programs: table-based
//! unwinding as Windows x64 does it.
//!
//! Each module's exception directory (`.pdata`) lists its functions with
//! unwind information describing their prologs; programs that generate
//! code add tables of their own (`RtlAddFunctionTable`). An exception — a
//! CPU fault (delivered by the kernel to `OTW_DispatchException64`) or
//! `RaiseException` — is dispatched by walking the stack frame by frame
//! ([`virtual_unwind`]) and calling each frame's language handler
//! (`__C_specific_handler`, `__CxxFrameHandler4`, ...), after the vectored
//! handlers. A handler that takes the exception calls `RtlUnwindEx`, which
//! walks again calling the termination handlers, then resumes at the
//! target with every register restored — for C++ `catch` after running the
//! runtime's consolidation callback (which runs the catch block).
//!
//! Where the subsystem called into guest code (a window procedure, a
//! handler), the walk goes on from the code that called the subsystem.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::rc::Rc;

use crate::{
    kernel::{
        context64,
        layout::SENTINEL_BASE,
        memory::FullRegisters,
    },
    win32::{ApiContext, ApiOutcome, GuestMemory},
};

const UNW_FLAG_EHANDLER: u32 = 1;
const UNW_FLAG_UHANDLER: u32 = 2;
const UNW_FLAG_CHAININFO: u32 = 4;

const EH_NONCONTINUABLE: u32 = 0x1;
const EH_UNWINDING: u32 = 0x2;
const EH_EXIT_UNWIND: u32 = 0x4;
const EH_TARGET_UNWIND: u32 = 0x20;

const STATUS_UNWIND: u32 = 0xC000_0027;
const STATUS_LONGJUMP: u32 = 0x8000_0026;
const STATUS_UNWIND_CONSOLIDATE: u32 = 0x8000_0029;
const STATUS_NONCONTINUABLE_EXCEPTION: u32 = 0xC000_0025;

const DISPATCHER_CONTEXT_SIZE: u32 = 0x50;

#[derive(Debug, Default)]
pub struct State {
    /// Each module's function table: (begin, end, unwind) RVAs, sorted.
    tables: HashMap<u32, Rc<Vec<[u32; 3]>>>,
    /// Where a stack walk continues past a call the subsystem made into
    /// guest code for exception handling: the stack pointer at the call,
    /// and the context beyond it — the exception's for handlers called
    /// while dispatching, the target frame's for a consolidation callback
    /// running a catch block (as a machine frame would).
    boundaries: Vec<(u32, FullRegisters)>,
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_EH").is_some()
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "OTW_DispatchException64" | "RtlRestoreContext" => 2,
        "RtlCaptureContext" | "RtlRaiseException" => 1,
        "RtlLookupFunctionEntry" => 3,
        "RtlVirtualUnwind" => 8,
        "RtlUnwindEx" => 6,
        "RtlUnwind" | "RaiseException" | "__C_specific_handler" => 4,
        _ => return None,
    })
}

fn rd32(memory: &mut dyn GuestMemory, va: u64) -> u32 {
    memory.read_u32(va as u32).unwrap_or(0)
}

fn rd64(memory: &mut dyn GuestMemory, va: u64) -> u64 {
    memory.read_u64(va as u32).unwrap_or(0)
}

fn rd8(memory: &mut dyn GuestMemory, va: u64) -> u8 {
    memory.read_bytes(va as u32, 1).and_then(|b| b.first().copied()).unwrap_or(0)
}

fn alloc(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

fn release(ctx: &ApiContext, va: u32) {
    ctx.shared.borrow_mut().heap.free(va);
}

// ── Function tables ──────────────────────────────────────────────────────

/// The 64-bit module containing an address: its base and size.
fn module_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, pc: u64) -> Option<(u32, u32)> {
    let mut bases = vec![ctx.image_base];
    bases.extend(ctx.modules.borrow().iter().map(|m| m.image_base));
    for base in bases {
        if base == 0 || pc < base as u64 {
            continue;
        }
        let pe = rd32(memory, base as u64 + 0x3C);
        if rd32(memory, (base + pe) as u64) != 0x4550 || memory.read_bytes(base + pe + 24, 2) != Some(vec![0x0B, 0x02]) {
            continue;
        }
        let size = rd32(memory, (base + pe + 24 + 56) as u64);
        if pc < base as u64 + size as u64 {
            return Some((base, size));
        }
    }
    None
}

/// A module's name and base, for traces.
fn module_name(ctx: &ApiContext, base: u32) -> String {
    let name = ctx.modules.borrow().iter().find(|m| m.image_base == base).map(|m| m.name.clone()).unwrap_or_else(|| "the program".into());
    format!("{name}+{base:#x}")
}

fn table_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, base: u32) -> Rc<Vec<[u32; 3]>> {
    if let Some(table) = ctx.shared.borrow().seh.tables.get(&base) {
        return table.clone();
    }
    let pe = rd32(memory, base as u64 + 0x3C);
    let directory = base + pe + 24 + 112 + 3 * 8;
    let (rva, size) = (rd32(memory, directory as u64), rd32(memory, directory as u64 + 4));
    let bytes = if rva != 0 { memory.read_bytes(base + rva, size as usize).unwrap_or_default() } else { Vec::new() };
    let mut entries: Vec<[u32; 3]> = bytes
        .chunks_exact(12)
        .map(|c| [0, 4, 8].map(|o| u32::from_le_bytes([c[o], c[o + 1], c[o + 2], c[o + 3]])))
        .collect();
    entries.sort_by_key(|e| e[0]);
    let table = Rc::new(entries);
    ctx.shared.borrow_mut().seh.tables.insert(base, table.clone());
    table
}

/// RtlLookupFunctionEntry: the image (or table) base and the address of
/// the RUNTIME_FUNCTION covering `pc`.
pub fn lookup(ctx: &ApiContext, memory: &mut dyn GuestMemory, pc: u64) -> Option<(u64, u64)> {
    if let Some((base, _)) = module_of(ctx, memory, pc) {
        let table = table_of(ctx, memory, base);
        let rva = (pc - base as u64) as u32;
        let index = table.partition_point(|e| e[0] <= rva);
        if index == 0 {
            return None;
        }
        let entry = table[index - 1];
        if rva >= entry[1] {
            return None;
        }
        // The address of that entry in the image.
        let pe = rd32(memory, base as u64 + 0x3C);
        let directory = rd32(memory, (base + pe + 24 + 112 + 3 * 8) as u64);
        let count = rd32(memory, (base + pe + 24 + 112 + 3 * 8 + 4) as u64) / 12;
        // Tables are sorted already in practice; find the entry itself.
        let (mut low, mut high) = (0u32, count);
        while low < high {
            let middle = (low + high) / 2;
            let at = (base + directory + middle * 12) as u64;
            let begin = rd32(memory, at);
            if begin <= rva && rva < rd32(memory, at + 4) {
                return Some((base as u64, at));
            }
            if begin > rva {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        return None;
    }
    // Tables added for generated code.
    let tables = ctx.shared.borrow().nt.function_tables.clone();
    for (base, table, count) in tables {
        if pc < base {
            continue;
        }
        let rva = pc - base;
        for index in 0..count as u64 {
            let at = table + index * 12;
            let (begin, end) = (rd32(memory, at) as u64, rd32(memory, at + 4) as u64);
            if begin <= rva && rva < end {
                return Some((base, at));
            }
        }
    }
    // Tables the program looks up itself (the .NET runtime's JIT code):
    // its callback gives the entry, relative to the table's base.
    if let Some(table) = crate::win32::nt6::clr::table_callback(ctx, pc) {
        let entry = memory.call_guest_wide(table.callback as u32, &[pc, table.context]).unwrap_or(0);
        if entry != 0 {
            return Some((table.base, entry));
        }
    }
    None
}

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
fn unwind_epilog(memory: &mut dyn GuestMemory, regs: &mut FullRegisters, begin: u64, end: u64) -> bool {
    let code = memory.read_bytes(regs.rip as u32, 64).unwrap_or_default();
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
        rsp += 8;
    }
    regs.rip = rd64(memory, rsp);
    regs.gpr[4] = rsp + 8;
    true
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
    let pc = regs.rip;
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
        let mut unwind = rd32(memory, function + 8) as u64;
        if unwind & 1 != 0 {
            // An index to the primary entry.
            let primary = base + (unwind & !1);
            unwind = rd32(memory, primary + 8) as u64;
        }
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
            if first && count != 0 && pc >= base + begin && pc < base + end && unwind_epilog(memory, regs, base + begin, base + end) {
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
                memory.read_bytes((info + 4 + (i + n) as u64 * 2) as u32, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0)
            };
            if prolog_offset >= code_offset {
                match op {
                    0 => {
                        regs.gpr[op_info as usize] = rd64(memory, regs.gpr[4]);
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
                    }
                    5 => {
                        let at = frame + (slot(memory, 1) as u64 | (slot(memory, 2) as u64) << 16);
                        regs.gpr[op_info as usize] = rd64(memory, at);
                    }
                    8 | 9 => {
                        let at = if op == 8 {
                            frame + slot(memory, 1) as u64 * 16
                        } else {
                            frame + (slot(memory, 1) as u64 | (slot(memory, 2) as u64) << 16)
                        };
                        let bytes = memory.read_bytes(at as u32, 16).unwrap_or_else(|| vec![0; 16]);
                        regs.xmm[op_info as usize].copy_from_slice(&bytes);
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
struct Step {
    handler: u64,
    data: u64,
    frame: u64,
    base: u64,
    entry: u64,
    next: FullRegisters,
}

fn step(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: u32, regs: &FullRegisters, levels: &mut Vec<u32>) -> Option<Step> {
    let mut regs = regs.clone();
    // Through a callback from the subsystem: on from its caller.
    while regs.rip == SENTINEL_BASE as u64 {
        let level = levels.pop()?;
        let consolidation =
            ctx.shared.borrow().seh.boundaries.iter().rev().find(|(at, _)| *at == level).map(|(_, target)| target.clone());
        match consolidation {
            Some(target) => regs = target,
            None => {
                regs.rip = rd64(memory, level as u64);
                regs.gpr[4] = level as u64 + 8;
            }
        }
    }
    if regs.rip == 0 {
        return None;
    }
    let mut next = regs.clone();
    match lookup(ctx, memory, regs.rip) {
        Some((base, entry)) => {
            let (handler, data, frame) = virtual_unwind(memory, kind, base, entry, &mut next);
            Some(Step { handler, data, frame, base, entry, next })
        }
        None => {
            // A leaf function (inside a module), or the end of the stack.
            module_of(ctx, memory, regs.rip)?;
            let frame = regs.gpr[4];
            next.rip = rd64(memory, frame);
            next.gpr[4] = frame + 8;
            Some(Step { handler: 0, data: 0, frame, base: 0, entry: 0, next })
        }
    }
}

/// The current frame's registers, as `step` will see them: `regs` after
/// following callback boundaries.
fn fill_dispatcher_context(
    memory: &mut dyn GuestMemory,
    dc: u32,
    regs: &FullRegisters,
    step: &Step,
    target_ip: u64,
    context: u32,
) {
    let mut bytes = vec![0u8; DISPATCHER_CONTEXT_SIZE as usize];
    for (index, value) in [regs.rip, step.base, step.entry, step.frame, target_ip, context as u64, step.handler, step.data, 0]
        .into_iter()
        .enumerate()
    {
        bytes[index * 8..index * 8 + 8].copy_from_slice(&value.to_le_bytes());
    }
    let _ = memory.write_bytes(dc, &bytes);
}

/// Follow callback boundaries so `regs` is a real guest frame (the
/// handler sees that frame's instruction pointer as ControlPc).
fn settle(ctx: &ApiContext, memory: &mut dyn GuestMemory, regs: &mut FullRegisters, levels: &mut Vec<u32>) -> bool {
    while regs.rip == SENTINEL_BASE as u64 {
        let Some(level) = levels.pop() else { return false };
        let consolidation =
            ctx.shared.borrow().seh.boundaries.iter().rev().find(|(at, _)| *at == level).map(|(_, target)| target.clone());
        match consolidation {
            Some(target) => *regs = target,
            None => {
                regs.rip = rd64(memory, level as u64);
                regs.gpr[4] = level as u64 + 8;
            }
        }
    }
    true
}

// ── Dispatch ─────────────────────────────────────────────────────────────

enum Outcome {
    Handled,
    Continue,
    Unhandled,
}

fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u32, context: u32) -> Outcome {
    // Vectored handlers first: handler(&EXCEPTION_POINTERS).
    let vectored = ctx.shared.borrow().nt.vectored.clone();
    if !vectored.is_empty() {
        let pointers = alloc(ctx, 16);
        let _ = memory.write_u64(pointers, record as u64);
        let _ = memory.write_u64(pointers + 8, context as u64);
        for (_, handler) in vectored {
            let result = memory.call_guest_wide(handler as u32, &[pointers as u64]);
            if memory.resume_pending() || memory.stopping() {
                return Outcome::Handled;
            }
            if result.map(|r| r as u32 as i32) == Some(-1) {
                release(ctx, pointers);
                return Outcome::Continue;
            }
        }
        release(ctx, pointers);
    }
    let mut regs = context64::read(memory, context);
    let mut levels = memory.callback_levels();
    let (work, dc) = (alloc(ctx, context64::CONTEXT_SIZE), alloc(ctx, DISPATCHER_CONTEXT_SIZE));
    let mut outcome = Outcome::Unhandled;
    // Handlers that walk the stack (unwinding) continue past their own
    // call at the exception's context.
    let boundary = memory.full_registers().map(|r| r.gpr[4] as u32).unwrap_or(0);
    ctx.shared.borrow_mut().seh.boundaries.push((boundary, regs.clone()));
    for _ in 0..4096 {
        if !settle(ctx, memory, &mut regs, &mut levels) {
            break;
        }
        let Some(step) = step(ctx, memory, UNW_FLAG_EHANDLER, &regs, &mut levels) else { break };
        if step.handler != 0 {
            if trace() {
                let module = module_of(ctx, memory, regs.rip).map(|(base, _)| module_name(ctx, base)).unwrap_or_default();
                eprintln!("[eh64] frame {:#x} at {:#x} ({module}): handler {:#x}", step.frame, regs.rip, step.handler);
            }
            context64::write(memory, work, &regs);
            fill_dispatcher_context(memory, dc, &regs, &step, 0, work);
            let result = memory.call_guest_wide(step.handler as u32, &[record as u64, step.frame, context as u64, dc as u64]);
            if memory.resume_pending() || memory.stopping() || result.is_none() {
                outcome = Outcome::Handled;
                break;
            }
            if result == Some(0) {
                outcome = Outcome::Continue;
                break;
            }
        }
        regs = step.next;
    }
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(index) = shared.seh.boundaries.iter().rposition(|(at, _)| *at == boundary) {
            shared.seh.boundaries.remove(index);
        }
    }
    release(ctx, work);
    release(ctx, dc);
    outcome
}

/// Dispatch an exception whose record and context are in guest memory,
/// then resume or end the process.
fn dispatch_and_finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u32, context: u32, count: usize) -> ApiOutcome {
    let code = memory.read_u32(record).unwrap_or(0);
    let flags = memory.read_u32(record + 4).unwrap_or(0);
    if trace() {
        eprintln!("[eh64] dispatch {code:#010x} at {:#x}", memory.read_u64(record + 0x10).unwrap_or(0));
    }
    let terminate = |code: u32| ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) };
    match dispatch(ctx, memory, record, context) {
        Outcome::Handled if memory.resume_pending() || memory.stopping() => ApiOutcome::new(0, count),
        Outcome::Continue if flags & EH_NONCONTINUABLE != 0 => {
            eprintln!("[eh] a handler continued a noncontinuable exception {code:#010x}; terminating");
            terminate(STATUS_NONCONTINUABLE_EXCEPTION)
        }
        Outcome::Continue => {
            let regs = context64::read(memory, context);
            memory.request_resume_full(regs);
            ApiOutcome::new(0, count)
        }
        _ => {
            // The top-level filter (SetUnhandledExceptionFilter) has its
            // say, as UnhandledExceptionFilter gives it on Windows: the
            // .NET runtime reports the exception there.
            let filter = ctx.shared.borrow().unhandled_filter;
            if filter != 0 && !memory.resume_pending() && !memory.stopping() {
                let pointers = alloc(ctx, 16);
                let _ = memory.write_u64(pointers, record as u64);
                let _ = memory.write_u64(pointers + 8, context as u64);
                let verdict = memory.call_guest_wide(filter, &[pointers as u64]).map(|r| r as u32 as i32);
                release(ctx, pointers);
                if memory.resume_pending() || memory.stopping() {
                    return ApiOutcome::new(0, count);
                }
                // EXCEPTION_CONTINUE_EXECUTION: go on with the context.
                if verdict == Some(-1) {
                    let regs = context64::read(memory, context);
                    memory.request_resume_full(regs);
                    return ApiOutcome::new(0, count);
                }
            }
            eprintln!(
                "[eh] unhandled exception {code:#010x} at {:#x}; this program has performed an illegal operation and will be shut down",
                memory.read_u64(record + 0x10).unwrap_or(0)
            );
            terminate(code)
        }
    }
}

/// The registers of the code that called the import being handled.
fn caller(memory: &mut dyn GuestMemory) -> FullRegisters {
    let mut regs = memory.full_registers().unwrap_or_default();
    let rsp = regs.gpr[4];
    regs.rip = rd64(memory, rsp);
    regs.gpr[4] = rsp + 8;
    regs
}

/// Put a record and context below the current stack and move the stack
/// pointer under them, so that calls into handlers leave them intact.
fn place(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: &[u8], regs: &FullRegisters) -> (u32, u32) {
    let _ = ctx;
    let mut current = memory.full_registers().unwrap_or_default();
    let rsp = current.gpr[4] as u32;
    let base = rsp.wrapping_sub(0x200 + context64::RECORD_SIZE + context64::CONTEXT_SIZE) & !0xF;
    let record_va = base + 0x30;
    let context_va = (record_va + context64::RECORD_SIZE + 15) & !15;
    let _ = memory.write_bytes(record_va, record);
    context64::write(memory, context_va, regs);
    current.gpr[4] = base as u64;
    memory.set_full_registers(&current);
    (record_va, context_va)
}

/// Resume at `regs` after an unwind; a consolidation (C++ catch) or long
/// jump record changes where.
fn restore(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut regs: FullRegisters, record: u32) {
    let code = memory.read_u32(record).unwrap_or(0);
    let count = memory.read_u32(record + 0x18).unwrap_or(0);
    let info = |memory: &mut dyn GuestMemory, i: u32| memory.read_u64(record + 0x20 + i * 8).unwrap_or(0);
    if code == STATUS_UNWIND_CONSOLIDATE && count >= 1 {
        // The callback (the C++ runtime's, which runs the catch block)
        // runs with the target frame's nonvolatile registers and returns
        // where to continue; a walk from inside it continues at the target.
        let callback = info(memory, 0);
        let saved = memory.full_registers().unwrap_or_default();
        let mut entry = saved.clone();
        for index in [3usize, 5, 6, 7, 12, 13, 14, 15] {
            entry.gpr[index] = regs.gpr[index];
        }
        entry.xmm[6..].copy_from_slice(&regs.xmm[6..]);
        memory.set_full_registers(&entry);
        let at = saved.gpr[4] as u32;
        ctx.shared.borrow_mut().seh.boundaries.push((at, regs.clone()));
        if trace() {
            eprintln!("[eh64] consolidate: callback {callback:#x}");
        }
        let result = memory.call_guest_wide(callback as u32, &[record as u64]);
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
        regs.rip = continuation;
    } else if code == STATUS_LONGJUMP && count >= 1 {
        // _JUMP_BUFFER: frame, rbx, rsp, rbp, rsi, rdi, r12-r15, rip,
        // mxcsr, fpcsr, spare, xmm6-15.
        let buffer = info(memory, 0) as u32;
        let read = |memory: &mut dyn GuestMemory, offset: u32| memory.read_u64(buffer + offset).unwrap_or(0);
        for (index, offset) in [(3usize, 0x08), (4, 0x10), (5, 0x18), (6, 0x20), (7, 0x28), (12, 0x30), (13, 0x38), (14, 0x40), (15, 0x48)] {
            regs.gpr[index] = read(memory, offset);
        }
        regs.rip = read(memory, 0x50);
        for index in 0..10 {
            let bytes = memory.read_bytes(buffer + 0x60 + index * 16, 16).unwrap_or_else(|| vec![0; 16]);
            regs.xmm[6 + index as usize].copy_from_slice(&bytes);
        }
    }
    if trace() {
        eprintln!("[eh64] resume at {:#x} rsp {:#x}", regs.rip, regs.gpr[4]);
    }
    memory.request_resume_full(regs);
}

/// RtlUnwindEx: call the termination handlers of every frame up to the
/// target, then resume at `target_ip` in it.
fn unwind(ctx: &ApiContext, memory: &mut dyn GuestMemory, target_frame: u64, target_ip: u64, record: u32, value: u64) {
    let mut regs = caller(memory);
    let record = if record != 0 {
        record
    } else {
        let block = alloc(ctx, context64::RECORD_SIZE);
        let _ = memory.write_bytes(block, &context64::record(STATUS_UNWIND, 0, regs.rip, &[]));
        block
    };
    let flags = memory.read_u32(record + 4).unwrap_or(0);
    let _ = memory.write_u32(record + 4, flags | EH_UNWINDING | if target_frame == 0 { EH_EXIT_UNWIND } else { 0 });
    let mut levels = memory.callback_levels();
    let (work, dc) = (alloc(ctx, context64::CONTEXT_SIZE), alloc(ctx, DISPATCHER_CONTEXT_SIZE));
    let mut reached = false;
    for _ in 0..4096 {
        if !settle(ctx, memory, &mut regs, &mut levels) {
            break;
        }
        let Some(step) = step(ctx, memory, UNW_FLAG_UHANDLER, &regs, &mut levels) else { break };
        if target_frame != 0 && step.frame > target_frame && step.base != 0 {
            eprintln!("[eh64] unwind passed its target frame {target_frame:#x} (at {:#x})", step.frame);
            break;
        }
        let at_target = step.frame == target_frame;
        if at_target {
            let flags = memory.read_u32(record + 4).unwrap_or(0);
            let _ = memory.write_u32(record + 4, flags | EH_TARGET_UNWIND);
        }
        if step.handler != 0 {
            if trace() {
                eprintln!("[eh64] unwind frame {:#x} at {:#x}: handler {:#x}", step.frame, regs.rip, step.handler);
            }
            context64::write(memory, work, &regs);
            fill_dispatcher_context(memory, dc, &regs, &step, target_ip, work);
            memory.call_guest_wide(step.handler as u32, &[record as u64, step.frame, work as u64, dc as u64]);
            if memory.resume_pending() || memory.stopping() {
                release(ctx, work);
                release(ctx, dc);
                return;
            }
        }
        if at_target {
            reached = true;
            break;
        }
        regs = step.next;
    }
    release(ctx, work);
    release(ctx, dc);
    if !reached && target_frame != 0 {
        eprintln!("[eh64] unwind did not reach its target frame {target_frame:#x}");
    }
    regs.gpr[0] = value;
    regs.rip = target_ip;
    restore(ctx, memory, regs, record);
}

/// For the trace: the texts a .NET exception object refers to (its
/// message, stack trace...): the strings among its first fields.
fn managed_strings(memory: &mut dyn GuestMemory, object: u64) -> Vec<String> {
    let mut found = Vec::new();
    for field in 1..20u64 {
        let value = rd64(memory, object + field * 8);
        if value == 0 || value > u32::MAX as u64 {
            continue;
        }
        let length = rd32(memory, value + 8);
        if length == 0 || length > 400 {
            continue;
        }
        let Some(bytes) = memory.read_bytes(value as u32 + 12, length as usize * 2) else { continue };
        let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        if units.iter().all(|&u| (0x20..0x7F).contains(&u) || u == 10 || u == 13) {
            found.push(String::from_utf16_lossy(&units));
        }
    }
    found
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    match name {
        "OTW_DispatchException64" => Some(dispatch_and_finish(ctx, memory, arg(0) as u32, arg(1) as u32, count)),
        "RaiseException" => {
            // (code, flags, count, arguments): ULONG_PTR arguments.
            let regs = caller(memory);
            let params: Vec<u64> = (0..arg(2).min(15)).map(|i| memory.read_u64(arg(3) as u32 + i as u32 * 8).unwrap_or(0)).collect();
            let record = context64::record(arg(0) as u32, arg(1) as u32 & EH_NONCONTINUABLE, regs.rip, &params);
            let (record, context) = place(ctx, memory, &record, &regs);
            if trace() {
                let module = module_of(ctx, memory, regs.rip).map(|(base, _)| module_name(ctx, base)).unwrap_or_default();
                eprintln!("[eh64] RaiseException {:#010x} from {:#x} ({module}) {params:x?}", arg(0), regs.rip);
                if arg(0) == 0xE06D_7363 && params.len() >= 4 {
                    eprintln!("[eh64]   C++ exception: {}", thrown_types(memory, params[2], params[3]).join(", "));
                }
                if arg(0) == 0xE043_4352 {
                    eprintln!("[eh64]   .NET exception: {params:x?} {}", managed_strings(memory, params.first().copied().unwrap_or(0)).join(" | "));
                }
            }
            Some(dispatch_and_finish(ctx, memory, record, context, count))
        }
        "RtlRaiseException" => {
            let regs = caller(memory);
            let bytes = memory.read_bytes(arg(0) as u32, context64::RECORD_SIZE as usize).unwrap_or_default();
            let (record, context) = place(ctx, memory, &bytes, &regs);
            Some(dispatch_and_finish(ctx, memory, record, context, count))
        }
        "RtlCaptureContext" => {
            let regs = caller(memory);
            context64::write(memory, arg(0) as u32, &regs);
            ok(0)
        }
        "RtlLookupFunctionEntry" => match lookup(ctx, memory, arg(0)) {
            Some((base, entry)) => {
                if arg(1) != 0 {
                    let _ = memory.write_u64(arg(1) as u32, base);
                }
                ok(entry)
            }
            None => {
                if arg(1) != 0 {
                    let _ = memory.write_u64(arg(1) as u32, 0);
                }
                ok(0)
            }
        },
        "RtlVirtualUnwind" => {
            // (type, base, pc, entry, context, &data, &frame, pointers)
            let mut regs = context64::read(memory, arg(4) as u32);
            regs.rip = arg(2);
            let (handler, data, frame) = virtual_unwind(memory, arg(0) as u32, arg(1), arg(3), &mut regs);
            context64::write(memory, arg(4) as u32, &regs);
            if arg(5) != 0 {
                let _ = memory.write_u64(arg(5) as u32, data);
            }
            if arg(6) != 0 {
                let _ = memory.write_u64(arg(6) as u32, frame);
            }
            ok(handler)
        }
        "RtlUnwindEx" | "RtlUnwind" => {
            unwind(ctx, memory, arg(0), arg(1), arg(2) as u32, arg(3));
            ok(0)
        }
        "__C_specific_handler" => ok(c_specific_handler(ctx, memory, arg(0) as u32, arg(1), arg(2) as u32, arg(3) as u32)),
        "RtlRestoreContext" => {
            let regs = context64::read(memory, arg(0) as u32);
            if arg(1) != 0 {
                restore(ctx, memory, regs, arg(1) as u32);
            } else {
                memory.request_resume_full(regs);
            }
            ok(0)
        }
        _ => None,
    }
}

/// The C compiler's language handler (`__try`/`__except`/`__finally`), as
/// MSVCRT and NTDLL export it for code whose unwind information names it:
/// the function's scope table (the handler data) lists the guarded ranges,
/// each with its filter or termination handler and the `__except` block
/// to go on at. Returns an `EXCEPTION_DISPOSITION`.
fn c_specific_handler(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u32, frame: u64, context: u32, dc: u32) -> u64 {
    const CONTINUE_EXECUTION: u64 = 0;
    const CONTINUE_SEARCH: u64 = 1;
    let base = rd64(memory, dc as u64 + 8);
    let control_pc = rd64(memory, dc as u64);
    let target_ip = rd64(memory, dc as u64 + 0x20);
    let table = rd64(memory, dc as u64 + 0x38);
    let first = rd32(memory, dc as u64 + 0x48);
    let flags = rd32(memory, record as u64 + 4);
    let scopes = c_scopes(memory, table);
    let pc = control_pc.wrapping_sub(base);
    if flags & (EH_UNWINDING | EH_EXIT_UNWIND) != 0 {
        // Unwinding: run the termination handlers of the ranges left.
        for (index, scope) in scopes.iter().enumerate().skip(first as usize) {
            if !scope.covers(pc) {
                continue;
            }
            let target = target_ip.wrapping_sub(base);
            if flags & EH_TARGET_UNWIND != 0 && scope.covers(target) {
                break;
            }
            if scope.jump != 0 {
                continue; // an __except block
            }
            let _ = memory.write_u32(dc + 0x48, index as u32 + 1);
            memory.call_guest_wide((base + scope.handler as u64) as u32, &[1, frame]);
        }
        return CONTINUE_SEARCH;
    }
    for scope in scopes.iter().skip(first as usize) {
        if !scope.covers(pc) || scope.jump == 0 {
            continue;
        }
        if scope.handler != 1 {
            // EXCEPTION_EXECUTE_HANDLER (1) without a filter; else ask it,
            // given { record, context }.
            let pointers = alloc(ctx, 16);
            let _ = memory.write_u64(pointers, record as u64);
            let _ = memory.write_u64(pointers + 8, context as u64);
            let verdict = memory.call_guest_wide((base + scope.handler as u64) as u32, &[pointers as u64, frame]).unwrap_or(0) as i32;
            release(ctx, pointers);
            match verdict {
                -1 => return CONTINUE_EXECUTION,
                0 => continue,
                _ => {}
            }
        }
        if trace() {
            eprintln!("[eh64] __C_specific_handler: __except at {:#x}", base + scope.jump as u64);
        }
        let code = rd32(memory, record as u64);
        unwind(ctx, memory, frame, base + scope.jump as u64, record, code as u64);
        return CONTINUE_SEARCH;
    }
    CONTINUE_SEARCH
}

/// One entry of a C scope table: RVAs of the guarded range, its filter (or
/// termination handler, or 1) and its `__except` block (0 for `__finally`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CScope {
    begin: u32,
    end: u32,
    handler: u32,
    jump: u32,
}

impl CScope {
    fn covers(&self, rva: u64) -> bool {
        (self.begin as u64..self.end as u64).contains(&rva)
    }
}

fn c_scopes(memory: &mut dyn GuestMemory, table: u64) -> Vec<CScope> {
    if table == 0 {
        return Vec::new();
    }
    let count = rd32(memory, table).min(1024);
    (0..count as u64)
        .map(|i| {
            let at = table + 4 + i * 16;
            CScope { begin: rd32(memory, at), end: rd32(memory, at + 4), handler: rd32(memory, at + 8), jump: rd32(memory, at + 12) }
        })
        .collect()
}

/// The type names a C++ exception may be caught as (its ThrowInfo's
/// catchable types, x64: RVAs from the throwing module's `base`), for
/// OTW_TRACE_EH: ".?AVbad_alloc@std@@" and its bases.
fn thrown_types(memory: &mut dyn GuestMemory, throw_info: u64, base: u64) -> Vec<String> {
    let at = |rva: u32| (base + rva as u64) as u32;
    let Some(array) = memory.read_u32(throw_info as u32 + 12).filter(|&rva| rva != 0) else {
        return vec!["?".into()];
    };
    let count = memory.read_u32(at(array)).unwrap_or(0).min(16);
    (0..count)
        .filter_map(|i| {
            let catchable = memory.read_u32(at(array) + 4 + i * 4)?;
            let descriptor = memory.read_u32(at(catchable) + 4)?;
            let name = crate::kernel::memory::read_cstr(memory, at(descriptor) + 16);
            Some(String::from_utf8_lossy(&name).into_owned())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// Memory anywhere, and the guest calls made.
    #[derive(Default)]
    struct Recorded {
        bytes: std::collections::BTreeMap<u32, u8>,
        calls: Vec<(u32, Vec<u64>)>,
        verdict: u64,
    }

    impl GuestMemory for Recorded {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va + i as u32, b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.calls.push((func, args.to_vec()));
            Some(self.verdict)
        }
    }

    const BASE: u64 = 0x40_0000;
    const RECORD: u32 = 0x1000;
    const DC: u32 = 0x2000;
    const TABLE: u32 = 0x3000;

    /// A dispatcher context at `pc` (an RVA) over one scope.
    fn setup(memory: &mut Recorded, pc: u32, scope: CScope, flags: u32) {
        memory.write_u32(RECORD + 4, flags).unwrap();
        memory.write_u64(DC, BASE + pc as u64).unwrap();
        memory.write_u64(DC + 8, BASE).unwrap();
        memory.write_u64(DC + 0x38, TABLE as u64).unwrap();
        memory.write_u32(DC + 0x48, 0).unwrap();
        memory.write_u32(TABLE, 1).unwrap();
        for (i, value) in [scope.begin, scope.end, scope.handler, scope.jump].into_iter().enumerate() {
            memory.write_u32(TABLE + 4 + i as u32 * 4, value).unwrap();
        }
    }

    #[test]
    fn finally_blocks_run_while_unwinding() {
        // MinGW's code names msvcrt!__C_specific_handler for its __finally.
        let ctx = ApiContext::default();
        let mut memory = Recorded::default();
        setup(&mut memory, 0x110, CScope { begin: 0x100, end: 0x200, handler: 0x500, jump: 0 }, EH_UNWINDING);
        assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD, 0x7000, 0, DC), 1);
        assert_eq!(memory.calls, vec![((BASE + 0x500) as u32, vec![1, 0x7000])]);
        assert_eq!(memory.read_u32(DC + 0x48), Some(1), "the scope is done");
        // Outside the range: nothing runs.
        let mut memory = Recorded::default();
        setup(&mut memory, 0x210, CScope { begin: 0x100, end: 0x200, handler: 0x500, jump: 0 }, EH_UNWINDING);
        assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD, 0x7000, 0, DC), 1);
        assert!(memory.calls.is_empty());
    }

    #[test]
    fn filters_decide_while_dispatching() {
        let ctx = ApiContext::default();
        // The filter says EXCEPTION_CONTINUE_SEARCH (0): look further out.
        let mut memory = Recorded::default();
        setup(&mut memory, 0x110, CScope { begin: 0x100, end: 0x200, handler: 0x600, jump: 0x180 }, 0);
        assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD, 0x7000, 0x5000, DC), 1);
        assert_eq!(memory.calls.len(), 1);
        assert_eq!(memory.calls[0].0, (BASE + 0x600) as u32);
        assert_eq!(memory.calls[0].1[1], 0x7000, "the frame goes second");
        // EXCEPTION_CONTINUE_EXECUTION (-1): resume where it happened.
        let mut memory = Recorded { verdict: u32::MAX as u64, ..Recorded::default() };
        setup(&mut memory, 0x110, CScope { begin: 0x100, end: 0x200, handler: 0x600, jump: 0x180 }, 0);
        assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD, 0x7000, 0x5000, DC), 0);
        // A __finally is not asked while dispatching.
        let mut memory = Recorded::default();
        setup(&mut memory, 0x110, CScope { begin: 0x100, end: 0x200, handler: 0x500, jump: 0 }, 0);
        assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD, 0x7000, 0, DC), 1);
        assert!(memory.calls.is_empty());
    }

    #[test]
    fn generated_code_is_looked_up_through_the_programs_callback() {
        // The .NET runtime's JIT-compiled code: RtlInstallFunctionTableCallback
        // over its code heap; the callback finds the function's entry.
        let ctx = ApiContext::default();
        let mut memory = Recorded { verdict: 0x9000, ..Recorded::default() };
        crate::win32::nt6::call(&ctx, &mut memory, "RtlInstallFunctionTableCallback", &[0x7_0003, 0x7_0000, 0x1_0000, 0x8000, 0x42, 0]);
        assert_eq!(lookup(&ctx, &mut memory, 0x7_1234), Some((0x7_0000, 0x9000)));
        assert_eq!(memory.calls, vec![(0x8000, vec![0x7_1234, 0x42])]);
        assert_eq!(lookup(&ctx, &mut memory, 0x9_0000), None, "outside its range: not asked");
        assert_eq!(memory.calls.len(), 1);
        // The callback finding nothing: no entry (a leaf function).
        memory.verdict = 0;
        assert_eq!(lookup(&ctx, &mut memory, 0x7_1234), None);
        // Deleted: not asked any more.
        crate::win32::nt::call(&ctx, &mut memory, "RtlDeleteFunctionTable", &[0x7_0003]);
        assert_eq!(lookup(&ctx, &mut memory, 0x7_1234), None);
        assert_eq!(memory.calls.len(), 2);
    }

    #[test]
    fn an_exception_no_frame_takes_goes_to_the_top_level_filter() {
        // The .NET runtime prints an unhandled exception from the filter
        // it set with SetUnhandledExceptionFilter.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().unhandled_filter = 0x8800;
        let mut memory = Recorded::default();
        memory.write_u32(RECORD, 0xE043_4352).unwrap();
        let outcome = dispatch_and_finish(&ctx, &mut memory, RECORD, 0x4000, 4);
        assert_eq!(outcome.exit_code, Some(0xE043_4352), "EXCEPTION_CONTINUE_SEARCH: the process ends");
        let (filter, args) = memory.calls.last().cloned().unwrap();
        assert_eq!(filter, 0x8800);
        assert_eq!(memory.read_u64(args[0] as u32), Some(RECORD as u64), "EXCEPTION_POINTERS");
        assert_eq!(memory.read_u64(args[0] as u32 + 8), Some(0x4000));
    }
}
