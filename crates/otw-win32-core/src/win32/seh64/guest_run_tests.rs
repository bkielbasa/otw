//! Tests of handlers run in guest code, and of a fault at address 0.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;

/// A 64-bit thread on the headless runner, where handlers run in
/// guest code (#478): the registers the call being made has, and where
/// it goes on. A nested call into guest code fails the test.
#[derive(Default)]
struct GuestRun {
    bytes: std::collections::BTreeMap<u32, u8>,
    regs: FullRegisters,
    resumed: Option<FullRegisters>,
    levels: Vec<u64>,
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
    fn callback_levels(&self) -> Vec<u64> {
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

/// Where an x64 RaiseException's record and context are (#1591).
const RAISE_SITE: u64 = crate::kernel::memory::RAISE_SITE64 as u64;

/// The thread going on at `at`, where KERNELBASE's code (as its image
/// has it, `kernel::memory::system_images64`) is a `ret`: where that
/// returns to, the stack popped.
fn returned(mut memory: GuestRun, at: &FullRegisters) -> FullRegisters {
    let images = crate::kernel::memory::system_images64();
    let (base, size, bytes) = &images[2];
    let offset = at.rip.checked_sub(u64::from(*base)).filter(|&o| o < u64::from(*size)).expect("in KERNELBASE's image") as usize;
    assert_eq!(bytes.get(offset), Some(&0xC3), "a ret at {:#x}", at.rip);
    let mut after = at.clone();
    after.rip = memory.read_u64(at.gpr[4] as u32).unwrap();
    after.gpr[4] += 8;
    after
}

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
    // continues, then on at the context: KERNELBASE's `ret` to the
    // caller of RaiseException (#1591).
    let (called, end, memory) = dispatched(&[0x5000, 0x6100]);
    assert_eq!(called.iter().map(|c| c.0).collect::<Vec<_>>(), [0x5000, 0x6000, 0x6100]);
    let end = end.expect("goes on");
    assert_eq!((end.rip, end.gpr[4], end.gpr[3]), (RAISE_SITE, SP, 0xB3));
    assert_eq!(returned(memory, &end).rip, CALLER);
    // Each saw the same EXCEPTION_POINTERS in RCX.
    let pointers = called[0].1[0];
    assert!(called.iter().all(|c| c.1[0] == pointers));
    // The filter continues.
    let (called, end, memory) = dispatched(&[0x8800]);
    assert_eq!(called.iter().map(|c| c.0).collect::<Vec<_>>(), [0x5000, 0x5100, 0x8800, 0x6000, 0x6100, 0x6200]);
    assert_eq!(returned(memory, &end.unwrap()).rip, CALLER);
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
    let shapes = core::cell::RefCell::new(Vec::<(u32, u32, u32)>::new());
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
                shapes.borrow_mut().push((code, rd32(memory, record as u64 + 4), rd32(memory, record as u64 + 0x18)));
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
    // Windows' records (#1446): flags 0x80, EXCEPTION_SOFTWARE_ORIGINATE.
    let windows = include_str!("../testdata/wait1382-windows.txt");
    let record = |case: &str, nth: &str| -> (u32, u32, u32) {
        let line = windows.lines().find(|l| l.starts_with(&format!("x64 dbg {case} #{nth}:"))).unwrap();
        let word = |key: &str| line.split(' ').skip_while(|w| *w != key).nth(1).unwrap().to_string();
        (u32::from_str_radix(word("code").trim_start_matches("0x"), 16).unwrap(), word("flags").parse().unwrap(), word("n").parse().unwrap())
    };
    assert_eq!(*shapes.borrow(), [record("ods_a", "1"); 2], "A's two handlers");
    shapes.borrow_mut().clear();
    assert_eq!(seen, [(0x5000, ANSI_C, thunk, SP, b"Hi".to_vec()), (0x5100, ANSI_C, thunk, SP, b"Hi".to_vec())]);
    assert_eq!(made, 2);
    // W: the wide exception, and as nobody continued it the ANSI one.
    let (seen, made, thunk) = said("OutputDebugStringW", &[]);
    let wide_ansi = [record("ods_w", "1"), record("ods_w", "2")];
    assert_eq!(*shapes.borrow(), [wide_ansi[0], wide_ansi[0], wide_ansi[1], wide_ansi[1]], "W's wide, then ANSI");
    assert_eq!(wide_ansi[0].1, 0x80);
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

#[test]
fn a_noncontinuable_exception_continued_in_guest_code_raises_round_after_round_without_nesting() {
    // A frame's handler, run in guest code, continues a noncontinuable
    // exception (#1431): STATUS_NONCONTINUABLE_EXCEPTION, its first
    // handler run under its record; the handler continuing each, until
    // the stack is used up. Each round a step from OTW_HandlerReturn64,
    // never a dispatch inside another.
    let mut ctx = guest_ctx();
    ctx.image_base = BASE as u32;
    let mut memory = raising();
    module_with_a_handler(&mut memory);
    memory.write_u64(SP as u32, BASE + 0x1050).unwrap();
    let outcome = call(&ctx, &mut memory, "RaiseException", &[0xE000_1431, 1, 0, 0]).unwrap();
    let mut seen = Vec::new();
    let (called, end) = run_handlers(&ctx, &mut memory, outcome, &mut |_, memory, handler, args| {
        assert_eq!(handler, BASE + 0x1800);
        let record = args[0] as u32;
        seen.push((memory.read_u32(record).unwrap(), memory.read_u32(record + 4).unwrap(), memory.read_u64(record + 8).unwrap(), memory.regs.gpr[4]));
        assert_eq!(ctx.shared.borrow().seh.in_guest.len(), 1, "the round before is over");
        0
    });
    assert_eq!(end, Err(0xC000_0005), "the stack used up");
    assert!(called.len() > 100, "{} rounds", called.len());
    assert_eq!((seen[0].0, seen[0].1), (0xE000_1431, 0x81));
    assert!(seen[1..].iter().all(|&(code, flags, chain, _)| (code, flags, chain) == (0xC000_0025, 0x81, 0)));
    assert!(seen.windows(2).all(|w| w[0].3 - w[1].3 == u64::from(NONCONTINUABLE_ROUND_64)), "each round 3312 bytes further down");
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
    levels: Vec<u64>,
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
    fn callback_levels(&self) -> Vec<u64> {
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
        self.levels.push(level);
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
            levels: vec![API_CALL],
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
    memory.levels = vec![API_CALL];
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

/// What a vectored handler sees of an x64 raise: the record's
/// ExceptionAddress, the context's Rip and Rsp, and where a virtual
/// unwind of the context goes (RtlLookupFunctionEntry, then
/// RtlVirtualUnwind or a leaf's Rip = [Rsp]), as `rtl1445.c` round 6's
/// handler does.
fn seen_raising(name: &str, args: &[u64]) -> (u64, u64, u64, (u64, u64)) {
    let ctx = guest_ctx();
    ctx.shared.borrow_mut().nt.vectored = vec![(1, 0x5000)];
    let mut memory = raising();
    let outcome = call(&ctx, &mut memory, name, args).unwrap();
    let mut seen = None;
    let (called, end) = run_handlers(&ctx, &mut memory, outcome, &mut |ctx, memory, _, args| {
        let (record, context) = (rd64(memory, args[0]) as u32, rd64(memory, args[0] + 8) as u32);
        let at = ctx_read(memory, context);
        let entry = call(ctx, memory, "RtlLookupFunctionEntry", &[at.rip, 0, 0]).unwrap().value;
        assert_eq!(entry, 0, "no function table entry at {:#x}", at.rip);
        let unwound = (rd64(memory, at.gpr[4]), at.gpr[4] + 8);
        seen = Some((rd64(memory, u64::from(record) + 0x10), at.rip, at.gpr[4], unwound));
        0xFFFF_FFFF
    });
    assert_eq!(called.len(), 1);
    let (address, rip, rsp, unwound) = seen.unwrap();
    // Continued, the call returns to its caller.
    let end = end.expect("goes on");
    let back = if end.rip == RAISE_SITE { returned(memory, &end) } else { end };
    assert_eq!((back.rip, back.gpr[4], back.gpr[3]), (CALLER, SP + 8, 0xB3), "{name}");
    (address, rip, rsp, unwound)
}

/// The module `rtl1445.c` names for an address: KERNELBASE.dll for
/// KERNELBASE's image, the program's for the caller.
fn module_named(address: u64) -> &'static str {
    use crate::kernel::memory::{KERNELBASE_HANDLE64, KERNELBASE_SIZE64};
    if (u64::from(KERNELBASE_HANDLE64)..u64::from(KERNELBASE_HANDLE64 + KERNELBASE_SIZE64)).contains(&address) {
        "KERNELBASE.dll"
    } else if address == CALLER {
        "rtl1445-x64.exe"
    } else {
        "none"
    }
}

/// #1591: an x64 RaiseException's ExceptionAddress and context Rip are
/// one address in KERNELBASE.dll (`wait1382.c` round 4's `x64 dbg
/// raise0`, `rtl1445.c` rounds 5 and 6), from where a virtual unwind
/// reaches the program's call (Windows: RaiseException's frame, its
/// unwound Rip the return address in the program); RtlRaiseException's
/// and a fault's are the program's (`rtl1445.c` round 6: a record's
/// ExceptionAddress of 0 or 0x5678 becomes the caller's return address).
#[test]
fn an_x64_raise_exceptions_address_and_context_are_kernelbases_and_unwind_to_the_call() {
    let windows = include_str!("../testdata/rtl1445-round6-x64-windows.txt");
    let line = |case: &str| windows.lines().find(|l| l.starts_with(&format!("{case} veh:"))).unwrap();
    let word = |line: &str, key: &str| line.split(' ').skip_while(|w| *w != key).nth(1).unwrap().to_string();
    let dbg = include_str!("../testdata/wait1382-windows.txt").lines().find(|l| l.starts_with("x64 dbg raise0 #1:")).unwrap();
    assert!(dbg.ends_with("addr KERNELBASE.dll chain 0"), "{dbg}");

    let (address, rip, rsp, (unwound, unwound_sp)) = seen_raising("RaiseException", &[0xE000_1445, 0, 0, 0]);
    let kb = line("r6_kb64");
    assert_eq!((module_named(address), module_named(rip), u8::from(address == rip)), (&*word(kb, "addr"), &*word(kb, "rip"), word(kb, "same").parse().unwrap()));
    assert_eq!(rip, RAISE_SITE);
    assert_eq!(rsp, SP, "the call's return address under it");
    // Windows unwinds into the program; OTW's leaf to the call's return.
    assert!(word(kb, "unwound").starts_with("rtl1445-x64.exe"), "{kb}");
    assert_eq!((unwound, unwound_sp), (CALLER, SP + 8));

    const RECORD: u32 = 0x7_0000;
    for (case, given) in [("r6_rtl64_0", 0u64), ("r6_rtl64_g", 0x5678)] {
        let mut record = crate::kernel::context64::record(0xE000_1445, 0, given, &[]);
        record.resize(crate::kernel::context64::RECORD_SIZE as usize, 0);
        let ctx = guest_ctx();
        ctx.shared.borrow_mut().nt.vectored = vec![(1, 0x5000)];
        let mut memory = raising();
        memory.write_bytes(RECORD, &record).unwrap();
        let outcome = call(&ctx, &mut memory, "RtlRaiseException", &[RECORD as u64]).unwrap();
        let mut seen = None;
        let (_, end) = run_handlers(&ctx, &mut memory, outcome, &mut |_, memory, _, args| {
            let (record, context) = (rd64(memory, args[0]), rd64(memory, args[0] + 8) as u32);
            seen = Some((rd64(memory, record + 0x10), ctx_read(memory, context).rip));
            0xFFFF_FFFF
        });
        let (address, rip) = seen.unwrap();
        let rtl = line(case);
        assert_eq!((module_named(address), module_named(rip), u8::from(address == rip)), (&*word(rtl, "addr"), &*word(rtl, "rip"), word(rtl, "same").parse().unwrap()), "{case}");
        assert_eq!(end.unwrap().rip, CALLER, "{case}");
    }
}

/// #2735: an x64 RtlRaiseException writes `ExceptionFlags | 0x80` and the
/// call's return address into the caller's own `EXCEPTION_RECORD` before
/// dispatching, so both a handler and the caller after continuation see them
/// (`raise1703.c`, Server 2025 x64 and Windows 11 ARM64).
#[test]
fn an_x64_rtl_raise_exception_leaves_its_flags_and_return_address_in_the_callers_record() {
    const CALLER_RECORD: u32 = 0x7_0000;
    const CHAINED: u64 = 0x7_0100;
    let windows = include_str!("../testdata/raise1703-windows.txt");
    let place_name = |at: u64| match at {
        0 => "0",
        0x5678 => "given",
        CALLER => "raiser",
        _ => "none",
    };

    for (case, given, initial_flags, chain) in [
        ("rtl_0_go", 0u64, 0u32, 0u64),
        ("rtl_given_go", 0x5678, 0, 0),
        ("rtl_chain_go", 0x5678, 1, CHAINED),
    ] {
        let mut record = crate::kernel::context64::record(0xE000_1703, initial_flags, given, &[0x11, 0x22]);
        record[8..16].copy_from_slice(&chain.to_le_bytes());
        record.resize(crate::kernel::context64::RECORD_SIZE as usize, 0);
        let ctx = guest_ctx();
        ctx.shared.borrow_mut().nt.vectored = vec![(1, 0x5000)];
        let mut memory = raising();
        memory.write_bytes(CALLER_RECORD, &record).unwrap();

        let outcome = call(&ctx, &mut memory, "RtlRaiseException", &[u64::from(CALLER_RECORD)]).unwrap();
        let mut during_handler = None;
        let (_, end) = run_handlers(&ctx, &mut memory, outcome, &mut |_, memory, _, _| {
            during_handler = Some((
                rd32(memory, u64::from(CALLER_RECORD) + 4),
                rd64(memory, u64::from(CALLER_RECORD) + 0x10),
            ));
            0xFFFF_FFFF
        });
        let expected_flags = initial_flags | EH_SOFTWARE_ORIGINATE;
        assert_eq!(during_handler, Some((expected_flags, CALLER)), "{case}: caller's record while handler runs");

        let back = end.expect("goes on");
        assert_eq!((back.rip, back.gpr[4]), (CALLER, SP + 8), "{case}");
        let left_flags = rd32(&mut memory, u64::from(CALLER_RECORD) + 4);
        let left_addr = rd64(&mut memory, u64::from(CALLER_RECORD) + 0x10);
        assert_eq!(rd32(&mut memory, u64::from(CALLER_RECORD)), 0xE000_1703, "{case}: code untouched");
        assert_eq!(rd64(&mut memory, u64::from(CALLER_RECORD) + 8), chain, "{case}: chain untouched");
        assert_eq!(rd32(&mut memory, u64::from(CALLER_RECORD) + 0x18), 2, "{case}: params count untouched");
        assert_eq!(
            (rd64(&mut memory, u64::from(CALLER_RECORD) + 0x20), rd64(&mut memory, u64::from(CALLER_RECORD) + 0x28)),
            (0x11, 0x22),
            "{case}: params untouched"
        );
        if case != "rtl_chain_go" {
            let line = format!("{case} returned: record flags 0x{left_flags:X} addr {} sp +0 fp +0", place_name(left_addr));
            let expected = windows.lines().find(|l| l.starts_with(&format!("{case} returned:"))).unwrap();
            assert_eq!(line, expected, "{case}");
        } else {
            assert_eq!((left_flags, left_addr), (0x81, CALLER), "{case}");
        }
    }
}
