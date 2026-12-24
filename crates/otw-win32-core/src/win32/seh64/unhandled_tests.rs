//! Tests of the exception no frame takes: the top-level filter, the error mode and the continue handlers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;

#[test]
fn an_exception_no_frame_takes_goes_to_the_top_level_filter() {
    // The .NET runtime prints an unhandled exception from the filter
    // it set with SetUnhandledExceptionFilter.
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().unhandled_filter = 0x8800;
    let mut memory = Recorded::default();
    memory.write_u32(RECORD, 0xE043_4352).unwrap();
    let outcome = dispatch_and_finish(&ctx, &mut memory, RECORD.into(), 0x4000, 4);
    assert_eq!(outcome.exit_code, Some(0xE043_4352), "EXCEPTION_CONTINUE_SEARCH: the process ends");
    let (filter, args) = memory.calls.last().cloned().unwrap();
    assert_eq!(filter, 0x8800);
    assert_eq!(memory.read_u64(args[0] as u32), Some(RECORD as u64), "EXCEPTION_POINTERS");
    assert_eq!(memory.read_u64(args[0] as u32 + 8), Some(0x4000));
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
    assert_eq!(c_specific_handler(&ctx, &mut memory, RECORD.into(), 0x7000, 0x5000, DC.into()), 0);
    assert_eq!(memory.answers, [eh::EXCEPTION_CONTINUE_EXECUTION]);
    assert_eq!(memory.calls.len(), 1);
    assert_eq!(memory.calls[0].0, HIGH);
    let pointers = memory.calls[0].1;
    assert_eq!((memory.read_u64(pointers as u32), memory.read_u64(pointers as u32 + 8)), (Some(RECORD as u64), Some(0x5000)));
    // It searches on: no debugger, so EXCEPTION_EXECUTE_HANDLER (the
    // __except block runs and the process would end).
    let mut memory = CrtFrame::new(&ctx, 8, BASE + 0x600, 0);
    setup(&mut memory, 0x110, scope, 0);
    c_specific_handler(&ctx, &mut memory, RECORD.into(), 0x7000, 0x5000, DC.into());
    assert_eq!((memory.answers.as_slice(), memory.calls.len()), ([1].as_slice(), 1));
    // None set: the same, nothing called.
    ctx.shared.borrow_mut().unhandled_filter = 0;
    let mut memory = CrtFrame::new(&ctx, 8, BASE + 0x600, u32::MAX);
    setup(&mut memory, 0x110, scope, 0);
    c_specific_handler(&ctx, &mut memory, RECORD.into(), 0x7000, 0x5000, DC.into());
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
    let outcome = dispatch_and_finish(&ctx, &mut memory, RECORD.into(), 0x4000, 4);
    assert_eq!(outcome.exit_code, None);
    assert_eq!(calls(&memory), [0x5000, 0x6000, 0x6100]);
    // No frame takes it, the filter continues: the continue handlers too.
    let mut memory = Recorded { continuing: vec![0x8800], ..Default::default() };
    memory.write_u32(RECORD, 0xC000_0005).unwrap();
    let outcome = dispatch_and_finish(&ctx, &mut memory, RECORD.into(), 0x4000, 4);
    assert_eq!(outcome.exit_code, None);
    assert_eq!(calls(&memory), [0x5000, 0x5100, 0x8800, 0x6000, 0x6100, 0x6200]);
    // Each saw the same EXCEPTION_POINTERS.
    let pointers = memory.calls[0].1[0];
    assert!(memory.calls.iter().all(|call| call.1 == [pointers]));
    // The filter has the process end: no continue handler.
    let mut memory = Recorded::default();
    memory.write_u32(RECORD, 0xC000_0005).unwrap();
    let outcome = dispatch_and_finish(&ctx, &mut memory, RECORD.into(), 0x4000, 4);
    assert_eq!(outcome.exit_code, Some(0xC000_0005));
    assert_eq!(calls(&memory), [0x5000, 0x5100, 0x8800]);
}
