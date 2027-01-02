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
        context64, context_arm64, context_ex, eh,
        layout::SENTINEL_BASE,
        memory::FullRegisters,
        unwind_arm64,
    },
    win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt},
};

mod c_handler;
pub mod cxx_frame;
mod dispatch;
mod guard;
mod registers;
mod rtl_unwind;
mod unwind;
#[cfg(test)]
mod arm64_raise_tests;
#[cfg(test)]
mod arm64_tests;
/// An ARM64 program's longjmp through `__finally` blocks (#2733).
#[cfg(test)]
mod c_handler_tests;
#[cfg(test)]
mod collided_tests;
// The target frame's handler and the context it resumes with (#2196).
#[cfg(test)]
mod target_context_tests;
#[cfg(test)]
mod continue_tests;
#[cfg(test)]
mod debug_context_tests;
#[cfg(test)]
mod dispatch_high_tests;
#[cfg(test)]
mod exit_unwind_tests;
#[cfg(test)]
mod function_tables_tests;
#[cfg(test)]
mod guest_run_tests;
#[cfg(test)]
mod high_base_tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod kernel_stack_tests;
#[cfg(test)]
mod noncontinuable_tests;
#[cfg(test)]
mod ntcontinue_step_tests;
#[cfg(any(test, feature = "testing"))]
pub mod test_support;
/// An exception in a timer's procedure, DispatchMessage taking it (#2625).
#[cfg(test)]
mod timerproc_tests;
#[cfg(test)]
mod trap_tests;
#[cfg(test)]
mod unhandled_tests;

pub use self::{c_handler::CScope, dispatch::*, guard::call_guarded, unwind::*};
pub use self::cxx_frame::{arg_count as cxx_arg_count, call as cxx_call};
pub use self::rtl_unwind::long_jump;
use self::{c_handler::*, rtl_unwind::*};

pub const UNW_FLAG_EHANDLER: u32 = 1;
const UNW_FLAG_UHANDLER: u32 = 2;
const UNW_FLAG_CHAININFO: u32 = 4;

pub const EH_NONCONTINUABLE: u32 = 0x1;
const EH_UNWINDING: u32 = 0x2;
const EH_EXIT_UNWIND: u32 = 0x4;
/// EXCEPTION_NESTED_CALL: the frames of an exception raised inside a
/// handler's call see it.
const EH_NESTED_CALL: u32 = 0x10;
const EH_TARGET_UNWIND: u32 = 0x20;
const EH_COLLIDED_UNWIND: u32 = 0x40;
/// EXCEPTION_SOFTWARE_ORIGINATE: a 64-bit process's RaiseException and
/// RtlRaiseException set it in the record, on x64 (`wait1382.c` round 3,
/// #1431) and on ARM64 (`raise1703.c`, #1703).
pub const EH_SOFTWARE_ORIGINATE: u32 = 0x80;

/// DISPATCHER_CONTEXT.ScopeIndex, on x64 and ARM64 alike.
const DC_SCOPE_INDEX: u32 = 0x48;

const STATUS_UNWIND: u32 = 0xC000_0027;
pub const STATUS_LONGJUMP: u32 = 0x8000_0026;
const STATUS_UNWIND_CONSOLIDATE: u32 = 0x8000_0029;
const STATUS_NONCONTINUABLE_EXCEPTION: u32 = 0xC000_0025;
const STATUS_INVALID_DISPOSITION: u32 = 0xC000_0026;
const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
const STATUS_BAD_FUNCTION_TABLE: u32 = 0xC000_00FF;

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
    pub boundaries: Vec<(u64, (Box<FullRegisters>, bool))>,
    /// The unwinds whose language handler is running, by the stack
    /// pointer at its call: where an exception raised in a termination
    /// handler collides with the unwind (#437).
    pub collided: Vec<(u64, Collided)>,
    /// `OTW_HandlerReturn64`'s thunk, once a handler has run in guest code.
    handler_return: Option<u32>,
    /// The dispatches whose handler runs in guest code (`run_in_guest`),
    /// of every thread, oldest first.
    in_guest: Vec<InGuest>,
    /// Exceptions a call of the system's raised to the vectored handlers
    /// alone (`raise_to_vectored`), whose handlers ran in guest code and
    /// are done: the call, made again, goes on from there (`raised_before`).
    raised: Vec<Raised>,
    /// C++ exceptions of programs on the system's MSVCRT: the catch
    /// blocks running, the unwinds to a catch (#2030).
    pub cxx: cxx_frame::Cxx,
    /// The callbacks of the system's that take every exception
    /// ([`call_guarded`], #2625): the thread and the callback's level.
    guards: Vec<(u32, u64)>,
    /// The process, 32-bit or 64-bit, turned
    /// UOI_TIMERPROC_EXCEPTION_SUPPRESSION off (`user::timerproc`).
    pub timerproc_exceptions_pass: bool,
}

impl State {
    /// The module at `base` was unloaded: another there has a function
    /// table of its own.
    pub fn forget_module(&mut self, base: u32) {
        self.tables.remove(&base);
    }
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
pub struct Collided {
    /// The frame being unwound: the context record the unwind handed its
    /// handler (read when the walk collides: the handler may have changed
    /// it, as CoreCLR does when it fixes the nonvolatile registers before
    /// it calls a catch), whether unwound to a call, and the callback
    /// levels the unwind's walk had left there.
    context: u64,
    unwound: bool,
    levels: Vec<u64>,
    /// The unwind's dispatcher context: its ScopeIndex is read when the
    /// walk collides (the language handler moves it on before each
    /// termination handler it calls).
    dc: u64,
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_EH").is_some()
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "OTW_DispatchException64" | "RtlRestoreContext" | "NtContinue" | "ZwContinue" => 2,
        HANDLER_RETURN => 0,
        "RtlCaptureContext" | "RtlRaiseException" | "SetUnhandledExceptionFilter" | "UnhandledExceptionFilter" | cxx_frame::CATCH_BLOCK => 1,
        "RtlLookupFunctionEntry" => 3,
        "RtlVirtualUnwind" => 8,
        "RtlUnwindEx" => 6,
        "RtlUnwind" | "RaiseException" | "__C_specific_handler" => 4,
        _ => return None,
    })
}

fn rd_bytes(memory: &mut dyn GuestMemory, va: u64, len: usize) -> Option<Vec<u8>> {
    // (A program mapped high and low, #129, where only its low view, at
    // the low half, can be read.)
    memory.read_bytes_at(va, len).or_else(|| memory.read_bytes(va as u32, len)) // guard: values (an image's low view)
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

#[cfg(any(test, feature = "testing"))]
pub fn ctx_read(memory: &mut dyn GuestMemory, va: u32) -> FullRegisters {
    *ctx_read_at(memory, u64::from(va))
}

/// A program's CONTEXT at its whole address: a 64-bit program's may be on
/// a stack or heap above 4 GiB (#1963).
#[inline(never)]
fn ctx_read_at(memory: &mut dyn GuestMemory, va: u64) -> Box<FullRegisters> {
    let arm64 = memory.is_arm64();
    let size = ctx_size(arm64) as usize;
    let bytes = rd_bytes(memory, va, size).unwrap_or_else(|| vec![0; size]);
    Box::new(if arm64 { context_arm64::decode(&bytes) } else { context64::decode(&bytes) })
}

/// [`ctx_read_at`] for resuming a thread from a CONTEXT: if an x64
/// handler cleared `CONTEXT_FLOATING_POINT` (`0x08`) in `ContextFlags`,
/// the thread keeps its own `MxCsr`, `XMM` and x87 registers.
#[inline(never)]
fn ctx_restore_at(memory: &mut dyn GuestMemory, va: u64) -> Box<FullRegisters> {
    let mut regs = ctx_read_at(memory, va);
    if !memory.is_arm64() {
        let flags = rd32(memory, va + 0x30);
        if flags != 0 && flags & 0x08 == 0 {
            if let Some(current) = memory.full_registers() {
                regs.mxcsr = current.mxcsr;
                regs.xmm = current.xmm;
                regs.x87 = current.x87;
            }
        }
    }
    regs
}

/// `NtContinue` / `ZwContinue` in a 64-bit process (`trap2301.c`,
/// `cont2348.c`, `rtl1445.c` round 3, #2619): the thread goes on from
/// the parts of `va` its `ContextFlags` name, with its debug registers
/// when `CONTEXT_DEBUG_REGISTERS` is among them.
#[inline(never)]
fn nt_continue(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, count: usize) -> ApiOutcome {
    if va == 0 {
        return ApiOutcome::wide(u64::from(STATUS_ACCESS_VIOLATION), count);
    }
    let arm64 = memory.is_arm64();
    let at = image_view(ctx, memory, va);
    let Some(bytes) = memory.read_bytes_at(at, ctx_size(arm64) as usize) else {
        return ApiOutcome::wide(u64::from(STATUS_ACCESS_VIOLATION), count);
    };
    let flags_at = if arm64 { 0 } else { 0x30 };
    let flags = u32::from_le_bytes(bytes[flags_at..flags_at + 4].try_into().unwrap_or([0; 4]));
    let decoded = Box::new(if arm64 { context_arm64::decode(&bytes) } else { context64::decode(&bytes) });
    let mut regs = if flags & 0x01 != 0 {
        registers::current(memory)
    } else {
        let mut regs = caller(memory);
        set_reg_ret(arm64, &mut regs, 0);
        regs
    };
    if arm64 {
        if flags & 0x01 != 0 {
            regs.cpsr = decoded.cpsr;
            regs.arm64_x[29] = decoded.arm64_x[29];
            regs.arm64_x[30] = decoded.arm64_x[30];
            regs.arm64_sp = decoded.arm64_sp;
            regs.arm64_pc = decoded.arm64_pc;
        }
        if flags & 0x02 != 0 {
            regs.arm64_x[..29].copy_from_slice(&decoded.arm64_x[..29]);
        }
        if flags & 0x04 != 0 {
            regs.v = decoded.v;
            regs.fpcr = decoded.fpcr;
            regs.fpsr = decoded.fpsr;
        }
    } else {
        if flags & 0x01 != 0 {
            regs.rip = decoded.rip;
            regs.gpr[4] = decoded.gpr[4];
            regs.eflags = u64::from((decoded.eflags as u32 & crate::kernel::memory::USER_EFLAGS_64) | 0x202);
        }
        if flags & 0x02 != 0 {
            regs.gpr[..4].copy_from_slice(&decoded.gpr[..4]);
            regs.gpr[5..].copy_from_slice(&decoded.gpr[5..]);
        }
        if flags & 0x08 != 0 {
            regs.mxcsr = decoded.mxcsr;
            regs.xmm = decoded.xmm;
            regs.x87 = decoded.x87;
        }
    }
    if trace() {
        eprintln!("[eh64] NtContinue at {:#x} sp {:#x}", reg_pc(arm64, &regs), reg_sp(arm64, &regs));
    }
    forget_left(ctx, memory.current_thread(), reg_sp(arm64, &regs));
    if !arm64 {
        crate::kernel::debugregs::from_context(memory, at, true);
    }
    registers::resume_at(memory, regs);
    ApiOutcome::wide(0, count)
}

#[cfg(any(test, feature = "testing"))]
pub fn ctx_write(memory: &mut dyn GuestMemory, va: u32, regs: &FullRegisters, unwound_to_call: bool) {
    ctx_write_at(memory, u64::from(va), regs, unwound_to_call);
}

fn ctx_write_at(memory: &mut dyn GuestMemory, va: u64, regs: &FullRegisters, unwound_to_call: bool) {
    if memory.is_arm64() {
        let _ = memory.write_bytes_at(va, &context_arm64::encode(regs));
        if unwound_to_call {
            let flags = rd32(memory, va);
            let _ = memory.write_u32_at(va, flags | unwind_arm64::CONTEXT_UNWOUND_TO_CALL);
        }
    } else {
        let _ = memory.write_bytes_at(va, &context64::encode(regs));
    }
}

/// [`ctx_write_at`] for an exception's own CONTEXT, which on x64 has
/// CONTEXT_XSTATE and so a CONTEXT_EX after it (#2618): `va` has room for
/// [`exception_ctx_size`] bytes. (An unwind's contexts are
/// RtlCaptureContext's: CONTEXT_FULL alone, as before.)
#[inline(never)]
fn ctx_write_exception_at(memory: &mut dyn GuestMemory, va: u64, regs: &FullRegisters, unwound_to_call: bool) {
    if memory.is_arm64() {
        return ctx_write_at(memory, va, regs, unwound_to_call);
    }
    let mut bytes = context64::encode_exception(regs);
    bytes.extend_from_slice(&context_ex::after(va, context64::CONTEXT_SIZE));
    let _ = memory.write_bytes_at(va, &bytes);
}

fn exception_ctx_size(arm64: bool) -> u32 {
    if arm64 { ctx_size(arm64) } else { context64::CONTEXT_SIZE + context_ex::ROOM }
}

/// RtlVirtualUnwind's x64 answer into the caller's context: the
/// registers an unwind restores (the integer ones and RIP, the XMM ones
/// in FltSave), nothing else. Windows writes no more (unwind1874.c, run
/// 51534452806: of a buffer it was given, only RBX, RSP and RIP changed,
/// and ContextFlags); a whole CONTEXT written over Free Pascal's shorter
/// one overwrote its function's return address, and Double Commander
/// jumped to 0 when it raised its first exception. Registers the unwind
/// left alone are written back as they were read.
fn write_unwound(memory: &mut dyn GuestMemory, va: u64, regs: &FullRegisters) {
    let bytes = crate::kernel::context64::encode(regs);
    let _ = memory.write_bytes_at(va + 0x78, &bytes[0x78..0x100]);
    let _ = memory.write_bytes_at(va + 0x1A0, &bytes[0x1A0..0x2A0]);
}

/// RtlCaptureContext's x64 context: ContextFlags to EFlags, the integer
/// registers, RIP, FltSave's header and x87 area and the XMM registers,
/// as Windows writes them (unwind1874.c round 2, run 51565746780: bytes
/// 0x30-0x48, 0x78-0x1A0 and 0x200-0x2A0, nothing past them; XMM0 to
/// XMM5 still held the probe's fill from its memcpy, so their bytes
/// could not show). Free
/// Pascal's TContext leaves out FltSave's 96 reserved bytes, so a whole
/// CONTEXT written into its fpc_RaiseException's overwrote that
/// function's return address and every exception Double Commander
/// raised went unhandled.
fn write_captured(memory: &mut dyn GuestMemory, va: u64, regs: &FullRegisters) {
    let bytes = crate::kernel::context64::encode(regs);
    for (from, to) in [(0x30, 0x48), (0x78, 0x2A0)] {
        let _ = memory.write_bytes_at(va + from as u64, &bytes[from..to]);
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

/// A block of the process's heap (below 4 GiB), as a whole address.
fn alloc(ctx: &ApiContext, size: u32) -> u64 {
    u64::from(ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0))
}

/// A block [`alloc`] gave back (none for one on a stack above 4 GiB).
fn release(ctx: &ApiContext, va: u64) {
    if let Ok(va) = u32::try_from(va) {
        ctx.shared.borrow_mut().heap.free(va);
    }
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
    crate::win32::vmem::images::image_at(ctx, memory, pc).map_or(pc, |at| u64::from(at.low))
}

fn module_of(ctx: &ApiContext, memory: &mut dyn GuestMemory, pc: u64) -> Option<(u32, u32)> {
    let pc = image_view(ctx, memory, pc);
    let mut bases = vec![ctx.image_base];
    bases.extend(ctx.modules.borrow().iter().map(|m| m.image_base));
    // win32u's stubs have their function table (a waiting thread's
    // stack walk, #1602).
    bases.push(crate::kernel::memory::WIN32U_HANDLE64);
    // So has an ARM64 process's KERNELBASE, for RaiseException (#1703).
    if memory.is_arm64() {
        bases.push(crate::kernel::memory::KERNELBASE_HANDLE64);
    }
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
/// For a pc in the high view of a program mapped twice, both are in that
/// view, where the program runs (#1470): its handlers are called there,
/// and DISPATCHER_CONTEXT's ImageBase is its HMODULE.
pub fn lookup(ctx: &ApiContext, memory: &mut dyn GuestMemory, pc: u64) -> Option<(u64, u64)> {
    let view = image_view(ctx, memory, pc);
    let shift = pc - view;
    lookup_low(ctx, memory, view).map(|(base, entry)| if shift == 0 { (base, entry) } else { (base + shift, entry + shift) })
}

fn lookup_low(ctx: &ApiContext, memory: &mut dyn GuestMemory, pc: u64) -> Option<(u64, u64)> {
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
    let tables = ctx.shared.borrow().nt.function_tables.covering(pc);
    for super::function_tables::FunctionTable { base, table, count, .. } in tables {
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

/// An exception a system function raises in the thread that called it
/// (as RtlRaiseStatus does inside it): the context is the caller's just
/// after the call, returning `result` should a handler continue it. A
/// 64-bit process's (x64 or ARM64); the thread pool's
/// STATUS_THREADPOOL_HANDLE_EXCEPTION (#1382).
pub fn raise_from_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, flags: u32, params: &[u64], result: u64, count: usize) -> ApiOutcome {
    let arm64 = memory.is_arm64();
    let mut regs = caller(memory);
    if arm64 {
        regs.arm64_x[0] = result;
    } else {
        regs.gpr[0] = result;
    }
    raise_with(ctx, memory, code, flags, params, &regs, count)
}

/// An exception raised with `regs` as its context (the thread goes on
/// there should a handler continue it).
pub fn raise_with(ctx: &ApiContext, memory: &mut dyn GuestMemory, code: u32, flags: u32, params: &[u64], regs: &FullRegisters, count: usize) -> ApiOutcome {
    let pc = reg_pc(memory.is_arm64(), regs);
    let record = context64::record(code, flags, pc, params);
    let (record, context) = place(ctx, memory, &record, regs, true);
    if trace() {
        eprintln!("[eh64] raise {code:#010x} flags {flags:#x} at {pc:#x} {params:x?}");
    }
    dispatch_and_finish(ctx, memory, record, context, count)
}

/// RtlVirtualUnwind(type, base, pc, entry, context, &data, &frame,
/// pointers), each pointer whole (#1963): the handler. (Not inlined: what
/// it saves would be in `call`'s frame, which a handler's call stays
/// under, #2748.)
#[inline(never)]
fn rtl_virtual_unwind(memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let arm64 = memory.is_arm64();
    let mut regs = ctx_read_at(memory, arg(4));
    set_reg_pc(arm64, &mut regs, arg(2));
    let mut saved = Saved::default();
    let (handler, data, frame) = virtual_unwind_saved(memory, arg(0) as u32, arg(1), arg(3), &mut regs, &mut saved);
    if arm64 {
        ctx_write_at(memory, arg(4), &regs, true);
    } else {
        write_unwound(memory, arg(4), &regs);
    }
    // Where the frame kept the registers it restored: CoreCLR reads them
    // back from there to resume after a catch.
    if arg(7) != 0 {
        saved.write_pointers(memory, arg(7), arm64);
        if trace() {
            let caller = reg_pc(arm64, &caller(memory));
            eprintln!("[eh64] RtlVirtualUnwind at {:#x} from {caller:#x}: saved {:x?}", arg(2), saved.gpr);
        }
    }
    if arg(5) != 0 {
        let _ = memory.write_u64_at(arg(5), data);
    }
    if arg(6) != 0 {
        let _ = memory.write_u64_at(arg(6), frame);
    }
    handler
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    match name {
        // (The record and the context whole: on a stack above 4 GiB, #2006.)
        "OTW_DispatchException64" => {
            // A CPU's exception: an x64 thread's debug registers in its
            // context (RaiseException's has none, #2348).
            if !memory.is_arm64() {
                let code = rd32(memory, arg(0));
                crate::kernel::debugregs::into_context(memory, arg(1), true, code);
            }
            Some(dispatch_and_finish(ctx, memory, arg(0), arg(1), count))
        }
        HANDLER_RETURN => Some(handler_returned(ctx, memory, count)),
        // The whole address: a filter above 4 GiB is called there (#271).
        "SetUnhandledExceptionFilter" => ok(std::mem::replace(&mut ctx.shared.borrow_mut().unhandled_filter, arg(0))),
        // The C runtime's frame asks it with the whole pointers (#310).
        "UnhandledExceptionFilter" => ok(super::xp::unhandled_exception_filter(ctx, memory, arg(0)) as u32 as u64),
        "RaiseException" => {
            // (code, flags, count, arguments): ULONG_PTR arguments.
            let arm64 = memory.is_arm64();
            let from = reg_pc(arm64, &caller(memory));
            // The record's address and the context are KERNELBASE's
            // (`raised_in_kernelbase`, #1591, #1703).
            let regs = raised_in_kernelbase(memory);
            let pc = reg_pc(arm64, &regs);
            // The arguments whole: on a stack or heap above 4 GiB (#1963).
            let params: Vec<u64> = (0..arg(2).min(15)).map(|i| rd64(memory, arg(3) + i * 8)).collect();
            // Of the flags only EXCEPTION_NONCONTINUABLE is kept (0xFFFFFFFF
            // gives 0x81); EXCEPTION_SOFTWARE_ORIGINATE is added (#1431).
            let flags = (arg(1) as u32 & EH_NONCONTINUABLE) | EH_SOFTWARE_ORIGINATE;
            let record = context64::record(arg(0) as u32, flags, pc, &params);
            let (record, context) = place(ctx, memory, &record, &regs, true);
            if trace() {
                let module = module_of(ctx, memory, from).map(|(base, _)| module_name(ctx, base)).unwrap_or_default();
                eprintln!("[eh64] RaiseException {:#010x} from {from:#x} ({module}) {params:x?}", arg(0));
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
            let mut bytes = rd_bytes(memory, arg(0), context64::RECORD_SIZE as usize).unwrap_or_default();
            // The record as given (its chained record too),
            // EXCEPTION_SOFTWARE_ORIGINATE added (#1431), its
            // ExceptionAddress the context's Rip or Pc, the caller's
            // return address, whatever it held (0 or 0x5678: `rtl1445.c`
            // round 6, #1591; `raise1703.c` on ARM64, #1703).
            let arm64 = memory.is_arm64();
            if bytes.len() >= 0x18 {
                bytes[4] |= EH_SOFTWARE_ORIGINATE as u8;
                bytes[0x10..0x18].copy_from_slice(&reg_pc(arm64, &regs).to_le_bytes());
                // The caller finds both in its own record when the call
                // returns (measured on x64 too, not done there: #2735).
                if arm64 {
                    let _ = memory.write_bytes_at(arg(0) + 4, &bytes[4..8]);
                    let _ = memory.write_bytes_at(arg(0) + 0x10, &bytes[0x10..0x18]);
                }
            }
            let (record, context) = place(ctx, memory, &bytes, &regs, true);
            Some(dispatch_and_finish(ctx, memory, record, context, count))
        }
        "RtlCaptureContext" => {
            let regs = caller(memory);
            // The CONTEXT whole: on a stack or heap above 4 GiB (#1963).
            if memory.is_arm64() {
                ctx_write_at(memory, arg(0), &regs, true);
            } else {
                write_captured(memory, arg(0), &regs);
            }
            ok(0)
        }
        "RtlLookupFunctionEntry" => match lookup(ctx, memory, arg(0)) {
            Some((base, entry)) => {
                if arg(1) != 0 {
                    let _ = memory.write_u64_at(arg(1), base);
                }
                ok(entry)
            }
            None => {
                if arg(1) != 0 {
                    let _ = memory.write_u64_at(arg(1), 0);
                }
                ok(0)
            }
        },
        "RtlVirtualUnwind" => ok(rtl_virtual_unwind(memory, a)),
        "RtlUnwindEx" | "RtlUnwind" => {
            if let Some(outcome) = long_jump_to_no_frame(ctx, memory, arg(0), arg(1), arg(2), count) {
                return Some(outcome);
            }
            // (The record whole, #2006.)
            unwind(ctx, memory, arg(0), arg(1), arg(2), arg(3));
            ok(0)
        }
        "__C_specific_handler" => ok(c_specific_handler(ctx, memory, arg(0), arg(1), arg(2), arg(3))),
        // A C++ catch block, run by an unwind's consolidation (#2030).
        cxx_frame::CATCH_BLOCK => ok(cxx_frame::call_catch_block(ctx, memory, arg(0))),
        "RtlRestoreContext" => {
            let arm64 = memory.is_arm64();
            let regs = ctx_restore_at(memory, arg(0));
            let unwound = arm64 && (rd32(memory, arg(0)) & unwind_arm64::CONTEXT_UNWOUND_TO_CALL != 0);
            if arg(1) != 0 {
                restore(ctx, memory, regs, unwound, arg(1));
            } else {
                forget_left(ctx, memory.current_thread(), reg_sp(arm64, &regs));
                // (The context's debug registers, `cont2348.c`, #1721.)
                if !arm64 {
                    crate::kernel::debugregs::from_context(memory, arg(0), true);
                }
                registers::resume_at(memory, regs);
            }
            ok(0)
        }
        "NtContinue" | "ZwContinue" => Some(nt_continue(ctx, memory, arg(0), count)),
        _ => None,
    }
}
