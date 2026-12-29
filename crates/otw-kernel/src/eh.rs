//! Structured exception handling: the kernel side.
//!
//! An exception — a CPU fault or a software `RaiseException` — is delivered
//! the way Windows NT does it: an `EXCEPTION_RECORD` and a `CONTEXT` are
//! written onto the thread's stack and the thread continues in the
//! user-mode [`dispatcher`] (NTDLL's `KiUserExceptionDispatcher`), which
//! walks the `FS:[0]` registration chain and calls each frame handler.
//! A handler takes over by unwinding ([`global_unwind`]) and asking the CPU
//! to resume elsewhere, or returns `ExceptionContinueExecution` to resume
//! the faulting context. The frame handlers themselves belong to the
//! language runtimes (see `win32::cxx` for MSVC C++ and `__try`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::memory::{ApiOutcome, GuestMemory, Resume};

mod guard;
pub use guard::call_guarded;
use guard::GUARD_FRAME_HANDLER;

pub const EH_NONCONTINUABLE: u32 = 0x1;
pub const EH_UNWINDING: u32 = 0x2;
pub const EH_EXIT_UNWIND: u32 = 0x4;
/// Set while a nested exception (raised inside a handler) is dispatched
/// through the frames the outer dispatch is still working on.
pub const EH_NESTED_CALL: u32 = 0x10;
pub const STATUS_NONCONTINUABLE_EXCEPTION: u32 = 0xC000_0025;
/// A frame handler's answer the dispatch or the unwind does not take.
pub const STATUS_INVALID_DISPOSITION: u32 = 0xC000_0026;
/// The record RtlUnwind makes when it is given none.
pub const STATUS_UNWIND: u32 = 0xC000_0027;
/// RtlUnwind to a frame below the head of the chain.
pub const STATUS_INVALID_UNWIND_TARGET: u32 = 0xC000_0029;
/// RtlUnwind meeting a record or a handler the dispatch would not take.
pub const STATUS_BAD_STACK: u32 = 0xC000_0028;
/// Exception codes the CPU raises for hardware faults.
pub const STATUS_ACCESS_VIOLATION: u32 = 0xC000_0005;
pub const STATUS_INTEGER_DIVIDE_BY_ZERO: u32 = 0xC000_0094;

/// `__fastfail(code)`: `int 0x29` with the code in ECX/RCX on x86 and
/// x64, `brk #0xF003` with it in X0 on ARM64. Windows' kernel
/// (KiRaiseSecurityCheckFailure) ends the process at once: no SEH or
/// vectored handler runs, the exception is STATUS_STACK_BUFFER_OVERRUN
/// with the code as its first parameter, and that is the exit code.
pub const FAST_FAIL_VECTOR: u8 = 0x29;
pub const FAST_FAIL_BRK_ARM64: u32 = 0xF003;
pub const STATUS_STACK_BUFFER_OVERRUN: u32 = 0xC000_0409;

/// The name of a `__fastfail` code (winnt.h's FAST_FAIL_*).
pub fn fast_fail_name(code: u64) -> &'static str {
    // winnt.h's first ones (15 to 17 are not used); later codes show as
    // numbers.
    const NAMES: [&str; 24] = [
        "LEGACY_GS_VIOLATION",
        "VTGUARD_CHECK_FAILURE",
        "STACK_COOKIE_CHECK_FAILURE",
        "CORRUPT_LIST_ENTRY",
        "INCORRECT_STACK",
        "INVALID_ARG",
        "GS_COOKIE_INIT",
        "FATAL_APP_EXIT",
        "RANGE_CHECK_FAILURE",
        "UNSAFE_REGISTRY_ACCESS",
        "GUARD_ICALL_CHECK_FAILURE",
        "GUARD_WRITE_CHECK_FAILURE",
        "INVALID_FIBER_SWITCH",
        "INVALID_SET_OF_CONTEXT",
        "INVALID_REFERENCE_COUNT",
        "",
        "",
        "",
        "INVALID_JUMP_BUFFER",
        "MRDATA_MODIFIED",
        "CERTIFICATION_FAILURE",
        "INVALID_EXCEPTION_CHAIN",
        "CRYPTO_LIBRARY",
        "INVALID_CALL_IN_DLL_CALLOUT",
    ];
    match NAMES.get(code as usize) {
        Some(name) if !name.is_empty() => name,
        _ => "?",
    }
}

/// The log line for a `__fastfail(code)` at `at`.
pub fn fast_fail_message(code: u64, at: u64) -> String {
    let name = match fast_fail_name(code) {
        "?" => String::new(),
        name => format!(" FAST_FAIL_{name}"),
    };
    format!("the program failed fast: __fastfail({code}{name}) at {at:#x}, exit code {STATUS_STACK_BUFFER_OVERRUN:#x} (STATUS_STACK_BUFFER_OVERRUN)")
}

/// Frame handler results.
pub const CONTINUE_EXECUTION: u32 = 0;
pub const CONTINUE_SEARCH: u32 = 1;
/// ExceptionNestedException: what NTDLL's own frame answers for an
/// exception raised in a handler it is running.
pub const NESTED_EXCEPTION: u32 = 2;
/// ExceptionCollidedUnwind.
pub const COLLIDED_UNWIND: u32 = 3;

pub const RECORD_SIZE: u32 = 80;
pub const CONTEXT_SIZE: u32 = crate::context32::CONTEXT_SIZE;
/// An exception's CONTEXT with what follows it ([`crate::context_ex`]).
pub const CONTEXT_ROOM: u32 = CONTEXT_SIZE + crate::context_ex::ROOM;
// CONTEXT (i386) register offsets.
pub const CTX_EDI: u32 = 0x9C;
pub const CTX_ESI: u32 = 0xA0;
pub const CTX_EBX: u32 = 0xA4;
pub const CTX_EDX: u32 = 0xA8;
pub const CTX_ECX: u32 = 0xAC;
pub const CTX_EAX: u32 = 0xB0;
pub const CTX_EBP: u32 = 0xB4;
pub const CTX_EIP: u32 = 0xB8;
pub const CTX_EFLAGS: u32 = 0xC0;
pub const CTX_ESP: u32 = 0xC4;

pub fn rd(memory: &mut dyn GuestMemory, va: u32) -> u32 {
    memory.read_u32(va).unwrap_or(0)
}

pub fn rdi(memory: &mut dyn GuestMemory, va: u32) -> i32 {
    rd(memory, va) as i32
}

pub fn wr(memory: &mut dyn GuestMemory, va: u32, value: u32) {
    let _ = memory.write_u32(va, value);
}

pub fn trace() -> bool {
    std::env::var_os("OTW_TRACE_EH").is_some()
}

/// Whether an exception registration record lies on the running thread's
/// stack (bounds from its TIB).
fn on_stack(memory: &mut dyn GuestMemory, address: u32) -> bool {
    let tib = memory.current_tib();
    let (top, bottom) = (rd(memory, tib + 4), rd(memory, tib + 8));
    (bottom..top).contains(&address) && address & 3 == 0
}

/// EXCEPTION_STACK_INVALID: the dispatch met a registration record it
/// cannot take.
pub const EH_STACK_INVALID: u32 = 0x8;

/// Whether a 32-bit dispatch takes the registration record at `frame`, as
/// Windows' does (without SEHOP): on the thread's stack ([`on_stack`]),
/// aligned, its handler not an address on that stack. (A record in the
/// heap, one misaligned by 1 and one whose handler is on the stack are
/// not taken; `rtl1445.c` round 5, #1563.)
fn takes_record(memory: &mut dyn GuestMemory, frame: u32) -> bool {
    if !on_stack(memory, frame) {
        return false;
    }
    let handler = rd(memory, frame + 4) & !3;
    !on_stack(memory, handler)
}

/// Outcome of dispatching one exception.
/// The handler address of the registration record the dispatcher links in
/// around every handler it calls (NTDLL's `RtlpExecuteHandlerForException`
/// frame). The dispatcher recognises it and never calls it.
fn dispatcher_frame_handler(memory: &dyn GuestMemory) -> u32 {
    memory.exception_dispatcher().unwrap_or(DISPATCHER_FRAME_HANDLER)
}

/// [`dispatcher_frame_handler`] with no dispatcher entry point.
const DISPATCHER_FRAME_HANDLER: u32 = 0xFFFF_FFF0;

/// Call frame handler `handler` for `frame` the way Windows does: with a
/// registration record of the dispatcher's own linked in at the head of
/// the chain for the duration of the call, unlinked again if it returns.
///
/// Language runtimes depend on that record. MSVC's C++ handler saves the
/// head of the chain before `RtlUnwind`, links it back in afterwards and,
/// when it jumps to the code after the `catch`, unlinks it again
/// (`_UnwindNestedFrames`, `_JumpToContinuation`): without the record it
/// relinks a frame of the program onto itself and the chain loops.
fn call_handler(
    memory: &mut dyn GuestMemory,
    handler: u32,
    record: u32,
    frame: u32,
    context: u32,
) -> Option<u32> {
    let tib = memory.current_tib();
    let Some(esp) = memory.registers().map(|registers| registers.esp) else {
        return memory.call_guest(handler, &[record, frame, context, 0]);
    };
    // Below the stack pointer, above where the handler's own frame goes.
    let own = (esp - 0x10) & !3;
    let head = rd(memory, tib);
    wr(memory, own, head);
    let own_handler = dispatcher_frame_handler(memory);
    wr(memory, own + 4, own_handler);
    wr(memory, own + 8, frame);
    wr(memory, tib, own);
    let result = memory.call_guest(handler, &[record, frame, context, 0]);
    if !memory.resume_pending() && !memory.stopping() {
        let next = rd(memory, own);
        wr(memory, tib, next);
    }
    result
}

/// Outcome of dispatching one exception.
enum Dispatch {
    /// A handler took over; execution resumes elsewhere.
    Handled,
    /// A handler asked to continue at the faulting context.
    ContinueExecution,
    Unhandled,
    /// Nobody took it, and the thread's start frame never sees it as an
    /// exception (its filter, the top-level one, is not asked).
    Unfiltered,
    /// A handler answered what a dispatch does not take.
    Invalid,
    /// The record at this address of a callback of the system's that takes
    /// every exception (`guard`) was reached.
    Guarded(u32),
}
// ── Raising and dispatch ─────────────────────────────────────────────────

/// `RaiseException` from inside a system call: the thread continues in the
/// dispatcher with a record for `code` and a context that returns from the
/// call (popping `arg_count` stack arguments).
pub fn raise(
    memory: &mut dyn GuestMemory,
    code: u32,
    flags: u32,
    params: &[u32],
    arg_count: usize,
) -> ApiOutcome {
    let registers = memory.registers().unwrap_or_default();
    let at = RaisedAt {
        eip: rd(memory, registers.esp),
        esp: registers.esp + 4 + 4 * arg_count as u32,
        eax: registers.eax,
    };
    raise_at(memory, code, flags, params, at, arg_count)
}

/// Where an exception raised from inside a system call goes on if a
/// handler continues it: the instruction, the stack pointer and EAX there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RaisedAt {
    pub eip: u32,
    pub esp: u32,
    pub eax: u32,
}

/// [`raise`] with the context's instruction, stack pointer and EAX given:
/// a call that returns a value when its exception is continued (the
/// thread pool's STATUS_THREADPOOL_HANDLE_EXCEPTION, #1382), or a thread
/// whose exception has no call of the program's to return to.
pub fn raise_at(
    memory: &mut dyn GuestMemory,
    code: u32,
    flags: u32,
    params: &[u32],
    at: RaisedAt,
    arg_count: usize,
) -> ApiOutcome {
    if trace() {
        eprintln!("[eh] raise {code:#010x} flags={flags:#x} params={params:08x?} at {:#010x}", at.eip);
    }
    let record = record_of(code, flags, at.eip, params);
    let registers = memory.registers().unwrap_or_default();
    let context = exception_context(memory, &registers, at);
    deliver(memory, &record, &context, registers.esp, arg_count)
}

/// An EXCEPTION_RECORD: `code`, `flags`, no chained record, `address`,
/// up to 15 parameters.
fn record_of(code: u32, flags: u32, address: u32, params: &[u32]) -> Vec<u8> {
    let mut record = vec![0u8; RECORD_SIZE as usize];
    let mut put = |offset: usize, value: u32| record[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    put(0, code);
    put(4, flags);
    put(12, address);
    let count = params.len().min(15);
    put(16, count as u32);
    for (index, value) in params.iter().take(count).enumerate() {
        put(20 + index * 4, *value);
    }
    record
}

/// How far below its frame pointer RaiseException's stack pointer is at
/// its call into NTDLL, before it is aligned down to 8 (Windows' context
/// has it 88 or 92 below, `rtl1445.c` round 5).
const RAISE_EXCEPTION_LOCALS: u32 = 88;

/// KERNEL32's (KERNELBASE's) RaiseException in a 32-bit process, from
/// inside its system call (4 stack arguments): as on Windows (`rtl1445.c`
/// round 5, #1564) the record's ExceptionAddress and the context's Eip
/// are RaiseException's own, an address in KERNELBASE's image at
/// `kernelbase` ([`crate::memory::RAISE_RETURN32`]), and the context's
/// frame is RaiseException's: Ebp just under the return address, holding
/// the caller's EBP (`push ebp; mov ebp, esp`), Esp below its locals. A
/// handler that continues goes on at KERNELBASE's `leave; ret 0x10`, so
/// the call returns to its caller with the caller's EBP, its stack popped.
pub fn raise_from_kernelbase(memory: &mut dyn GuestMemory, code: u32, flags: u32, params: &[u32], kernelbase: u32) -> ApiOutcome {
    let registers = memory.registers().unwrap_or_default();
    let site = kernelbase.wrapping_add(crate::memory::RAISE_RETURN32);
    if trace() {
        eprintln!(
            "[eh] RaiseException {code:#010x} flags={flags:#x} params={params:08x?} from {:#010x}",
            rd(memory, registers.esp)
        );
    }
    let ebp = registers.esp.wrapping_sub(4);
    wr(memory, ebp, registers.ebp);
    let at = RaisedAt { eip: site, esp: ebp.wrapping_sub(RAISE_EXCEPTION_LOCALS) & !7, eax: registers.eax };
    let frame = crate::memory::Registers { ebp, ..registers };
    let record = record_of(code, flags, site, params);
    let context = exception_context(memory, &frame, at);
    deliver(memory, &record, &context, at.esp, 4)
}

/// The dword at `offset` of a CONTEXT's bytes.
fn context_word(context: &[u8], offset: u32) -> u32 {
    context.get(offset as usize..offset as usize + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap_or([0; 4])))
}

/// Set the dword at `offset` of a CONTEXT's bytes.
fn put_context_word(context: &mut [u8], offset: u32, value: u32) {
    if let Some(slot) = context.get_mut(offset as usize..offset as usize + 4) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
}

/// A 32-bit exception's CONTEXT (`CONTEXT_EXCEPTION`, with `FloatSave`,
/// `ExtendedRegisters` and the WOW64 selectors; `dispatcher_reporting`
/// adds `CONTEXT_DEBUG_REGISTERS` -> `0x1007F`, `trap2301.c`, #2618) of
/// the thread at a call into the system, going on at `at`.
#[inline(never)]
pub fn exception_context(memory: &mut dyn GuestMemory, registers: &crate::memory::Registers, at: RaisedAt) -> Vec<u8> {
    let mut full = memory.full_registers().unwrap_or_default();
    full.gpr[..8].copy_from_slice(
        &[at.eax, registers.ecx, registers.edx, registers.ebx, at.esp, registers.ebp, registers.esi, registers.edi]
            .map(u64::from),
    );
    full.rip = u64::from(at.eip);
    full.eflags = u64::from(thread_eflags(memory)) & !crate::debugregs::EFLAGS_RF;
    crate::context32::encode_exception(&full, crate::abi32::CODE_SELECTOR, crate::abi32::DATA_SELECTOR)
}

/// A CONTEXT (CONTEXT_FULL, its integer and control registers, as
/// RtlUnwind gives its handlers) of the
/// thread at a call into the system, as it goes on at `at`, with its
/// `eflags` ([`thread_eflags`]): a handler continuing it gives the thread
/// back the flags it had.
pub fn context_at(registers: &crate::memory::Registers, at: RaisedAt, eflags: u32) -> Vec<u8> {
    let mut context = vec![0u8; CONTEXT_SIZE as usize];
    let mut put = |offset: u32, value: u32| context[offset as usize..offset as usize + 4].copy_from_slice(&value.to_le_bytes());
    put(0, 0x0001_0007); // CONTEXT_FULL
    for (offset, value) in [
        (CTX_EFLAGS, eflags),
        (CTX_EDI, registers.edi),
        (CTX_ESI, registers.esi),
        (CTX_EBX, registers.ebx),
        (CTX_EDX, registers.edx),
        (CTX_ECX, registers.ecx),
        (CTX_EAX, at.eax),
        (CTX_EBP, registers.ebp),
        (CTX_EIP, at.eip),
        (CTX_ESP, at.esp),
    ] {
        put(offset, value);
    }
    context
}

/// The running thread's EFlags (0x202 when the runner cannot say).
pub fn thread_eflags(memory: &mut dyn GuestMemory) -> u32 {
    memory.full_registers().map_or(0x202, |full| full.eflags as u32)
}

/// What follows the CONTEXT `bytes` at `at`: a CONTEXT_EX and an XSAVE
/// area when its ContextFlags have CONTEXT_XSTATE, else nothing.
fn after_context(bytes: &[u8], at: u32) -> Vec<u8> {
    if context_word(bytes, 0) & crate::context_ex::CONTEXT_XSTATE == 0 {
        return Vec::new();
    }
    crate::context_ex::after(at.into(), CONTEXT_SIZE)
}

/// The thread goes on in the dispatcher with a copy of `record`
/// (RECORD_SIZE bytes) and of `context` (CONTEXT_SIZE bytes), written
/// under `below` (the stack pointer of the call, or the stack pointer of
/// the context NtRaiseException is given, as Windows' kernel does): the
/// dispatcher's return address (the context's instruction), &record,
/// &context, the record, the context. The process ends with the
/// record's code when it has no dispatcher.
pub fn deliver(memory: &mut dyn GuestMemory, record: &[u8], context: &[u8], below: u32, arg_count: usize) -> ApiOutcome {
    let code = u32::from_le_bytes(record[..4].try_into().unwrap_or([0; 4]));
    let Some(dispatcher) = memory.exception_dispatcher() else {
        eprintln!("[eh] exception {code:#010x} with no dispatcher; terminating");
        return ApiOutcome { wide: None, value: 0, arg_count, exit_code: Some(code) };
    };
    let registers = memory.registers().unwrap_or_default();
    // Below the caller's frame: return address, &record, &context, record, context.
    let base = below.wrapping_sub(0x40 + 12 + RECORD_SIZE + CONTEXT_ROOM) & !0xF;
    let (at_record, at_context) = (base + 12, base + 12 + RECORD_SIZE);
    let mut frame = vec![0u8; (12 + RECORD_SIZE + CONTEXT_SIZE) as usize];
    let eip = context.get(CTX_EIP as usize..CTX_EIP as usize + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap_or([0; 4])));
    for (offset, value) in [(0usize, eip), (4, at_record), (8, at_context)] {
        frame[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    let record_len = record.len().min(RECORD_SIZE as usize);
    frame[12..12 + record_len].copy_from_slice(&record[..record_len]);
    let context_len = context.len().min(CONTEXT_SIZE as usize);
    let from = 12 + RECORD_SIZE as usize;
    frame[from..from + context_len].copy_from_slice(&context[..context_len]);
    frame.extend_from_slice(&after_context(context, at_context));
    let _ = memory.write_bytes(base, &frame);
    memory.request_resume(Resume {
        eip: dispatcher,
        esp: base,
        ebp: registers.ebp,
        regs: None,
        eflags: None,
    });
    ApiOutcome::new(0, arg_count)
}

/// Every record of `record`'s chain (its ExceptionRecord, that one's, and
/// so on) can be read. Windows' 32-bit RtlRaiseException returns
/// STATUS_ACCESS_VIOLATION at once, no handler called, when one cannot
/// (WOW64 reads the chain before the kernel dispatches; `rtl1445.c`,
/// #1445).
pub fn chain_readable(memory: &mut dyn GuestMemory, record: u32) -> bool {
    let mut next = rd(memory, record + 8);
    for _ in 0..64 {
        if next == 0 {
            return true;
        }
        if memory.read_bytes(next, RECORD_SIZE as usize).is_none() {
            return false;
        }
        next = rd(memory, next + 8);
    }
    true
}

/// NtContinue in a 32-bit process: the thread goes on at the CONTEXT at
/// `context`: its instruction, stack and frame pointers and EFlags, and
/// its integer registers when its ContextFlags have CONTEXT_INTEGER (the
/// others as they are), as on Windows (`rtl1445.c`, #1445, #1562).
pub fn continue_at(memory: &mut dyn GuestMemory, context: u32) -> ApiOutcome {
    let mut resume = resume_from_context(memory, context);
    if rd(memory, context) & 0x2 == 0 {
        resume.regs = None;
    }
    if trace() {
        eprintln!("[eh] NtContinue at {:#010x}", resume.eip);
    }
    memory.request_resume(resume);
    ApiOutcome::new(0, 2)
}

/// Where the CONTEXT at `context` goes on: with CONTEXT_CONTROL in its
/// ContextFlags its EFlags too, the bits a program may set
/// ([`crate::memory::USER_EFLAGS_32`]; the trap flag among them: one
/// instruction, then EXCEPTION_SINGLE_STEP, #1562). The thread takes the
/// context's debug registers (`debugregs::from_context`, #2348).
#[inline(never)]
pub fn resume_from_context(memory: &mut dyn GuestMemory, context: u32) -> Resume {
    crate::debugregs::from_context(memory, context.into(), false);
    let flags = rd(memory, context);
    if flags & (0x08 | 0x20) != 0 {
        if let (Some(mut full), Some(bytes)) = (memory.full_registers(), memory.read_bytes(context, CONTEXT_SIZE as usize)) {
            crate::context32::apply_fp_to_full(&mut full, &bytes, flags);
            memory.set_full_registers(&full);
        }
    }
    let control = flags & CONTEXT_CONTROL != 0;
    Resume {
        eip: rd(memory, context + CTX_EIP),
        esp: rd(memory, context + CTX_ESP),
        ebp: rd(memory, context + CTX_EBP),
        regs: Some([
            rd(memory, context + CTX_EAX),
            rd(memory, context + CTX_EBX),
            rd(memory, context + CTX_ECX),
            rd(memory, context + CTX_EDX),
            rd(memory, context + CTX_ESI),
            rd(memory, context + CTX_EDI),
        ]),
        eflags: control.then(|| rd(memory, context + CTX_EFLAGS)),
    }
}

/// CONTEXT_CONTROL's bit of ContextFlags (with CONTEXT_i386's or not).
pub const CONTEXT_CONTROL: u32 = 0x1;

/// What a process's exception dispatch calls besides its frame handlers:
/// NTDLL's lists (AddVectoredExceptionHandler's and
/// AddVectoredContinueHandler's, each first to call first) and the
/// top-level filter (SetUnhandledExceptionFilter, 0 for none). The
/// subsystem keeps them (`SystemCalls::exception_handlers`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vectored {
    pub exception: Vec<u64>,
    pub continue_: Vec<u64>,
    pub filter: u64,
    /// Which frame handlers a 32-bit dispatch and RtlUnwind take.
    pub check: Handlers,
}

/// What decides whether a 32-bit process's dispatch and RtlUnwind take a
/// frame's handler (NTDLL's RtlIsValidHandler): the subsystem's, which
/// knows the images (IMAGE_DLLCHARACTERISTICS_NO_SEH, SafeSEH tables), the
/// program's memory and its DEP (`win32::seh32::handler_check`).
pub trait HandlerCheck {
    fn takes(&self, memory: &mut dyn GuestMemory, handler: u32) -> bool;
}

/// A process's [`HandlerCheck`]; none takes every handler.
#[derive(Clone, Default)]
pub struct Handlers(pub Option<std::rc::Rc<dyn HandlerCheck>>);

impl Handlers {
    /// Whether the handler at `handler` is taken.
    pub fn takes(&self, memory: &mut dyn GuestMemory, handler: u32) -> bool {
        self.0.as_ref().map_or(true, |check| check.takes(memory, handler))
    }
}

impl core::fmt::Debug for Handlers {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(if self.0.is_some() { "Handlers(checked)" } else { "Handlers(all)" })
    }
}

impl PartialEq for Handlers {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => std::rc::Rc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

impl Eq for Handlers {}

/// What a vectored handler or the top-level filter returns to go on at
/// the exception's context.
pub const EXCEPTION_CONTINUE_EXECUTION: i32 = -1;

/// What one returns to leave the exception to the next.
pub const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

/// What the top-level filter returns when it took the crash (ran its own
/// report): the process ends with no other.
pub const EXCEPTION_EXECUTE_HANDLER: i32 = 1;

/// NTDLL's `RtlpCallVectoredHandlers`: each of `handlers` in turn with
/// `&EXCEPTION_POINTERS` (stdcall in a 32-bit process) until one returns
/// EXCEPTION_CONTINUE_EXECUTION. `Some(true)` if one did, `Some(false)` if
/// none did, `None` if one took over (resumed elsewhere, or the process is
/// ending). The same for both lists and for both widths of process.
pub fn call_vectored(memory: &mut dyn GuestMemory, handlers: &[u64], pointers: u64) -> Option<bool> {
    for &handler in handlers {
        let result = memory.call_guest_at(handler, &[pointers]);
        if trace() {
            eprintln!("[eh] vectored handler {handler:#x}: {result:x?}");
        }
        if memory.resume_pending() || memory.stopping() {
            return None;
        }
        if result.map(|r| r as u32 as i32) == Some(EXCEPTION_CONTINUE_EXECUTION) {
            return Some(true);
        }
    }
    Some(false)
}

/// [`dispatcher_with`] for a process with no vectored handlers and no
/// top-level filter.
pub fn dispatcher(
    memory: &mut dyn GuestMemory,
    record: u32,
    context: u32,
) -> ApiOutcome {
    dispatcher_with(memory, record, context, &Vectored::default())
}

/// The user-mode exception dispatcher (NTDLL's `KiUserExceptionDispatcher`
/// and `RtlDispatchException`), entered with a record and context on the
/// stack (by a CPU fault or [`raise`]). As on Windows: the vectored
/// exception handlers first, then the `FS:[0]` frame handlers, then the
/// top-level filter (on Windows the `__except` around each thread's start
/// calls it). When a vectored handler, a frame handler or the filter goes
/// on at the context, the vectored continue handlers see it before it
/// resumes. Either a handler takes over, the context is resumed (possibly
/// as changed by a handler), or the process terminates with the exception
/// code (#284).
pub fn dispatcher_with(
    memory: &mut dyn GuestMemory,
    record: u32,
    context: u32,
    handlers: &Vectored,
) -> ApiOutcome {
    dispatcher_reporting(memory, record, context, handlers, &mut |_| {})
}

/// [`dispatcher_with`], calling `crashed` with the memory when nobody
/// handled the exception and it ends the process with no filter having
/// taken it (EXCEPTION_EXECUTE_HANDLER: the program's own report): the
/// subsystem reports the crash then (#28).
pub fn dispatcher_reporting(
    memory: &mut dyn GuestMemory,
    record: u32,
    context: u32,
    handlers: &Vectored,
    crashed: &mut dyn FnMut(&mut dyn GuestMemory),
) -> ApiOutcome {
    let code = rd(memory, record);
    let flags = rd(memory, record + 4);
    crate::debugregs::into_context(memory, context.into(), false, code);
    // An exception NTDLL raised about this one was continued: the
    // dispatch goes on with the frame after the one that answered, or
    // (raised elsewhere) the exception's context goes on.
    let resumed = memory.registers().and_then(|registers| resumed_after(memory, registers.esp));
    if resumed == Some(NO_FRAME) {
        let resume = resume_from_context(memory, context);
        memory.request_resume(resume);
        return ApiOutcome::new(0, 2);
    }
    // EXCEPTION_POINTERS for the vectored handlers and the filter: below
    // the stack pointer, under the dispatcher's own registration record
    // (`call_handler`) and above the frames of the handlers it calls.
    let pointers = memory.registers().map(|registers| {
        let at = (registers.esp.wrapping_sub(0x18)) & !3;
        wr(memory, at, record);
        wr(memory, at + 4, context);
        u64::from(at)
    });
    // (Going on after a frame: the vectored handlers have had it.)
    let vectored = match pointers {
        Some(pointers) if !handlers.exception.is_empty() && resumed.is_none() => call_vectored(memory, &handlers.exception, pointers),
        _ => Some(false),
    };
    let first = match resumed {
        Some(after) => rd(memory, after),
        None => {
            let tib = memory.current_tib();
            rd(memory, tib)
        }
    };
    let mut answered = NO_FRAME;
    let mut outcome = match vectored {
        None => Dispatch::Handled,
        // (Windows does not hold a vectored handler's continue against
        // EXCEPTION_NONCONTINUABLE.)
        Some(true) => Dispatch::ContinueExecution,
        // A frame continuing a noncontinuable exception: Windows raises
        // STATUS_NONCONTINUABLE_EXCEPTION instead, before any continue
        // handler (#1431).
        Some(false) => match dispatch(memory, record, context, first, &mut answered, &handlers.check) {
            Dispatch::ContinueExecution if flags & EH_NONCONTINUABLE != 0 => {
                return raise_status_after(memory, STATUS_NONCONTINUABLE_EXCEPTION, record, context, answered);
            }
            // A frame handler's answer other than ExceptionContinueExecution,
            // ExceptionContinueSearch and ExceptionNestedException (an
            // ExceptionCollidedUnwind among them): Windows raises
            // STATUS_INVALID_DISPOSITION, noncontinuable, chaining the
            // exception, from the head of the chain (`rtl1445.c` disp3,
            // disp5, #1445).
            Dispatch::Invalid => return raise_status_after(memory, STATUS_INVALID_DISPOSITION, record, context, answered),
            // A record raised with EXCEPTION_UNWINDING or
            // EXCEPTION_EXIT_UNWIND: the thread's start frame takes the
            // call for an unwind, so its filter (the top-level one) is not
            // asked (`rtl1445.c` rtl_2_0_0, rtl_ff_0_0).
            Dispatch::Unhandled if flags & (EH_UNWINDING | EH_EXIT_UNWIND) != 0 => Dispatch::Unfiltered,
            other => other,
        },
    };
    // A handler that neither resumed nor ended the process (a callback
    // that could not run) would return to the faulting instruction.
    if matches!(outcome, Dispatch::Handled) && !memory.resume_pending() && !memory.stopping() {
        outcome = Dispatch::Unhandled;
    }
    // No frame took it: the top-level filter has its say.
    let mut filter_took = false;
    if let (Dispatch::Unhandled, Some(pointers)) = (&outcome, pointers.filter(|_| handlers.filter != 0)) {
        if trace() {
            eprintln!("[eh] top-level filter {:#010x}", handlers.filter);
        }
        let verdict = memory.call_guest_at(handlers.filter, &[pointers]);
        if memory.resume_pending() || memory.stopping() {
            outcome = Dispatch::Handled;
        } else if verdict.map(|r| r as u32 as i32) == Some(EXCEPTION_CONTINUE_EXECUTION) {
            // (On Windows the filter answers for the `__except` around the
            // thread's start: a frame's answer.)
            if flags & EH_NONCONTINUABLE != 0 {
                return raise_noncontinuable(memory, record, context);
            }
            outcome = Dispatch::ContinueExecution;
        } else if verdict.map(|r| r as u32 as i32) == Some(EXCEPTION_EXECUTE_HANDLER) {
            filter_took = true;
        }
    }
    match outcome {
        Dispatch::Handled => ApiOutcome::new(0, 2),
        Dispatch::Guarded(guard) => guard::leave(memory, guard, record, context, &handlers.check),
        Dispatch::ContinueExecution => {
            if let Some(pointers) = pointers.filter(|_| !handlers.continue_.is_empty()) {
                if call_vectored(memory, &handlers.continue_, pointers).is_none() {
                    return ApiOutcome::new(0, 2);
                }
            }
            let resume = resume_from_context(memory, context);
            if trace() {
                eprintln!("[eh] continue at {:#010x}", resume.eip);
            }
            memory.request_resume(resume);
            ApiOutcome::new(0, 2)
        }
        // (Windows: the dispatch ends unhandled, the continue handlers
        // see it, the kernel ends the process with its code.)
        Dispatch::Unfiltered => {
            if let Some(pointers) = pointers.filter(|_| !handlers.continue_.is_empty()) {
                if call_vectored(memory, &handlers.continue_, pointers).is_none() {
                    return ApiOutcome::new(0, 2);
                }
            }
            let returns_to = frame_return(memory, context);
            eprintln!(
                "[eh] unhandled exception {code:#010x} at {:#010x} (its frame returns to {returns_to:#010x}, flags {:#x}, no top-level filter); the process ends",
                rd(memory, record + 12),
                rd(memory, record + 4)
            );
            crashed(memory);
            terminate(code)
        }
        Dispatch::Unhandled | Dispatch::Invalid => {
            let returns_to = frame_return(memory, context);
            eprintln!(
                "[eh] unhandled exception {code:#010x} at {:#010x} (its frame returns to {returns_to:#010x}); this program has performed an illegal operation and will be shut down",
                rd(memory, record + 12)
            );
            if !filter_took {
                crashed(memory);
            }
            if let Some(outcome) = unwind_before_exit(memory, record, context, &handlers.check) {
                return outcome;
            }
            terminate(code)
        }
    }
}

/// Where the frame of the context at `context` returns to ([EBP+4]): for
/// RaiseException, whose address is KERNELBASE's, the program's call.
fn frame_return(memory: &mut dyn GuestMemory, context: u32) -> u32 {
    let ebp = rd(memory, context + CTX_EBP);
    rd(memory, ebp.wrapping_add(4))
}

/// The top-level filter had its say (EXCEPTION_EXECUTE_HANDLER, or
/// kernel32's own filter deciding so with none set): as the `__except`
/// around the thread's start does on Windows, every frame of the chain is
/// unwound (RtlUnwind to that frame: each handler called with a
/// STATUS_UNWIND record of NTDLL's, flags EXCEPTION_UNWINDING, no
/// parameters), so `__finally` blocks and the destructors of C++ frames
/// run before the process ends with the exception's code (`rtl1445.c`,
/// the frames' lines after each `uef:` one, and round 3's r3_uef and
/// r3_uef_default, #1561). The record is written over the exception's
/// own (the filter is done with it). None when the walk reached the end;
/// otherwise how the thread goes on: a handler answering wrongly gets
/// STATUS_INVALID_DISPOSITION raised (chaining the unwind's record, a
/// round further down the stack: Windows' process goes on so until its
/// stack is used up), or a handler took over.
fn unwind_before_exit(memory: &mut dyn GuestMemory, record: u32, context: u32, check: &Handlers) -> Option<ApiOutcome> {
    // (The start frame is the chain's end: the target no frame is.)
    unwind_own(memory, u32::MAX, record, context, check)
}

/// The unwind an `__except` of the system's makes to its frame `target`,
/// as [`unwind_before_exit`] has it.
fn unwind_own(memory: &mut dyn GuestMemory, target: u32, record: u32, context: u32, check: &Handlers) -> Option<ApiOutcome> {
    memory.exception_dispatcher()?;
    let mut bytes = vec![0u8; RECORD_SIZE as usize];
    bytes[..4].copy_from_slice(&STATUS_UNWIND.to_le_bytes());
    bytes[12..16].copy_from_slice(&NTDLL_RAISE_SITE32.to_le_bytes());
    memory.write_bytes(record, &bytes)?;
    // The context the handlers get is NTDLL's too (Windows': its Eip in
    // NTDLL, Esp below the exception's, `rtl1445.c` round 5): the
    // exception's, its Eip and Esp given back once the walk is done (an
    // exception raised then copies it, and goes on at it if continued).
    let (eip, esp) = (rd(memory, context + CTX_EIP), rd(memory, context + CTX_ESP));
    let below = memory.registers().map_or(0, |registers| registers.esp.wrapping_sub(0x100) & !3);
    wr(memory, context + CTX_EIP, NTDLL_RAISE_SITE32);
    wr(memory, context + CTX_ESP, below);
    let unwound = unwind(memory, target, record, context, check);
    if unwound != Unwound::Stopped {
        wr(memory, context + CTX_EIP, eip);
        wr(memory, context + CTX_ESP, esp);
    }
    match unwound {
        Unwound::Reached | Unwound::End => None,
        Unwound::Raise(status) => Some(raise_status(memory, status, record, context)),
        Unwound::Stopped => Some(ApiOutcome::new(0, 2)),
    }
}

/// How far down the stack each STATUS_NONCONTINUABLE_EXCEPTION raised
/// after a continued noncontinuable exception goes in a 32-bit process:
/// Windows' frames for it took 1368 bytes a round on Server 2025 (2984
/// on 2022), `wait1382.c` round 3 (#1431).
pub const NONCONTINUABLE_ROUND_32: u32 = 1368;

/// What is left of the stack under the lowest round: the guard page.
const STACK_RESERVE_32: u32 = 0x1000;

/// A frame handler or the top-level filter continued `record`, a
/// noncontinuable exception: as RtlDispatchException does on Windows
/// (`wait1382.c` round 3, #1431), STATUS_NONCONTINUABLE_EXCEPTION is
/// raised: flags 1, no parameters, ExceptionRecord the exception
/// continued (so each round's chains the round before), its address the
/// dispatcher's (NTDLL's on Windows), the context the continued one's. The
/// thread goes on in the dispatcher with it, [`NONCONTINUABLE_ROUND_32`]
/// further down the stack, the frame walk from the head of the chain
/// reaching the same handlers: one that continues it again gets another,
/// each a fresh dispatch (no nesting in OTW), until the next would go
/// under the stack's bottom (the TIB's StackLimit) and the process ends
/// with STATUS_ACCESS_VIOLATION, as it mostly did on Windows after the
/// stack overflow its handlers saw.
fn raise_noncontinuable(memory: &mut dyn GuestMemory, record: u32, context: u32) -> ApiOutcome {
    raise_status(memory, STATUS_NONCONTINUABLE_EXCEPTION, record, context)
}

/// Where in a 32-bit process NTDLL's code raises: in its image
/// ([`crate::memory::RAISE_RETURN32`]).
pub const NTDLL_RAISE_SITE32: u32 = crate::memory::NTDLL_HANDLE + crate::memory::RAISE_RETURN32;

/// No frame for a dispatch to go on after: the context of the exception
/// goes on ([`resumed_after`]).
const NO_FRAME: u32 = 0;

/// The words under an NTDLL context's stack pointer, after the
/// dispatcher's address and arguments, that say the dispatcher is entered
/// to go on with an exception's dispatch: this, the frame, and the two
/// XORed.
const RESUME_MAGIC: u32 = 0x4F54_5752;

/// Whether the dispatcher, entered with its stack pointer at `esp`, goes
/// on with a dispatch: the frame after which (or [`NO_FRAME`]).
fn resumed_after(memory: &mut dyn GuestMemory, esp: u32) -> Option<u32> {
    let words = memory.read_bytes(esp.wrapping_add(12), 12)?;
    let word = |i: usize| u32::from_le_bytes(words[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
    (word(0) == RESUME_MAGIC && word(2) == RESUME_MAGIC ^ word(1)).then(|| word(1))
}

/// How far above an NTDLL context's stack pointer its frame pointer is
/// (Windows' 136, `rtl1445.c` round 5).
const NTDLL_FRAME32: u32 = 136;

/// NTDLL raising `code` about `record` (its dispatch or an unwind gone
/// wrong): as [`raise_noncontinuable`] does for
/// STATUS_NONCONTINUABLE_EXCEPTION, a noncontinuable exception chaining
/// `record`, a round further down the stack (STATUS_INVALID_DISPOSITION,
/// STATUS_INVALID_UNWIND_TARGET, `rtl1445.c`, #1445). [`raise_status_after`]
/// with no frame to go on after.
pub fn raise_status(memory: &mut dyn GuestMemory, code: u32, record: u32, context: u32) -> ApiOutcome {
    raise_status_after(memory, code, record, context, NO_FRAME)
}

/// [`raise_status`] from a dispatch whose frame `after` answered. As on
/// Windows (`rtl1445.c` round 5, #1564), the exception is at an address in
/// NTDLL ([`NTDLL_RAISE_SITE32`]) and its context is NTDLL's: the
/// registers of `context` but for Eip (that address), Esp (below the
/// exception's record and context) and Ebp ([`NTDLL_FRAME32`] above, a
/// frame returning into NTDLL). A vectored handler continuing it goes on
/// there: back in the dispatch of `record`, with the frame after `after`
/// (on Windows the walk goes on, the vectored handlers not called again);
/// with no frame (an unwind's, a filter's) the context of `record` goes on.
pub fn raise_status_after(memory: &mut dyn GuestMemory, code: u32, record: u32, context: u32, after: u32) -> ApiOutcome {
    let registers = memory.registers().unwrap_or_default();
    let Some(dispatcher) = memory.exception_dispatcher() else {
        eprintln!("[eh] {code:#010x} about the exception {:#010x}; terminating", rd(memory, record));
        return terminate(code);
    };
    let base = registers.esp.wrapping_sub(NONCONTINUABLE_ROUND_32) & !3;
    let tib = memory.current_tib();
    let bottom = rd(memory, tib + 8);
    if base > registers.esp || base < bottom.saturating_add(STACK_RESERVE_32).max(0x1_0000) {
        eprintln!(
            "[eh] {code:#010x} raised again and again about {:#010x}: the stack is used up; terminating",
            rd(memory, record)
        );
        return terminate(STATUS_ACCESS_VIOLATION);
    }
    let (new_record, new_context) = (base + 12, base + 12 + RECORD_SIZE);
    let mut bytes = vec![0u8; (12 + RECORD_SIZE) as usize];
    for (at, value) in [
        (0, dispatcher),
        (4, new_record),
        (8, new_context),
        (12, code),
        (16, EH_NONCONTINUABLE),
        (20, record),
        (24, NTDLL_RAISE_SITE32),
    ] {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    let _ = memory.write_bytes(base, &bytes);
    let mut continued = memory.read_bytes(context, CONTEXT_SIZE as usize).unwrap_or_else(|| vec![0; CONTEXT_SIZE as usize]);
    // NTDLL's context: its stack pointer above the record and context,
    // where `ret` (NTDLL's code there) enters the dispatcher again with
    // `record` and `context` to go on after `after`; its frame returning
    // into NTDLL.
    let esp = (new_context + CONTEXT_ROOM + 0x40) & !3;
    let ebp = esp + NTDLL_FRAME32;
    let mut frame = Vec::new();
    for value in [dispatcher, 0, record, context, RESUME_MAGIC, after, RESUME_MAGIC ^ after] {
        frame.extend_from_slice(&value.to_le_bytes());
    }
    let _ = memory.write_bytes(esp, &frame);
    let caller_ebp = context_word(&continued, CTX_EBP);
    let _ = memory.write_bytes(ebp, &[caller_ebp.to_le_bytes(), NTDLL_RAISE_SITE32.to_le_bytes()].concat());
    for (offset, value) in [(CTX_EIP, NTDLL_RAISE_SITE32), (CTX_ESP, esp), (CTX_EBP, ebp)] {
        put_context_word(&mut continued, offset, value);
    }
    let after = after_context(&continued, new_context);
    continued.extend_from_slice(&after);
    let _ = memory.write_bytes(new_context, &continued);
    if trace() {
        eprintln!("[eh] {code:#010x} raised about {:#010x} at esp {base:#010x}", rd(memory, record));
    }
    memory.request_resume(Resume { eip: dispatcher, esp: base, ebp: registers.ebp, regs: None, eflags: None });
    ApiOutcome::new(0, 2)
}

/// The dispatcher's outcome when the process ends with `code`.
fn terminate(code: u32) -> ApiOutcome {
    ApiOutcome {
        wide: None,
        value: 0,
        arg_count: 2,
        exit_code: Some(code),
    }
}

/// The frame walk, from `frame` (the head of the chain, or the frame after
/// the one a dispatch goes on after, [`resumed_after`]); `answered` is set
/// to the frame whose handler answered last.
fn dispatch(memory: &mut dyn GuestMemory, record: u32, context: u32, mut frame: u32, answered: &mut u32, check: &Handlers) -> Dispatch {
    let own_handler = dispatcher_frame_handler(memory);
    // The frame whose handler raised this exception, while it is nested.
    let mut nested_frame = 0;
    // A program's handler answered ExceptionNestedException.
    let mut answered_nested = false;
    for _ in 0..4096 {
        if memory.resume_pending() || memory.stopping() {
            return Dispatch::Handled;
        }
        if frame == u32::MAX {
            return if answered_nested { Dispatch::Unfiltered } else { Dispatch::Unhandled };
        }
        // A record the dispatch cannot take: EXCEPTION_STACK_INVALID, the
        // walk stops, and the thread's start frame (the top-level filter)
        // is never reached; the continue handlers see it and the process
        // ends with the code (`rtl1445.c` ntraise1 and round 5, #1563).
        if !takes_record(memory, frame) {
            let flags = rd(memory, record + 4);
            wr(memory, record + 4, flags | EH_STACK_INVALID);
            if trace() {
                eprintln!("[eh] registration record {frame:#010x} (handler {:#010x}) cannot be taken: EXCEPTION_STACK_INVALID", rd(memory, frame + 4));
            }
            return Dispatch::Unfiltered;
        }
        let handler = rd(memory, frame + 4);
        if trace() {
            eprintln!("[eh] frame {frame:#010x} handler {handler:#010x}");
        }
        if handler == own_handler {
            // An outer dispatch is running a handler: this exception was
            // raised inside it (ExceptionNestedException).
            let flags = rd(memory, record + 4);
            wr(memory, record + 4, flags | EH_NESTED_CALL);
            nested_frame = nested_frame.max(rd(memory, frame + 8));
            frame = rd(memory, frame);
            continue;
        }
        if handler == GUARD_FRAME_HANDLER {
            // The system's own `__except` round a callback takes it. (A
            // record raised as an unwind's is none to an `__except`.)
            if rd(memory, record + 4) & (EH_UNWINDING | EH_EXIT_UNWIND) == 0 {
                return Dispatch::Guarded(frame);
            }
            frame = rd(memory, frame);
            continue;
        }
        // A handler the process does not take (in an image marked
        // IMAGE_DLLCHARACTERISTICS_NO_SEH, not in its image's SafeSEH
        // table, outside every image with DEP on): as a record it cannot
        // take, when the walk reaches it (`rtl1445.c` round 6, #1593).
        if !check.takes(memory, handler) {
            let flags = rd(memory, record + 4);
            wr(memory, record + 4, flags | EH_STACK_INVALID);
            if trace() {
                eprintln!("[eh] frame {frame:#010x}: its handler {handler:#010x} is not taken: EXCEPTION_STACK_INVALID");
            }
            return Dispatch::Unfiltered;
        }
        let result = call_handler(memory, handler, record, frame, context);
        if memory.resume_pending() || memory.stopping() {
            return Dispatch::Handled;
        }
        *answered = frame;
        match result {
            Some(CONTINUE_EXECUTION) => return Dispatch::ContinueExecution,
            Some(CONTINUE_SEARCH) => {}
            // ExceptionNestedException from a handler of the program's,
            // not raised in a handler: Windows takes the frame to go on
            // nesting to from the handler's DispatcherContext, which it
            // did not fill in. The record is nested from there on, past
            // every frame, and nobody else taking it the thread's start
            // frame does not ask the top-level filter (`rtl1445.c` disp2,
            // #1445).
            Some(NESTED_EXCEPTION) => {
                let flags = rd(memory, record + 4);
                wr(memory, record + 4, flags | EH_NESTED_CALL);
                nested_frame = u32::MAX;
                answered_nested = true;
            }
            Some(_) => return Dispatch::Invalid,
            None => return Dispatch::Handled,
        }
        if frame == nested_frame {
            let flags = rd(memory, record + 4);
            wr(memory, record + 4, flags & !EH_NESTED_CALL);
            nested_frame = 0;
        }
        frame = rd(memory, frame);
    }
    Dispatch::Unhandled
}

/// RtlUnwind: call every handler above `target` with EH_UNWINDING so they
/// run their cleanup, popping them from the chain.
pub fn global_unwind(
    memory: &mut dyn GuestMemory,
    target: u32,
    record: u32,
    context: u32,
) {
    let flags = rd(memory, record + 4);
    wr(memory, record + 4, flags | EH_UNWINDING);
    let tib = memory.current_tib();
    let own_handler = dispatcher_frame_handler(memory);
    let mut frame = rd(memory, tib);
    for _ in 0..4096 {
        if frame == target || frame == u32::MAX || !on_stack(memory, frame) {
            break;
        }
        let next = rd(memory, frame);
        let handler = rd(memory, frame + 4);
        // The system's own records just come off the chain.
        if handler != own_handler && handler != GUARD_FRAME_HANDLER {
            call_handler(memory, handler, record, frame, context);
            if memory.resume_pending() || memory.stopping() {
                return;
            }
        }
        wr(memory, tib, next);
        frame = next;
    }
    wr(memory, record + 4, flags);
}

/// How [`unwind`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unwound {
    /// The target frame is the head of the chain: RtlUnwind returns.
    Reached,
    /// The end of the chain, the target not on it (or 0, an exit
    /// unwind): Windows raises the record again as a second chance, and
    /// with no debugger the process ends with its code.
    End,
    /// Windows raises this status, chaining the unwind's record:
    /// STATUS_INVALID_UNWIND_TARGET, STATUS_INVALID_DISPOSITION or
    /// STATUS_BAD_STACK.
    Raise(u32),
    /// A handler took over (resumed elsewhere), or the process is ending.
    Stopped,
}

/// A 32-bit RtlUnwind's walk, as on Windows (`rtl1445.c`, #1445): the
/// record gets EXCEPTION_UNWINDING (and EXCEPTION_EXIT_UNWIND when
/// `target` is 0), kept once it is done; each frame from the head of the
/// chain down to `target` has its handler called (NTDLL's own records
/// just come off) and is unlinked. A target below a frame still on the
/// chain is STATUS_INVALID_UNWIND_TARGET, before that frame's handler is
/// called; a handler answering other than ExceptionContinueSearch (or
/// ExceptionCollidedUnwind) is STATUS_INVALID_DISPOSITION; a record the
/// dispatch would not take ([`takes_record`]) or whose handler `check`
/// refuses is STATUS_BAD_STACK.
pub fn unwind(memory: &mut dyn GuestMemory, target: u32, record: u32, context: u32, check: &Handlers) -> Unwound {
    let mut flags = rd(memory, record + 4) | EH_UNWINDING;
    if target == 0 {
        flags |= EH_EXIT_UNWIND;
    }
    wr(memory, record + 4, flags);
    let tib = memory.current_tib();
    let own_handler = dispatcher_frame_handler(memory);
    for _ in 0..4096 {
        let frame = rd(memory, tib);
        if frame == target {
            return Unwound::Reached;
        }
        if frame == u32::MAX {
            return Unwound::End;
        }
        if target != 0 && target < frame {
            return Unwound::Raise(STATUS_INVALID_UNWIND_TARGET);
        }
        // A record the dispatch would not take, or a handler it would not
        // call: STATUS_BAD_STACK, the frames above it unwound, it still
        // on the chain (`rtl1445.c` round 6 `r6_uw_*`, #1593).
        let handler = rd(memory, frame + 4);
        let systems = handler == own_handler || handler == GUARD_FRAME_HANDLER;
        if !takes_record(memory, frame) || (!systems && !check.takes(memory, handler)) {
            if trace() {
                eprintln!("[eh] unwind frame {frame:#010x} (handler {handler:#010x}) cannot be taken: STATUS_BAD_STACK");
            }
            return Unwound::Raise(STATUS_BAD_STACK);
        }
        if trace() {
            eprintln!("[eh] unwind frame {frame:#010x} handler {handler:#010x}");
        }
        if !systems {
            let result = call_handler(memory, handler, record, frame, context);
            if memory.resume_pending() || memory.stopping() {
                return Unwound::Stopped;
            }
            match result {
                Some(CONTINUE_SEARCH | COLLIDED_UNWIND) | None => {}
                Some(_) => return Unwound::Raise(STATUS_INVALID_DISPOSITION),
            }
        }
        let next = rd(memory, frame);
        wr(memory, tib, next);
    }
    Unwound::Reached
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::layout::{STACK_BASE, STACK_END, TIB_BASE};
    use crate::memory::Registers;

    /// #436: a fast fail's log line names its code (a /GS cookie
    /// failure is 2), where it happened and the exit code it gives.
    #[test]
    fn a_fast_fail_is_logged_with_its_code_and_where() {
        assert_eq!(fast_fail_name(2), "STACK_COOKIE_CHECK_FAILURE");
        assert_eq!(fast_fail_name(7), "FATAL_APP_EXIT");
        assert_eq!(fast_fail_name(16), "?");
        assert_eq!(fast_fail_name(u64::MAX), "?");
        assert_eq!(
            fast_fail_message(2, 0x1344_2e77),
            "the program failed fast: __fastfail(2 FAST_FAIL_STACK_COOKIE_CHECK_FAILURE) at 0x13442e77, exit code 0xc0000409 (STATUS_STACK_BUFFER_OVERRUN)"
        );
        assert!(fast_fail_message(99, 0x10).starts_with("the program failed fast: __fastfail(99) at 0x10,"));
        assert_eq!(STATUS_STACK_BUFFER_OVERRUN, 0xC000_0409);
    }

    /// The KiUserExceptionDispatcher entry point.
    const DISPATCHER: u32 = 0x7000_0000;
    /// Frame handlers standing in for the language runtime's:
    /// MSVC's C++ handler for a frame whose `catch` takes the exception,
    const CATCHES: u32 = 0x0040_1000;
    /// a frame handler with nothing to catch (its cleanup runs on unwind),
    const PASSES: u32 = 0x0040_2000;
    /// and one that raises another exception while handling the first
    /// (a `_set_se_translator` translator throwing a C++ exception).
    const RAISES: u32 = 0x0040_3000;
    /// A frame handler that goes on at the context (ExceptionContinueExecution).
    const CONTINUES: u32 = 0x0040_4000;
    /// A frame handler answering what a dispatch does not take (5).
    const ANSWERS_5: u32 = 0x0040_6000;
    /// A vectored handler continuing what NTDLL raises, searching on others.
    const CONTINUES_NTDLLS: u32 = 0x0041_5000;

    /// Vectored handlers and top-level filters: two that look and search on,
    const LOOKS: u32 = 0x0041_0000;
    const LOOKS_TOO: u32 = 0x0041_1000;
    /// one that mends the context and continues there,
    const FIXES: u32 = 0x0041_2000;
    /// one that continues as it is,
    const STOPS: u32 = 0x0041_3000;
    /// and a filter that has the process end (EXCEPTION_EXECUTE_HANDLER).
    const EXECUTES: u32 = 0x0041_4000;
    /// Where [`FIXES`] sends the thread on.
    const FIXED_EIP: u32 = 0x0040_9000;

    const RECORD: u32 = 0x0018_0000;
    const NESTED_RECORD: u32 = 0x0018_1000;
    const CONTEXT: u32 = 0x0018_2000;
    const END: u32 = u32::MAX;

    /// A thread's memory and stack pointer, running the handlers above.
    #[derive(Default)]
    struct Thread {
        bytes: std::collections::BTreeMap<u32, u8>,
        esp: u32,
        resume: Option<Resume>,
        /// (handler, frame, exception flags) of every handler call.
        calls: Vec<(u32, u32, u32)>,
    }

    impl Thread {
        fn new(chain: &[(u32, u32)]) -> Self {
            let mut thread = Thread { esp: 0x001F_0000, ..Default::default() };
            for (index, &(frame, handler)) in chain.iter().enumerate() {
                let next = chain.get(index + 1).map_or(END, |&(next, _)| next);
                wr(&mut thread, frame, next);
                wr(&mut thread, frame + 4, handler);
            }
            wr(&mut thread, TIB_BASE, chain[0].0);
            wr(&mut thread, TIB_BASE + 4, STACK_END);
            wr(&mut thread, TIB_BASE + 8, STACK_BASE);
            thread
        }

        fn head(&mut self) -> u32 {
            rd(self, TIB_BASE)
        }

        /// MSVC's `CatchIt`: unwind to the catching frame, then continue
        /// after the `catch` block (`_UnwindNestedFrames`,
        /// `_JumpToContinuation`), keeping to their use of the chain head.
        fn catch(&mut self, record: u32, frame: u32, context: u32) {
            let dispatcher_frame = rd(self, TIB_BASE);
            global_unwind(self, frame, record, context);
            let flags = rd(self, record + 4);
            wr(self, record + 4, flags & !EH_UNWINDING);
            let head = rd(self, TIB_BASE);
            wr(self, dispatcher_frame, head);
            wr(self, TIB_BASE, dispatcher_frame);
            let head = rd(self, TIB_BASE);
            let next = rd(self, head);
            wr(self, TIB_BASE, next);
            self.resume = Some(Resume { eip: 0x0040_5000, esp: frame - 0x20, ebp: frame + 12, regs: None, eflags: None });
        }
    }

    impl GuestMemory for Thread {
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
        fn registers(&mut self) -> Option<Registers> {
            Some(Registers { esp: self.esp, ..Default::default() })
        }
        fn exception_dispatcher(&self) -> Option<u32> {
            Some(DISPATCHER)
        }
        fn resume_pending(&self) -> bool {
            self.resume.is_some()
        }
        fn request_resume(&mut self, resume: Resume) {
            self.resume = Some(resume);
        }
        fn call_guest(&mut self, func: u32, args: &[u32]) -> Option<u32> {
            if let [pointers] = *args {
                // A vectored handler or the top-level filter: handler(&EXCEPTION_POINTERS).
                let (record, context) = (rd(self, pointers), rd(self, pointers + 4));
                let ntdlls = rd(self, record + 12) == NTDLL_RAISE_SITE32;
                if !ntdlls {
                    assert_eq!((record, context), (RECORD, CONTEXT), "EXCEPTION_POINTERS of the exception");
                }
                let flags = rd(self, record + 4);
                self.calls.push((func, 0, flags));
                return Some(match func {
                    FIXES => {
                        wr(self, context + CTX_EIP, FIXED_EIP);
                        EXCEPTION_CONTINUE_EXECUTION as u32
                    }
                    CONTINUES_NTDLLS if ntdlls => EXCEPTION_CONTINUE_EXECUTION as u32,
                    STOPS => EXCEPTION_CONTINUE_EXECUTION as u32,
                    EXECUTES => 1,
                    _ => 0,
                });
            }
            let (record, frame, context) = (args[0], args[1], args[2]);
            let flags = rd(self, record + 4);
            self.calls.push((func, frame, flags));
            // The handler runs on the stack below the caller.
            let esp = self.esp;
            self.esp -= 0x200;
            let unwinding = flags & EH_UNWINDING != 0;
            let nested = flags & EH_NESTED_CALL != 0;
            match func {
                CATCHES if !unwinding => self.catch(record, frame, context),
                RAISES if !unwinding && !nested && record == RECORD => {
                    wr(self, NESTED_RECORD, 0xE06D_7363);
                    dispatcher(self, NESTED_RECORD, CONTEXT);
                }
                _ => {}
            }
            self.esp = esp;
            if self.resume.is_some() {
                return None;
            }
            if func == CONTINUES && !unwinding {
                return Some(CONTINUE_EXECUTION);
            }
            if func == ANSWERS_5 && !unwinding {
                return Some(5);
            }
            Some(CONTINUE_SEARCH)
        }
    }

    #[test]
    fn a_catch_in_the_raising_function_leaves_its_frame_at_the_head() {
        // `throw` inside the `try` of the function that catches it.
        let (catcher, outer) = (0x001F_8000, 0x001F_9000);
        let mut thread = Thread::new(&[(catcher, CATCHES), (outer, PASSES)]);
        wr(&mut thread, RECORD, 0xE06D_7363);
        dispatcher(&mut thread, RECORD, CONTEXT);
        assert!(thread.resume.is_some(), "the catch block's continuation runs");
        assert_eq!(thread.head(), catcher);
        // Not linked onto itself: its epilogue restores the outer frame.
        assert_eq!(rd(&mut thread, catcher), outer);
    }

    #[test]
    fn a_catch_further_out_unwinds_the_frames_in_between() {
        let (inner, catcher, outer) = (0x001F_7000, 0x001F_8000, 0x001F_9000);
        let mut thread = Thread::new(&[(inner, PASSES), (catcher, CATCHES), (outer, PASSES)]);
        wr(&mut thread, RECORD, 0xE06D_7363);
        dispatcher(&mut thread, RECORD, CONTEXT);
        assert_eq!(thread.head(), catcher);
        assert_eq!(rd(&mut thread, catcher), outer);
        let inner_calls: Vec<u32> = thread.calls.iter().filter(|c| c.1 == inner).map(|c| c.2).collect();
        assert_eq!(inner_calls, [0, EH_UNWINDING], "searched, then unwound");
        assert!(thread.calls.iter().all(|c| c.1 != outer), "frames past the catch are not called");
    }

    #[test]
    fn handlers_run_under_a_dispatcher_frame_that_is_gone_afterwards() {
        let (frame, outer) = (0x001F_8000, 0x001F_9000);
        let mut thread = Thread::new(&[(frame, PASSES), (outer, CATCHES)]);
        // Record where the chain head points while the first handler runs.
        wr(&mut thread, RECORD, 0xC000_0005);
        let esp = thread.esp;
        dispatcher(&mut thread, RECORD, CONTEXT);
        // The dispatcher's record sat just below the stack pointer, linked
        // in front of the frame whose handler ran; none is left behind.
        let own = (esp - 0x10) & !3;
        assert_eq!(rd(&mut thread, own + 4), DISPATCHER);
        assert_eq!(rd(&mut thread, own + 8), outer);
        assert_eq!(thread.head(), outer);
        assert_eq!(rd(&mut thread, outer), END);
    }

    #[test]
    fn an_exception_raised_inside_a_handler_is_nested_and_caught_further_out() {
        let (translator, catcher, outer) = (0x001F_7000, 0x001F_8000, 0x001F_9000);
        let mut thread = Thread::new(&[(translator, RAISES), (catcher, CATCHES), (outer, PASSES)]);
        wr(&mut thread, RECORD, 0xC000_0005);
        dispatcher(&mut thread, RECORD, CONTEXT);
        // The nested dispatch walks the raising frame again, marked nested;
        // the mark is gone by the time it reaches the frames further out.
        let nested: Vec<(u32, u32)> = thread
            .calls
            .iter()
            .skip(1)
            .filter(|c| c.2 & EH_UNWINDING == 0)
            .map(|c| (c.1, c.2 & EH_NESTED_CALL))
            .collect();
        assert_eq!(nested, [(translator, EH_NESTED_CALL), (catcher, 0)]);
        assert!(thread.calls.contains(&(RAISES, translator, EH_UNWINDING)), "the raising frame is unwound");
        assert_eq!(thread.head(), catcher);
        assert_eq!(rd(&mut thread, catcher), outer);
    }

    #[test]
    fn an_exception_raised_at_a_given_frame_goes_on_there_with_the_value_given() {
        // The thread pool's STATUS_THREADPOOL_HANDLE_EXCEPTION (#1382):
        // continued, RegisterWaitForSingleObject returns TRUE.
        let mut thread = Thread::new(&[(0x001F_8000, PASSES)]);
        let at = RaisedAt { eip: 0x0040_1234, esp: 0x001F_0100, eax: 1 };
        raise_at(&mut thread, 0xC000_070A, 1, &[0xC000_00F1, 0x44, 0x100, 0, 0x0040_1000], at, 6);
        let resume = thread.resume.expect("on in the dispatcher");
        assert_eq!(resume.eip, DISPATCHER);
        let (record, context) = (rd(&mut thread, resume.esp + 4), rd(&mut thread, resume.esp + 8));
        assert_eq!((rd(&mut thread, record), rd(&mut thread, record + 4), rd(&mut thread, record + 12)), (0xC000_070A, 1, 0x0040_1234));
        let params: Vec<u32> = (0..rd(&mut thread, record + 16)).map(|i| rd(&mut thread, record + 20 + 4 * i)).collect();
        assert_eq!(params, [0xC000_00F1, 0x44, 0x100, 0, 0x0040_1000]);
        assert_eq!((rd(&mut thread, context + CTX_EIP), rd(&mut thread, context + CTX_ESP), rd(&mut thread, context + CTX_EAX)), (0x0040_1234, 0x001F_0100, 1));
    }

    /// The handlers called (vectored and filter ones show frame 0), in order.
    fn called(thread: &Thread) -> Vec<(u32, u32)> {
        thread.calls.iter().map(|&(handler, frame, _)| (handler, frame)).collect()
    }

    fn handlers(exception: &[u32], continue_: &[u32], filter: u32) -> Vectored {
        Vectored {
            exception: exception.iter().map(|&h| h.into()).collect(),
            continue_: continue_.iter().map(|&h| h.into()).collect(),
            filter: filter.into(),
            ..Default::default()
        }
    }

    #[test]
    fn the_vectored_handlers_see_an_exception_before_the_frames_in_their_order() {
        let (frame, catcher) = (0x001F_8000, 0x001F_9000);
        let mut thread = Thread::new(&[(frame, PASSES), (catcher, CATCHES)]);
        wr(&mut thread, RECORD, STATUS_ACCESS_VIOLATION);
        dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[LOOKS, LOOKS_TOO], &[STOPS], 0));
        assert_eq!(called(&thread)[..4], [(LOOKS, 0), (LOOKS_TOO, 0), (PASSES, frame), (CATCHES, catcher)]);
        // A catch unwinds and jumps: nothing goes on at the context, so no
        // continue handler is called.
        assert!(!thread.calls.iter().any(|c| c.0 == STOPS));
        assert_eq!(thread.resume.map(|r| r.eip), Some(0x0040_5000));
    }

    #[test]
    fn a_vectored_handler_that_continues_ends_the_search_and_the_continue_handlers_follow() {
        let frame = 0x001F_8000;
        let mut thread = Thread::new(&[(frame, CATCHES)]);
        wr(&mut thread, RECORD, STATUS_ACCESS_VIOLATION);
        let outcome = dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[LOOKS, FIXES, LOOKS_TOO], &[LOOKS, STOPS, LOOKS_TOO], 0));
        // The handlers after the one that continued, and the frames, are not called;
        // the continue handlers are, until one of them continues.
        assert_eq!(called(&thread), [(LOOKS, 0), (FIXES, 0), (LOOKS, 0), (STOPS, 0)]);
        assert_eq!(outcome.exit_code, None);
        assert_eq!(thread.resume.map(|r| r.eip), Some(FIXED_EIP), "at the context as the handler left it");
    }

    #[test]
    fn a_frame_handler_that_continues_has_the_continue_handlers_called() {
        let frame = 0x001F_8000;
        let mut thread = Thread::new(&[(frame, CONTINUES)]);
        wr(&mut thread, RECORD, STATUS_ACCESS_VIOLATION);
        wr(&mut thread, CONTEXT + CTX_EIP, 0x0040_7000);
        dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[LOOKS], &[LOOKS_TOO], 0));
        assert_eq!(called(&thread), [(LOOKS, 0), (CONTINUES, frame), (LOOKS_TOO, 0)]);
        assert_eq!(thread.resume.map(|r| r.eip), Some(0x0040_7000));
    }

    #[test]
    fn a_noncontinuable_exception_a_frame_continues_raises_another_but_a_vectored_one_resumes() {
        // (The rounds replayed against Windows: otw-win32-core's
        // seh64/noncontinuable_tests.rs, #1431.)
        let frame = 0x001F_8000;
        let mut thread = Thread::new(&[(frame, CONTINUES)]);
        wr(&mut thread, RECORD, 0xE000_0001);
        wr(&mut thread, RECORD + 4, EH_NONCONTINUABLE);
        wr(&mut thread, CONTEXT + CTX_EIP, 0x0040_7000);
        let outcome = dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[], &[LOOKS], 0));
        assert_eq!(outcome.exit_code, None);
        assert!(!thread.calls.iter().any(|c| c.0 == LOOKS), "no continue handler for it");
        // On in the dispatcher, under the stack pointer, with
        // STATUS_NONCONTINUABLE_EXCEPTION chaining it, at an address in
        // NTDLL (the dispatcher's before #1564), with NTDLL's context.
        let resume = thread.resume.expect("the dispatcher again");
        assert_eq!((resume.eip, resume.esp), (DISPATCHER, 0x001F_0000 - NONCONTINUABLE_ROUND_32));
        let (record, context) = (rd(&mut thread, resume.esp + 4), rd(&mut thread, resume.esp + 8));
        let fields = [0, 4, 8, 12, 16].map(|at| rd(&mut thread, record + at));
        assert_eq!(fields, [STATUS_NONCONTINUABLE_EXCEPTION, EH_NONCONTINUABLE, RECORD, NTDLL_RAISE_SITE32, 0]);
        assert_eq!(rd(&mut thread, context + CTX_EIP), NTDLL_RAISE_SITE32);
        // With no room left on the stack for it: the process ends.
        let mut thread = Thread::new(&[(frame, CONTINUES)]);
        thread.esp = STACK_BASE + 0x1400;
        wr(&mut thread, RECORD + 4, EH_NONCONTINUABLE);
        let outcome = dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[], &[], 0));
        assert_eq!(outcome.exit_code, Some(STATUS_ACCESS_VIOLATION));
        let mut thread = Thread::new(&[(frame, CONTINUES)]);
        wr(&mut thread, RECORD, 0xE000_0001);
        wr(&mut thread, RECORD + 4, EH_NONCONTINUABLE);
        let outcome = dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[FIXES], &[], 0));
        assert_eq!(outcome.exit_code, None);
        assert_eq!(thread.resume.map(|r| r.eip), Some(FIXED_EIP));
    }

    #[test]
    fn the_top_level_filter_has_the_last_say() {
        let frame = 0x001F_8000;
        // It continues: the continue handlers see it, and the thread goes on.
        let mut thread = Thread::new(&[(frame, PASSES)]);
        wr(&mut thread, RECORD, STATUS_ACCESS_VIOLATION);
        let outcome = dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[LOOKS], &[LOOKS_TOO], FIXES));
        assert_eq!(called(&thread), [(LOOKS, 0), (PASSES, frame), (FIXES, 0), (LOOKS_TOO, 0)]);
        assert_eq!((outcome.exit_code, thread.resume.map(|r| r.eip)), (None, Some(FIXED_EIP)));
        // It has the handler run: the process ends with the exception's code.
        let mut thread = Thread::new(&[(frame, PASSES)]);
        wr(&mut thread, RECORD, STATUS_ACCESS_VIOLATION);
        let outcome = dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[], &[LOOKS_TOO], EXECUTES));
        // (Then the frame is unwound before the process ends, #1561.)
        assert_eq!(called(&thread), [(PASSES, frame), (EXECUTES, 0), (PASSES, frame)]);
        assert_eq!(outcome.exit_code, Some(STATUS_ACCESS_VIOLATION));
    }

    #[test]
    fn with_none_of_them_the_frames_alone_decide() {
        let frame = 0x001F_8000;
        let mut thread = Thread::new(&[(frame, PASSES)]);
        wr(&mut thread, RECORD, STATUS_INTEGER_DIVIDE_BY_ZERO);
        let outcome = dispatcher(&mut thread, RECORD, CONTEXT);
        // Asked, then unwound before the process ends (#1561).
        assert_eq!(called(&thread), [(PASSES, frame), (PASSES, frame)]);
        assert_eq!(rd(&mut thread, RECORD), STATUS_UNWIND, "the unwind's record");
        assert_eq!(rd(&mut thread, RECORD + 4), EH_UNWINDING);
        assert_eq!(outcome.exit_code, Some(STATUS_INTEGER_DIVIDE_BY_ZERO));
    }

    #[test]
    fn a_record_the_dispatch_cannot_take_stops_the_walk_with_exception_stack_invalid_and_no_filter() {
        // `rtl1445.c` round 5 without SEHOP (#1563): frame 3 is called,
        // then record 2 (in the heap, misaligned by 1, or with its handler
        // on the stack) stops the walk: flags 8, the continue handlers see
        // it, no filter, no unwind, the process ends with the code.
        let (head, outer) = (0x001F_7000, 0x001F_9000);
        for (bad, handler) in [(0x0080_0040, PASSES), (0x001F_8001, PASSES), (0x001F_8000, 0x001F_6000)] {
            let mut thread = Thread::new(&[(head, PASSES), (bad, handler), (outer, PASSES)]);
            wr(&mut thread, RECORD, 0xE000_1445);
            let outcome = dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[LOOKS], &[LOOKS_TOO], EXECUTES));
            assert_eq!(thread.calls, [(LOOKS, 0, 0), (PASSES, head, 0), (LOOKS_TOO, 0, EH_STACK_INVALID)], "{bad:#x}");
            assert_eq!(outcome.exit_code, Some(0xE000_1445));
            assert_eq!(thread.head(), head, "nothing unwound");
        }
        // The same chain well formed: every frame, the filter, the unwind.
        let mut thread = Thread::new(&[(head, PASSES), (0x001F_8000, PASSES), (outer, PASSES)]);
        wr(&mut thread, RECORD, 0xE000_1445);
        let outcome = dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[LOOKS], &[LOOKS_TOO], EXECUTES));
        assert_eq!(called(&thread)[..5], [(LOOKS, 0), (PASSES, head), (PASSES, 0x001F_8000), (PASSES, outer), (EXECUTES, 0)]);
        assert_eq!(outcome.exit_code, Some(0xE000_1445));
        // A head that is not a record either (0, not the chain's end).
        let mut thread = Thread::new(&[(head, PASSES)]);
        wr(&mut thread, TIB_BASE, 0);
        let outcome = dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[], &[], EXECUTES));
        assert!(thread.calls.is_empty());
        assert_eq!(rd(&mut thread, RECORD + 4), EH_STACK_INVALID);
        assert!(outcome.exit_code.is_some());
    }

    #[test]
    fn an_ntdll_exception_a_vectored_handler_continues_goes_on_with_the_dispatch_after_the_frame_that_answered() {
        // `rtl1445.c` round 5's r5_disp5v (#1564): h2 answers 5, NTDLL
        // raises STATUS_INVALID_DISPOSITION from its own code, the vectored
        // handler continues that: the continue handlers see it, then the
        // walk goes on with h1 for the exception, the filter, the unwind.
        let (answers, outer) = (0x001F_7000, 0x001F_9000);
        let mut thread = Thread::new(&[(answers, ANSWERS_5), (outer, PASSES)]);
        wr(&mut thread, RECORD, 0xE000_1445);
        wr(&mut thread, CONTEXT + CTX_EBP, 0x001F_A000);
        let handlers = handlers(&[CONTINUES_NTDLLS], &[LOOKS_TOO], EXECUTES);
        dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers);
        let resume = thread.resume.take().expect("STATUS_INVALID_DISPOSITION raised");
        thread.esp = resume.esp;
        let (record, context) = (rd(&mut thread, resume.esp + 4), rd(&mut thread, resume.esp + 8));
        assert_eq!([0, 4, 8, 12].map(|at| rd(&mut thread, record + at)), [STATUS_INVALID_DISPOSITION, 1, RECORD, NTDLL_RAISE_SITE32]);
        // NTDLL's context: Eip in NTDLL, Esp above the copies and below
        // the exception's frames, a frame returning into NTDLL.
        let (eip, esp, ebp) = (rd(&mut thread, context + CTX_EIP), rd(&mut thread, context + CTX_ESP), rd(&mut thread, context + CTX_EBP));
        assert_eq!((eip, ebp - esp), (NTDLL_RAISE_SITE32, NTDLL_FRAME32));
        assert!(esp > context + CONTEXT_SIZE && esp < 0x001F_0000, "{esp:#x}");
        assert_eq!((rd(&mut thread, ebp), rd(&mut thread, ebp + 4)), (0x001F_A000, NTDLL_RAISE_SITE32));
        thread.calls.clear();
        dispatcher_with(&mut thread, record, context, &handlers);
        assert_eq!(called(&thread), [(CONTINUES_NTDLLS, 0), (LOOKS_TOO, 0)]);
        let resume = thread.resume.take().expect("on at NTDLL's context");
        assert_eq!((resume.eip, resume.esp, resume.ebp), (eip, esp, ebp));
        // NTDLL's `ret` there: into the dispatcher, with the exception.
        assert_eq!(rd(&mut thread, esp), DISPATCHER);
        thread.esp = esp + 4;
        let (record, context) = (rd(&mut thread, esp + 8), rd(&mut thread, esp + 12));
        assert_eq!((record, context), (RECORD, CONTEXT));
        thread.calls.clear();
        let outcome = dispatcher_with(&mut thread, record, context, &handlers);
        // No vectored handler again; h1, the filter, then both unwound.
        assert_eq!(called(&thread), [(PASSES, outer), (EXECUTES, 0), (ANSWERS_5, answers), (PASSES, outer)]);
        assert_eq!(outcome.exit_code, Some(0xE000_1445));
    }

    #[test]
    fn an_ntdll_exception_raised_outside_a_dispatch_goes_on_at_the_exceptions_context_when_continued() {
        // (An unwind's STATUS_INVALID_UNWIND_TARGET, not measured: OTW goes
        // on at the context it is about, as before #1564.)
        let mut thread = Thread::new(&[(0x001F_8000, PASSES)]);
        wr(&mut thread, CONTEXT + CTX_EIP, 0x0040_7000);
        wr(&mut thread, CONTEXT + CTX_ESP, 0x001F_0100);
        raise_status(&mut thread, STATUS_INVALID_UNWIND_TARGET, RECORD, CONTEXT);
        let resume = thread.resume.take().unwrap();
        let context = rd(&mut thread, resume.esp + 8);
        let esp = rd(&mut thread, context + CTX_ESP);
        assert_eq!(rd(&mut thread, context + CTX_EIP), NTDLL_RAISE_SITE32);
        thread.esp = esp + 4;
        dispatcher_with(&mut thread, RECORD, CONTEXT, &handlers(&[], &[], 0));
        let resume = thread.resume.take().unwrap();
        assert_eq!((resume.eip, resume.esp), (0x0040_7000, 0x001F_0100));
        assert!(thread.calls.is_empty());
    }

    #[test]
    fn raise_exception_is_at_kernelbases_address_in_a_frame_of_its_own_that_returns_to_the_call() {
        // `rtl1445.c` round 5's r5_kb (#1564): the record's address and the
        // context's Eip in KERNELBASE, Ebp under the return address holding
        // the caller's EBP, Esp 88 or 92 below it.
        const KERNELBASE: u32 = crate::memory::KERNELBASE_HANDLE32;
        let mut thread = Thread::new(&[(0x001F_8000, PASSES)]);
        let esp = 0x001F_0004;
        thread.esp = esp;
        wr(&mut thread, esp, 0x0040_2345);
        raise_from_kernelbase(&mut thread, 0xE000_1445, 1, &[7], KERNELBASE);
        let resume = thread.resume.take().expect("in the dispatcher");
        assert_eq!(resume.eip, DISPATCHER);
        let (record, context) = (rd(&mut thread, resume.esp + 4), rd(&mut thread, resume.esp + 8));
        let site = KERNELBASE + crate::memory::RAISE_RETURN32;
        assert_eq!([0, 4, 12, 16, 20].map(|at| rd(&mut thread, record + at)), [0xE000_1445, 1, site, 1, 7]);
        let (eip, cesp, ebp) = (rd(&mut thread, context + CTX_EIP), rd(&mut thread, context + CTX_ESP), rd(&mut thread, context + CTX_EBP));
        assert_eq!((eip, ebp), (site, esp - 4));
        assert_eq!(cesp, (ebp - 88) & !7);
        assert!(ebp - cesp == 88 || ebp - cesp == 92);
        assert_eq!(rd(&mut thread, ebp + 4), 0x0040_2345, "the frame returns to the call");
        assert!(context + CONTEXT_SIZE <= cesp, "the copies under the context's stack");
        // KERNELBASE's code there, `leave; ret 0x10`, and NTDLL's `ret`.
        let images = crate::memory::system_images32();
        let code = |image: usize, len: usize| images[image].2[crate::memory::RAISE_RETURN32 as usize..][..len].to_vec();
        assert_eq!(code(2, 4), [0xC9, 0xC2, 0x10, 0x00]);
        assert_eq!(code(0, 1), [0xC3]);
        assert_eq!(images[0].0 + crate::memory::RAISE_RETURN32, NTDLL_RAISE_SITE32);
        // Continued: `leave` (ESP = EBP, EBP popped: the caller's), `ret
        // 0x10`: after the call, its four arguments popped.
        let after_leave = ebp + 4;
        let caller_ebp = rd(&mut thread, ebp);
        assert_eq!(caller_ebp, 0, "the thread's EBP at the call");
        assert_eq!((rd(&mut thread, after_leave), after_leave + 4 + 16), (0x0040_2345, esp + 4 + 16));
    }
}
