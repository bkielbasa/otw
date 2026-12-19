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
        context64, context_arm64, eh,
        layout::SENTINEL_BASE,
        memory::FullRegisters,
        unwind_arm64,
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
const EH_COLLIDED_UNWIND: u32 = 0x40;

/// DISPATCHER_CONTEXT.ScopeIndex, on x64 and ARM64 alike.
const DC_SCOPE_INDEX: u32 = 0x48;

const STATUS_UNWIND: u32 = 0xC000_0027;
const STATUS_LONGJUMP: u32 = 0x8000_0026;
const STATUS_UNWIND_CONSOLIDATE: u32 = 0x8000_0029;
const STATUS_NONCONTINUABLE_EXCEPTION: u32 = 0xC000_0025;
const STATUS_INVALID_DISPOSITION: u32 = 0xC000_0026;

const DISPATCHER_CONTEXT_SIZE: u32 = 0x50;
const DISPATCHER_CONTEXT_ARM64_SIZE: u32 = 0x58;
const DISPATCHER_CONTEXT_ARM64_ALLOC: u32 = DISPATCHER_CONTEXT_ARM64_SIZE + 0xA0;

#[derive(Debug, Default)]
pub struct State {
    /// Each module's function table: (begin, end, unwind_or_entry) RVAs, sorted.
    tables: HashMap<u32, Rc<Vec<[u32; 3]>>>,
    /// Where a stack walk continues past a call the subsystem made into
    /// guest code for exception handling: the stack pointer at the call,
    /// and the `(context, unwound_to_call)` beyond it — the exception's for
    /// handlers called while dispatching, the target frame's for a
    /// consolidation callback running a catch block (as a machine frame would).
    boundaries: Vec<(u32, (FullRegisters, bool))>,
    /// The unwinds whose language handler is running, by the stack
    /// pointer at its call: where an exception raised in a termination
    /// handler collides with the unwind (#437).
    collided: Vec<(u32, Collided)>,
    /// `OTW_HandlerReturn64`'s thunk, once a handler has run in guest code.
    handler_return: Option<u32>,
    /// The dispatches whose handler runs in guest code (`run_in_guest`),
    /// of every thread, oldest first.
    in_guest: Vec<InGuest>,
    /// Exceptions a call of the system's raised to the vectored handlers
    /// alone (`raise_to_vectored`), whose handlers ran in guest code and
    /// are done: the call, made again, goes on from there (`raised_before`).
    raised: Vec<Raised>,
}

/// A raise to the vectored handlers alone that is done (see `State::raised`).
#[derive(Clone, Debug)]
struct Raised {
    thread: u32,
    /// The stack pointer of the call that raised, at its entry.
    sp: u64,
    code: u32,
    continued: bool,
    carried: [u64; 2],
}

/// What `raise_to_vectored` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Raise {
    /// The handlers ran (as nested calls): whether one of them returned
    /// EXCEPTION_CONTINUE_EXECUTION, or went on elsewhere itself.
    Done(bool),
    /// The call being made returns into the first handler, in guest code;
    /// the handlers done, the call is made again, and `raised_before`
    /// tells it then how they ended. The call must do nothing more now.
    InGuest,
}

/// An unwind (RtlUnwindEx) calling a frame's language handler. On Windows
/// it calls it through RtlpExecuteHandlerForUnwind, whose own handler
/// answers ExceptionCollidedUnwind to any walk that reaches it (an
/// exception raised in a `__finally`, a `finally` funclet): the walk then
/// goes on from the frame being unwound, with the unwind's dispatcher
/// context (its ScopeIndex), and never visits the frames the unwind had
/// already left.
#[derive(Clone, Debug)]
struct Collided {
    /// The frame being unwound: the context record the unwind handed its
    /// handler (read when the walk collides: the handler may have changed
    /// it, as CoreCLR does when it fixes the nonvolatile registers before
    /// it calls a catch), whether unwound to a call, and the callback
    /// levels the unwind's walk had left there.
    context: u32,
    unwound: bool,
    levels: Vec<u32>,
    /// The unwind's dispatcher context: its ScopeIndex is read when the
    /// walk collides (the language handler moves it on before each
    /// termination handler it calls).
    dc: u32,
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_EH").is_some()
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "OTW_DispatchException64" | "RtlRestoreContext" => 2,
        HANDLER_RETURN => 0,
        "RtlCaptureContext" | "RtlRaiseException" | "SetUnhandledExceptionFilter" | "UnhandledExceptionFilter" => 1,
        "RtlLookupFunctionEntry" => 3,
        "RtlVirtualUnwind" => 8,
        "RtlUnwindEx" => 6,
        "RtlUnwind" | "RaiseException" | "__C_specific_handler" => 4,
        _ => return None,
    })
}

fn rd_bytes(memory: &mut dyn GuestMemory, va: u64, len: usize) -> Option<Vec<u8>> {
    memory.read_bytes_at(va, len).or_else(|| memory.read_bytes(va as u32, len))
}

fn rd32(memory: &mut dyn GuestMemory, va: u64) -> u32 {
    rd_bytes(memory, va, 4)
        .and_then(|b| b.try_into().ok())
        .map(u32::from_le_bytes)
        .unwrap_or(0)
}

fn rd64(memory: &mut dyn GuestMemory, va: u64) -> u64 {
    rd_bytes(memory, va, 8)
        .and_then(|b| b.try_into().ok())
        .map(u64::from_le_bytes)
        .unwrap_or(0)
}

fn rd8(memory: &mut dyn GuestMemory, va: u64) -> u8 {
    rd_bytes(memory, va, 1).and_then(|b| b.first().copied()).unwrap_or(0)
}

fn reg_pc(arm64: bool, regs: &FullRegisters) -> u64 {
    if arm64 { regs.arm64_pc } else { regs.rip }
}

fn set_reg_pc(arm64: bool, regs: &mut FullRegisters, pc: u64) {
    if arm64 {
        regs.arm64_pc = pc;
    } else {
        regs.rip = pc;
    }
}

fn reg_sp(arm64: bool, regs: &FullRegisters) -> u64 {
    if arm64 { regs.arm64_sp } else { regs.gpr[4] }
}

fn set_reg_sp(arm64: bool, regs: &mut FullRegisters, sp: u64) {
    if arm64 {
        regs.arm64_sp = sp;
    } else {
        regs.gpr[4] = sp;
    }
}

fn set_reg_ret(arm64: bool, regs: &mut FullRegisters, value: u64) {
    if arm64 {
        regs.arm64_x[0] = value;
    } else {
        regs.gpr[0] = value;
    }
}

fn ctx_size(arm64: bool) -> u32 {
    if arm64 { context_arm64::CONTEXT_SIZE } else { context64::CONTEXT_SIZE }
}

fn dc_alloc_size(arm64: bool) -> u32 {
    if arm64 { DISPATCHER_CONTEXT_ARM64_ALLOC } else { DISPATCHER_CONTEXT_SIZE }
}

fn ctx_read(memory: &mut dyn GuestMemory, va: u32) -> FullRegisters {
    if memory.is_arm64() {
        context_arm64::read(memory, va)
    } else {
        context64::read(memory, va)
    }
}

fn ctx_write(memory: &mut dyn GuestMemory, va: u32, regs: &FullRegisters, unwound_to_call: bool) {
    if memory.is_arm64() {
        context_arm64::write(memory, va, regs);
        if unwound_to_call {
            let flags = rd32(memory, va as u64);
            let _ = memory.write_u32(va, flags | unwind_arm64::CONTEXT_UNWOUND_TO_CALL);
        }
    } else {
        context64::write(memory, va, regs);
    }
}

fn is_arm64_base(memory: &mut dyn GuestMemory, base: u64) -> bool {
    if base != 0 {
        let pe = rd32(memory, base + 0x3C) as u64;
        if rd32(memory, base + pe) == 0x4550 {
            if let Some(m) = rd_bytes(memory, base + pe + 4, 2) {
                if m == [0x64, 0xAA] {
                    return true;
                }
                if m == [0x64, 0x86] {
                    return false;
                }
            }
        }
    }
    memory.is_arm64()
}

fn alloc(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0)
}

fn release(ctx: &ApiContext, va: u32) {
    ctx.shared.borrow_mut().heap.free(va);
}

// ── Function tables ──────────────────────────────────────────────────────

/// The 64-bit module containing an address: its base and size.
/// An address in a program mapped at its preferred base above 4 GiB as
/// well as low (#129, `PeImage::high_base`) as the same place in the low
/// view, where the system knows the image; any other address as it is.
/// (The image's header keeps the base it was linked for: the high one.)
pub fn image_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, pc: u64) -> u64 {
    if pc <= u32::MAX as u64 {
        return pc;
    }
    let low = pc as u32;
    let mut bases = vec![ctx.image_base];
    bases.extend(ctx.modules.borrow().iter().map(|m| m.image_base));
    for base in bases {
        if base == 0 || low < base {
            continue;
        }
        let pe = rd32(memory, base as u64 + 0x3C);
        if rd32(memory, (base + pe) as u64) != 0x4550 || memory.read_bytes(base + pe + 24, 2) != Some(vec![0x0B, 0x02]) {
            continue;
        }
        let size = rd32(memory, (base + pe + 24 + 56) as u64);
        let linked = rd64(memory, (base + pe + 24 + 24) as u64);
        if (low as u64) < base as u64 + size as u64 && linked > u32::MAX as u64 && linked as u32 == base && pc - linked < size as u64 {
            return low as u64;
        }
    }
    pc
}

fn module_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, pc: u64) -> Option<(u32, u32)> {
    let pc = image_view(ctx, memory, pc);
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
    let entries: Vec<[u32; 3]> = if is_arm64_base(memory, base as u64) {
        let image_size = rd32(memory, (base + pe + 24 + 56) as u64);
        let mut raw: Vec<(unwind_arm64::PdataEntry, u32)> = bytes
            .chunks_exact(8)
            .enumerate()
            .filter_map(|(i, c)| {
                let begin_rva = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                let unwind_data = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
                (!(begin_rva == 0 && unwind_data == 0))
                    .then_some((unwind_arm64::PdataEntry { begin_rva, unwind_data }, rva + (i as u32) * 8))
            })
            .collect();
        raw.sort_by_key(|(e, _)| e.begin_rva);
        (0..raw.len())
            .map(|i| {
                let (pentry, entry_rva) = raw[i];
                let next_begin = raw.get(i + 1).map(|(e, _)| e.begin_rva);
                let end_rva = unwind_arm64::function_end_rva(memory, base as u64, pentry, next_begin, image_size);
                [pentry.begin_rva, end_rva, entry_rva]
            })
            .collect()
    } else {
        let mut entries: Vec<[u32; 3]> = bytes
            .chunks_exact(12)
            .map(|c| [0, 4, 8].map(|o| u32::from_le_bytes([c[o], c[o + 1], c[o + 2], c[o + 3]])))
            .collect();
        entries.sort_by_key(|e| e[0]);
        entries
    };
    let table = Rc::new(entries);
    ctx.shared.borrow_mut().seh.tables.insert(base, table.clone());
    table
}

/// RtlLookupFunctionEntry: the image (or table) base and the address of
/// the RUNTIME_FUNCTION covering `pc`.
pub fn lookup(ctx: &ApiContext, memory: &mut dyn GuestMemory, pc: u64) -> Option<(u64, u64)> {
    let pc = image_view(ctx, memory, pc);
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
        if is_arm64_base(memory, base as u64) {
            return Some((base as u64, base as u64 + entry[2] as u64));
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
                return Some((base as u64, primary_entry(memory, base as u64, at)));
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
        if is_arm64_base(memory, base) {
            for index in 0..count as u64 {
                let at = table + index * 8;
                let pentry = unwind_arm64::PdataEntry {
                    begin_rva: rd32(memory, at),
                    unwind_data: rd32(memory, at + 4),
                };
                if pentry.begin_rva == 0 && pentry.unwind_data == 0 {
                    continue;
                }
                let end = unwind_arm64::function_end_rva(memory, base, pentry, None, u32::MAX) as u64;
                if (pentry.begin_rva as u64) <= rva && rva < end {
                    return Some((base, at));
                }
            }
        } else {
            for index in 0..count as u64 {
                let at = table + index * 12;
                let (begin, end) = (rd32(memory, at) as u64, rd32(memory, at + 4) as u64);
                if begin <= rva && rva < end {
                    return Some((base, primary_entry(memory, base, at)));
                }
            }
        }
    }
    // Tables the program looks up itself (the .NET runtime's JIT code):
    // its callback gives the entry, relative to the table's base.
    if let Some(table) = crate::win32::nt6::clr::table_callback(ctx, pc) {
        let entry = memory.call_guest_at(table.callback, &[pc, table.context]).unwrap_or(0);
        if entry != 0 {
            return Some((table.base, entry));
        }
    }
    None
}

/// The entry of the function a RUNTIME_FUNCTION belongs to. An entry
/// whose UnwindData has its low bit set (RUNTIME_FUNCTION_INDIRECTION)
/// covers a piece of a function the compiler moved away from it (a cold
/// block): it holds the RVA of the function's own entry instead of unwind
/// data. Windows' RtlLookupFunctionEntry gives that entry, and code that
/// reads the entry itself depends on it: the C runtime's
/// __GSHandlerCheck finds the frame's security cookie through the unwind
/// data of `DispatcherContext->FunctionEntry` (#443).
fn primary_entry(memory: &mut dyn GuestMemory, base: u64, mut at: u64) -> u64 {
    // Each step leads to another entry; a few at most in real images, and
    // a loop in a broken table must not hang the walk.
    for _ in 0..8 {
        let unwind = rd32(memory, at + 8);
        if unwind & 1 == 0 {
            break;
        }
        at = base + (unwind & !1) as u64;
    }
    at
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
fn unwind_epilog(memory: &mut dyn GuestMemory, regs: &mut FullRegisters, begin: u64, end: u64, saved: &mut Saved) -> bool {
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
    /// (ARM64: KNONVOLATILE_CONTEXT_POINTERS_ARM64) at `va`.
    pub fn write_pointers(&self, memory: &mut dyn GuestMemory, va: u32, arm64: bool) {
        if arm64 {
            for (offset, at) in self.arm64.pointers() {
                let _ = memory.write_u64(va + offset, at);
            }
            return;
        }
        for (index, at) in self.xmm.iter().enumerate() {
            if let Some(at) = at {
                let _ = memory.write_u64(va + index as u32 * 8, *at);
            }
        }
        for (index, at) in self.gpr.iter().enumerate() {
            if let Some(at) = at {
                let _ = memory.write_u64(va + 0x80 + index as u32 * 8, *at);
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
                memory.read_bytes((info + 4 + (i + n) as u64 * 2) as u32, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0)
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
                        let bytes = memory.read_bytes(at as u32, 16).unwrap_or_else(|| vec![0; 16]);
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
struct Step {
    control_pc: u64,
    unwound: bool,
    handler: u64,
    data: u64,
    frame: u64,
    base: u64,
    entry: u64,
    next: FullRegisters,
    next_unwound: bool,
}

fn step(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    kind: u32,
    regs: &FullRegisters,
    unwound_to_call: bool,
    levels: &mut Vec<u32>,
) -> Option<Step> {
    let arm64 = memory.is_arm64();
    let mut regs = regs.clone();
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
        let mut next = regs.clone();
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
    let mut next = regs.clone();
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
            // of the stack.
            if !crate::win32::native::is_leaf(ctx, control_pc) {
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
/// following callback boundaries.
fn fill_dispatcher_context(
    memory: &mut dyn GuestMemory,
    dc: u32,
    regs: &FullRegisters,
    step: &Step,
    target_ip: u64,
    context: u32,
) {
    if memory.is_arm64() {
        let mut bytes = vec![0u8; DISPATCHER_CONTEXT_ARM64_ALLOC as usize];
        let nonvol_va = (dc + DISPATCHER_CONTEXT_ARM64_SIZE) as u64;
        for (index, value) in [
            step.control_pc,
            step.base,
            step.entry,
            step.frame,
            target_ip,
            context as u64,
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
        let _ = memory.write_bytes(dc, &bytes);
        return;
    }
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
///
/// A level where an unwind called a language handler is a collided
/// unwind: the walk goes on at the frame being unwound, and `collided`
/// says so (the caller calls that frame's handler with the unwind's
/// ScopeIndex).
fn settle(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    regs: &mut FullRegisters,
    unwound_to_call: &mut bool,
    levels: &mut Vec<u32>,
    collided: &mut Option<Collided>,
) -> bool {
    let arm64 = memory.is_arm64();
    loop {
        // The return from a handler run in guest code: on beyond it.
        if !arm64 {
            if let Some((beyond, unwound)) = beyond_handler(ctx, memory.current_thread(), regs) {
                if trace() {
                    eprintln!("[eh64] past a handler's call: on at {:#x} sp {:#x}", beyond.rip, beyond.gpr[4]);
                }
                *regs = beyond;
                *unwound_to_call = unwound;
                continue;
            }
        }
        if reg_pc(arm64, regs) != SENTINEL_BASE as u64 {
            break;
        }
        let Some(level) = levels.pop() else { return false };
        let unwinding = ctx.shared.borrow().seh.collided.iter().rev().find(|(at, _)| *at == level).map(|(_, c)| c.clone());
        if let Some(unwinding) = unwinding {
            *regs = ctx_read(memory, unwinding.context);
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
                *regs = target;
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
                    let record = crate::kernel::levels::arm64_level_record(level as u64);
                    regs.arm64_pc = rd64(memory, record + 8);
                    regs.arm64_x[30] = regs.arm64_pc;
                    regs.arm64_sp = level as u64;
                } else {
                    regs.rip = rd64(memory, level as u64);
                    regs.gpr[4] = level as u64 + 8;
                }
            }
        }
    }
    true
}

// ── Dispatch ─────────────────────────────────────────────────────────────

/// `RaiseException(code, 0, params)` inside a function of the system's
/// that catches it itself (`__except` around the raise): only the
/// process's vectored handlers see it, before the function's own frame
/// takes it; the program's frame handlers never do. Whether one of the
/// handlers returned EXCEPTION_CONTINUE_EXECUTION (-1). Called from inside
/// an API call, `inside` (a KERNEL32 function): the record's address and
/// the context's instruction pointer are that function's own (its thunk),
/// its stack pointer at the return address, as a leaf function that has
/// just been entered. On Windows they are inside KERNELBASE, never in the
/// caller's code: CoreCLR's vectored handler takes an exception whose
/// context is at managed code for one of managed code's own and throws it
/// there (ILSpy's Trace.WriteLine at start-up, OutputDebugStringW from a
/// P/Invoke, ended the program with an SEHException, #58). Where there
/// is no thunk to give, the caller's address. OutputDebugString raises
/// its DBG_PRINTEXCEPTION_C this way (#263).
///
/// For a 32-bit process too: its EXCEPTION_RECORD and i386 CONTEXT, its
/// handlers called as stdcall.
///
/// Where handlers run in guest code (the headless x64 runner,
/// `GuestMemory::handlers_in_guest`) the vectored handlers do too (#489):
/// the call being made returns into the first, each returns into
/// `OTW_HandlerReturn64`, and after the last the thread goes on at the
/// exception's context, which is `inside`'s thunk as the program called
/// it: the call is made again, asks `raised_before`, and goes on from
/// its raise (`Raise::InGuest`; `carried` is what it wants back then).
/// Called nested instead, a handler that waited (CoreCLR's takes locks)
/// could not come off the CPU, and what it waited for, it waited for
/// with every thread beneath it on the host stack stopped (#475, #478).
pub fn raise_to_vectored(ctx: &ApiContext, memory: &mut dyn GuestMemory, inside: &str, code: u32, params: &[u64], carried: [u64; 2]) -> Raise {
    let handlers = super::nt::exception_handlers(ctx);
    if handlers.exception.is_empty() {
        return Raise::Done(false);
    }
    let wide = memory.ptr_size() == 8;
    let thunk = super::kernel32::import_thunk(ctx, "KERNEL32.dll", inside);
    if let (Some(inside), Some(back)) = (thunk, handler_return_thunk(ctx, memory)) {
        let mut regs = memory.full_registers().unwrap_or_default();
        regs.rip = inside as u64;
        let sp = regs.gpr[4] as u32;
        let bytes = context64::record(code, 0, regs.rip, params);
        let (record, context) = (alloc(ctx, context64::RECORD_SIZE), alloc(ctx, ctx_size(false)));
        let _ = memory.write_bytes(record, &bytes);
        ctx_write(memory, context, &regs, false);
        if trace() {
            eprintln!("[eh] {code:#010x} to {} vectored handler(s) in guest code {params:x?}", handlers.exception.len());
        }
        let mut dispatch = Dispatch::new(ctx, memory, record, context);
        dispatch.vectored_only = Some(VectoredOnly { regs, carried, continued: false });
        forget_left(ctx, memory.current_thread(), sp);
        let next = dispatch.advance(ctx, memory, None);
        let _ = run_in_guest(ctx, memory, dispatch, next, sp, back, 0);
        return Raise::InGuest;
    }
    let (record, context, pointers) = if wide {
        let arm64 = memory.is_arm64();
        let regs = match thunk {
            Some(thunk) => {
                let mut regs = memory.full_registers().unwrap_or_default();
                if arm64 {
                    regs.arm64_pc = thunk as u64;
                } else {
                    regs.rip = thunk as u64;
                }
                regs
            }
            None => caller(memory),
        };
        let bytes = context64::record(code, 0, reg_pc(arm64, &regs), params);
        let (record, context, pointers) = (alloc(ctx, context64::RECORD_SIZE), alloc(ctx, ctx_size(arm64)), alloc(ctx, 16));
        let _ = memory.write_bytes(record, &bytes);
        ctx_write(memory, context, &regs, false);
        let _ = memory.write_u64(pointers, record as u64);
        let _ = memory.write_u64(pointers + 8, context as u64);
        (record, context, pointers)
    } else {
        let registers = memory.registers().unwrap_or_default();
        // (eip, esp): in the function, the return address on top; else
        // back in the caller.
        let (eip, esp) = match thunk {
            Some(thunk) => (thunk, registers.esp),
            None => (memory.read_u32(registers.esp).unwrap_or(0), registers.esp.wrapping_add(4)),
        };
        let (record, context, pointers) = (alloc(ctx, eh::RECORD_SIZE), alloc(ctx, eh::CONTEXT_SIZE), alloc(ctx, 8));
        let mut bytes = vec![0u8; eh::RECORD_SIZE as usize];
        let count = params.len().min(15);
        for (at, value) in [(0, code), (12, eip), (16, count as u32)] {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        for (index, value) in params.iter().take(count).enumerate() {
            bytes[20 + index * 4..24 + index * 4].copy_from_slice(&(*value as u32).to_le_bytes());
        }
        let _ = memory.write_bytes(record, &bytes);
        let mut bytes = vec![0u8; eh::CONTEXT_SIZE as usize];
        let put = |bytes: &mut Vec<u8>, at: u32, value: u32| bytes[at as usize..at as usize + 4].copy_from_slice(&value.to_le_bytes());
        put(&mut bytes, 0, 0x0001_0007); // CONTEXT_FULL
        for (at, value) in [
            (eh::CTX_EDI, registers.edi),
            (eh::CTX_ESI, registers.esi),
            (eh::CTX_EBX, registers.ebx),
            (eh::CTX_EDX, registers.edx),
            (eh::CTX_ECX, registers.ecx),
            (eh::CTX_EAX, registers.eax),
            (eh::CTX_EBP, registers.ebp),
            (eh::CTX_EIP, eip),
            (eh::CTX_ESP, esp),
        ] {
            put(&mut bytes, at, value);
        }
        let _ = memory.write_bytes(context, &bytes);
        let _ = memory.write_u32(pointers, record);
        let _ = memory.write_u32(pointers + 4, context);
        (record, context, pointers)
    };
    if trace() {
        eprintln!("[eh] {code:#010x} to {} vectored handler(s) {params:x?}", handlers.exception.len());
    }
    // A handler that continues: the continue handlers see it too (#284).
    let continued = match eh::call_vectored(memory, &handlers.exception, pointers as u64) {
        Some(true) => eh::call_vectored(memory, &handlers.continue_, pointers as u64).map(|_| true),
        other => other,
    };
    // (A handler that jumped elsewhere: the blocks stay.)
    let Some(continued) = continued else { return Raise::Done(true) };
    for block in [record, context, pointers] {
        release(ctx, block);
    }
    Raise::Done(continued)
}

/// The call being made is one made again after its exception's vectored
/// handlers ran in guest code (`Raise::InGuest`): the exception's code,
/// whether a handler returned EXCEPTION_CONTINUE_EXECUTION, and what the
/// call gave `raise_to_vectored` to carry. None for a call made afresh.
pub fn raised_before(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<(u32, bool, [u64; 2])> {
    if ctx.shared.borrow().seh.raised.is_empty() {
        return None;
    }
    let thread = memory.current_thread();
    let sp = memory.full_registers()?.gpr[4];
    let mut shared = ctx.shared.borrow_mut();
    let index = shared.seh.raised.iter().rposition(|r| r.thread == thread && r.sp == sp)?;
    let raised = shared.seh.raised.remove(index);
    Some((raised.code, raised.continued, raised.carried))
}

/// A dispatch to the vectored handlers alone (`raise_to_vectored`).
#[derive(Clone, Debug)]
struct VectoredOnly {
    /// The registers of the call that raised, at its entry: where the
    /// thread goes on (the call made again) when the handlers are done.
    regs: FullRegisters,
    carried: [u64; 2],
    /// A handler returned EXCEPTION_CONTINUE_EXECUTION.
    continued: bool,
}

/// One exception's dispatch (NTDLL's `RtlDispatchException` and what
/// `KiUserExceptionDispatcher` does after it) as a series of steps: each
/// handler it calls is a step's end, and the next step begins with what
/// that handler returned. The vectored handlers first, then each frame's
/// language handler, then the top-level filter; when one of them goes on
/// at the context, the vectored continue handlers before it does.
///
/// Two ways to run it. Called from the subsystem (`run_nested`), each
/// handler runs as a callback nested in the call that raised: inside it
/// the thread cannot come off the CPU. In guest code (`run_in_guest`,
/// the headless x64 runner), the call that raised returns into the
/// handler, the handler returns into `OTW_HandlerReturn64`, which takes
/// the next step: no callback level, so a handler that waits comes off
/// the CPU like any other code. On the runner, where threads that wait
/// inside a callback run the others nested on the host stack, a thread
/// run from another's wait that raised and, in its handler, waited for
/// something only that thread could do waited for good (#478).
#[derive(Clone, Debug)]
struct Dispatch {
    record: u32,
    context: u32,
    /// EXCEPTION_POINTERS for the vectored handlers and the filter (0
    /// when the process has none of them).
    pointers: u32,
    handlers: eh::Vectored,
    code: u32,
    flags: u32,
    stage: Stage,
    /// The frame walk: where it is, whether unwound to a call, the
    /// callback levels it has not passed yet, a collided unwind it met.
    regs: FullRegisters,
    unwound: bool,
    levels: Vec<u32>,
    collided: Option<Collided>,
    /// The context and dispatcher context handed to frame handlers.
    work: u32,
    dc: u32,
    /// Where the walk goes on when the running frame handler says
    /// ExceptionContinueSearch.
    next: (FullRegisters, bool),
    steps: u32,
    /// The exception's context as the dispatch began: where a walk from
    /// inside one of its handlers goes on past the handler's call.
    beyond: (FullRegisters, bool),
    /// Run nested: the stack pointer of the callback level its frame
    /// handlers run in (a `boundaries` entry while they do).
    boundary: Option<u32>,
    /// The top-level filter took the crash (EXCEPTION_EXECUTE_HANDLER):
    /// its own report, no "has stopped working" (#28).
    filter_took: bool,
    /// Raised inside a call of the system's that catches it itself: no
    /// frame handler and no filter is asked (`raise_to_vectored`).
    vectored_only: Option<VectoredOnly>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Start,
    /// Vectored handler `n` is running.
    Vectored(usize),
    /// A frame's language handler is running.
    Frame,
    /// The top-level filter is running.
    Filter,
    /// Continue handler `n` is running (or is to run, at 0 with no
    /// result yet).
    Continuing(usize),
}

/// What a step ends with.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    /// Call a handler with these arguments.
    Call(u64, Vec<u64>),
    /// Go on at the context (as handlers may have changed it).
    Resume,
    /// The process ends with this code.
    Terminate(u32),
}

impl Dispatch {
    fn new(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u32, context: u32) -> Dispatch {
        let code = memory.read_u32(record).unwrap_or(0);
        let flags = memory.read_u32(record + 4).unwrap_or(0);
        // The vectored handlers', the continue handlers' and the top-level
        // filter's EXCEPTION_POINTERS, for a process that has any of them.
        let handlers = super::nt::exception_handlers(ctx);
        let pointers = if handlers == eh::Vectored::default() {
            0
        } else {
            let pointers = alloc(ctx, 16);
            let _ = memory.write_u64(pointers, record as u64);
            let _ = memory.write_u64(pointers + 8, context as u64);
            pointers
        };
        let arm64 = memory.is_arm64();
        let regs = ctx_read(memory, context);
        let unwound = arm64 && (rd32(memory, context as u64) & unwind_arm64::CONTEXT_UNWOUND_TO_CALL != 0);
        Dispatch {
            record,
            context,
            pointers,
            handlers,
            code,
            flags,
            stage: Stage::Start,
            beyond: (regs.clone(), unwound),
            next: (regs.clone(), unwound),
            regs,
            unwound,
            levels: memory.callback_levels(),
            collided: None,
            work: 0,
            dc: 0,
            steps: 0,
            boundary: None,
            filter_took: false,
            vectored_only: None,
        }
    }

    /// The next step, `returned` what the handler that ran last returned
    /// (None at the start, or when a nested call could not be made).
    fn advance(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, returned: Option<u64>) -> Next {
        let continued = returned.map(|r| r as u32 as i32) == Some(eh::EXCEPTION_CONTINUE_EXECUTION);
        match self.stage {
            Stage::Start => self.vectored(ctx, memory, 0),
            Stage::Vectored(n) => {
                if trace() {
                    eprintln!("[eh] vectored handler {:#x}: {returned:x?}", self.handlers.exception[n]);
                }
                if continued {
                    if let Some(only) = &mut self.vectored_only {
                        only.continued = true;
                    }
                    self.continuing(0, None)
                } else {
                    self.vectored(ctx, memory, n + 1)
                }
            }
            Stage::Frame => match returned {
                // ExceptionContinueExecution.
                Some(0) => {
                    self.end_walk(ctx);
                    if self.flags & EH_NONCONTINUABLE != 0 {
                        eprintln!("[eh] a handler continued a noncontinuable exception {:#010x}; terminating", self.code);
                        release(ctx, self.pointers);
                        return Next::Terminate(STATUS_NONCONTINUABLE_EXCEPTION);
                    }
                    self.continuing(0, None)
                }
                Some(_) => {
                    (self.regs, self.unwound) = self.next.clone();
                    self.walk(ctx, memory)
                }
                // The handler could not be called: no frame takes it.
                None => {
                    self.end_walk(ctx);
                    self.unhandled(ctx)
                }
            },
            Stage::Filter => {
                self.filter_took = returned.map(|r| r as u32 as i32) == Some(super::xp::EXCEPTION_EXECUTE_HANDLER);
                // EXCEPTION_CONTINUE_EXECUTION: go on with the context.
                if continued {
                    self.continuing(0, None)
                } else {
                    release(ctx, self.pointers);
                    Next::Terminate(self.code)
                }
            }
            Stage::Continuing(n) => self.continuing(n + 1, Some(continued)),
        }
    }

    fn vectored(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, n: usize) -> Next {
        match self.handlers.exception.get(n) {
            Some(&handler) => {
                self.stage = Stage::Vectored(n);
                Next::Call(handler, vec![self.pointers as u64])
            }
            // The call that raised takes it itself: no frame is asked.
            None if self.vectored_only.is_some() => Next::Resume,
            None => {
                let arm64 = memory.is_arm64();
                self.work = alloc(ctx, ctx_size(arm64));
                self.dc = alloc(ctx, dc_alloc_size(arm64));
                if let Some(boundary) = self.boundary {
                    // Handlers that walk the stack (unwinding) continue
                    // past their own call at the exception's context.
                    ctx.shared.borrow_mut().seh.boundaries.push((boundary, self.beyond.clone()));
                }
                self.walk(ctx, memory)
            }
        }
    }

    /// On up the stack to the next frame with a language handler.
    fn walk(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Next {
        let arm64 = memory.is_arm64();
        while self.steps < 4096 {
            self.steps += 1;
            if !settle(ctx, memory, &mut self.regs, &mut self.unwound, &mut self.levels, &mut self.collided) {
                break;
            }
            let Some(step) = step(ctx, memory, UNW_FLAG_EHANDLER, &self.regs, self.unwound, &mut self.levels) else { break };
            // Past a collided unwind: the frame being unwound's handler goes
            // on from the unwind's scope index.
            let scope_index = self.collided.take().map(|c: Collided| rd32(memory, (c.dc + DC_SCOPE_INDEX) as u64)).unwrap_or(0);
            if step.handler != 0 {
                if trace() {
                    let pc = reg_pc(arm64, &self.regs);
                    let module = module_of(ctx, memory, pc).map(|(base, _)| module_name(ctx, base)).unwrap_or_default();
                    eprintln!(
                        "[eh64] frame {:#x} at {pc:#x} ({module}): handler {:#x} (sp {:#x} fp {:#x})",
                        step.frame,
                        step.handler,
                        reg_sp(arm64, &self.regs),
                        if arm64 { self.regs.arm64_x[29] } else { self.regs.gpr[5] }
                    );
                }
                // While dispatching, Windows' DispatcherContext.ContextRecord
                // is the caller's context (the frame virtually unwound), as
                // CoreCLR's first pass takes it; while unwinding, the frame's own.
                ctx_write(memory, self.work, &step.next, step.next_unwound);
                fill_dispatcher_context(memory, self.dc, &self.regs, &step, 0, self.work);
                let _ = memory.write_u32(self.dc + DC_SCOPE_INDEX, scope_index);
                self.stage = Stage::Frame;
                self.next = (step.next.clone(), step.next_unwound);
                return Next::Call(step.handler, vec![self.record as u64, step.frame, self.context as u64, self.dc as u64]);
            }
            self.regs = step.next;
            self.unwound = step.next_unwound;
        }
        self.end_walk(ctx);
        self.unhandled(ctx)
    }

    /// No frame took it: the top-level filter (SetUnhandledExceptionFilter)
    /// has its say, as UnhandledExceptionFilter gives it on Windows (the
    /// .NET runtime reports the exception there).
    fn unhandled(&mut self, ctx: &ApiContext) -> Next {
        if self.handlers.filter != 0 {
            self.stage = Stage::Filter;
            return Next::Call(self.handlers.filter, vec![self.pointers as u64]);
        }
        release(ctx, self.pointers);
        Next::Terminate(self.code)
    }

    /// The continue handlers, each until one continues (`continued` says
    /// whether the last did), then on at the context (#284).
    fn continuing(&mut self, n: usize, continued: Option<bool>) -> Next {
        if continued != Some(true) {
            if let Some(&handler) = self.handlers.continue_.get(n) {
                self.stage = Stage::Continuing(n);
                return Next::Call(handler, vec![self.pointers as u64]);
            }
        }
        Next::Resume
    }

    /// The frame walk is over: its blocks go.
    fn end_walk(&mut self, ctx: &ApiContext) {
        if let Some(boundary) = self.boundary.take() {
            let mut shared = ctx.shared.borrow_mut();
            if let Some(index) = shared.seh.boundaries.iter().rposition(|(at, _)| *at == boundary) {
                shared.seh.boundaries.remove(index);
            }
        }
        for block in [std::mem::take(&mut self.work), std::mem::take(&mut self.dc)] {
            if block != 0 {
                release(ctx, block);
            }
        }
    }
}

/// The name of the call a handler run in guest code returns into.
pub const HANDLER_RETURN: &str = "OTW_HandlerReturn64";

/// Dispatch an exception whose record and context are in guest memory,
/// then resume or end the process: in guest code where the runner can
/// (`GuestMemory::handlers_in_guest`), otherwise nested.
fn dispatch_and_finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u32, context: u32, count: usize) -> ApiOutcome {
    if trace() {
        eprintln!("[eh64] dispatch {:#010x} at {:#x}", memory.read_u32(record).unwrap_or(0), memory.read_u64(record + 0x10).unwrap_or(0));
    }
    let mut dispatch = Dispatch::new(ctx, memory, record, context);
    if let Some(thunk) = handler_return_thunk(ctx, memory) {
        // Dispatches this thread left (resumed above them) are over.
        let sp = memory.full_registers().map(|r| r.gpr[4] as u32).unwrap_or(0);
        forget_left(ctx, memory.current_thread(), sp);
        let next = dispatch.advance(ctx, memory, None);
        return run_in_guest(ctx, memory, dispatch, next, sp, thunk, count);
    }
    run_nested(ctx, memory, dispatch, count)
}

/// The thunk a handler run in guest code returns into, where the runner
/// runs handlers so: the headless x64 runner (not ARM64's, not a 32-bit
/// process, not bare metal, whose threads have stacks of their own).
fn handler_return_thunk(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<u32> {
    if !memory.handlers_in_guest() || memory.is_arm64() || memory.ptr_size() != 8 {
        return None;
    }
    if let Some(thunk) = ctx.shared.borrow().seh.handler_return {
        return Some(thunk);
    }
    let thunk = super::kernel32::import_thunk(ctx, "KERNEL32.dll", HANDLER_RETURN)?;
    ctx.shared.borrow_mut().seh.handler_return = Some(thunk);
    Some(thunk)
}

/// Each handler a nested call, the dispatch's steps in one go.
fn run_nested(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut dispatch: Dispatch, count: usize) -> ApiOutcome {
    dispatch.boundary = Some(memory.full_registers().map(|r| reg_sp(memory.is_arm64(), &r) as u32).unwrap_or(0));
    let taken_over = |memory: &mut dyn GuestMemory| memory.resume_pending() || memory.stopping();
    let mut next = dispatch.advance(ctx, memory, None);
    loop {
        match next {
            Next::Call(handler, args) => {
                let result = memory.call_guest_at(handler, &args);
                if taken_over(memory) {
                    // A handler took over (resumed elsewhere, or the process
                    // ends). (It keeps EXCEPTION_POINTERS: it may still look.)
                    dispatch.end_walk(ctx);
                    return ApiOutcome::new(0, count);
                }
                next = dispatch.advance(ctx, memory, result);
            }
            Next::Resume | Next::Terminate(_) => return finish(ctx, memory, &dispatch, next, count),
        }
    }
}

/// Call the next handler in guest code: the call being made (the one
/// that raised, or `OTW_HandlerReturn64`) returns into it, with a frame
/// under `below` (the stack pointer the dispatch began at, under its
/// record and context) whose return address is `thunk`.
fn run_in_guest(ctx: &ApiContext, memory: &mut dyn GuestMemory, dispatch: Dispatch, next: Next, below: u32, thunk: u32, count: usize) -> ApiOutcome {
    let Next::Call(handler, args) = next else {
        return finish(ctx, memory, &dispatch, next, count);
    };
    let frame = handler_frame(below, args.len());
    let mut bytes = vec![0u8; 8 * (args.len().max(4) + 1)];
    bytes[..8].copy_from_slice(&(thunk as u64).to_le_bytes());
    for (index, arg) in args.iter().enumerate().skip(4) {
        bytes[8 + index * 8..16 + index * 8].copy_from_slice(&arg.to_le_bytes());
    }
    let _ = memory.write_bytes(frame, &bytes);
    let mut regs = memory.full_registers().unwrap_or_default();
    regs.rip = handler;
    regs.gpr[4] = frame as u64;
    // RCX, RDX, R8, R9.
    for (register, arg) in [1usize, 2, 8, 9].into_iter().zip(&args) {
        regs.gpr[register] = *arg;
    }
    if trace() {
        eprintln!("[eh64] {:?}: handler {handler:#x} in guest code, frame {frame:#x}", dispatch.stage);
    }
    let thread = memory.current_thread();
    ctx.shared.borrow_mut().seh.in_guest.push(InGuest { thread, frame, below, dispatch });
    memory.request_resume_full(regs);
    ApiOutcome::new(0, count)
}

/// Where a handler called in guest code gets its frame: under `below`, as
/// a nested call would (a gap, then the return address, the 32-byte home
/// area and any further arguments), 8 off 16-byte alignment at entry.
fn handler_frame(below: u32, args: usize) -> u32 {
    let slots = args.max(4) as u32;
    ((below.wrapping_sub(0x80 + 8 * (slots + 1))) & !0xF).wrapping_sub(8)
}

/// A handler run in guest code returned (into `OTW_HandlerReturn64`):
/// the dispatch it belongs to takes its next step.
fn handler_returned(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: usize) -> ApiOutcome {
    let regs = memory.full_registers().unwrap_or_default();
    let thread = memory.current_thread();
    let frame = (regs.gpr[4] as u32).wrapping_sub(8);
    let found = {
        let mut shared = ctx.shared.borrow_mut();
        let in_guest = &mut shared.seh.in_guest;
        match in_guest.iter().rposition(|d| d.thread == thread && d.frame == frame) {
            Some(index) => {
                // Dispatches of this thread begun after it, deeper in its
                // handler, were left without returning: over.
                let left: Vec<InGuest> = in_guest.drain(index + 1..).collect();
                let (keep, gone): (Vec<_>, Vec<_>) = left.into_iter().partition(|d| d.thread != thread);
                in_guest.extend(keep);
                Some((in_guest.remove(index), gone))
            }
            None => None,
        }
    };
    let Some((InGuest { below, mut dispatch, .. }, gone)) = found else {
        eprintln!("[eh64] thread {thread}: a handler returned at {frame:#x} with no dispatch there; terminating");
        return ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(STATUS_INVALID_DISPOSITION) };
    };
    for mut left in gone {
        left.dispatch.end_walk(ctx);
    }
    let Some(thunk) = handler_return_thunk(ctx, memory) else {
        return ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(STATUS_INVALID_DISPOSITION) };
    };
    let next = dispatch.advance(ctx, memory, Some(regs.gpr[0]));
    run_in_guest(ctx, memory, dispatch, next, below, thunk, count)
}

/// A dispatch whose handler runs in guest code.
#[derive(Clone, Debug)]
pub struct InGuest {
    thread: u32,
    /// Where the handler's return address is.
    frame: u32,
    /// The stack pointer the dispatch began at.
    below: u32,
    dispatch: Dispatch,
}

/// The thread has gone on at `sp`: its dispatches in guest code whose
/// handlers' frames are under it are over (a handler unwound to a catch
/// above them, or went on there itself).
fn forget_left(ctx: &ApiContext, thread: u32, sp: u32) {
    let gone: Vec<InGuest> = {
        let mut shared = ctx.shared.borrow_mut();
        let in_guest = &mut shared.seh.in_guest;
        let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(in_guest).into_iter().partition(|d| d.thread == thread && d.frame < sp);
        *in_guest = keep;
        // A thread that ended mid-dispatch, or never came back: at most a
        // few hundred kept.
        let excess = in_guest.len().saturating_sub(256);
        in_guest.drain(..excess);
        gone
    };
    for mut left in gone {
        left.dispatch.end_walk(ctx);
    }
}

/// Where a walk reaches the return into `OTW_HandlerReturn64` (a handler
/// run in guest code, `regs` just past its frame): the exception's
/// context beyond it, as the call to the handler from a dispatcher frame
/// would go on on Windows.
fn beyond_handler(ctx: &ApiContext, thread: u32, regs: &FullRegisters) -> Option<(FullRegisters, bool)> {
    let shared = ctx.shared.borrow();
    if shared.seh.handler_return != Some(regs.rip as u32) || regs.rip >> 32 != 0 {
        return None;
    }
    let frame = (regs.gpr[4] as u32).wrapping_sub(8);
    shared.seh.in_guest.iter().rev().find(|d| d.thread == thread && d.frame == frame).map(|d| d.dispatch.beyond.clone())
}

/// How a dispatch ends: on at the context (after the continue handlers),
/// or the process ends.
fn finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, dispatch: &Dispatch, next: Next, count: usize) -> ApiOutcome {
    match next {
        Next::Terminate(code) => {
            if code == dispatch.code {
                // "<program> has stopped working" (#28), unless the filter
                // reported it itself.
                if !dispatch.filter_took {
                    super::werfault::report(ctx, memory, dispatch.record as u64, dispatch.context as u64);
                }
                report_unhandled(ctx, memory, dispatch.record, dispatch.context, code);
            }
            ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) }
        }
        _ => {
            release(ctx, dispatch.pointers);
            if let Some(only) = &dispatch.vectored_only {
                // Back in the call that raised, made again: its thunk, the
                // registers as the program called it.
                for block in [dispatch.record, dispatch.context] {
                    release(ctx, block);
                }
                let raised = Raised { thread: memory.current_thread(), sp: only.regs.gpr[4], code: dispatch.code, continued: only.continued, carried: only.carried };
                {
                    let mut shared = ctx.shared.borrow_mut();
                    let done = &mut shared.seh.raised;
                    // (A thread that ended before it made the call again:
                    // at most a few kept.)
                    let excess = (done.len() + 1).saturating_sub(64);
                    done.drain(..excess);
                    done.push(raised);
                }
                memory.request_resume_full(only.regs.clone());
                return ApiOutcome::new(0, count);
            }
            let regs = ctx_read(memory, dispatch.context);
            memory.request_resume_full(regs);
            ApiOutcome::new(0, count)
        }
    }
}

fn report_unhandled(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u32, context: u32, code: u32) {
    let at = memory.read_u64(record + 0x10).unwrap_or(0);
    eprintln!(
        "[eh] unhandled exception {code:#010x} at {at:#x}{}; this program has performed an illegal operation and will be shut down",
        module_offset(&ctx.modules.borrow(), at).map(|place| format!(" ({place})")).unwrap_or_default()
    );
    if std::env::var_os("OTW_TRACE_FAULTS").is_some() && !memory.is_arm64() {
        let regs = ctx_read(memory, context);
        let names = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"];
        let listed: Vec<String> = names.iter().zip(regs.gpr.iter()).map(|(name, value)| format!("{name} {value:#x}")).collect();
        eprintln!("[eh] registers: {}", listed.join(" "));
        let rsp = regs.gpr[4];
        let stack: Vec<String> = (0..24u64)
            .map(|i| rd64(memory, rsp + i * 8))
            .map(|value| match module_offset(&ctx.modules.borrow(), value) {
                Some(place) => format!("{value:#x}={place}"),
                None => format!("{value:#x}"),
            })
            .collect();
        eprintln!("[eh] stack: {}", stack.join(" "));
    }
}

/// `module+offset` for an address inside one of `modules`, for the log.
fn module_offset(modules: &[super::LoadedModule], address: u64) -> Option<String> {
    let address = u32::try_from(address).ok()?;
    modules
        .iter()
        .find(|m| address >= m.image_base && address - m.image_base < m.size)
        .map(|m| format!("{}+{:#x}", m.name, address - m.image_base))
}

/// For the logs: the return addresses into loaded modules on the stack
/// of the import being handled (the first `count`, `module+offset`), a
/// rough call stack of a 64-bit program.
pub fn stack_places(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: usize) -> String {
    if memory.is_arm64() {
        return String::new();
    }
    let rsp = memory.full_registers().unwrap_or_default().gpr[4];
    let modules = ctx.modules.borrow();
    (0..256u64)
        .filter_map(|i| u32::try_from(rsp + i * 8).ok().and_then(|at| memory.read_u64(at)))
        .filter_map(|value| module_offset(&modules, value))
        .take(count)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The registers of the code that called the import being handled.
fn caller(memory: &mut dyn GuestMemory) -> FullRegisters {
    let mut regs = memory.full_registers().unwrap_or_default();
    if memory.is_arm64() {
        regs.arm64_pc = regs.arm64_x[30];
    } else {
        let rsp = regs.gpr[4];
        regs.rip = rd64(memory, rsp);
        regs.gpr[4] = rsp + 8;
    }
    regs
}

/// Put a record and context below the current stack and move the stack
/// pointer under them, so that calls into handlers leave them intact.
fn place(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    record: &[u8],
    regs: &FullRegisters,
    unwound_to_call: bool,
) -> (u32, u32) {
    let _ = ctx;
    let arm64 = memory.is_arm64();
    let mut current = memory.full_registers().unwrap_or_default();
    let sp = reg_sp(arm64, &current) as u32;
    let base = sp.wrapping_sub(0x200 + context64::RECORD_SIZE + ctx_size(arm64)) & !0xF;
    let record_va = base + 0x30;
    let context_va = (record_va + context64::RECORD_SIZE + 15) & !15;
    let _ = memory.write_bytes(record_va, record);
    ctx_write(memory, context_va, regs, unwound_to_call);
    set_reg_sp(arm64, &mut current, base as u64);
    memory.set_full_registers(&current);
    (record_va, context_va)
}

/// Resume at `regs` after an unwind; a consolidation (C++ catch) or long
/// jump record changes where.
fn restore(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut regs: FullRegisters, unwound: bool, record: u32) {
    let arm64 = memory.is_arm64();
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
        let at = reg_sp(arm64, &saved) as u32;
        ctx.shared.borrow_mut().seh.boundaries.push((at, (regs.clone(), unwound)));
        if trace() {
            eprintln!("[eh64] consolidate: callback {callback:#x}");
        }
        let result = memory.call_guest_at(callback, &[record as u64]);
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
        let buffer = info(memory, 0) as u32;
        let read = |memory: &mut dyn GuestMemory, offset: u32| memory.read_u64(buffer + offset).unwrap_or(0);
        if arm64 {
            // ARM64 _JUMP_BUFFER: Frame, X19..X28, Fp, Lr, Sp, Fpcr, Fpsr, D8..D15.
            for i in 0..10usize {
                regs.arm64_x[19 + i] = read(memory, 0x08 + (i as u32) * 8);
            }
            regs.arm64_x[29] = read(memory, 0x58);
            regs.arm64_x[30] = read(memory, 0x60);
            regs.arm64_pc = regs.arm64_x[30];
            regs.arm64_sp = read(memory, 0x68);
            regs.fpcr = memory.read_u32(buffer + 0x70).unwrap_or(0);
            regs.fpsr = memory.read_u32(buffer + 0x74).unwrap_or(0);
            for i in 0..8usize {
                let d = read(memory, 0x78 + (i as u32) * 8);
                regs.v[8 + i][..8].copy_from_slice(&d.to_le_bytes());
            }
        } else {
            // _JUMP_BUFFER: frame, rbx, rsp, rbp, rsi, rdi, r12-r15, rip,
            // mxcsr, fpcsr, spare, xmm6-15.
            for (index, offset) in [(3usize, 0x08), (4, 0x10), (5, 0x18), (6, 0x20), (7, 0x28), (12, 0x30), (13, 0x38), (14, 0x40), (15, 0x48)] {
                regs.gpr[index] = read(memory, offset);
            }
            regs.rip = read(memory, 0x50);
            for index in 0..10 {
                let bytes = memory.read_bytes(buffer + 0x60 + index * 16, 16).unwrap_or_else(|| vec![0; 16]);
                regs.xmm[6 + index as usize].copy_from_slice(&bytes);
            }
        }
    }
    if trace() {
        eprintln!("[eh64] resume at {:#x} sp {:#x}", reg_pc(arm64, &regs), reg_sp(arm64, &regs));
    }
    forget_left(ctx, memory.current_thread(), reg_sp(arm64, &regs) as u32);
    memory.request_resume_full(regs);
}

/// RtlUnwindEx: call the termination handlers of every frame up to the
/// target, then resume at `target_ip` in it.
fn unwind(ctx: &ApiContext, memory: &mut dyn GuestMemory, target_frame: u64, target_ip: u64, record: u32, value: u64) {
    let arm64 = memory.is_arm64();
    let mut regs = caller(memory);
    let mut unwound = arm64;
    let record = if record != 0 {
        record
    } else {
        let block = alloc(ctx, context64::RECORD_SIZE);
        let _ = memory.write_bytes(block, &context64::record(STATUS_UNWIND, 0, reg_pc(arm64, &regs), &[]));
        block
    };
    let flags = memory.read_u32(record + 4).unwrap_or(0);
    let _ = memory.write_u32(record + 4, flags | EH_UNWINDING | if target_frame == 0 { EH_EXIT_UNWIND } else { 0 });
    let mut levels = memory.callback_levels();
    let (work, dc) = (alloc(ctx, ctx_size(arm64)), alloc(ctx, dc_alloc_size(arm64)));
    let mut reached = false;
    let mut collided = None;
    for _ in 0..4096 {
        if !settle(ctx, memory, &mut regs, &mut unwound, &mut levels, &mut collided) {
            break;
        }
        let levels_here = levels.clone();
        let Some(step) = step(ctx, memory, UNW_FLAG_UHANDLER, &regs, unwound, &mut levels) else { break };
        // Past a collided unwind: the frame the other unwind was in, its
        // handler called again from that unwind's scope index, the record
        // marked EXCEPTION_COLLIDED_UNWIND.
        let scope_index = collided.take().map(|c: Collided| rd32(memory, (c.dc + DC_SCOPE_INDEX) as u64));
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
                eprintln!(
                    "[eh64] unwind frame {:#x} at {:#x}: handler {:#x} (sp {:#x} fp {:#x}, scope {scope_index:?})",
                    step.frame,
                    reg_pc(arm64, &regs),
                    step.handler,
                    reg_sp(arm64, &regs),
                    if arm64 { regs.arm64_x[29] } else { regs.gpr[5] }
                );
            }
            ctx_write(memory, work, &regs, unwound);
            fill_dispatcher_context(memory, dc, &regs, &step, target_ip, work);
            let _ = memory.write_u32(dc + DC_SCOPE_INDEX, scope_index.unwrap_or(0));
            if scope_index.is_some() {
                let flags = memory.read_u32(record + 4).unwrap_or(0);
                let _ = memory.write_u32(record + 4, flags | EH_COLLIDED_UNWIND);
            }
            // A walk that reaches this call (an exception raised in a
            // termination handler) collides with this unwind.
            let at = memory.full_registers().map(|r| reg_sp(arm64, &r) as u32).unwrap_or(0);
            let unwinding = Collided { context: work, unwound, levels: levels_here, dc };
            ctx.shared.borrow_mut().seh.collided.push((at, unwinding));
            memory.call_guest_at(step.handler, &[record as u64, step.frame, work as u64, dc as u64]);
            {
                let mut shared = ctx.shared.borrow_mut();
                if let Some(index) = shared.seh.collided.iter().rposition(|(a, _)| *a == at) {
                    shared.seh.collided.remove(index);
                }
            }
            if memory.resume_pending() || memory.stopping() {
                release(ctx, work);
                release(ctx, dc);
                return;
            }
            let flags = memory.read_u32(record + 4).unwrap_or(0);
            let _ = memory.write_u32(record + 4, flags & !EH_COLLIDED_UNWIND);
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
    if !reached && target_frame != 0 {
        eprintln!("[eh64] unwind did not reach its target frame {target_frame:#x}");
    }
    set_reg_ret(arm64, &mut regs, value);
    set_reg_pc(arm64, &mut regs, target_ip);
    restore(ctx, memory, regs, unwound, record);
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
    // Raised in another thread's preemption: the thread comes off the CPU
    // and raises it when it next runs (#475). Not where handlers run in
    // guest code: there they come off the CPU themselves when they wait
    // (#478).
    if matches!(name, "OTW_DispatchException64" | "RaiseException" | "RtlRaiseException")
        && handler_return_thunk(ctx, memory).is_none()
        && super::sync::put_off_dispatch(ctx, memory)
    {
        return Some(ApiOutcome::new(0, count));
    }
    match name {
        "OTW_DispatchException64" => Some(dispatch_and_finish(ctx, memory, arg(0) as u32, arg(1) as u32, count)),
        HANDLER_RETURN => Some(handler_returned(ctx, memory, count)),
        // The whole address: a filter above 4 GiB is called there (#271).
        "SetUnhandledExceptionFilter" => ok(std::mem::replace(&mut ctx.shared.borrow_mut().unhandled_filter, arg(0))),
        // The C runtime's frame asks it with the whole pointers (#310).
        "UnhandledExceptionFilter" => ok(super::xp::unhandled_exception_filter(ctx, memory, arg(0)) as u32 as u64),
        "RaiseException" => {
            // (code, flags, count, arguments): ULONG_PTR arguments.
            let arm64 = memory.is_arm64();
            let regs = caller(memory);
            let pc = reg_pc(arm64, &regs);
            let params: Vec<u64> = (0..arg(2).min(15)).map(|i| memory.read_u64(arg(3) as u32 + i as u32 * 8).unwrap_or(0)).collect();
            let record = context64::record(arg(0) as u32, arg(1) as u32 & EH_NONCONTINUABLE, pc, &params);
            let (record, context) = place(ctx, memory, &record, &regs, true);
            if trace() {
                let module = module_of(ctx, memory, pc).map(|(base, _)| module_name(ctx, base)).unwrap_or_default();
                eprintln!("[eh64] RaiseException {:#010x} from {pc:#x} ({module}) {params:x?}", arg(0));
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
            let (record, context) = place(ctx, memory, &bytes, &regs, true);
            Some(dispatch_and_finish(ctx, memory, record, context, count))
        }
        "RtlCaptureContext" => {
            let regs = caller(memory);
            ctx_write(memory, arg(0) as u32, &regs, true);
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
            let arm64 = memory.is_arm64();
            let mut regs = ctx_read(memory, arg(4) as u32);
            set_reg_pc(arm64, &mut regs, arg(2));
            let mut saved = Saved::default();
            let (handler, data, frame) = virtual_unwind_saved(memory, arg(0) as u32, arg(1), arg(3), &mut regs, &mut saved);
            ctx_write(memory, arg(4) as u32, &regs, true);
            // Where the frame kept the registers it restored: CoreCLR
            // reads them back from there to resume after a catch.
            if arg(7) != 0 {
                saved.write_pointers(memory, arg(7) as u32, arm64);
                if trace() {
                    let caller = reg_pc(arm64, &caller(memory));
                    eprintln!("[eh64] RtlVirtualUnwind at {:#x} from {caller:#x}: saved {:x?}", arg(2), saved.gpr);
                }
            }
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
            let arm64 = memory.is_arm64();
            let regs = ctx_read(memory, arg(0) as u32);
            let unwound = arm64 && (rd32(memory, arg(0)) & unwind_arm64::CONTEXT_UNWOUND_TO_CALL != 0);
            if arg(1) != 0 {
                restore(ctx, memory, regs, unwound, arg(1) as u32);
            } else {
                forget_left(ctx, memory.current_thread(), reg_sp(arm64, &regs) as u32);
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
    let funclet_frame = if memory.is_arm64() {
        let nonvol = rd64(memory, dc as u64 + 0x50);
        if nonvol != 0 {
            rd64(memory, nonvol + 10 * 8)
        } else {
            frame
        }
    } else {
        frame
    };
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
            memory.call_guest_at(base + scope.handler as u64, &[1, funclet_frame]);
            // An exception it raised was taken further out (a collided
            // unwind): this unwind is over.
            if memory.resume_pending() || memory.stopping() {
                break;
            }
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
            let verdict = memory.call_guest_at(base + scope.handler as u64, &[pointers as u64, funclet_frame]).unwrap_or(0) as i32;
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
        calls: Vec<(u64, Vec<u64>)>,
        verdict: u64,
        /// Functions that return EXCEPTION_CONTINUE_EXECUTION instead.
        continuing: Vec<u64>,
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
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            self.calls.push((func, args.to_vec()));
            Some(if self.continuing.contains(&func) { 0xFFFF_FFFF } else { self.verdict })
        }
    }

    const BASE: u64 = 0x40_0000;
    /// Code above 4 GiB: JIT code, a DLL placed high in a 64-bit process
    /// (#271). Its low half is code of its own (0x2345_6780), so a call
    /// cut to it goes somewhere else.
    const HIGH: u64 = 0x1_2345_6780;
    const RECORD: u32 = 0x1000;
    const DC: u32 = 0x2000;
    const TABLE: u32 = 0x3000;

    /// A dispatcher context at `pc` (an RVA) over one scope.
    fn setup<M: GuestMemory>(memory: &mut M, pc: u32, scope: CScope, flags: u32) {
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
        assert_eq!(memory.calls, vec![(BASE + 0x500, vec![1, 0x7000])]);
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
        assert_eq!(memory.calls[0].0, BASE + 0x600);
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
    fn bsearchs_machine_code_unwinds_to_its_caller() {
        // bsearch runs as OTW's machine code that calls the program's
        // comparison function (#256). An exception that function raises
        // (or a stack walk from it) must get through bsearch's frame to its
        // caller, as through msvcrt's own bsearch: its function table is
        // registered where the code is placed.
        const AT: u64 = 0x7_0000;
        const SP: u64 = 0x9_0000;
        let ctx = ApiContext::default();
        let mut memory = Recorded::default();
        let native = crate::kernel::syscall::Native { code: crate::win32::ucrt::native_x64("bsearch").unwrap(), slow: true };
        memory.write_bytes(AT as u32, &crate::kernel::syscall::placed(native, AT, 0x6_0000)).unwrap();
        crate::win32::native::placed_at(&ctx, native, AT);
        // Inside its body, past the call to the comparison function.
        let return_from_compare = AT + 0x6B;
        let (base, entry) = lookup(&ctx, &mut memory, return_from_compare).expect("bsearch's function entry");
        assert_eq!((base, entry), (AT, AT + 0xBC));
        assert_eq!(lookup(&ctx, &mut memory, AT + 0x200), None, "past its code: not bsearch's");
        // Its frame: 0x20 of home space, then r14, r13, r12, rdi, rsi, rbp,
        // rbx as pushed, then the return address into its caller.
        let saved = [(14usize, 0xE14u64), (13, 0xE13), (12, 0xE12), (7, 0xED1), (6, 0xE51), (5, 0xEB9), (3, 0xEB3)];
        for (i, &(_, value)) in saved.iter().enumerate() {
            memory.write_bytes((SP + 0x20 + 8 * i as u64) as u32, &value.to_le_bytes()).unwrap();
        }
        memory.write_bytes((SP + 0x58) as u32, &0x14_0001_2345u64.to_le_bytes()).unwrap();
        let mut regs = FullRegisters::default();
        regs.rip = return_from_compare;
        regs.gpr[4] = SP;
        virtual_unwind(&mut memory, 1, base, entry, &mut regs);
        assert_eq!(regs.rip, 0x14_0001_2345, "back in bsearch's caller");
        assert_eq!(regs.gpr[4], SP + 0x60, "the caller's stack pointer");
        for (register, value) in saved {
            assert_eq!(regs.gpr[register], value, "register {register} as the caller had it");
        }
    }

    #[test]
    fn qsorts_machine_code_unwinds_to_its_caller() {
        // qsort runs as OTW's machine code that calls the program's
        // comparison function (#261): an exception from that function
        // unwinds through qsort's frame to its caller.
        const AT: u64 = 0x7_0000;
        const SP: u64 = 0x9_0000;
        let ctx = ApiContext::default();
        let mut memory = Recorded::default();
        let native = crate::kernel::syscall::Native { code: crate::win32::ucrt::native_x64("qsort").unwrap(), slow: true };
        memory.write_bytes(AT as u32, &crate::kernel::syscall::placed(native, AT, 0x6_0000)).unwrap();
        crate::win32::native::placed_at(&ctx, native, AT);
        // Inside its body, past a call to the comparison function.
        assert_eq!(memory.read_bytes(AT as u32 + 0xB0, 3).unwrap(), [0x41, 0xFF, 0xD4], "call r12");
        let return_from_compare = AT + 0xB3;
        let (base, entry) = lookup(&ctx, &mut memory, return_from_compare).expect("qsort's function entry");
        assert_eq!((base, entry), (AT, AT + 0x27C));
        // Its frame: 0x408 bytes (home space and the stack of parts), then
        // r15, r14, r13, r12, rdi, rsi, rbp, rbx as pushed, then the return
        // address into its caller.
        let saved = [(15usize, 0xE15u64), (14, 0xE14), (13, 0xE13), (12, 0xE12), (7, 0xED1), (6, 0xE51), (5, 0xEB9), (3, 0xEB3)];
        for (i, &(_, value)) in saved.iter().enumerate() {
            memory.write_bytes((SP + 0x408 + 8 * i as u64) as u32, &value.to_le_bytes()).unwrap();
        }
        memory.write_bytes((SP + 0x448) as u32, &0x14_0001_2345u64.to_le_bytes()).unwrap();
        let mut regs = FullRegisters::default();
        regs.rip = return_from_compare;
        regs.gpr[4] = SP;
        virtual_unwind(&mut memory, 1, base, entry, &mut regs);
        assert_eq!(regs.rip, 0x14_0001_2345, "back in qsort's caller");
        assert_eq!(regs.gpr[4], SP + 0x450, "the caller's stack pointer");
        for (register, value) in saved {
            assert_eq!(regs.gpr[register], value, "register {register} as the caller had it");
        }
        // Its exchange, after the function's range, is a leaf called from
        // the body (an element it cannot write faults there): one step
        // back into the body, then through the frame as above.
        let in_swap = AT + 0x230;
        assert_eq!(lookup(&ctx, &mut memory, in_swap), None);
        memory.write_bytes((SP - 8) as u32, &return_from_compare.to_le_bytes()).unwrap();
        let mut regs = FullRegisters::default();
        regs.rip = in_swap;
        regs.gpr[4] = SP - 8;
        let leaf = step(&ctx, &mut memory, UNW_FLAG_EHANDLER, &regs, false, &mut Vec::new()).expect("a leaf's step");
        assert_eq!((leaf.next.rip, leaf.next.gpr[4]), (return_from_compare, SP));
        let body = step(&ctx, &mut memory, UNW_FLAG_EHANDLER, &leaf.next, true, &mut Vec::new()).expect("qsort's step");
        assert_eq!((body.next.rip, body.next.gpr[4]), (0x14_0001_2345, SP + 0x450));
    }

    /// An x64 module at `BASE` with one function (0x1000..0x1100) that
    /// reserves 0x28 bytes and has a language handler at 0x1800.
    fn module_with_a_handler(memory: &mut dyn GuestMemory) {
        let base = BASE as u32;
        memory.write_bytes(base, b"MZ").unwrap();
        memory.write_u32(base + 0x3C, 0x80).unwrap();
        let pe = base + 0x80;
        memory.write_bytes(pe, b"PE\0\0").unwrap();
        memory.write_bytes(pe + 4, &0x8664u16.to_le_bytes()).unwrap();
        let optional = pe + 24;
        memory.write_bytes(optional, &0x020Bu16.to_le_bytes()).unwrap();
        memory.write_u32(optional + 56, 0x1_0000).unwrap();
        memory.write_u32(optional + 112 + 3 * 8, 0x3000).unwrap();
        memory.write_u32(optional + 112 + 3 * 8 + 4, 12).unwrap();
        for (i, value) in [0x1000u32, 0x1100, 0x2000].into_iter().enumerate() {
            memory.write_u32(base + 0x3000 + 4 * i as u32, value).unwrap();
        }
        // UNWIND_INFO: version 1 with UNW_FLAG_EHANDLER, a prologue of 4
        // bytes, one slot (sub rsp, 0x28: UWOP_ALLOC_SMALL 4), padded to
        // two; the handler's RVA.
        memory.write_bytes(base + 0x2000, &[0x09, 0x04, 0x01, 0x00, 0x04, 0x42, 0x00, 0x00]).unwrap();
        memory.write_u32(base + 0x2008, 0x1800).unwrap();
    }

    #[test]
    fn a_fault_in_a_machine_code_leaf_reaches_the_callers_handler() {
        // strlen(NULL) inside a __try: strlen is OTW's machine code, placed
        // outside every module and with no function entry. Windows unwinds
        // code with no entry as a leaf (the return address at RSP), so the
        // caller's handler is asked. The walk used to end there, the
        // exception unhandled (#262).
        const AT: u64 = 0x7_0000;
        const SP: u64 = 0x9_0000;
        const CONTEXT: u32 = 0x5000;
        let strlen = crate::kernel::syscall::Native { code: crate::win32::ucrt::native_x64("strlen").unwrap(), slow: false };
        let dispatched = |placed: bool| {
            let mut ctx = ApiContext::default();
            ctx.image_base = BASE as u32;
            let mut memory = Recorded::default();
            module_with_a_handler(&mut memory);
            memory.write_bytes(AT as u32, strlen.code).unwrap();
            if placed {
                crate::win32::native::placed_at(&ctx, strlen, AT);
            }
            // Called from the module's function, past its prologue.
            memory.write_bytes(SP as u32, &(BASE + 0x1050).to_le_bytes()).unwrap();
            memory.write_u32(RECORD, 0xC000_0005).unwrap();
            let mut regs = FullRegisters::default();
            regs.rip = AT + 3;
            regs.gpr[4] = SP;
            crate::kernel::context64::write(&mut memory, CONTEXT, &regs);
            dispatch_and_finish(&ctx, &mut memory, RECORD, CONTEXT, 4);
            memory.calls
        };
        let calls = dispatched(true);
        assert_eq!(calls.len(), 1, "the module's handler: {calls:x?}");
        let (handler, args) = &calls[0];
        assert_eq!(*handler, BASE + 0x1800);
        assert_eq!(args[0], RECORD as u64);
        assert_eq!(args[1], SP + 8, "the function's frame: its stack pointer, past the return address");
        assert_eq!(args[2], CONTEXT as u64);
        // Code that is not OTW's leaf, outside every module: the end of
        // the stack, as before.
        assert!(dispatched(false).is_empty());
        // BaseThreadInitThunk makes a frame and has no unwind data: a walk
        // ends there, as at the start of the stack.
        let ctx = ApiContext::default();
        let thunk = crate::win32::native::kernel_native("BaseThreadInitThunk").unwrap();
        crate::win32::native::placed_at(&ctx, thunk, AT);
        assert!(!crate::win32::native::is_leaf(&ctx, AT + 4));
    }

    #[test]
    fn a_cold_piece_of_a_function_is_looked_up_and_unwound_as_the_function() {
        // clr.dll keeps rarely run blocks away from their functions: the
        // block's .pdata entry has the low bit of UnwindData set and holds
        // the RVA of the function's entry. RtlLookupFunctionEntry gives the
        // function's entry, as Windows does: a handler that reads it
        // (__GSHandlerCheck_EH finds the frame's cookie through its frame
        // register) saw the block's entry and failed fast with 0xC0000409
        // when a C++ exception left the block (#443).
        let mut ctx = ApiContext::default();
        ctx.image_base = BASE as u32;
        let mut memory = Recorded::default();
        module_with_a_handler(&mut memory);
        // A second entry: the block at 0x1A00..0x1A40, pointing at the first.
        memory.write_u32(BASE as u32 + 0x80 + 24 + 112 + 3 * 8 + 4, 24).unwrap();
        for (i, value) in [0x1A00u32, 0x1A40, 0x3000 | 1].into_iter().enumerate() {
            memory.write_u32(BASE as u32 + 0x300C + 4 * i as u32, value).unwrap();
        }
        assert_eq!(lookup(&ctx, &mut memory, BASE + 0x1A20), Some((BASE, BASE + 0x3000)));
        assert_eq!(lookup(&ctx, &mut memory, BASE + 0x1020), Some((BASE, BASE + 0x3000)));

        // Unwound from the block's second byte with the function's entry:
        // the whole frame (sub rsp, 0x28), not the function's prolog.
        const S: u64 = 0x8_0000;
        memory.write_u64((S + 0x28) as u32, BASE + 0x9999).unwrap();
        let mut regs = FullRegisters::default();
        regs.rip = BASE + 0x1A02;
        regs.gpr[4] = S;
        let (handler, data, frame) = virtual_unwind(&mut memory, 1, BASE, BASE + 0x3000, &mut regs);
        assert_eq!((regs.rip, regs.gpr[4]), (BASE + 0x9999, S + 0x30));
        assert_eq!((handler, data, frame), (BASE + 0x1800, BASE + 0x200C, S));
        // Given the block's own entry, RtlVirtualUnwind reads the
        // function's RUNTIME_FUNCTION (at an odd address) as unwind data,
        // as Windows does (scripts/windows-oracle/netfx443.c): here no
        // codes, so a leaf's return.
        memory.write_u64(S as u32, BASE + 0x7777).unwrap();
        let mut regs = FullRegisters::default();
        regs.rip = BASE + 0x1A02;
        regs.gpr[4] = S;
        virtual_unwind(&mut memory, 0, BASE, BASE + 0x300C, &mut regs);
        assert_eq!((regs.rip, regs.gpr[4]), (BASE + 0x7777, S + 8));

        // An exception in the block: the handler's dispatcher context
        // names the function's entry.
        const CONTEXT: u32 = 0x5000;
        memory.write_u32(RECORD, 0xE06D_7363).unwrap();
        regs.rip = BASE + 0x1A02;
        regs.gpr[4] = S;
        crate::kernel::context64::write(&mut memory, CONTEXT, &regs);
        dispatch_and_finish(&ctx, &mut memory, RECORD, CONTEXT, 4);
        let (handler, args) = memory.calls[0].clone();
        assert_eq!(handler, BASE + 0x1800);
        assert_eq!(args[1], S, "the frame");
        let dc = args[3] as u32;
        assert_eq!(memory.read_u64(dc + 0x10), Some(BASE + 0x3000), "FunctionEntry");
        assert_eq!(memory.read_u64(dc + 0x38), Some(BASE + 0x200C), "HandlerData");
    }

    #[test]
    fn a_piece_in_an_added_table_is_looked_up_as_its_function() {
        // Windows, for a table of RtlAddFunctionTable (the oracle's
        // "added: piece 0x200-0x240 -> the function's entry").
        let ctx = ApiContext::default();
        let mut memory = Recorded::default();
        const AT: u64 = 0x10_0000;
        for (i, value) in [0x100u32, 0x180, 0x2000, 0x200, 0x240, 0x1000 | 1].into_iter().enumerate() {
            memory.write_u32((AT + 0x1000) as u32 + 4 * i as u32, value).unwrap();
        }
        crate::win32::nt::call(&ctx, &mut memory, "RtlAddFunctionTable", &[AT + 0x1000, 2, AT]);
        assert_eq!(lookup(&ctx, &mut memory, AT + 0x220), Some((AT, AT + 0x1000)));
        assert_eq!(lookup(&ctx, &mut memory, AT + 0x120), Some((AT, AT + 0x1000)));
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

    #[test]
    fn handlers_and_filters_above_4_gib_are_called_at_their_whole_address() {
        // #271: each was called at the low 32 bits of its address.
        // A __finally and a filter of a module above 4 GiB (base + RVA).
        let ctx = ApiContext::default();
        let high_base = HIGH & !0xFFFF;
        for (flags, scope) in [
            (EH_UNWINDING, CScope { begin: 0x100, end: 0x200, handler: 0x500, jump: 0 }),
            (0, CScope { begin: 0x100, end: 0x200, handler: 0x600, jump: 0x180 }),
        ] {
            let mut memory = Recorded::default();
            setup(&mut memory, 0x110, scope, flags);
            memory.write_u64(DC, high_base + 0x110).unwrap();
            memory.write_u64(DC + 8, high_base).unwrap();
            c_specific_handler(&ctx, &mut memory, RECORD, 0x7000, 0x5000, DC);
            assert_eq!(memory.calls.len(), 1);
            assert_eq!(memory.calls[0].0, high_base + scope.handler as u64);
        }

        // A vectored handler, then the top-level filter.
        let ctx = ApiContext::default();
        let mut memory = Recorded::default();
        crate::win32::nt::call(&ctx, &mut memory, "AddVectoredExceptionHandler", &[1, HIGH]);
        let set = call(&ctx, &mut memory, "SetUnhandledExceptionFilter", &[HIGH + 0x40]).unwrap();
        assert_eq!(set.wide, Some(0), "no filter before");
        assert_eq!(arg_count("SetUnhandledExceptionFilter"), Some(1));
        memory.write_u32(RECORD, 0xE043_4352).unwrap();
        dispatch_and_finish(&ctx, &mut memory, RECORD, 0x4000, 4);
        let called: Vec<u64> = memory.calls.iter().map(|(f, _)| *f).collect();
        assert_eq!(called, vec![HIGH, HIGH + 0x40]);
        // The previous filter comes back whole.
        let again = call(&ctx, &mut memory, "SetUnhandledExceptionFilter", &[0]).unwrap();
        assert_eq!(again.wide, Some(HIGH + 0x40));

        // The callback that finds a function entry in generated code.
        let ctx = ApiContext::default();
        let mut memory = Recorded { verdict: 0x9000, ..Recorded::default() };
        crate::win32::nt6::call(&ctx, &mut memory, "RtlInstallFunctionTableCallback", &[0x7_0003, 0x7_0000, 0x1_0000, HIGH, 0x42, 0]);
        assert_eq!(lookup(&ctx, &mut memory, 0x7_1234), Some((0x7_0000, 0x9000)));
        assert_eq!(memory.calls, vec![(HIGH, vec![0x7_1234, 0x42])]);
    }

    /// A program whose `__except` filter (the funclet at `funclet`) is
    /// `UnhandledExceptionFilter(GetExceptionInformation())`, as the C
    /// runtime's start-up frame has it (#310); its top-level filter
    /// answers `answer`.
    struct CrtFrame<'a> {
        ctx: &'a ApiContext,
        bytes: std::collections::BTreeMap<u32, u8>,
        width: u32,
        funclet: u64,
        answer: u32,
        /// The top-level filter's calls: (function, pointers).
        calls: Vec<(u64, u64)>,
        /// What UnhandledExceptionFilter answered the funclet.
        answers: Vec<i32>,
    }

    impl<'a> CrtFrame<'a> {
        fn new(ctx: &'a ApiContext, width: u32, funclet: u64, answer: u32) -> Self {
            CrtFrame { ctx, bytes: Default::default(), width, funclet, answer, calls: Vec::new(), answers: Vec::new() }
        }

        fn call(&mut self, func: u64, pointers: u64) -> Option<u64> {
            if func == self.funclet {
                let ctx = self.ctx;
                let verdict = crate::win32::xp::unhandled_exception_filter(ctx, self, pointers);
                self.answers.push(verdict);
                return Some(verdict as u32 as u64);
            }
            self.calls.push((func, pointers));
            Some(self.answer as u64)
        }
    }

    impl GuestMemory for CrtFrame<'_> {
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
            self.width
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            self.call(func, args.first().copied().unwrap_or(0))
        }
        fn call_guest_ex(&mut self, func: u32, args: &[u32], ebp: Option<u32>, _ecx: Option<u32>) -> Option<u32> {
            // A 32-bit funclet reads GetExceptionInformation() at [ebp-0x14].
            let pointers = match ebp {
                Some(ebp) => self.read_u32(ebp - 0x14)? as u64,
                None => args.first().copied().unwrap_or(0) as u64,
            };
            self.call(func as u64, pointers).map(|value| value as u32)
        }
    }

    #[test]
    fn the_c_runtimes_64_bit_frame_reaches_the_top_level_filter() {
        // DBGSTR.EXE's crt_frame (#310): __C_specific_handler asks the
        // __except filter, which asks UnhandledExceptionFilter, which asks
        // the program's filter (above 4 GiB) with the same pointers.
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().unhandled_filter = HIGH;
        let scope = CScope { begin: 0x100, end: 0x200, handler: 0x600, jump: 0x180 };
        // It mends the fault: EXCEPTION_CONTINUE_EXECUTION all the way
        // down, ExceptionContinueExecution (0) to the dispatcher.
        let mut memory = CrtFrame::new(&ctx, 8, BASE + 0x600, u32::MAX);
        setup(&mut memory, 0x110, scope, 0);
        assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD, 0x7000, 0x5000, DC), 0);
        assert_eq!(memory.answers, [eh::EXCEPTION_CONTINUE_EXECUTION]);
        assert_eq!(memory.calls.len(), 1);
        assert_eq!(memory.calls[0].0, HIGH);
        let pointers = memory.calls[0].1;
        assert_eq!((memory.read_u64(pointers as u32), memory.read_u64(pointers as u32 + 8)), (Some(RECORD as u64), Some(0x5000)));
        // It searches on: no debugger, so EXCEPTION_EXECUTE_HANDLER (the
        // __except block runs and the process would end).
        let mut memory = CrtFrame::new(&ctx, 8, BASE + 0x600, 0);
        setup(&mut memory, 0x110, scope, 0);
        c_specific_handler(&ctx, &mut memory, RECORD, 0x7000, 0x5000, DC);
        assert_eq!((memory.answers.as_slice(), memory.calls.len()), ([1].as_slice(), 1));
        // None set: the same, nothing called.
        ctx.shared.borrow_mut().unhandled_filter = 0;
        let mut memory = CrtFrame::new(&ctx, 8, BASE + 0x600, u32::MAX);
        setup(&mut memory, 0x110, scope, 0);
        c_specific_handler(&ctx, &mut memory, RECORD, 0x7000, 0x5000, DC);
        assert_eq!((memory.answers.as_slice(), memory.calls.len()), ([1].as_slice(), 0));
    }

    #[test]
    fn the_c_runtimes_32_bit_frame_reaches_the_top_level_filter() {
        // DBGSTR32.EXE's crt_frame (#310): _except_handler3 asks the scope's
        // filter, which asks UnhandledExceptionFilter, which asks the
        // program's filter with the pointers the frame handler made.
        const FRAME: u32 = 0x3000;
        const SCOPES: u32 = 0x3100;
        const FILTER: u32 = 0x40_1500;
        fn run(ctx: &ApiContext, answer: u32) -> (u32, CrtFrame<'_>) {
            let mut memory = CrtFrame::new(ctx, 4, FILTER as u64, answer);
            memory.write_u32(FRAME + 8, SCOPES).unwrap();
            memory.write_u32(FRAME + 12, 0).unwrap(); // the try level
            for (i, value) in [u32::MAX, FILTER, 0x40_1600].into_iter().enumerate() {
                memory.write_u32(SCOPES + i as u32 * 4, value).unwrap();
            }
            memory.write_u32(RECORD, 0xC000_0094).unwrap();
            let disposition = crate::win32::cxx::except_handler3(ctx, &mut memory, RECORD, FRAME, 0x5000);
            (disposition, memory)
        }
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().unhandled_filter = 0x40_1000;
        // It mends the fault: ExceptionContinueExecution.
        let (disposition, memory) = run(&ctx, u32::MAX);
        assert_eq!(disposition, 0);
        assert_eq!(memory.answers, [eh::EXCEPTION_CONTINUE_EXECUTION]);
        assert_eq!(memory.calls.len(), 1);
        let (filter, pointers) = memory.calls[0];
        let mut memory = memory;
        assert_eq!(filter, 0x40_1000);
        assert_eq!((memory.read_u32(pointers as u32), memory.read_u32(pointers as u32 + 4)), (Some(RECORD), Some(0x5000)));
        // It searches on: EXCEPTION_EXECUTE_HANDLER, the __except block.
        let (_, memory) = run(&ctx, 0);
        assert_eq!((memory.answers.as_slice(), memory.calls.len()), ([1].as_slice(), 1));
    }

    #[test]
    fn unhandled_exception_filter_asks_the_top_level_filter_and_gives_its_answer() {
        // #310: the C runtime's `__except` round `main` asks
        // UnhandledExceptionFilter, which calls the program's filter (its
        // crash reporter) with the same pointers, at its whole address.
        const POINTERS: u64 = 0x1800;
        let uef = |ctx: &ApiContext, memory: &mut Recorded| {
            let outcome = call(ctx, memory, "UnhandledExceptionFilter", &[POINTERS]).unwrap();
            assert_eq!(outcome.arg_count, 1);
            outcome.wide.unwrap() as u32 as i32
        };
        let ctx = ApiContext::default();
        let mut memory = Recorded::default();
        memory.write_u64(POINTERS as u32, RECORD as u64).unwrap();
        memory.write_u32(RECORD, 0xC000_0005).unwrap();
        // No filter: EXCEPTION_EXECUTE_HANDLER, the process ends.
        assert_eq!(uef(&ctx, &mut memory), 1);
        assert!(memory.calls.is_empty());
        // A filter that continues: EXCEPTION_CONTINUE_EXECUTION.
        call(&ctx, &mut memory, "SetUnhandledExceptionFilter", &[HIGH]).unwrap();
        memory.continuing = vec![HIGH];
        assert_eq!(uef(&ctx, &mut memory), eh::EXCEPTION_CONTINUE_EXECUTION);
        assert_eq!(memory.calls, vec![(HIGH, vec![POINTERS])]);
        // One that runs the handler: that answer.
        memory.continuing.clear();
        memory.verdict = 1;
        assert_eq!(uef(&ctx, &mut memory), 1);
        // One that searches on: no debugger to take it, so the handler
        // runs (the crash reported first).
        memory.verdict = 0;
        assert_eq!(uef(&ctx, &mut memory), 1);
        assert_eq!(memory.calls.len(), 3);
    }

    #[test]
    fn a_32_bit_programs_unhandled_exception_filter_calls_its_filter_too() {
        let ctx = ApiContext::default();
        let mut memory = Recorded { continuing: vec![0x40_1000], ..Recorded::default() };
        let uef = |memory: &mut Recorded| crate::win32::xp::dispatch(&ctx, memory, "UnhandledExceptionFilter", &[0x1800]).unwrap();
        assert_eq!(uef(&mut memory).value, 1, "no filter: EXCEPTION_EXECUTE_HANDLER");
        crate::win32::xp::dispatch(&ctx, &mut memory, "SetUnhandledExceptionFilter", &[0x40_1000]).unwrap();
        let outcome = uef(&mut memory);
        assert_eq!((outcome.value, outcome.arg_count), (0xFFFF_FFFF, 1), "EXCEPTION_CONTINUE_EXECUTION, stdcall of one");
        assert_eq!(memory.calls, vec![(0x40_1000, vec![0x1800])]);
        // MSVCRT's _XcptFilter, round `main`, gives the same answer.
        assert_eq!(crate::win32::cxx::xcpt_filter(&ctx, &mut memory, 0xC000_0094, 0x1800), 0xFFFF_FFFF);
        assert_eq!(memory.calls.len(), 2);
    }

    #[test]
    fn the_error_mode_is_kept_and_decides_the_crash_report() {
        // SEM_NOGPFAULTERRORBOX: UnhandledExceptionFilter reports nothing.
        let ctx = ApiContext::default();
        let mut memory = Recorded::default();
        assert!(crate::win32::xp::reports_crash(&ctx));
        let set = |memory: &mut Recorded, mode: u32| {
            crate::win32::dispatch_with_memory(&ctx, memory, "KERNEL32.dll", &crate::kernel::pe::ImportName::ByName("SetErrorMode".into()), &[mode], 0).unwrap().value
        };
        assert_eq!(set(&mut memory, 0x8003), 0);
        assert!(!crate::win32::xp::reports_crash(&ctx));
        let mode = crate::win32::nt6::call(&ctx, &mut memory, "GetErrorMode", &[]).map(|o| o.wide.unwrap_or(o.value as u64));
        assert_eq!(mode, Some(0x8003));
        assert_eq!(set(&mut memory, 0x0001), 0x8003);
        assert!(crate::win32::xp::reports_crash(&ctx));
        // No debugger, so the filter is asked.
        assert_eq!(crate::win32::xp::dispatch(&ctx, &mut memory, "IsDebuggerPresent", &[]).unwrap().value, 0);
    }

    #[test]
    fn a_32_bit_programs_top_level_filter_is_kept_as_before() {
        let ctx = ApiContext::default();
        let mut memory = Recorded::default();
        let set = |memory: &mut Recorded, filter: u32| {
            crate::win32::xp::dispatch(&ctx, memory, "SetUnhandledExceptionFilter", &[filter]).unwrap().value
        };
        assert_eq!(set(&mut memory, 0x40_1000), 0);
        assert_eq!(set(&mut memory, 0x40_2000), 0x40_1000);
        assert_eq!(ctx.shared.borrow().unhandled_filter, 0x40_2000);
    }

    #[test]
    fn the_continue_handlers_follow_a_vectored_handler_or_the_filter_that_continues() {
        let ctx = ApiContext::default();
        let calls = |memory: &Recorded| memory.calls.iter().map(|call| call.0).collect::<Vec<_>>();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.nt.vectored = vec![(1, 0x5000), (2, 0x5100)];
            shared.nt.continue_handlers = vec![(3, 0x6000), (4, 0x6100), (5, 0x6200)];
            shared.unhandled_filter = 0x8800;
        }
        // A vectored handler continues: the rest, the frames and the filter
        // are skipped; the continue handlers run until one continues.
        let mut memory = Recorded { continuing: vec![0x5000, 0x6100], ..Default::default() };
        memory.write_u32(RECORD, 0xC000_0005).unwrap();
        let outcome = dispatch_and_finish(&ctx, &mut memory, RECORD, 0x4000, 4);
        assert_eq!(outcome.exit_code, None);
        assert_eq!(calls(&memory), [0x5000, 0x6000, 0x6100]);
        // No frame takes it, the filter continues: the continue handlers too.
        let mut memory = Recorded { continuing: vec![0x8800], ..Default::default() };
        memory.write_u32(RECORD, 0xC000_0005).unwrap();
        let outcome = dispatch_and_finish(&ctx, &mut memory, RECORD, 0x4000, 4);
        assert_eq!(outcome.exit_code, None);
        assert_eq!(calls(&memory), [0x5000, 0x5100, 0x8800, 0x6000, 0x6100, 0x6200]);
        // Each saw the same EXCEPTION_POINTERS.
        let pointers = memory.calls[0].1[0];
        assert!(memory.calls.iter().all(|call| call.1 == [pointers]));
        // The filter has the process end: no continue handler.
        let mut memory = Recorded::default();
        memory.write_u32(RECORD, 0xC000_0005).unwrap();
        let outcome = dispatch_and_finish(&ctx, &mut memory, RECORD, 0x4000, 4);
        assert_eq!(outcome.exit_code, Some(0xC000_0005));
        assert_eq!(calls(&memory), [0x5000, 0x5100, 0x8800]);
    }

    #[derive(Default)]
    struct Arm64Recorded {
        bytes: std::collections::BTreeMap<u32, u8>,
        regs: FullRegisters,
        resumed: Option<FullRegisters>,
        calls: Vec<(u32, Vec<u64>)>,
        levels: Vec<u32>,
        handler_fn: u32,
        filter_fn: u32,
    }

    impl GuestMemory for Arm64Recorded {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va.wrapping_add(i))).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va.wrapping_add(i as u32), b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn is_arm64(&self) -> bool {
            true
        }
        fn full_registers(&mut self) -> Option<FullRegisters> {
            Some(self.regs.clone())
        }
        fn set_full_registers(&mut self, registers: &FullRegisters) {
            self.regs = registers.clone();
        }
        fn request_resume_full(&mut self, registers: FullRegisters) {
            self.resumed = Some(registers);
        }
        fn resume_pending(&self) -> bool {
            self.resumed.is_some()
        }
        fn callback_levels(&self) -> Vec<u32> {
            self.levels.clone()
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            self.calls.push((func, args.to_vec()));
            if func == self.handler_fn {
                // Route guest language-handler call into __C_specific_handler,
                // simulating a callback frame with LR = SENTINEL_BASE!
                let saved_regs = self.regs.clone();
                let sp_at_call = self.regs.arm64_sp as u32;
                self.levels.push(sp_at_call);
                self.regs.arm64_sp = (sp_at_call - 0x80) as u64;
                self.regs.arm64_x[30] = SENTINEL_BASE as u64;
                let ctx = SHARED_TEST_CTX.with(|c| c.borrow().clone().unwrap());
                let res = c_specific_handler(&ctx, self, args[0] as u32, args[1], args[2] as u32, args[3] as u32);
                self.levels.pop();
                self.regs = saved_regs;
                if self.resumed.is_some() {
                    return None;
                }
                return Some(res);
            }
            if func == self.filter_fn {
                // Filter checks local variable at [x1 - 4] == 17!
                let fp = args[1];
                let local = self.read_u32((fp - 4) as u32).unwrap_or(0);
                return Some(if local == 17 { 1 } else { 0 });
            }
            Some(0)
        }
    }

    std::thread_local! {
        static SHARED_TEST_CTX: core::cell::RefCell<Option<ApiContext>> = const { core::cell::RefCell::new(None) };
    }

    fn write_arm64_pe_header(mem: &mut Arm64Recorded, base: u32, image_size: u32, pdata_rva: u32, pdata_size: u32) {
        mem.write_bytes(base, b"MZ").unwrap();
        mem.write_u32(base + 0x3C, 0x80).unwrap();
        let pe = base + 0x80;
        mem.write_bytes(pe, b"PE\0\0").unwrap();
        mem.write_bytes(pe + 4, &0xAA64u16.to_le_bytes()).unwrap(); // IMAGE_FILE_MACHINE_ARM64
        let opt = pe + 24;
        mem.write_bytes(opt, &0x020Bu16.to_le_bytes()).unwrap(); // PE32+
        mem.write_u64(opt + 24, base as u64).unwrap();
        mem.write_u32(opt + 56, image_size).unwrap();
        mem.write_u32(opt + 108, 16).unwrap();
        // Exception directory (index 3)
        mem.write_u32(opt + 112 + 3 * 8, pdata_rva).unwrap();
        mem.write_u32(opt + 112 + 3 * 8 + 4, pdata_size).unwrap();
    }

    #[test]
    fn arm64_capture_lookup_and_virtual_unwind_roundtrip() {
        let mut ctx = ApiContext::default();
        ctx.image_base = BASE as u32;
        let mut mem = Arm64Recorded::default();
        write_arm64_pe_header(&mut mem, BASE as u32, 0x10000, 0x5000, 16);

        // Function 0 at 0x1000..0x1050: packed Flag=1, len=20 insns, RegF=0, RegI=2, H=0, CR=3, FrameSize=32 (savsz=16, locsz=16)
        let packed_word = 1 | (20 << 2) | (2 << 16) | (3 << 21) | ((32 / 16) << 23);
        mem.write_u32(BASE as u32 + 0x5000, 0x1000).unwrap();
        mem.write_u32(BASE as u32 + 0x5004, packed_word).unwrap();

        // Function 1 at 0x2000..0x2060: unpacked .xdata at 0x6000 (len=24 insns, X=1, E=1, CodeWords=1)
        mem.write_u32(BASE as u32 + 0x5008, 0x2000).unwrap();
        mem.write_u32(BASE as u32 + 0x500C, 0x6000).unwrap();
        mem.write_u32(BASE as u32 + 0x6000, 24 | (1 << 20) | (1 << 21) | (1 << 27)).unwrap();
        // prolog: mov fp, sp (0xE1); stp x29, x30, [sp, #-32]! (0x83); end (0xE4); nop (0xE3)
        mem.write_bytes(BASE as u32 + 0x6004, &[0xE1, 0x83, 0xE4, 0xE3]).unwrap();
        mem.write_u32(BASE as u32 + 0x6008, 0x7000).unwrap(); // handler RVA
        mem.write_u32(BASE as u32 + 0x600C, 0xABCD).unwrap(); // handler data

        // 1) RtlCaptureContext
        mem.regs.arm64_sp = 0x0070_F000;
        mem.regs.arm64_x[29] = 0x0070_F000;
        mem.regs.arm64_x[30] = BASE + 0x2020; // caller return PC inside Function 1
        mem.regs.arm64_x[19] = 0xCAFE_1919;
        let ctx_buf = 0x0020_0000u64;
        call(&ctx, &mut mem, "RtlCaptureContext", &[ctx_buf]).unwrap();
        let captured = crate::kernel::context_arm64::read(&mut mem, ctx_buf as u32);
        assert_eq!(captured.arm64_pc, BASE + 0x2020);
        assert_eq!(captured.arm64_sp, 0x0070_F000);
        assert_eq!(captured.arm64_x[19], 0xCAFE_1919);
        let flags = mem.read_u32(ctx_buf as u32).unwrap();
        assert_ne!(flags & crate::kernel::context_arm64::CONTEXT_ARM64, 0);
        assert_ne!(flags & crate::kernel::unwind_arm64::CONTEXT_UNWOUND_TO_CALL, 0);

        // 2) RtlLookupFunctionEntry on both functions + out-of-range
        let base_out = 0x0020_1000u64;
        let e0 = call(&ctx, &mut mem, "RtlLookupFunctionEntry", &[BASE + 0x1020, base_out, 0]).unwrap();
        assert_eq!(e0.wide, Some(BASE + 0x5000));
        assert_eq!(mem.read_u64(base_out as u32), Some(BASE));

        let e1 = call(&ctx, &mut mem, "RtlLookupFunctionEntry", &[BASE + 0x2020, base_out, 0]).unwrap();
        assert_eq!(e1.wide, Some(BASE + 0x5008));

        let miss = call(&ctx, &mut mem, "RtlLookupFunctionEntry", &[BASE + 0x1060, base_out, 0]).unwrap();
        assert_eq!(miss.wide, Some(0));

        // 3) RtlVirtualUnwind on Function 1
        mem.write_u64(0x0070_F000, 0x0070_F800).unwrap(); // saved caller FP
        mem.write_u64(0x0070_F008, BASE + 0x1024).unwrap(); // saved caller LR
        let data_out = 0x0020_1010u64;
        let frame_out = 0x0020_1018u64;
        let handler = call(
            &ctx,
            &mut mem,
            "RtlVirtualUnwind",
            &[1, BASE, BASE + 0x2020, BASE + 0x5008, ctx_buf, data_out, frame_out, 0],
        )
        .unwrap();
        assert_eq!(handler.wide, Some(BASE + 0x7000));
        assert_eq!(mem.read_u64(data_out as u32), Some(BASE + 0x600C));
        assert_eq!(mem.read_u64(frame_out as u32), Some(0x0070_F020), "EstablisherFrame = caller SP");
        let unwound = crate::kernel::context_arm64::read(&mut mem, ctx_buf as u32);
        assert_eq!(unwound.arm64_sp, 0x0070_F020);
        assert_eq!(unwound.arm64_x[29], 0x0070_F800);
        assert_eq!(unwound.arm64_pc, BASE + 0x1024);
    }

    #[test]
    fn arm64_raise_exception_runs_finally_with_fp_and_resumes_at_except_via_rtl_unwind_ex() {
        let mut ctx = ApiContext::default();
        ctx.image_base = BASE as u32;

        let mut mem = Arm64Recorded::default();
        mem.handler_fn = (BASE + 0x8000) as u32;
        mem.filter_fn = (BASE + 0x8100) as u32;
        let dtor_fn = (BASE + 0x8200) as u32;
        write_arm64_pe_header(&mut mem, BASE as u32, 0x10000, 0x5000, 16);

        // Outer function `main_fn` at RVA 0x1000..0x1080 (32 insns):
        //   sub sp, sp, #48; stp x29, x30, [sp, #16]; add x29, sp, #16
        //   caller_sp = 0x0070_F000 -> main_sp = 0x0070_EFD0, main_fp = 0x0070_EFE0
        //   local_var = 17 at [main_fp - 4] = 0x0070_EFDC
        //   __try [0x1018, 0x1030), filter = 0x8100, __except jump = 0x1060
        mem.write_u32(BASE as u32 + 0x5000, 0x1000).unwrap();
        mem.write_u32(BASE as u32 + 0x5004, 0x6000).unwrap();
        mem.write_u32(BASE as u32 + 0x6000, 32 | (1 << 20) | (1 << 21) | (2 << 27)).unwrap();
        mem.write_bytes(BASE as u32 + 0x6004, &[0xE2, 0x02, 0x42, 0x03, 0xE4, 0xE3, 0xE3, 0xE3]).unwrap();
        mem.write_u32(BASE as u32 + 0x600C, 0x8000).unwrap(); // __C_specific_handler stub
        mem.write_u32(BASE as u32 + 0x6010, 1).unwrap(); // 1 scope
        mem.write_u32(BASE as u32 + 0x6014, 0x1018).unwrap(); // begin
        mem.write_u32(BASE as u32 + 0x6018, 0x1030).unwrap(); // end
        mem.write_u32(BASE as u32 + 0x601C, 0x8100).unwrap(); // filter RVA
        mem.write_u32(BASE as u32 + 0x6020, 0x1060).unwrap(); // __except target RVA

        // Inner function `inner_fn` at RVA 0x2000..0x2060 (24 insns):
        //   sub sp, sp, #64; stp x19, x20, [sp, #0]; stp x29, x30, [sp, #16]; str d8, [sp, #32]; add x29, sp, #16
        //   entry SP = main_sp = 0x0070_EFD0 -> inner_sp = 0x0070_EF90, inner_fp = 0x0070_EFA0
        //   __try [0x2018, 0x2030) where `bl RaiseException` is at 0x202C, so LR == BASE + 0x2030 == LabelEnd!
        //   __finally dtor = 0x8200, jump = 0
        mem.write_u32(BASE as u32 + 0x5008, 0x2000).unwrap();
        mem.write_u32(BASE as u32 + 0x500C, 0x6100).unwrap();
        mem.write_u32(BASE as u32 + 0x6100, 24 | (1 << 20) | (1 << 21) | (3 << 27)).unwrap();
        mem.write_bytes(
            BASE as u32 + 0x6104,
            &[
                0xE2, 0x02, // add fp, sp, #16
                0xDC, 0x04, // str d8, [sp, #32]
                0x42,       // stp x29, x30, [sp, #16]
                0xC8, 0x00, // stp x19, x20, [sp, #0]
                0x04,       // sub sp, #64
                0xE4, 0xE3, 0xE3, 0xE3,
            ],
        )
        .unwrap();
        mem.write_u32(BASE as u32 + 0x6110, 0x8000).unwrap(); // __C_specific_handler stub
        mem.write_u32(BASE as u32 + 0x6114, 1).unwrap(); // 1 scope
        mem.write_u32(BASE as u32 + 0x6118, 0x2018).unwrap(); // begin
        mem.write_u32(BASE as u32 + 0x611C, 0x2030).unwrap(); // end (== LR offset!)
        mem.write_u32(BASE as u32 + 0x6120, 0x8200).unwrap(); // finally dtor RVA
        mem.write_u32(BASE as u32 + 0x6124, 0).unwrap(); // jump = 0 (__finally)

        // Populate stack frames in memory
        let caller_sp = 0x0070_F000u64;
        let main_sp = caller_sp - 48; // 0x0070_EFD0
        let main_fp = main_sp + 16;   // 0x0070_EFE0
        let inner_sp = main_sp - 64;  // 0x0070_EF90
        let inner_fp = inner_sp + 16; // 0x0070_EFA0

        mem.write_u64(main_sp as u32 + 16, 0x0070_F900).unwrap(); // caller FP
        mem.write_u64(main_sp as u32 + 24, BASE + 0x0900).unwrap(); // caller LR
        mem.write_u32((main_fp - 4) as u32, 17).unwrap(); // local_var == 17 so filter returns 1!

        mem.write_u64(inner_sp as u32, 0x7777_1919).unwrap(); // saved main X19
        mem.write_u64(inner_sp as u32 + 8, 0x7777_2020).unwrap(); // saved main X20
        mem.write_u64(inner_sp as u32 + 16, main_fp).unwrap(); // saved main FP (X29)
        mem.write_u64(inner_sp as u32 + 24, BASE + 0x1024).unwrap(); // saved LR inside main's __try [0x1018, 0x1030)
        mem.write_u64(inner_sp as u32 + 32, 0x8888_D8D8).unwrap(); // saved main D8

        // State at entry to RaiseException called via BL from 0x202C inside inner_fn:
        mem.regs.arm64_sp = inner_sp;
        mem.regs.arm64_x[29] = inner_fp;
        mem.regs.arm64_x[30] = BASE + 0x2030; // LR == LabelEnd!
        mem.regs.arm64_x[19] = 0xDEAD; // clobbered in inner_fn

        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
        let outcome = call(&ctx, &mut mem, "RaiseException", &[0xE000_0001, 0, 0, 0]).unwrap();
        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
        assert_eq!(outcome.exit_code, None);

        // Verify filter got main_fp in X1, and inner __finally dtor got inner_fp in X1!
        let filter_calls: Vec<_> = mem.calls.iter().filter(|(f, _)| *f == mem.filter_fn).collect();
        assert_eq!(filter_calls.len(), 1);
        assert_eq!(filter_calls[0].1[1], main_fp, "filter X1 must be main_fn's FP (X29)");

        let dtor_calls: Vec<_> = mem.calls.iter().filter(|(f, _)| *f == dtor_fn).collect();
        assert_eq!(dtor_calls.len(), 1);
        assert_eq!(dtor_calls[0].1, vec![1, inner_fp], "finally funclet X1 must be inner_fn's FP (X29)");

        // Verify resumed registers at main_fn's __except landing block!
        let resumed = mem.resumed.expect("RtlUnwindEx must request_resume_full");
        assert_eq!(resumed.arm64_pc, BASE + 0x1060);
        assert_eq!(resumed.arm64_x[0], 0xE000_0001);
        assert_eq!(resumed.arm64_sp, main_sp);
        assert_eq!(resumed.arm64_x[29], main_fp);
        assert_eq!(resumed.arm64_x[19], 0x7777_1919);
        assert_eq!(resumed.arm64_x[20], 0x7777_2020);
        assert_eq!(u64::from_le_bytes(resumed.v[8][..8].try_into().unwrap()), 0x8888_D8D8);
    }

    /// A 64-bit program's stack as the CPU runner keeps it for calls into
    /// guest code: each call a level at the caller's stack pointer, the
    /// callee entered with the sentinel as its return address. The
    /// language handler runs as `__C_specific_handler`; termination
    /// handlers and filters note what ran; the first call of `raiser`
    /// raises E2 from inside it (#437).
    #[derive(Default)]
    struct Nested {
        bytes: std::collections::BTreeMap<u32, u8>,
        regs: FullRegisters,
        resumed: Option<FullRegisters>,
        levels: Vec<u32>,
        /// What ran: a filter (with the code it saw), a termination handler.
        ran: Vec<(u64, u32)>,
        /// Each language handler call: (frame, record flags, scope index).
        handled: Vec<(u64, u32, u32)>,
        /// The stack pointer of each call's DispatcherContext.ContextRecord.
        contexts: Vec<u64>,
        raiser: u64,
        raised: bool,
        filters: Vec<u64>,
        /// A filter's answer is EXCEPTION_CONTINUE_SEARCH for this code.
        declines: Vec<(u64, u32)>,
    }

    const NESTED_HANDLER: u64 = BASE + 0x8000;
    const E1: u32 = 0xE000_0001;
    const E2: u32 = 0xE000_0002;

    impl GuestMemory for Nested {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            Some((0..len as u32).map(|i| self.bytes.get(&(va.wrapping_add(i))).copied().unwrap_or(0)).collect())
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            for (i, &b) in bytes.iter().enumerate() {
                self.bytes.insert(va.wrapping_add(i as u32), b);
            }
            Some(())
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.write_bytes(va, &value.to_le_bytes())
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn full_registers(&mut self) -> Option<FullRegisters> {
            Some(self.regs.clone())
        }
        fn set_full_registers(&mut self, registers: &FullRegisters) {
            self.regs = registers.clone();
        }
        fn request_resume_full(&mut self, registers: FullRegisters) {
            self.resumed = Some(registers);
        }
        fn resume_pending(&self) -> bool {
            self.resumed.is_some()
        }
        fn callback_levels(&self) -> Vec<u32> {
            self.levels.clone()
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            let saved = self.regs.clone();
            let level = self.regs.gpr[4] as u32;
            self.levels.push(level);
            let entry = (level - 0x200) & !0xF;
            self.write_u64(entry, SENTINEL_BASE as u64).unwrap();
            self.regs.gpr[4] = entry as u64;
            let ctx = SHARED_TEST_CTX.with(|c| c.borrow().clone().unwrap());
            let result = if func == NESTED_HANDLER {
                let flags = self.read_u32(args[0] as u32 + 4).unwrap();
                let scope = self.read_u32(args[3] as u32 + DC_SCOPE_INDEX).unwrap();
                self.handled.push((args[1], flags, scope));
                let context = self.read_u64(args[3] as u32 + 0x28).unwrap() as u32;
                let rsp = self.read_u64(context + 0x98).unwrap();
                self.contexts.push(rsp);
                c_specific_handler(&ctx, self, args[0] as u32, args[1], args[2] as u32, args[3] as u32)
            } else if self.filters.contains(&func) {
                let record = self.read_u64(args[0] as u32).unwrap() as u32;
                let code = self.read_u32(record).unwrap();
                self.ran.push((func, code));
                u64::from(!self.declines.contains(&(func, code)))
            } else {
                self.ran.push((func, 0));
                if func == self.raiser && !self.raised {
                    // RaiseException(E2) from inside the termination
                    // handler: its caller is the sentinel.
                    self.raised = true;
                    let at = self.regs.gpr[4] as u32 - 8;
                    self.write_u64(at, SENTINEL_BASE as u64).unwrap();
                    self.regs.gpr[4] = at as u64;
                    call(&ctx, self, "RaiseException", &[E2 as u64, 0, 0, 0]).unwrap();
                }
                0
            };
            self.levels.pop();
            self.regs = saved;
            if self.resumed.is_some() {
                return None;
            }
            Some(result)
        }
    }

    /// An x64 image at BASE: functions (begin, end RVAs, scopes) each with
    /// `sub rsp, 0x28` as its prolog and `__C_specific_handler` (at
    /// NESTED_HANDLER) as its language handler.
    fn x64_image(memory: &mut Nested, functions: &[(u32, u32, &[CScope])]) {
        let base = BASE as u32;
        memory.write_bytes(base, b"MZ").unwrap();
        memory.write_u32(base + 0x3C, 0x80).unwrap();
        let pe = base + 0x80;
        memory.write_bytes(pe, b"PE\0\0").unwrap();
        memory.write_bytes(pe + 4, &0x8664u16.to_le_bytes()).unwrap();
        let opt = pe + 24;
        memory.write_bytes(opt, &0x020Bu16.to_le_bytes()).unwrap();
        memory.write_u64(opt + 24, BASE).unwrap();
        memory.write_u32(opt + 56, 0x10000).unwrap();
        memory.write_u32(opt + 108, 16).unwrap();
        memory.write_u32(opt + 112 + 3 * 8, 0x5000).unwrap();
        memory.write_u32(opt + 112 + 3 * 8 + 4, functions.len() as u32 * 12).unwrap();
        for (i, &(begin, end, scopes)) in functions.iter().enumerate() {
            let info = 0x6000 + i as u32 * 0x100;
            let entry = base + 0x5000 + i as u32 * 12;
            memory.write_u32(entry, begin).unwrap();
            memory.write_u32(entry + 4, end).unwrap();
            memory.write_u32(entry + 8, info).unwrap();
            // Version 1, UNW_FLAG_EHANDLER | UNW_FLAG_UHANDLER, a 4-byte
            // prolog, one code: UWOP_ALLOC_SMALL 0x28 at offset 4.
            memory.write_bytes(base + info, &[1 | (3 << 3), 4, 1, 0, 4, 0x42, 0, 0]).unwrap();
            memory.write_u32(base + info + 8, (NESTED_HANDLER - BASE) as u32).unwrap();
            memory.write_u32(base + info + 12, scopes.len() as u32).unwrap();
            for (j, scope) in scopes.iter().enumerate() {
                for (k, value) in [scope.begin, scope.end, scope.handler, scope.jump].into_iter().enumerate() {
                    memory.write_u32(base + info + 16 + j as u32 * 16 + k as u32 * 4, value).unwrap();
                }
            }
        }
    }

    /// Calls `inner` (from `middle`, from `outer`), which raises E1 at
    /// RVA 0x3015: `outer`'s __except (filter 0x8100) takes every
    /// exception; `inner`'s __finally A (0x8400, innermost) raises E2 while
    /// E1 unwinds; `inner`'s __finally B (0x8500) and `middle`'s C (0x8300)
    /// are further out. The stack pointers of `inner`, `middle`, `outer`.
    fn collided_program(memory: &mut Nested) -> (u64, u64, u64) {
        let finally = |begin, end, handler| CScope { begin, end, handler, jump: 0 };
        x64_image(
            memory,
            &[
                (0x1000, 0x1100, &[CScope { begin: 0x1010, end: 0x1020, handler: 0x8100, jump: 0x1080 }]),
                (0x2000, 0x2100, &[finally(0x2010, 0x2020, 0x8300)]),
                (0x3000, 0x3100, &[finally(0x3010, 0x3020, 0x8400), finally(0x3008, 0x3030, 0x8500)]),
            ],
        );
        memory.raiser = BASE + 0x8400;
        memory.filters = vec![BASE + 0x8100];
        let inner = 0x0080_0000u64;
        let (middle, outer) = (inner + 0x30, inner + 0x60);
        memory.write_u64(inner as u32 + 0x28, BASE + 0x2015).unwrap();
        memory.write_u64(middle as u32 + 0x28, BASE + 0x1015).unwrap();
        memory.write_u64(outer as u32 + 0x28, 0).unwrap();
        // In RaiseException, called from `inner` at 0x3010.
        memory.write_u64(inner as u32 - 8, BASE + 0x3015).unwrap();
        memory.regs.gpr[4] = inner - 8;
        memory.regs.gpr[3] = 0xB0B0;
        (inner, middle, outer)
    }

    #[test]
    fn an_exception_raised_in_a_finally_while_unwinding_collides_with_that_unwind() {
        // On Windows the new exception's dispatch reaches the frame of the
        // call into the termination handler (RtlpExecuteHandlerForUnwind),
        // whose handler answers ExceptionCollidedUnwind: the walk goes on
        // at the frame being unwound with the unwind's ScopeIndex (A is
        // done), never through the frames E1's unwind left, and the unwind
        // E2's handler starts does the same, the record marked
        // EXCEPTION_COLLIDED_UNWIND there. E1's unwind is abandoned.
        let mut ctx = ApiContext::default();
        ctx.image_base = BASE as u32;
        let mut memory = Nested::default();
        let (inner, middle, outer) = collided_program(&mut memory);
        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
        let outcome = call(&ctx, &mut memory, "RaiseException", &[E1 as u64, 0, 0, 0]).unwrap();
        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
        assert_eq!(outcome.exit_code, None);
        let (filter, a, b, c) = (BASE + 0x8100, BASE + 0x8400, BASE + 0x8500, BASE + 0x8300);
        assert_eq!(memory.ran, vec![(filter, E1), (a, 0), (filter, E2), (b, 0), (c, 0)], "each block once, as on Windows");
        let (dispatching, unwinding) = (0, EH_UNWINDING);
        assert_eq!(
            memory.handled,
            vec![
                // E1: dispatch, then the unwind to `outer` runs A.
                (inner, dispatching, 0),
                (middle, dispatching, 0),
                (outer, dispatching, 0),
                (inner, unwinding, 0),
                // E2 from inside A: on at `inner` past A's scope.
                (inner, dispatching, 1),
                (middle, dispatching, 0),
                (outer, dispatching, 0),
                // E2's unwind: `inner` as a collided unwind, then on out.
                (inner, unwinding | EH_COLLIDED_UNWIND, 1),
                (middle, unwinding, 0),
                (outer, unwinding | EH_TARGET_UNWIND, 0),
            ]
        );
        // DispatcherContext.ContextRecord: the caller's context while
        // dispatching (as CoreCLR's first pass takes it), the frame's own
        // while unwinding.
        assert_eq!(memory.contexts[..4], [middle, outer, outer + 0x30, inner]);
        assert_eq!(memory.contexts[4..], [middle, outer, outer + 0x30, inner, middle, outer]);
        let resumed = memory.resumed.expect("resumes at the __except block");
        assert_eq!((resumed.rip, resumed.gpr[4], resumed.gpr[0]), (BASE + 0x1080, outer, E2 as u64));
        assert!(ctx.shared.borrow().seh.collided.is_empty() && ctx.shared.borrow().seh.boundaries.is_empty());
    }

    /// The stack of `collided_program`: `outer` called `middle` at RVA
    /// 0x1015, which called `inner` at 0x2015, which is in RaiseException
    /// (E1), called at 0x3015. The stack pointers of the three.
    fn collided_stack(memory: &mut Nested) -> (u64, u64, u64) {
        let inner = 0x0080_0000u64;
        let (middle, outer) = (inner + 0x30, inner + 0x60);
        memory.write_u64(inner as u32 + 0x28, BASE + 0x2015).unwrap();
        memory.write_u64(middle as u32 + 0x28, BASE + 0x1015).unwrap();
        memory.write_u64(outer as u32 + 0x28, 0).unwrap();
        memory.write_u64(inner as u32 - 8, BASE + 0x3015).unwrap();
        memory.regs.gpr[4] = inner - 8;
        (inner, middle, outer)
    }

    fn raise_e1(memory: &mut Nested) -> ApiContext {
        let mut ctx = ApiContext::default();
        ctx.image_base = BASE as u32;
        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
        let outcome = call(&ctx, memory, "RaiseException", &[E1 as u64, 0, 0, 0]).unwrap();
        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
        assert_eq!(outcome.exit_code, None);
        ctx
    }

    /// What a .NET 8 program whose finally blocks throw ran through
    /// (OtwEh's scenario "two", `ri1m1Ai2BY2nk` on Windows, #437): the
    /// frame whose finally A raises E2 while E1 unwinds has an __except of
    /// its own round its finally blocks, which had declined E1 and takes
    /// E2. The walk for E2 goes on in that frame past A: its filter is
    /// asked (not the outer one again), B runs once, and the program goes
    /// on at that frame's __except block; E1's unwind to the outer one
    /// never ends.
    #[test]
    fn a_frame_takes_the_exception_its_own_finally_raised_while_unwinding() {
        let mut memory = Nested::default();
        let (a, b, inner_filter, outer_filter) = (BASE + 0x8400, BASE + 0x8500, BASE + 0x8600, BASE + 0x8100);
        x64_image(
            &mut memory,
            &[
                (0x1000, 0x1100, &[CScope { begin: 0x1010, end: 0x1020, handler: 0x8100, jump: 0x1080 }]),
                (0x2000, 0x2100, &[]),
                (
                    0x3000,
                    0x3100,
                    &[
                        CScope { begin: 0x3010, end: 0x3020, handler: 0x8400, jump: 0 },
                        CScope { begin: 0x3008, end: 0x3030, handler: 0x8500, jump: 0 },
                        CScope { begin: 0x3004, end: 0x3040, handler: 0x8600, jump: 0x3080 },
                    ],
                ),
            ],
        );
        memory.raiser = a;
        memory.filters = vec![outer_filter, inner_filter];
        memory.declines = vec![(inner_filter, E1)];
        let (inner, _, _) = collided_stack(&mut memory);
        let ctx = raise_e1(&mut memory);
        assert_eq!(memory.ran, vec![(inner_filter, E1), (outer_filter, E1), (a, 0), (inner_filter, E2), (b, 0)], "i1 m1 A i2 B, as on Windows");
        let resumed = memory.resumed.expect("resumes at the inner __except block");
        assert_eq!((resumed.rip, resumed.gpr[4], resumed.gpr[0]), (BASE + 0x3080, inner, E2 as u64));
        assert!(ctx.shared.borrow().seh.collided.is_empty() && ctx.shared.borrow().seh.boundaries.is_empty());
    }

    /// OtwEh's scenario "three" (`rm1BAm2CX2` on Windows, #437): E2 is
    /// raised by a finally of a frame further out than the one that raised
    /// E1. The frame E1's unwind has already left (its finally B ran) is
    /// not visited again, neither by E2's dispatch nor by its unwind; the
    /// finally C beyond runs once, and the outer __except gets E2.
    #[test]
    fn an_exception_raised_in_an_outer_frames_finally_does_not_visit_the_frames_already_unwound() {
        let mut memory = Nested::default();
        let (a, b, c, filter) = (BASE + 0x8400, BASE + 0x8500, BASE + 0x8300, BASE + 0x8100);
        x64_image(
            &mut memory,
            &[
                (
                    0x1000,
                    0x1100,
                    &[CScope { begin: 0x1010, end: 0x1020, handler: 0x8300, jump: 0 }, CScope { begin: 0x1008, end: 0x1030, handler: 0x8100, jump: 0x1080 }],
                ),
                (0x2000, 0x2100, &[CScope { begin: 0x2010, end: 0x2020, handler: 0x8400, jump: 0 }]),
                (0x3000, 0x3100, &[CScope { begin: 0x3010, end: 0x3020, handler: 0x8500, jump: 0 }]),
            ],
        );
        memory.raiser = a;
        memory.filters = vec![filter];
        let (inner, _, outer) = collided_stack(&mut memory);
        let ctx = raise_e1(&mut memory);
        assert_eq!(memory.ran, vec![(filter, E1), (b, 0), (a, 0), (filter, E2), (c, 0)], "m1 B A m2 C, as on Windows");
        let visits: Vec<u32> = memory.handled.iter().filter(|(frame, _, _)| *frame == inner).map(|&(_, flags, _)| flags).collect();
        assert_eq!(visits, [0, EH_UNWINDING], "the innermost frame: E1's dispatch and E1's unwind, nothing of E2");
        let resumed = memory.resumed.expect("resumes at the outer __except block");
        assert_eq!((resumed.rip, resumed.gpr[4], resumed.gpr[0]), (BASE + 0x1080, outer, E2 as u64));
        assert!(ctx.shared.borrow().seh.collided.is_empty() && ctx.shared.borrow().seh.boundaries.is_empty());
    }

    #[test]
    fn a_walk_from_a_termination_handler_goes_on_at_the_frame_being_unwound() {
        let mut ctx = ApiContext::default();
        ctx.image_base = BASE as u32;
        let mut memory = Nested::default();
        let (inner, middle, _) = collided_program(&mut memory);
        // RtlUnwindEx's call of `inner`'s handler, at stack pointer 0x7F_0000,
        // inside A (scope index 1), and A's own call one level in.
        let (call_sp, dc, context) = (0x007F_0000u32, 0x0070_0000u32, 0x0071_0000u32);
        memory.write_u32(dc + DC_SCOPE_INDEX, 1).unwrap();
        let mut frame = FullRegisters::default();
        frame.rip = BASE + 0x3015;
        frame.gpr[4] = inner;
        ctx_write(&mut memory, context, &frame, false);
        ctx.shared.borrow_mut().seh.collided.push((call_sp, Collided { context, unwound: false, levels: vec![0x0090_0000], dc }));
        // The handler changes the record before the walk reaches it (CoreCLR
        // puts the resume frame's nonvolatile registers in before it calls
        // a catch): the walk goes on with the record as it is then.
        frame.gpr[5] = 0x0012_3450;
        ctx_write(&mut memory, context, &frame, false);
        memory.write_u64(call_sp - 0x200, SENTINEL_BASE as u64).unwrap();
        let mut regs = FullRegisters::default();
        regs.rip = SENTINEL_BASE as u64;
        let (mut unwound, mut levels, mut collided) = (true, vec![0x0090_0000, call_sp, call_sp - 0x200], None);
        assert!(settle(&ctx, &mut memory, &mut regs, &mut unwound, &mut levels, &mut collided));
        assert_eq!((regs.rip, regs.gpr[4], unwound), (frame.rip, inner, false), "the frame being unwound");
        assert_eq!(regs.gpr[5], 0x0012_3450, "the unwind's context record as the handler left it");
        assert_eq!(levels, vec![0x0090_0000], "the unwind's own levels");
        assert_eq!(collided.map(|c| c.dc), Some(dc));
        // From there the walk goes on out as usual.
        let step = step(&ctx, &mut memory, UNW_FLAG_UHANDLER, &regs, unwound, &mut levels).unwrap();
        assert_eq!((step.frame, step.next.rip, step.next.gpr[4]), (inner, BASE + 0x2015, middle));
    }

    /// A function at BASE+0x5000 whose prolog is
    ///   push rbp; push rbx; push rsi; sub rsp, 0x40;
    ///   mov [rsp+0x30], rdi; movaps [rsp+0x20], xmm6; lea rbp, [rsp+0x10]
    /// with its UNWIND_INFO at BASE+0x6000 and RUNTIME_FUNCTION at
    /// BASE+0x7000. Returns the entry's address.
    fn function_saving_registers(memory: &mut Recorded) -> u64 {
        let info = BASE as u32 + 0x6000;
        // Version 1, no handler; a 0x1C-byte prolog; 9 code slots; rbp
        // is the frame register, at offset 1 (*16).
        let mut unwind = vec![1u8, 0x1C, 9, 0x15];
        // The codes, last prolog instruction first: offset, op | info << 4.
        for code in [
            [0x1C, 0x03], // UWOP_SET_FPREG
            [0x18, 0x68], // UWOP_SAVE_XMM128 xmm6, at frame + 2 * 16
            [0x02, 0x00],
            [0x12, 0x74], // UWOP_SAVE_NONVOL rdi, at frame + 6 * 8
            [0x06, 0x00],
            [0x0D, 0x72], // UWOP_ALLOC_SMALL 0x40
            [0x03, 0x60], // UWOP_PUSH_NONVOL rsi
            [0x02, 0x30], // UWOP_PUSH_NONVOL rbx
            [0x01, 0x50], // UWOP_PUSH_NONVOL rbp
            [0x00, 0x00], // (padding to an even count)
        ] {
            unwind.extend_from_slice(&code);
        }
        memory.write_bytes(info, &unwind).unwrap();
        let entry = BASE as u32 + 0x7000;
        for (i, value) in [0x5000u32, 0x5100, 0x6000].into_iter().enumerate() {
            memory.write_u32(entry + i as u32 * 4, value).unwrap();
        }
        entry as u64
    }

    #[test]
    fn rtl_virtual_unwind_says_where_each_restored_register_was_saved() {
        // CoreCLR resumes after a catch with the nonvolatile registers it
        // finds by walking the stack with RtlVirtualUnwind's
        // KNONVOLATILE_CONTEXT_POINTERS (FixNonvolatileRegisters): each
        // frame's saved registers, where the frame put them (#450, #451).
        let ctx = ApiContext::default();
        let mut memory = Recorded::default();
        let entry = function_saving_registers(&mut memory);
        // The body's stack: rsp = S; rbp = S + 0x10 (frame = S).
        const S: u64 = 0x8_0000;
        let mut regs = FullRegisters::default();
        regs.rip = BASE + 0x5040;
        regs.gpr[4] = S;
        regs.gpr[5] = S + 0x10;
        memory.write_u64((S + 0x30) as u32, 0xD1).unwrap(); // rdi
        memory.write_bytes((S + 0x20) as u32, &[0x66; 16]).unwrap(); // xmm6
        memory.write_u64((S + 0x40) as u32, 0x51).unwrap(); // rsi
        memory.write_u64((S + 0x48) as u32, 0xB3).unwrap(); // rbx
        memory.write_u64((S + 0x50) as u32, 0xB9).unwrap(); // rbp
        memory.write_u64((S + 0x58) as u32, BASE + 0x9999).unwrap(); // return address
        const CONTEXT: u32 = 0x1_0000;
        const POINTERS: u32 = 0x2_0000;
        ctx_write(&mut memory, CONTEXT, &regs, false);
        // Pointers the caller had: kept for the registers the frame did not save.
        memory.write_u64(POINTERS + 0x80 + 12 * 8, 0x1212).unwrap();
        let args = [0, BASE, regs.rip, entry, CONTEXT as u64, 0, 0, POINTERS as u64];
        call(&ctx, &mut memory, "RtlVirtualUnwind", &args).unwrap();
        let unwound = ctx_read(&mut memory, CONTEXT);
        assert_eq!((unwound.rip, unwound.gpr[4]), (BASE + 0x9999, S + 0x60));
        assert_eq!([unwound.gpr[3], unwound.gpr[5], unwound.gpr[6], unwound.gpr[7]], [0xB3, 0xB9, 0x51, 0xD1]);
        let pointer = |memory: &mut Recorded, reg: u32| memory.read_u64(POINTERS + 0x80 + reg * 8).unwrap();
        assert_eq!(pointer(&mut memory, 3), S + 0x48, "rbx: where it was pushed");
        assert_eq!(pointer(&mut memory, 5), S + 0x50, "rbp: where it was pushed");
        assert_eq!(pointer(&mut memory, 6), S + 0x40, "rsi: where it was pushed");
        assert_eq!(pointer(&mut memory, 7), S + 0x30, "rdi: where it was stored");
        assert_eq!(memory.read_u64(POINTERS + 6 * 8).unwrap(), S + 0x20, "xmm6: where it was stored");
        assert_eq!(pointer(&mut memory, 12), 0x1212, "r12: not this frame's, left as it was");
        assert_eq!(pointer(&mut memory, 13), 0, "r13: not written");
        assert_eq!(pointer(&mut memory, 4), 0, "no pointer for rsp");
        // Without a pointers block (CoreCLR passes NULL now and then) nothing is written there.
        let mut memory2 = Recorded::default();
        let entry = function_saving_registers(&mut memory2);
        ctx_write(&mut memory2, CONTEXT, &regs, false);
        call(&ctx, &mut memory2, "RtlVirtualUnwind", &[0, BASE, regs.rip, entry, CONTEXT as u64, 0, 0, 0]).unwrap();
        assert!(memory2.bytes.keys().all(|&at| at < 0x1000 || at >= CONTEXT), "nothing written at address 0");
    }

    #[test]
    fn an_epilogs_pops_say_where_the_registers_were() {
        // Inside an epilog the unwind reads the pops' slots: those are
        // the registers' places too.
        let mut memory = Recorded::default();
        let entry = function_saving_registers(&mut memory);
        // At BASE+0x5080: add rsp, 0x40; pop rsi; pop rbx; pop rbp; ret
        memory.write_bytes(BASE as u32 + 0x5080, &[0x48, 0x83, 0xC4, 0x40, 0x5E, 0x5B, 0x5D, 0xC3]).unwrap();
        const S: u64 = 0x8_0000;
        for (i, value) in [0x51u64, 0xB3, 0xB9, BASE + 0x9999].into_iter().enumerate() {
            memory.write_u64((S + 0x40 + i as u64 * 8) as u32, value).unwrap();
        }
        let mut regs = FullRegisters::default();
        regs.rip = BASE + 0x5080;
        regs.gpr[4] = S;
        let mut saved = Saved::default();
        virtual_unwind_saved(&mut memory, 0, BASE, entry, &mut regs, &mut saved);
        assert_eq!((regs.rip, regs.gpr[4]), (BASE + 0x9999, S + 0x60));
        assert_eq!([regs.gpr[6], regs.gpr[3], regs.gpr[5]], [0x51, 0xB3, 0xB9]);
        assert_eq!([saved.gpr[6], saved.gpr[3], saved.gpr[5]], [Some(S + 0x40), Some(S + 0x48), Some(S + 0x50)]);
        assert_eq!(saved.gpr[7], None, "rdi is not popped in this epilog");
    }

    /// A 64-bit thread on the headless runner, where handlers run in
    /// guest code (#478): the registers the call being made has, and where
    /// it goes on. A nested call into guest code fails the test.
    #[derive(Default)]
    struct GuestRun {
        bytes: std::collections::BTreeMap<u32, u8>,
        regs: FullRegisters,
        resumed: Option<FullRegisters>,
        levels: Vec<u32>,
    }

    impl GuestMemory for GuestRun {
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
        fn current_thread(&self) -> u32 {
            4128
        }
        fn handlers_in_guest(&self) -> bool {
            true
        }
        fn full_registers(&mut self) -> Option<FullRegisters> {
            Some(self.regs.clone())
        }
        fn set_full_registers(&mut self, registers: &FullRegisters) {
            let rip = self.regs.rip;
            self.regs = registers.clone();
            self.regs.rip = rip;
        }
        fn request_resume_full(&mut self, registers: FullRegisters) {
            self.resumed = Some(registers);
        }
        fn resume_pending(&self) -> bool {
            self.resumed.is_some()
        }
        fn call_guest_at(&mut self, func: u64, _args: &[u64]) -> Option<u64> {
            panic!("{func:#x} called nested: inside it the thread could not come off the CPU");
        }
        fn threads_beneath(&self) -> Vec<u32> {
            vec![4100, 4144]
        }
        fn callback_levels(&self) -> Vec<u32> {
            self.levels.clone()
        }
        fn suspend_thread(&mut self) -> bool {
            panic!("the exception was put off");
        }
    }

    const THUNKS: u32 = 0x7F00_0000;
    /// Where the raising code's stack is, and where it called from.
    const SP: u64 = 0x9_0000;
    const CALLER: u64 = 0x40_1234;

    fn guest_ctx() -> ApiContext {
        let mut ctx = ApiContext::default();
        ctx.builtin = Rc::new(HashMap::from([("__dynamic_base".to_string(), THUNKS)]));
        ctx
    }

    /// A thread at `CALLER`'s call, its stack at `SP`.
    fn raising() -> GuestRun {
        let mut memory = GuestRun::default();
        memory.regs.gpr[4] = SP;
        memory.regs.gpr[3] = 0xB3;
        memory.write_u64(SP as u32, CALLER).unwrap();
        memory
    }

    /// What the guest does with a dispatch that runs its handlers in it:
    /// the call made returned into a handler, which `answer`s (it may make
    /// calls of its own) and returns into OTW_HandlerReturn64, until the
    /// thread goes on elsewhere or the process ends. The handlers called,
    /// with their arguments, and how it ended.
    #[allow(clippy::type_complexity)]
    fn run_handlers(
        ctx: &ApiContext,
        memory: &mut GuestRun,
        mut outcome: ApiOutcome,
        answer: &mut dyn FnMut(&ApiContext, &mut GuestRun, u64, [u64; 4]) -> u64,
    ) -> (Vec<(u64, [u64; 4])>, Result<FullRegisters, u32>) {
        let mut called = Vec::new();
        loop {
            if let Some(code) = outcome.exit_code {
                return (called, Err(code));
            }
            let regs = memory.resumed.take().expect("the thread goes on somewhere");
            let thunk = ctx.shared.borrow().seh.handler_return.expect("a handler's return thunk") as u64;
            if memory.read_u64(regs.gpr[4] as u32) != Some(thunk) {
                return (called, Ok(regs));
            }
            assert_eq!(regs.gpr[4] % 16, 8, "8 off 16-byte alignment at a handler's entry");
            assert!(regs.gpr[4] < SP - 0x80, "under the raising code's stack");
            let args = [regs.gpr[1], regs.gpr[2], regs.gpr[8], regs.gpr[9]];
            called.push((regs.rip, args));
            memory.regs = regs.clone();
            let rax = answer(ctx, memory, regs.rip, args);
            if memory.resumed.is_some() {
                // The handler went on elsewhere itself (RtlUnwindEx).
                return (called, Ok(memory.resumed.take().unwrap()));
            }
            // `ret`: into the thunk, the handler's frame popped.
            memory.regs = regs.clone();
            memory.regs.gpr[0] = rax;
            memory.regs.gpr[4] += 8;
            memory.regs.rip = thunk;
            outcome = call(ctx, memory, HANDLER_RETURN, &[]).unwrap();
        }
    }

    #[test]
    fn handlers_run_in_guest_code_and_return_into_the_next_step() {
        // The same dispatches as when each handler is a nested call
        // (`the_continue_handlers_follow_...`), with no nested call:
        // vectored handlers, the top-level filter and the continue
        // handlers each run in the thread's own code.
        let ctx = guest_ctx();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.nt.vectored = vec![(1, 0x5000), (2, 0x5100)];
            shared.nt.continue_handlers = vec![(3, 0x6000), (4, 0x6100), (5, 0x6200)];
            shared.unhandled_filter = 0x8800;
        }
        assert_eq!(arg_count(HANDLER_RETURN), Some(0));
        let dispatched = |continuing: &[u64]| {
            let mut memory = raising();
            let outcome = call(&ctx, &mut memory, "RaiseException", &[0xC000_0005, 0, 0, 0]).unwrap();
            assert_eq!(outcome.exit_code, None);
            let mut answer = |_: &ApiContext, _: &mut GuestRun, handler: u64, _: [u64; 4]| {
                if continuing.contains(&handler) { 0xFFFF_FFFF } else { 0 }
            };
            let (called, end) = run_handlers(&ctx, &mut memory, outcome, &mut answer);
            assert!(ctx.shared.borrow().seh.in_guest.is_empty(), "no dispatch left over");
            (called, end, memory)
        };
        // A vectored handler continues: the continue handlers until one
        // continues, then on at the context: the caller of RaiseException.
        let (called, end, _) = dispatched(&[0x5000, 0x6100]);
        assert_eq!(called.iter().map(|c| c.0).collect::<Vec<_>>(), [0x5000, 0x6000, 0x6100]);
        let end = end.expect("goes on");
        assert_eq!((end.rip, end.gpr[4], end.gpr[3]), (CALLER, SP + 8, 0xB3));
        // Each saw the same EXCEPTION_POINTERS in RCX.
        let pointers = called[0].1[0];
        assert!(called.iter().all(|c| c.1[0] == pointers));
        // The filter continues.
        let (called, end, _) = dispatched(&[0x8800]);
        assert_eq!(called.iter().map(|c| c.0).collect::<Vec<_>>(), [0x5000, 0x5100, 0x8800, 0x6000, 0x6100, 0x6200]);
        assert_eq!(end.unwrap().rip, CALLER);
        // The filter has the process end.
        let (called, end, memory) = dispatched(&[]);
        assert_eq!(called.iter().map(|c| c.0).collect::<Vec<_>>(), [0x5000, 0x5100, 0x8800]);
        assert_eq!(end, Err(0xC000_0005));
        drop(memory);
        // Raised over two threads on the host stack (#475 put such an
        // exception off, taking the thread off the CPU: `suspend_thread`
        // fails the test): here it is dispatched at once, a handler that
        // waits coming off the CPU itself.
        let mut memory = raising();
        let outcome = call(&ctx, &mut memory, "RaiseException", &[0xC000_0005, 0, 0, 0]).unwrap();
        assert_eq!(memory.resumed.as_ref().map(|r| r.rip), Some(0x5000), "into the first handler");
        let (_, end) = run_handlers(&ctx, &mut memory, outcome, &mut |_, _, _, _| 0);
        assert_eq!(end, Err(0xC000_0005));
    }

    /// #489: OutputDebugString's exceptions go to the vectored handlers in
    /// guest code where handlers run so (the x64 runner): the call returns
    /// into the first handler, each returns into OTW_HandlerReturn64, and
    /// the thread goes on at the call's own thunk, as the program called
    /// it; made again, the call goes on from its raise (the ANSI
    /// exception after the wide one nobody continued, then its return).
    /// No handler is a nested call (`GuestRun` fails the test on one):
    /// CoreCLR's, which takes locks, comes off the CPU when it waits.
    #[test]
    fn a_debug_strings_exception_goes_to_the_vectored_handlers_in_guest_code() {
        const TEXT: u32 = 0x3000;
        const WIDE_C: u32 = 0x4001_000A;
        const ANSI_C: u32 = 0x4001_0006;
        let ctx = guest_ctx();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.nt.vectored = vec![(1, 0x5000), (2, 0x5100)];
            shared.nt.continue_handlers = vec![(3, 0x6000)];
        }
        // What the handlers saw: (handler, code, the context's RIP and
        // RSP, the ANSI string it points at), and how often the call was
        // made.
        let said = |name: &str, continuing: &[u64]| {
            let wide = name == "OutputDebugStringW";
            let thunk = crate::win32::kernel32::import_thunk(&ctx, "KERNEL32.dll", name).unwrap() as u64;
            let mut memory = raising();
            let text: Vec<u8> = if wide { "Hi".encode_utf16().flat_map(u16::to_le_bytes).collect() } else { b"Hi".to_vec() };
            memory.write_bytes(TEXT, &text).unwrap();
            memory.regs.gpr[1] = TEXT as u64;
            ctx.shared.borrow_mut().last_error = 0xDEAD_BEEF;
            let mut seen = Vec::new();
            let mut made = 0;
            loop {
                made += 1;
                assert!(made < 5, "the call is made again for ever");
                let outcome = crate::win32::nt::call(&ctx, &mut memory, name, &[TEXT as u64]).unwrap();
                if memory.resumed.is_none() {
                    // The call returned to the program.
                    assert_eq!(outcome.exit_code, None);
                    break;
                }
                let mut answer = |ctx: &ApiContext, memory: &mut GuestRun, handler: u64, args: [u64; 4]| {
                    let (record, context) = (rd64(memory, args[0]) as u32, rd64(memory, args[0] + 8) as u32);
                    let at = ctx_read(memory, context);
                    let code = rd32(memory, record as u64);
                    // The ANSI string: the second parameter of the ANSI
                    // exception, the fourth of the wide one.
                    let string = rd64(memory, record as u64 + 0x20 + if code == WIDE_C { 24 } else { 8 }) as u32;
                    seen.push((handler, code, at.rip, at.gpr[4], crate::kernel::memory::read_cstr(memory, string)));
                    // A handler's own calls leave their last error.
                    ctx.shared.borrow_mut().last_error = 5;
                    if continuing.contains(&handler) { 0xFFFF_FFFF } else { 0 }
                };
                let (_, end) = run_handlers(&ctx, &mut memory, outcome, &mut answer);
                let end = end.expect("the thread goes on");
                assert_eq!((end.rip, end.gpr[4], end.gpr[1], end.gpr[3]), (thunk, SP, TEXT as u64, 0xB3), "at the call, as the program made it");
                memory.regs = end;
            }
            let shared = ctx.shared.borrow();
            assert!(shared.seh.in_guest.is_empty() && shared.seh.raised.is_empty(), "nothing left over");
            assert_eq!(shared.last_error, 0xDEAD_BEEF, "the last error as it was");
            (seen, made, thunk)
        };
        // A: its one exception to each handler, then the call returns.
        let (seen, made, thunk) = said("OutputDebugStringA", &[]);
        assert_eq!(seen, [(0x5000, ANSI_C, thunk, SP, b"Hi".to_vec()), (0x5100, ANSI_C, thunk, SP, b"Hi".to_vec())]);
        assert_eq!(made, 2);
        // W: the wide exception, and as nobody continued it the ANSI one.
        let (seen, made, thunk) = said("OutputDebugStringW", &[]);
        assert_eq!(seen.iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(), [(0x5000, WIDE_C), (0x5100, WIDE_C), (0x5000, ANSI_C), (0x5100, ANSI_C)]);
        assert!(seen.iter().all(|s| (s.2, s.3, s.4.as_slice()) == (thunk, SP, &b"Hi"[..])), "{seen:x?}");
        assert_eq!(made, 3);
        // A handler continues the wide one: the continue handlers see it,
        // the later handlers and the ANSI exception do not come.
        let (seen, made, _) = said("OutputDebugStringW", &[0x5000]);
        assert_eq!(seen.iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(), [(0x5000, WIDE_C), (0x6000, WIDE_C)]);
        assert_eq!(made, 2);
        // The second continues the ANSI one.
        let (seen, made, _) = said("OutputDebugStringA", &[0x5100]);
        assert_eq!(seen.iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(), [(0x5000, ANSI_C), (0x5100, ANSI_C), (0x6000, ANSI_C)]);
        assert_eq!(made, 2);
    }

    /// #489: a handler of such an exception that does not return (it
    /// unwinds, or goes on elsewhere) leaves nothing that a later call of
    /// the same function, at the same stack, would take for its own raise.
    #[test]
    fn a_debug_strings_handler_that_goes_on_elsewhere_leaves_the_next_call_a_fresh_one() {
        const TEXT: u32 = 0x3000;
        let ctx = guest_ctx();
        ctx.shared.borrow_mut().nt.vectored = vec![(1, 0x5000)];
        let mut memory = raising();
        memory.write_bytes(TEXT, b"Hi").unwrap();
        memory.regs.gpr[1] = TEXT as u64;
        let _ = crate::win32::nt::call(&ctx, &mut memory, "OutputDebugStringA", &[TEXT as u64]).unwrap();
        assert_eq!(memory.resumed.take().map(|r| r.rip), Some(0x5000), "into the handler");
        assert_eq!(ctx.shared.borrow().seh.in_guest.len(), 1);
        assert_eq!(raised_before(&ctx, &mut memory), None, "the handler has not returned");
        // The thread goes on at its caller without the handler returning,
        // and calls the function again from there: a raise of its own,
        // the dispatch left behind forgotten.
        let outcome = crate::win32::nt::call(&ctx, &mut memory, "OutputDebugStringA", &[TEXT as u64]).unwrap();
        assert_eq!(ctx.shared.borrow().seh.in_guest.len(), 1, "the dispatch the thread left is over");
        let mut handlers = 0;
        let (_, end) = run_handlers(&ctx, &mut memory, outcome, &mut |_, _, _, _| {
            handlers += 1;
            0
        });
        assert_eq!(handlers, 1);
        memory.regs = end.unwrap();
        let _ = crate::win32::nt::call(&ctx, &mut memory, "OutputDebugStringA", &[TEXT as u64]).unwrap();
        assert!(memory.resumed.is_none(), "the call returns");
        assert!(ctx.shared.borrow().seh.in_guest.is_empty() && ctx.shared.borrow().seh.raised.is_empty());
    }

    /// A frame with a language handler (`module_with_a_handler`'s function,
    /// at `frame`'s stack pointer), as an exception's context at `CONTEXT`.
    fn faulting_in_a_function(memory: &mut GuestRun, context: u32, frame: u64) {
        module_with_a_handler(memory);
        let mut regs = FullRegisters::default();
        regs.rip = BASE + 0x1050;
        regs.gpr[4] = frame;
        crate::kernel::context64::write(memory, context, &regs);
    }

    #[test]
    fn a_walk_from_a_handler_run_in_guest_code_goes_on_past_its_call() {
        // A fault in a function with a handler. The handler, running in
        // guest code, raises an exception of its own: that walk goes from
        // the handler through its return into OTW_HandlerReturn64 on to the
        // first exception's frames, as on Windows past the dispatcher's
        // frame, and the function's handler is asked again.
        const CONTEXT: u32 = 0x5000;
        const FRAME: u64 = 0xA_0000;
        let mut ctx = guest_ctx();
        ctx.image_base = BASE as u32;
        let mut memory = raising();
        faulting_in_a_function(&mut memory, CONTEXT, FRAME);
        memory.write_u32(RECORD, 0xC000_0005).unwrap();
        let outcome = call(&ctx, &mut memory, "OTW_DispatchException64", &[RECORD as u64, CONTEXT as u64]).unwrap();
        let mut nested = Vec::new();
        let mut answer = |ctx: &ApiContext, memory: &mut GuestRun, handler: u64, args: [u64; 4]| {
            assert_eq!(handler, BASE + 0x1800);
            assert_eq!(args[0], RECORD as u64);
            assert_eq!(args[1], FRAME, "the function's frame");
            assert_eq!(args[2], CONTEXT as u64);
            // The handler (a leaf of the module) raises, from its entry.
            let entry = memory.regs.gpr[4];
            memory.regs.gpr[4] = entry - 8;
            memory.write_u64(entry as u32 - 8, BASE + 0x1804).unwrap();
            let raised = call(ctx, memory, "RaiseException", &[0xE043_4352, 0, 0, 0]).unwrap();
            assert_eq!(ctx.shared.borrow().seh.in_guest.len(), 2, "both dispatches under way");
            let (called, end) = run_handlers(ctx, memory, raised, &mut |_, _, _, _| 1);
            nested.push((called, end));
            1
        };
        let (called, end) = run_handlers(&ctx, &mut memory, outcome, &mut answer);
        assert_eq!(called.len(), 1);
        let (nested_called, nested_end) = &nested[0];
        assert_eq!(nested_called.len(), 1, "the function's handler, asked from the nested walk: {nested_called:x?}");
        assert_eq!(nested_called[0].0, BASE + 0x1800);
        assert_eq!(nested_called[0].1[1], FRAME);
        assert_eq!(*nested_end, Err(0xE043_4352), "no frame took the nested one");
        // ExceptionContinueSearch, and no frame further: the process ends.
        assert_eq!(end, Err(0xC000_0005));
    }

    #[test]
    fn a_handler_run_in_guest_code_unwinds_to_its_target_and_its_dispatch_is_over() {
        // CoreCLR's handler, run in guest code, takes the exception: it
        // unwinds (RtlUnwindEx) from inside itself, past its own call, to
        // the frame that catches. The thread goes on there, and the
        // dispatch it left is forgotten.
        const CONTEXT: u32 = 0x5000;
        const FRAME: u64 = 0xA_0000;
        let mut ctx = guest_ctx();
        ctx.image_base = BASE as u32;
        let mut memory = raising();
        faulting_in_a_function(&mut memory, CONTEXT, FRAME);
        memory.write_u32(RECORD, 0xC000_0005).unwrap();
        let outcome = call(&ctx, &mut memory, "OTW_DispatchException64", &[RECORD as u64, CONTEXT as u64]).unwrap();
        let mut answer = |ctx: &ApiContext, memory: &mut GuestRun, _: u64, args: [u64; 4]| {
            let entry = memory.regs.gpr[4];
            memory.regs.gpr[4] = entry - 8;
            memory.write_u64(entry as u32 - 8, BASE + 0x1804).unwrap();
            call(ctx, memory, "RtlUnwindEx", &[args[1], BASE + 0x1080, RECORD as u64, 0x77, CONTEXT as u64, 0]).unwrap();
            0
        };
        let (called, end) = run_handlers(&ctx, &mut memory, outcome, &mut answer);
        assert_eq!(called.len(), 1);
        let end = end.expect("on at the catch");
        assert_eq!((end.rip, end.gpr[4], end.gpr[0]), (BASE + 0x1080, FRAME, 0x77));
        assert!(ctx.shared.borrow().seh.in_guest.is_empty(), "the dispatch left is over");
        // A handler that returns where no dispatch is: the process ends.
        memory.regs.gpr[4] = FRAME;
        let lost = call(&ctx, &mut memory, HANDLER_RETURN, &[]).unwrap();
        assert_eq!(lost.exit_code, Some(STATUS_INVALID_DISPOSITION));
    }

    /// OTW called the program through a function pointer of 0 (#543,
    /// #541): `module_with_a_handler`'s function called an API at
    /// `API_CALL` (its stack pointer there, the return address
    /// BASE+0x1050, is the callback level), the API called 0 with its
    /// return address OTW's callback sentinel at `FAULT_SP`. The fault's
    /// context: at 0, that stack.
    const API_CALL: u64 = 0xA_0000;
    const FAULT_SP: u64 = 0x9_F000;

    fn called_through_0(memory: &mut dyn GuestMemory, context: u32) {
        module_with_a_handler(memory);
        memory.write_u64(API_CALL as u32, BASE + 0x1050).unwrap();
        memory.write_u64(FAULT_SP as u32, SENTINEL_BASE as u64).unwrap();
        memory.write_u32(RECORD, 0xC000_0005).unwrap();
        let mut regs = FullRegisters::default();
        regs.gpr[4] = FAULT_SP;
        crate::kernel::context64::write(memory, context, &regs);
    }

    #[test]
    fn a_fault_at_0_is_a_leaf_whose_return_address_is_the_callers() {
        // As RtlVirtualUnwind takes code with no function entry: the
        // return address at the stack pointer. A return address of 0 ends
        // the stack as before.
        let ctx = ApiContext::default();
        let mut memory = Recorded::default();
        memory.write_u64(FAULT_SP as u32, BASE + 0x1050).unwrap();
        let mut regs = FullRegisters::default();
        regs.gpr[4] = FAULT_SP;
        let leaf = step(&ctx, &mut memory, UNW_FLAG_EHANDLER, &regs, false, &mut Vec::new()).expect("a leaf's step");
        assert_eq!((leaf.frame, leaf.handler, leaf.next.rip, leaf.next.gpr[4]), (FAULT_SP, 0, BASE + 0x1050, FAULT_SP + 8));
        assert!(leaf.next_unwound);
        assert!(step(&ctx, &mut memory, UNW_FLAG_EHANDLER, &regs, true, &mut Vec::new()).is_none(), "a return to 0: the end");
    }

    /// Bare metal (and ARM64, 32-bit): each handler a nested call into
    /// guest code at a callback level of its own. The handler at
    /// BASE+0x1800 unwinds to its function (RtlUnwindEx) when `unwinds`.
    struct NestedRun<'a> {
        ctx: &'a ApiContext,
        bytes: std::collections::BTreeMap<u32, u8>,
        regs: FullRegisters,
        levels: Vec<u32>,
        calls: Vec<(u64, Vec<u64>)>,
        resumed: Option<FullRegisters>,
        unwinds: bool,
    }

    impl GuestMemory for NestedRun<'_> {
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
        fn full_registers(&mut self) -> Option<FullRegisters> {
            Some(self.regs.clone())
        }
        fn set_full_registers(&mut self, registers: &FullRegisters) {
            self.regs = registers.clone();
        }
        fn request_resume_full(&mut self, registers: FullRegisters) {
            self.resumed = Some(registers);
        }
        fn resume_pending(&self) -> bool {
            self.resumed.is_some()
        }
        fn callback_levels(&self) -> Vec<u32> {
            self.levels.clone()
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            self.calls.push((func, args.to_vec()));
            if func != BASE + 0x1800 || !self.unwinds {
                return Some(1); // ExceptionContinueSearch
            }
            // The nested call: a level at the caller's stack pointer, the
            // handler's frame under it returning to the sentinel; the
            // handler calls RtlUnwindEx from BASE+0x1804.
            let saved = self.regs.clone();
            let level = saved.gpr[4];
            self.levels.push(level as u32);
            let entry = (level - 0x100) & !0xF;
            self.write_u64(entry as u32, SENTINEL_BASE as u64).unwrap();
            self.write_u64(entry as u32 - 8, BASE + 0x1804).unwrap();
            self.regs.gpr[4] = entry - 8;
            let ctx = self.ctx;
            call(ctx, self, "RtlUnwindEx", &[args[1], BASE + 0x1080, RECORD as u64, 0x77, 0, 0]).unwrap();
            self.levels.pop();
            self.regs = saved;
            Some(0)
        }
    }

    #[test]
    fn a_fault_at_0_inside_a_callback_reaches_and_unwinds_to_the_frame_above_it_nested() {
        // Bare metal: the dispatch from the fault's context, at 0, goes
        // through the leaf to OTW's callback sentinel and on at the API's
        // caller, whose handler is asked with its frame. Its unwind starts
        // inside the handler's own nested call, goes past it at the
        // exception's context (pc 0 again) and through the callback level
        // to the frame: it used to stop at pc 0 ("unwind did not reach
        // its target frame", #541).
        const CONTEXT: u32 = 0x5000;
        let mut ctx = ApiContext::default();
        ctx.image_base = BASE as u32;
        for unwinds in [false, true] {
            let mut memory = NestedRun {
                ctx: &ctx,
                bytes: Default::default(),
                regs: FullRegisters::default(),
                levels: vec![API_CALL as u32],
                calls: Vec::new(),
                resumed: None,
                unwinds,
            };
            called_through_0(&mut memory, CONTEXT);
            // The program's dispatcher calls in under the record and context.
            memory.regs.gpr[4] = FAULT_SP - 0x800;
            memory.write_u64((FAULT_SP - 0x800) as u32, 0x7F00_1000).unwrap();
            let outcome = call(&ctx, &mut memory, "OTW_DispatchException64", &[RECORD as u64, CONTEXT as u64]).unwrap();
            assert_eq!(memory.calls.len(), 1, "the function's handler: {:x?}", memory.calls);
            let (handler, args) = &memory.calls[0];
            assert_eq!((*handler, args[0], args[1], args[2]), (BASE + 0x1800, RECORD as u64, API_CALL + 8, CONTEXT as u64));
            if unwinds {
                let end = memory.resumed.expect("on at the target");
                assert_eq!((end.rip, end.gpr[4], end.gpr[0]), (BASE + 0x1080, API_CALL + 8, 0x77));
                assert!(ctx.shared.borrow().seh.boundaries.is_empty());
            } else {
                // ExceptionContinueSearch, no frame further: the process ends.
                assert_eq!(outcome.exit_code, Some(0xC000_0005));
            }
        }
    }

    #[test]
    fn a_fault_at_0_inside_a_callback_reaches_and_unwinds_to_the_frame_above_it_in_guest_code() {
        // The headless x64 runner: the same, its handlers run in guest code.
        const CONTEXT: u32 = 0x5000;
        let mut ctx = guest_ctx();
        ctx.image_base = BASE as u32;
        let mut memory = raising();
        memory.levels = vec![API_CALL as u32];
        called_through_0(&mut memory, CONTEXT);
        let outcome = call(&ctx, &mut memory, "OTW_DispatchException64", &[RECORD as u64, CONTEXT as u64]).unwrap();
        assert_eq!(outcome.exit_code, None);
        let mut answer = |ctx: &ApiContext, memory: &mut GuestRun, handler: u64, args: [u64; 4]| {
            assert_eq!(handler, BASE + 0x1800);
            assert_eq!(args[1], API_CALL + 8, "the function's frame, above the callback");
            let entry = memory.regs.gpr[4];
            memory.regs.gpr[4] = entry - 8;
            memory.write_u64(entry as u32 - 8, BASE + 0x1804).unwrap();
            call(ctx, memory, "RtlUnwindEx", &[args[1], BASE + 0x1080, RECORD as u64, 0x77, CONTEXT as u64, 0]).unwrap();
            0
        };
        let (called, end) = run_handlers(&ctx, &mut memory, outcome, &mut answer);
        assert_eq!(called.len(), 1);
        let end = end.expect("on at the catch");
        assert_eq!((end.rip, end.gpr[4], end.gpr[0]), (BASE + 0x1080, API_CALL + 8, 0x77));
    }

    /// An ARM64 program whose `main_fn` (RVA 0x1000, the frame of
    /// `arm64_raise_exception_runs_finally_...`: FP at its SP + 16, a
    /// local of 17 the filter checks at FP - 4, `__try` [0x1018, 0x1030)
    /// with its `__except` at 0x1060) called an API with `bl` at 0x101C
    /// from its stack pointer `ARM64_MAIN_SP`, the callback level (#560).
    /// The runner left the caller's frame record {FP, LR} under the level;
    /// the callback started with the caller's X19-X29 and LR the sentinel,
    /// its stack `ARM64_CALLBACK_SP`. `record` false: as before #560, no
    /// record (the walk could not go on past the level).
    const ARM64_MAIN_SP: u64 = 0x0070_F000 - 48;
    const ARM64_MAIN_FP: u64 = ARM64_MAIN_SP + 16;
    const ARM64_CALLBACK_SP: u64 = ARM64_MAIN_SP - 0x80;

    fn arm64_called_back(mem: &mut Arm64Recorded, record: bool) -> ApiContext {
        let mut ctx = ApiContext::default();
        ctx.image_base = BASE as u32;
        mem.handler_fn = (BASE + 0x8000) as u32;
        mem.filter_fn = (BASE + 0x8100) as u32;
        write_arm64_pe_header(mem, BASE as u32, 0x10000, 0x5000, 16);
        // main_fn: sub sp, sp, #48; stp x29, x30, [sp, #16]; add x29, sp, #16.
        mem.write_u32(BASE as u32 + 0x5000, 0x1000).unwrap();
        mem.write_u32(BASE as u32 + 0x5004, 0x6000).unwrap();
        mem.write_u32(BASE as u32 + 0x6000, 32 | (1 << 20) | (1 << 21) | (2 << 27)).unwrap();
        mem.write_bytes(BASE as u32 + 0x6004, &[0xE2, 0x02, 0x42, 0x03, 0xE4, 0xE3, 0xE3, 0xE3]).unwrap();
        mem.write_u32(BASE as u32 + 0x600C, 0x8000).unwrap();
        mem.write_u32(BASE as u32 + 0x6010, 1).unwrap();
        mem.write_u32(BASE as u32 + 0x6014, 0x1018).unwrap();
        mem.write_u32(BASE as u32 + 0x6018, 0x1030).unwrap();
        mem.write_u32(BASE as u32 + 0x601C, 0x8100).unwrap();
        mem.write_u32(BASE as u32 + 0x6020, 0x1060).unwrap();
        // cb_fn (RVA 0x3000, 16 instructions): stp x29, x30, [sp, #-16]!;
        // mov x29, sp; ... bl RaiseException at 0x3010.
        mem.write_u32(BASE as u32 + 0x5008, 0x3000).unwrap();
        mem.write_u32(BASE as u32 + 0x500C, 0x6200).unwrap();
        mem.write_u32(BASE as u32 + 0x6200, 16 | (1 << 21) | (1 << 27)).unwrap();
        mem.write_bytes(BASE as u32 + 0x6204, &[0xE1, 0x81, 0xE4, 0xE3]).unwrap();
        // main_fn's frame: its caller's FP and LR, the local.
        mem.write_u64(ARM64_MAIN_SP as u32 + 16, 0x0070_F900).unwrap();
        mem.write_u64(ARM64_MAIN_SP as u32 + 24, BASE + 0x0900).unwrap();
        mem.write_u32((ARM64_MAIN_FP - 4) as u32, 17).unwrap();
        mem.levels = vec![ARM64_MAIN_SP as u32];
        if record {
            let mut caller = FullRegisters::default();
            caller.arm64_x[29] = ARM64_MAIN_FP;
            caller.arm64_x[30] = BASE + 0x1020;
            let at = crate::kernel::levels::arm64_level_record(ARM64_MAIN_SP);
            mem.write_bytes(at as u32, &crate::kernel::levels::arm64_level_record_bytes(&caller)).unwrap();
        }
        ctx
    }

    fn arm64_filter_saw(mem: &Arm64Recorded) -> Vec<u64> {
        mem.calls.iter().filter(|(f, _)| *f == mem.filter_fn).map(|(_, args)| args[1]).collect()
    }

    #[test]
    fn an_arm64_exception_raised_inside_a_callback_reaches_and_unwinds_to_the_frame_above_it() {
        // cb_fn, called back with main_fn's FP, saved it in its frame
        // record and raises: the walk unwinds cb_fn to the sentinel, goes
        // on at main_fn's return address from the level's record (it used
        // to end there, #560), and main_fn's unwind (sp = fp - 16) finds
        // its frame from the FP cb_fn gave back. Its filter takes it, the
        // unwind ends at its __except.
        for record in [false, true] {
            let mut mem = Arm64Recorded::default();
            let ctx = arm64_called_back(&mut mem, record);
            let entry = ARM64_CALLBACK_SP - 16;
            mem.write_u64(entry as u32, ARM64_MAIN_FP).unwrap();
            mem.write_u64(entry as u32 + 8, SENTINEL_BASE as u64).unwrap();
            mem.regs.arm64_sp = entry;
            mem.regs.arm64_x[29] = entry;
            mem.regs.arm64_x[30] = BASE + 0x3014;
            mem.regs.arm64_x[19] = 0x1919;
            SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
            let outcome = call(&ctx, &mut mem, "RaiseException", &[0xE000_0001, 0, 0, 0]).unwrap();
            SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
            if !record {
                assert!(arm64_filter_saw(&mem).is_empty(), "no frame above the level without its record");
                assert_eq!(outcome.exit_code, Some(0xE000_0001));
                continue;
            }
            assert_eq!(outcome.exit_code, None);
            assert_eq!(arm64_filter_saw(&mem), [ARM64_MAIN_FP], "main_fn's filter, with its FP");
            let resumed = mem.resumed.expect("on at the __except");
            assert_eq!(
                (resumed.arm64_pc, resumed.arm64_sp, resumed.arm64_x[29], resumed.arm64_x[0], resumed.arm64_x[19]),
                (BASE + 0x1060, ARM64_MAIN_SP, ARM64_MAIN_FP, 0xE000_0001, 0x1919)
            );
        }
    }

    #[test]
    fn an_arm64_fault_at_0_inside_a_callback_reaches_and_unwinds_to_the_frame_above_it() {
        // The system called the program through a function pointer of 0
        // (NULLCB.EXE on ARM64): the fault's context at 0, LR the
        // sentinel, the callback's stack and main_fn's FP. A leaf, then
        // the level, then main_fn's __except.
        const CONTEXT: u32 = 0x5000;
        let mut mem = Arm64Recorded::default();
        let ctx = arm64_called_back(&mut mem, true);
        let mut regs = FullRegisters::default();
        regs.arm64_sp = ARM64_CALLBACK_SP;
        regs.arm64_x[29] = ARM64_MAIN_FP;
        regs.arm64_x[30] = SENTINEL_BASE as u64;
        regs.arm64_x[19] = 0x1919;
        crate::kernel::context_arm64::write(&mut mem, CONTEXT, &regs);
        mem.write_u32(RECORD, 0xC000_0005).unwrap();
        // The program's dispatcher calls in below the fault's stack.
        mem.regs.arm64_sp = ARM64_CALLBACK_SP - 0x800;
        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
        let outcome = call(&ctx, &mut mem, "OTW_DispatchException64", &[RECORD as u64, CONTEXT as u64]).unwrap();
        SHARED_TEST_CTX.with(|c| *c.borrow_mut() = None);
        assert_eq!(outcome.exit_code, None);
        assert_eq!(arm64_filter_saw(&mem), [ARM64_MAIN_FP]);
        let resumed = mem.resumed.expect("on at the __except");
        assert_eq!(
            (resumed.arm64_pc, resumed.arm64_sp, resumed.arm64_x[29], resumed.arm64_x[0], resumed.arm64_x[19]),
            (BASE + 0x1060, ARM64_MAIN_SP, ARM64_MAIN_FP, 0xC000_0005, 0x1919)
        );
    }
}
