//! Dispatching an exception: the vectored handlers, the walk calling each frame's handler (nested or in guest code) and the unhandled end.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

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
    let handlers = super::super::nt::exception_handlers(ctx);
    if handlers.exception.is_empty() {
        return Raise::Done(false);
    }
    let wide = memory.ptr_size() == 8;
    let thunk = super::super::kernel32::import_thunk(ctx, "KERNEL32.dll", inside);
    if let (Some(inside), Some(back)) = (thunk, handler_return_thunk(ctx, memory)) {
        let mut regs = registers::current(memory);
        regs.rip = inside as u64;
        // (The stack pointer whole: a stack above 4 GiB, #2006.)
        let sp = regs.gpr[4];
        // An x64 RaiseException's record has EXCEPTION_SOFTWARE_ORIGINATE
        // (OutputDebugString raises through it in KERNELBASE; #1446).
        let bytes = context64::record(code, EH_SOFTWARE_ORIGINATE, regs.rip, params);
        let (record, context) = (alloc(ctx, context64::RECORD_SIZE), alloc(ctx, ctx_size(false)));
        let _ = memory.write_bytes_at(record, &bytes);
        ctx_write_at(memory, context, &regs, false);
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
                let mut regs = registers::current(memory);
                if arm64 {
                    regs.arm64_pc = thunk as u64;
                } else {
                    regs.rip = thunk as u64;
                }
                regs
            }
            None => caller(memory),
        };
        // (On ARM64 too: `raise1703.c`'s ods, #1703.)
        let bytes = context64::record(code, EH_SOFTWARE_ORIGINATE, reg_pc(arm64, &regs), params);
        let (record, context, pointers) = (alloc(ctx, context64::RECORD_SIZE), alloc(ctx, ctx_size(arm64)), alloc(ctx, 16));
        let _ = memory.write_bytes_at(record, &bytes);
        ctx_write_at(memory, context, &regs, false);
        let _ = memory.write_u64_at(pointers, record);
        let _ = memory.write_u64_at(pointers + 8, context);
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
        let _ = memory.write_bytes_at(record, &bytes);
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
        let _ = memory.write_bytes_at(context, &bytes);
        // (A 32-bit process's blocks are below 4 GiB.)
        let _ = memory.write_u32_at(pointers, record as u32);
        let _ = memory.write_u32_at(pointers + 4, context as u32);
        (record, context, pointers)
    };
    if trace() {
        eprintln!("[eh] {code:#010x} to {} vectored handler(s) {params:x?}", handlers.exception.len());
    }
    // A handler that continues: the continue handlers see it too (#284).
    let continued = match eh::call_vectored(memory, &handlers.exception, pointers) {
        Some(true) => eh::call_vectored(memory, &handlers.continue_, pointers).map(|_| true),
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
    let sp = registers::stack_pointer(memory)?;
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
    regs: Box<FullRegisters>,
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
///
/// Nested, it stays on the kernel stack while a handler runs, and a
/// handler that faults brings another: its registers are in boxes, and
/// what makes a step is never inlined into `run_nested`, whose frame is
/// all of a level's that is the dispatch's (#2748).
#[derive(Clone, Debug)]
struct Dispatch {
    /// The record, the context and the blocks below at their whole
    /// addresses: a 64-bit program's stack may be above 4 GiB (#2006).
    record: u64,
    context: u64,
    /// EXCEPTION_POINTERS for the vectored handlers and the filter (0
    /// when the process has none of them).
    pointers: u64,
    handlers: eh::Vectored,
    code: u32,
    flags: u32,
    stage: Stage,
    /// The frame walk: where it is, whether unwound to a call, the
    /// callback levels it has not passed yet, a collided unwind it met.
    regs: Box<FullRegisters>,
    unwound: bool,
    levels: Vec<u64>,
    collided: Option<Collided>,
    /// The context and dispatcher context handed to frame handlers.
    work: u64,
    dc: u64,
    /// Where the walk goes on when the running frame handler says
    /// ExceptionContinueSearch.
    next: (Box<FullRegisters>, bool),
    steps: u32,
    /// The exception's context as the dispatch began: where a walk from
    /// inside one of its handlers goes on past the handler's call.
    beyond: (Box<FullRegisters>, bool),
    /// Run nested: the stack pointer of the callback level its frame
    /// handlers run in (a `boundaries` entry while they do; whole, as
    /// `GuestMemory::callback_levels` gives them, #2059).
    boundary: Option<u64>,
    /// The top-level filter took the crash (EXCEPTION_EXECUTE_HANDLER):
    /// its own report, no "has stopped working" (#28).
    filter_took: bool,
    /// Raised inside a call of the system's that catches it itself: no
    /// frame handler and no filter is asked (`raise_to_vectored`).
    vectored_only: Option<VectoredOnly>,
    /// A STATUS_NONCONTINUABLE_EXCEPTION raised after a continued
    /// noncontinuable exception (`reraise`): the lowest stack pointer its
    /// rounds may take before the stack is used up.
    floor: Option<u64>,
    /// The process ends after the top-level filter (its
    /// EXCEPTION_EXECUTE_HANDLER, or none set): the frames are unwound
    /// first ([`exit_unwind`]).
    exits: bool,
    /// STATUS_INVALID_DISPOSITION raised by that unwind
    /// ([`invalid_disposition`]): the frames see EXCEPTION_NESTED_CALL, no
    /// filter is asked, and after the continue handlers the process ends.
    nested: bool,
    /// The continue handlers run before the process ends (`nested`).
    ends: bool,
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
    /// A frame handler or the top-level filter continued a noncontinuable
    /// exception: STATUS_NONCONTINUABLE_EXCEPTION is raised (`reraise`).
    Reraise,
    /// The walk came to a callback of the system's that takes every
    /// exception: it returns 0 (`guard`, #2625).
    Guarded,
}

impl Dispatch {
    #[inline(never)]
    fn new(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, context: u64) -> Box<Dispatch> {
        let code = rd32(memory, record);
        let flags = rd32(memory, record + 4);
        // The vectored handlers', the continue handlers' and the top-level
        // filter's EXCEPTION_POINTERS, for a process that has any of them.
        let handlers = super::super::nt::exception_handlers(ctx);
        let pointers = if handlers == eh::Vectored::default() {
            0
        } else {
            let pointers = alloc(ctx, 16);
            let _ = memory.write_u64_at(pointers, record);
            let _ = memory.write_u64_at(pointers + 8, context);
            pointers
        };
        let arm64 = memory.is_arm64();
        let regs = ctx_read_at(memory, context);
        let unwound = arm64 && (rd32(memory, context) & unwind_arm64::CONTEXT_UNWOUND_TO_CALL != 0);
        Box::new(Dispatch {
            record,
            context,
            pointers,
            handlers,
            code,
            flags,
            stage: Stage::Start,
            beyond: (registers::copy(&regs), unwound),
            next: (registers::copy(&regs), unwound),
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
            floor: None,
            exits: false,
            nested: false,
            ends: false,
        })
    }

    /// The next step, `returned` what the handler that ran last returned
    /// (None at the start, or when a nested call could not be made).
    #[inline(never)]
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
                // ExceptionContinueExecution: of a noncontinuable exception
                // RtlDispatchException raises STATUS_NONCONTINUABLE_EXCEPTION
                // instead, before any continue handler (#1431).
                Some(0) => {
                    self.end_walk(ctx);
                    if self.flags & EH_NONCONTINUABLE != 0 {
                        return Next::Reraise;
                    }
                    self.continuing(0, None)
                }
                Some(_) => {
                    // (`next` is written again before it is next read.)
                    std::mem::swap(&mut self.regs, &mut self.next.0);
                    self.unwound = self.next.1;
                    self.walk(ctx, memory)
                }
                // The handler could not be called: no frame takes it.
                None => {
                    self.end_walk(ctx);
                    self.unhandled(ctx, memory)
                }
            },
            Stage::Filter => {
                self.filter_took = returned.map(|r| r as u32 as i32) == Some(super::super::xp::EXCEPTION_EXECUTE_HANDLER);
                // EXCEPTION_CONTINUE_EXECUTION: go on with the context. (On
                // Windows the filter answers for the `__except` around the
                // thread's start: a frame's answer, a noncontinuable
                // exception's raising STATUS_NONCONTINUABLE_EXCEPTION, #1431.)
                if continued && self.flags & EH_NONCONTINUABLE != 0 {
                    Next::Reraise
                } else if continued {
                    self.continuing(0, None)
                } else {
                    release(ctx, self.pointers);
                    self.exits = true;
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
                Next::Call(handler, vec![self.pointers])
            }
            // The call that raised takes it itself: no frame is asked.
            None if self.vectored_only.is_some() => Next::Resume,
            None => {
                let arm64 = memory.is_arm64();
                if !arm64 {
                    // The frames (and the filter after them) see the flags
                    // without 0x02 to 0x40: RtlRaiseException's flags 0xFF
                    // reach the vectored handlers whole, the frames as
                    // 0x81 (`wait1382.c` round 3, #1431).
                    let flags = rd32(memory, self.record + 4);
                    if flags & 0x7E != 0 {
                        let _ = memory.write_u32_at(self.record + 4, flags & !0x7E);
                    }
                }
                self.work = alloc(ctx, ctx_size(arm64));
                self.dc = alloc(ctx, dc_alloc_size(arm64));
                if let Some(boundary) = self.boundary {
                    // Handlers that walk the stack (unwinding) continue
                    // past their own call at the exception's context.
                    ctx.shared.borrow_mut().seh.boundaries.push((boundary, (registers::copy(&self.beyond.0), self.beyond.1)));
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
            match settle_to(ctx, memory, &mut self.regs, &mut self.unwound, &mut self.levels, &mut self.collided, true) {
                Settled::Frame => {}
                Settled::Guard => {
                    self.end_walk(ctx);
                    return Next::Guarded;
                }
                Settled::End => break,
            }
            let Some(step) = step(ctx, memory, UNW_FLAG_EHANDLER, &self.regs, self.unwound, &mut self.levels) else { break };
            // Past a collided unwind: the frame being unwound's handler goes
            // on from the unwind's scope index.
            let scope_index = self.collided.take().map(|c: Collided| rd32(memory, c.dc + u64::from(DC_SCOPE_INDEX))).unwrap_or(0);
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
                if self.nested {
                    let flags = rd32(memory, self.record + 4);
                    let _ = memory.write_u32_at(self.record + 4, flags | EH_NESTED_CALL);
                }
                ctx_write_at(memory, self.work, &step.next, step.next_unwound);
                fill_dispatcher_context(memory, self.dc, &self.regs, &step, 0, self.work);
                let _ = memory.write_u32_at(self.dc + u64::from(DC_SCOPE_INDEX), scope_index);
                self.stage = Stage::Frame;
                self.next = (step.next, step.next_unwound);
                return Next::Call(step.handler, vec![self.record, step.frame, self.context, self.dc]);
            }
            self.regs = step.next;
            self.unwound = step.next_unwound;
        }
        self.end_walk(ctx);
        self.unhandled(ctx, memory)
    }

    /// No frame took it: the top-level filter (SetUnhandledExceptionFilter)
    /// has its say, as UnhandledExceptionFilter gives it on Windows (the
    /// .NET runtime reports the exception there).
    fn unhandled(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Next {
        if self.nested {
            // The continue handlers see it without EXCEPTION_NESTED_CALL,
            // then the process ends (`rtl1445.c` round 4, r4_hret0, #1573).
            let flags = rd32(memory, self.record + 4);
            let _ = memory.write_u32_at(self.record + 4, flags & !EH_NESTED_CALL);
            self.ends = true;
            return self.continuing(0, None);
        }
        if self.handlers.filter != 0 {
            self.stage = Stage::Filter;
            return Next::Call(self.handlers.filter, vec![self.pointers]);
        }
        release(ctx, self.pointers);
        self.exits = true;
        Next::Terminate(self.code)
    }

    /// The continue handlers, each until one continues (`continued` says
    /// whether the last did), then on at the context (#284).
    fn continuing(&mut self, n: usize, continued: Option<bool>) -> Next {
        if continued != Some(true) {
            if let Some(&handler) = self.handlers.continue_.get(n) {
                self.stage = Stage::Continuing(n);
                return Next::Call(handler, vec![self.pointers]);
            }
        }
        if self.ends {
            return Next::Terminate(self.code);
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

/// How far down the stack each STATUS_NONCONTINUABLE_EXCEPTION raised
/// after a continued noncontinuable exception goes in a 64-bit process:
/// Windows' frames for it (RtlRaiseException's record and context,
/// KiUserExceptionDispatcher's, the handler's call) took 3312 bytes a
/// round on Server 2025 (3296 on 2022), `wait1382.c` round 3 (#1431).
pub const NONCONTINUABLE_ROUND_64: u32 = 3312;

/// What is left of the stack under the lowest round: Windows' guard
/// page and the room to dispatch the overflow.
const STACK_RESERVE: u32 = 0x3000;

/// A frame handler or the top-level filter continued a noncontinuable
/// exception (`Next::Reraise`): RtlDispatchException raises
/// STATUS_NONCONTINUABLE_EXCEPTION from inside the dispatch, as Windows
/// does (`wait1382.c` round 3, #1431): flags 0x81 (noncontinuable,
/// raised by software), no parameters, no chained record (x64 leaves
/// ExceptionRecord 0), its address in NTDLL. It is dispatched like any
/// other, the walk from the exception's context reaching the same frames,
/// so a handler that continues it again gets another, each one round
/// [`NONCONTINUABLE_ROUND_64`] further down the stack, its record and
/// context placed there: the guest's stack is used up as on Windows, and
/// when the next round would go under what is left of it (the TEB's
/// DeallocationStack or StackLimit, else 1 MiB under the first round)
/// the process ends with STATUS_ACCESS_VIOLATION, as it mostly did on
/// Windows after the stack overflow its handlers saw. Each round is a
/// step of the same loop (`run_nested`, `handler_returned`), never a
/// nested call of OTW's. `dispatch` becomes the new exception's; the
/// first step of it and the stack pointer under its record.
#[inline(never)]
fn reraise(ctx: &ApiContext, memory: &mut dyn GuestMemory, dispatch: &mut Dispatch, below: u64) -> (Next, u64) {
    let nested = dispatch.boundary.is_some();
    dispatch.end_walk(ctx);
    release(ctx, dispatch.pointers);
    let arm64 = memory.is_arm64();
    let floor = dispatch.floor.unwrap_or_else(|| stack_floor(memory, below));
    let next_below = below.wrapping_sub(u64::from(NONCONTINUABLE_ROUND_64)) & !0xF;
    if next_below < floor || next_below > below {
        eprintln!("[eh] the noncontinuable exception {:#010x} continued again and again: the stack is used up; terminating", dispatch.code);
        return (Next::Terminate(STATUS_ACCESS_VIOLATION), below);
    }
    let original = rd64(memory, dispatch.record + 0x10);
    let address = super::super::kernel32::import_thunk(ctx, "ntdll.dll", "RtlRaiseException").map(u64::from).unwrap_or(original);
    let bytes = context64::record(STATUS_NONCONTINUABLE_EXCEPTION, EH_NONCONTINUABLE | EH_SOFTWARE_ORIGINATE, address, &[]);
    let record = next_below + 0x30;
    let context = (record + u64::from(context64::RECORD_SIZE) + 15) & !15;
    let _ = memory.write_bytes_at(record, &bytes);
    let (regs, unwound) = &dispatch.beyond;
    ctx_write_at(memory, context, regs, *unwound);
    if trace() {
        eprintln!("[eh64] a noncontinuable {:#010x} continued: {STATUS_NONCONTINUABLE_EXCEPTION:#010x} at sp {next_below:#x}", dispatch.code);
    }
    if let Some(mut current) = memory.full_registers() {
        set_reg_sp(arm64, &mut current, next_below);
        memory.set_full_registers(&current);
    }
    let mut again = Dispatch::new(ctx, memory, record, context);
    again.floor = Some(floor);
    again.boundary = nested.then_some(next_below);
    *dispatch = *again;
    (dispatch.advance(ctx, memory, None), next_below)
}

/// The lowest stack pointer the rounds of [`reraise`] may take: above
/// the bottom of the thread's stack by [`STACK_RESERVE`]; 1 MiB (the
/// default stack) under `sp` when the TEB does not say. Whole: a stack
/// above 4 GiB (#2006).
fn stack_floor(memory: &mut dyn GuestMemory, sp: u64) -> u64 {
    let teb = memory.current_tib();
    let limit = memory.read_u64(teb + 0x10).unwrap_or(0);
    let deallocation = memory.read_u64(teb + 0x1478).unwrap_or(0);
    let low = if deallocation != 0 && deallocation <= limit { deallocation } else { limit };
    if teb != 0 && low != 0 && low < sp {
        low.saturating_add(u64::from(STACK_RESERVE))
    } else {
        sp.saturating_sub(0x10_0000).max(0x1_0000)
    }
}

/// The name of the call a handler run in guest code returns into.
pub const HANDLER_RETURN: &str = "OTW_HandlerReturn64";

/// Dispatch an exception whose record and context are in guest memory,
/// then resume or end the process: in guest code where the runner can
/// (`GuestMemory::handlers_in_guest`), otherwise nested.
pub(super) fn dispatch_and_finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, context: u64, count: usize) -> ApiOutcome {
    if trace() {
        eprintln!("[eh64] dispatch {:#010x} at {:#x}", rd32(memory, record), rd64(memory, record + 0x10));
    }
    let mut dispatch = Dispatch::new(ctx, memory, record, context);
    if let Some(thunk) = handler_return_thunk(ctx, memory) {
        // Dispatches this thread left (resumed above them) are over.
        let sp = registers::stack_pointer(memory).unwrap_or(0);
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
    let thunk = super::super::kernel32::import_thunk(ctx, "KERNEL32.dll", HANDLER_RETURN)?;
    ctx.shared.borrow_mut().seh.handler_return = Some(thunk);
    Some(thunk)
}

/// Each handler a nested call, the dispatch's steps in one go.
fn run_nested(ctx: &ApiContext, memory: &mut dyn GuestMemory, mut dispatch: Box<Dispatch>, count: usize) -> ApiOutcome {
    let mut below = registers::stack_pointer(memory).unwrap_or(0);
    dispatch.boundary = Some(below);
    let taken_over = |memory: &mut dyn GuestMemory| memory.resume_pending() || memory.stopping();
    let mut next = dispatch.advance(ctx, memory, None);
    loop {
        match next {
            // The next exception's dispatch, in this same loop.
            Next::Reraise => (next, below) = reraise(ctx, memory, &mut dispatch, below),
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
            Next::Resume | Next::Terminate(_) | Next::Guarded => return finish(ctx, memory, &dispatch, next, count),
        }
    }
}

/// Call the next handler in guest code: the call being made (the one
/// that raised, or `OTW_HandlerReturn64`) returns into it, with a frame
/// under `below` (the stack pointer the dispatch began at, under its
/// record and context) whose return address is `thunk`.
fn run_in_guest(ctx: &ApiContext, memory: &mut dyn GuestMemory, dispatch: Box<Dispatch>, next: Next, below: u64, thunk: u32, count: usize) -> ApiOutcome {
    let Next::Call(handler, args) = next else {
        return finish(ctx, memory, &dispatch, next, count);
    };
    let frame = handler_frame(below, args.len());
    let mut bytes = vec![0u8; 8 * (args.len().max(4) + 1)];
    bytes[..8].copy_from_slice(&(thunk as u64).to_le_bytes());
    for (index, arg) in args.iter().enumerate().skip(4) {
        bytes[8 + index * 8..16 + index * 8].copy_from_slice(&arg.to_le_bytes());
    }
    let _ = memory.write_bytes_at(frame, &bytes);
    let mut regs = registers::current(memory);
    regs.rip = handler;
    regs.gpr[4] = frame;
    // RCX, RDX, R8, R9.
    for (register, arg) in [1usize, 2, 8, 9].into_iter().zip(&args) {
        regs.gpr[register] = *arg;
    }
    if trace() {
        eprintln!("[eh64] {:?}: handler {handler:#x} in guest code, frame {frame:#x}", dispatch.stage);
    }
    let thread = memory.current_thread();
    ctx.shared.borrow_mut().seh.in_guest.push(InGuest { thread, frame, below, dispatch });
    registers::resume_at(memory, regs);
    ApiOutcome::new(0, count)
}

/// Where a handler called in guest code gets its frame: under `below`, as
/// a nested call would (a gap, then the return address, the 32-byte home
/// area and any further arguments), 8 off 16-byte alignment at entry.
fn handler_frame(below: u64, args: usize) -> u64 {
    let slots = args.max(4) as u64;
    ((below.wrapping_sub(0x80 + 8 * (slots + 1))) & !0xF).wrapping_sub(8)
}

/// A handler run in guest code returned (into `OTW_HandlerReturn64`):
/// the dispatch it belongs to takes its next step.
pub(super) fn handler_returned(ctx: &ApiContext, memory: &mut dyn GuestMemory, count: usize) -> ApiOutcome {
    let regs = registers::current(memory);
    let thread = memory.current_thread();
    let frame = regs.gpr[4].wrapping_sub(8);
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
    let (next, below) = match dispatch.advance(ctx, memory, Some(regs.gpr[0])) {
        // STATUS_NONCONTINUABLE_EXCEPTION: its first handler runs next,
        // under its record (#1431).
        Next::Reraise => reraise(ctx, memory, &mut dispatch, below),
        next => (next, below),
    };
    run_in_guest(ctx, memory, dispatch, next, below, thunk, count)
}

/// A dispatch whose handler runs in guest code.
#[derive(Clone, Debug)]
pub struct InGuest {
    pub(super) thread: u32,
    /// Where the handler's return address is (whole, as `below`: a stack
    /// above 4 GiB, #2006).
    pub(super) frame: u64,
    /// The stack pointer the dispatch began at.
    below: u64,
    dispatch: Box<Dispatch>,
}

/// The thread has gone on at `sp`: its dispatches in guest code whose
/// handlers' frames are under it are over (a handler unwound to a catch
/// above them, or went on there itself).
pub(super) fn forget_left(ctx: &ApiContext, thread: u32, sp: u64) {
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
pub(super) fn beyond_handler(ctx: &ApiContext, thread: u32, regs: &FullRegisters) -> Option<(Box<FullRegisters>, bool)> {
    let shared = ctx.shared.borrow();
    if shared.seh.handler_return != Some(regs.rip as u32) || regs.rip >> 32 != 0 {
        return None;
    }
    let frame = regs.gpr[4].wrapping_sub(8);
    shared.seh.in_guest.iter().rev().find(|d| d.thread == thread && d.frame == frame).map(|d| {
        let (beyond, unwound) = &d.dispatch.beyond;
        (registers::copy(beyond), *unwound)
    })
}

/// How a dispatch ends: on at the context (after the continue handlers),
/// or the process ends.
#[inline(never)]
fn finish(ctx: &ApiContext, memory: &mut dyn GuestMemory, dispatch: &Dispatch, next: Next, count: usize) -> ApiOutcome {
    match next {
        Next::Terminate(code) => {
            if code == dispatch.code {
                // "<program> has stopped working" (#28), unless the filter
                // reported it itself.
                if !dispatch.filter_took && !dispatch.nested {
                    super::super::werfault::report(ctx, memory, dispatch.record, dispatch.context);
                }
                report_unhandled(ctx, memory, dispatch.record, dispatch.context, code);
            }
            if dispatch.exits {
                if let Some(outcome) = exit_unwind(ctx, memory, dispatch, count) {
                    return outcome;
                }
            }
            ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: Some(code) }
        }
        Next::Guarded => {
            release(ctx, dispatch.pointers);
            let left = guard::leave(ctx, memory, dispatch.record, (registers::copy(&dispatch.beyond.0), dispatch.beyond.1));
            ApiOutcome { value: 0, wide: None, arg_count: count, exit_code: (!left).then_some(dispatch.code) }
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
                registers::resume_at(memory, registers::copy(&only.regs));
                return ApiOutcome::new(0, count);
            }
            let regs = ctx_read_at(memory, dispatch.context);
            // (An x64 thread's debug registers, #2348.)
            if !memory.is_arm64() {
                crate::kernel::debugregs::from_context(memory, dispatch.context, true);
            }
            registers::resume_at(memory, regs);
            ApiOutcome::new(0, count)
        }
    }
}

/// The top-level filter had its say (EXCEPTION_EXECUTE_HANDLER, or none
/// set): as the `__except` round the thread's start does on Windows, the
/// frames are unwound before the process ends, so `__finally` blocks and
/// the destructors of C++ frames run (`rtl1445.c` round 3's r3_uef and
/// r3_uef_default, round 4, #1573). Each frame's language handler with
/// UNW_FLAG_UHANDLER is called, innermost first, with the exception's own
/// record, its flags EXCEPTION_UNWINDING alone (Windows' 0x2, whatever
/// they were), the frame's own context and a TargetIp in NTDLL (the
/// thread start's `__except` block): an unwind to that frame, no exit
/// unwind. None when it reached the stack's end: the process ends with
/// the code. Otherwise how the thread goes on: an exception raised in a
/// handler is dispatched from there (it collides with this unwind; the
/// filter is asked again, and the process ends with that exception's
/// code after its own unwind, or a frame takes it), and a handler
/// answering other than ExceptionContinueSearch gets
/// STATUS_INVALID_DISPOSITION raised ([`invalid_disposition`]). A handler
/// that never returns keeps the thread, as on Windows (another thread's
/// ExitProcess ends the process, r4_hloop).
fn exit_unwind(ctx: &ApiContext, memory: &mut dyn GuestMemory, dispatch: &Dispatch, count: usize) -> Option<ApiOutcome> {
    let _ = memory.write_u32_at(dispatch.record + 4, EH_UNWINDING);
    let target = super::super::kernel32::import_thunk(ctx, "ntdll.dll", "RtlUserThreadStart").map(u64::from).unwrap_or(0);
    let (regs, unwound) = (registers::copy(&dispatch.beyond.0), dispatch.beyond.1);
    if trace() {
        eprintln!("[eh64] {:#010x}: the frames are unwound before the process ends", dispatch.code);
    }
    match walk_unwinding(ctx, memory, regs, unwound, Target::Frame(0), target, dispatch.record, true) {
        Walked::Done(..) => None,
        Walked::TookOver => Some(ApiOutcome::new(0, count)),
        Walked::Disposition(answer) => {
            if trace() {
                eprintln!("[eh64] a handler answered {answer:#x} unwinding: {STATUS_INVALID_DISPOSITION:#010x}");
            }
            Some(invalid_disposition(ctx, memory, dispatch, count))
        }
    }
}

/// A handler answered the exit unwind other than ExceptionContinueSearch:
/// STATUS_INVALID_DISPOSITION, raised from NTDLL (flags noncontinuable
/// and EXCEPTION_SOFTWARE_ORIGINATE, as every exception NTDLL raises on
/// x64 and ARM64, no parameters, no chained record) at the exception's
/// context, is dispatched as an exception raised inside the thread start's
/// handler: the vectored handlers, the frames (from the exception's again)
/// with EXCEPTION_NESTED_CALL, no filter, the continue handlers, then the
/// process ends with it (no second unwind), as on Windows (`rtl1445.c`
/// round 4, r4_hret0, #1573).
fn invalid_disposition(ctx: &ApiContext, memory: &mut dyn GuestMemory, dispatch: &Dispatch, count: usize) -> ApiOutcome {
    let address = super::super::kernel32::import_thunk(ctx, "ntdll.dll", "RtlUnwindEx").map(u64::from).unwrap_or(0);
    let flags = EH_NONCONTINUABLE | EH_SOFTWARE_ORIGINATE;
    let bytes = context64::record(STATUS_INVALID_DISPOSITION, flags, address, &[]);
    let (record, context) = place(ctx, memory, &bytes, &dispatch.beyond.0, dispatch.beyond.1);
    let mut raised = Dispatch::new(ctx, memory, record, context);
    raised.nested = true;
    run_nested(ctx, memory, raised, count)
}

#[inline(never)]
fn report_unhandled(ctx: &ApiContext, memory: &mut dyn GuestMemory, record: u64, context: u64, code: u32) {
    let at = rd64(memory, record + 0x10);
    eprintln!(
        "[eh] unhandled exception {code:#010x} at {at:#x}{}; this program has performed an illegal operation and will be shut down",
        module_offset(&ctx.modules.borrow(), at).map(|place| format!(" ({place})")).unwrap_or_default()
    );
    if std::env::var_os("OTW_TRACE_FAULTS").is_some() && !memory.is_arm64() {
        let regs = ctx_read_at(memory, context);
        let names =["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"];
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
fn module_offset(modules: &[super::super::LoadedModule], address: u64) -> Option<String> {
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
        .filter_map(|i| memory.read_u64_at(rsp + i * 8))
        .filter_map(|value| module_offset(&modules, value))
        .take(count)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The registers of the code that called the import being handled.
pub(super) fn caller(memory: &mut dyn GuestMemory) -> Box<FullRegisters> {
    let mut regs = registers::current(memory);
    if memory.is_arm64() {
        regs.arm64_pc = regs.arm64_x[30];
    } else {
        let rsp = regs.gpr[4];
        regs.rip = rd64(memory, rsp);
        regs.gpr[4] = rsp + 8;
    }
    regs
}

/// The context of a 64-bit process's RaiseException, called from the
/// program.
///
/// x64: as on Windows its Rip is an address in KERNELBASE (where
/// RaiseException called RtlRaiseException, `rtl1445.c` rounds 5 and 6,
/// #1591), the record's ExceptionAddress the same; KERNELBASE's code
/// there is a `ret` with no function table entry
/// ([`crate::kernel::memory::RAISE_SITE64`]), its Rsp the call's return
/// address, so that a virtual unwind (a leaf's, Rip = [Rsp]) reaches the
/// program's frame as Windows' does through RaiseException's own, and a
/// handler continuing it returns to the call. The other registers are
/// the call's.
///
/// ARM64 (`raise1703.c`, #1703): Pc and Lr are the same place in
/// KERNELBASE, there the end of a function with Windows' frame and a
/// function table entry ([`crate::kernel::memory::raise_arm64`]); the
/// frame is put on the stack, the thread's stack pointer under it: the
/// caller's Fp and Lr right under its Sp, Fp at them.
pub(super) fn raised_in_kernelbase(memory: &mut dyn GuestMemory) -> Box<FullRegisters> {
    let mut regs = registers::current(memory);
    if memory.is_arm64() {
        let record = regs.arm64_sp.wrapping_sub(16);
        let _ = memory.write_u64_at(record, regs.arm64_x[29]);
        let _ = memory.write_u64_at(record.wrapping_add(8), regs.arm64_x[30]);
        regs.arm64_sp = regs.arm64_sp.wrapping_sub(crate::kernel::memory::raise_arm64::RAISE_FRAME_ARM64);
        memory.set_full_registers(&regs);
        regs.arm64_x[29] = record;
        regs.arm64_x[30] = u64::from(crate::kernel::memory::RAISE_SITE64);
        regs.arm64_pc = regs.arm64_x[30];
        return regs;
    }
    regs.rip = u64::from(crate::kernel::memory::RAISE_SITE64);
    regs
}

/// Put a record and context below the current stack and move the stack
/// pointer under them, so that calls into handlers leave them intact.
/// Their whole addresses: a 64-bit program's stack may be above 4 GiB
/// (#2006).
pub(super) fn place(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    record: &[u8],
    regs: &FullRegisters,
    unwound_to_call: bool,
) -> (u64, u64) {
    let _ = ctx;
    let arm64 = memory.is_arm64();
    let mut current = registers::current(memory);
    let sp = reg_sp(arm64, &current);
    let base = sp.wrapping_sub(u64::from(0x200 + context64::RECORD_SIZE + ctx_size(arm64))) & !0xF;
    let record_va = base + 0x30;
    let context_va = (record_va + u64::from(context64::RECORD_SIZE) + 15) & !15;
    let _ = memory.write_bytes_at(record_va, record);
    ctx_write_at(memory, context_va, regs, unwound_to_call);
    set_reg_sp(arm64, &mut current, base);
    memory.set_full_registers(&current);
    (record_va, context_va)
}
