//! Tests of exceptions raised while unwinding: collided unwinds.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;

/// A 64-bit program's stack as the CPU runner keeps it for calls into
/// guest code: each call a level at the caller's stack pointer, the
/// callee entered with the sentinel as its return address. The
/// language handler runs as `__C_specific_handler`; termination
/// handlers and filters note what ran; the first call of `raiser`
/// raises E2 (or `raise`) from inside it (#437).
#[derive(Default)]
pub(super) struct Nested {
    pub(super) bytes: std::collections::BTreeMap<u32, u8>,
    pub(super) regs: FullRegisters,
    pub(super) resumed: Option<FullRegisters>,
    pub(super) levels: Vec<u64>,
    /// What ran: a filter (with the code it saw), a termination handler.
    pub(super) ran: Vec<(u64, u32)>,
    /// Each language handler call: (frame, record flags, scope index).
    pub(super) handled: Vec<(u64, u32, u32)>,
    /// The stack pointer of each call's DispatcherContext.ContextRecord.
    pub(super) contexts: Vec<u64>,
    pub(super) raiser: u64,
    pub(super) raised: bool,
    /// What `raiser` raises (E2 when None).
    pub(super) raise: Option<u32>,
    pub(super) filters: Vec<u64>,
    /// A filter's answer is EXCEPTION_CONTINUE_SEARCH for this code.
    pub(super) declines: Vec<(u64, u32)>,
    /// Vectored (continue) handlers: they note the exception, search on.
    pub(super) watchers: Vec<u64>,
    /// A language handler of its own (not `__C_specific_handler`): it
    /// notes each call and answers ExceptionContinueSearch, or
    /// `raw_unwinding` while unwinding.
    pub(super) raw: u64,
    pub(super) raw_unwinding: Option<u64>,
    /// Each of its calls: (record, DispatcherContext.TargetIp, the
    /// context record's Rip).
    pub(super) raw_calls: Vec<(u32, u64, u64)>,
    /// What it writes into its context record (offset, value) when it is
    /// the target of an unwind (EXCEPTION_TARGET_UNWIND), #2196.
    pub(super) raw_target_writes: Vec<(u32, u64)>,
    /// In order: each filter, vectored handler and raw handler call with
    /// the code and flags it saw, each termination handler's (0, 0).
    pub(super) log: Vec<(u64, u32, u32)>,
    /// The process ended inside a call (a nested exception's code).
    pub(super) exit: Option<u32>,
    /// Functions of the program the system calls back, run by `body`, and
    /// what they do (`timerproc_tests`).
    pub(super) bodies: Vec<u64>,
    pub(super) body: Option<fn(&mut Nested, &ApiContext, u64)>,
    pub(super) what: &'static str,
}

pub(super) const NESTED_HANDLER: u64 = BASE + 0x8000;
pub(super) const E1: u32 = 0xE000_0001;
pub(super) const E2: u32 = 0xE000_0002;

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
    fn callback_levels(&self) -> Vec<u64> {
        self.levels.clone()
    }
    fn stopping(&self) -> bool {
        self.exit.is_some()
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(func.into(), args)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let saved = self.regs.clone();
        let level = self.regs.gpr[4] as u32;
        self.levels.push(u64::from(level));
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
            c_specific_handler(&ctx, self, args[0], args[1], args[2], args[3])
        } else if func == self.raw && func != 0 {
            let record = args[0] as u32;
            let (code, flags) = (self.read_u32(record).unwrap(), self.read_u32(record + 4).unwrap());
            self.log.push((func, code, flags));
            let target = self.read_u64(args[3] as u32 + 0x20).unwrap();
            let context = self.read_u64(args[3] as u32 + 0x28).unwrap() as u32;
            let rip = self.read_u64(context + 0xF8).unwrap();
            self.raw_calls.push((record, target, rip));
            if flags & EH_TARGET_UNWIND != 0 {
                for (offset, value) in self.raw_target_writes.clone() {
                    self.write_u64(context + offset, value).unwrap();
                }
            }
            if flags & EH_UNWINDING != 0 { self.raw_unwinding.unwrap_or(1) } else { 1 }
        } else if self.filters.contains(&func) || self.watchers.contains(&func) {
            let record = self.read_u64(args[0] as u32).unwrap() as u32;
            let code = self.read_u32(record).unwrap();
            let flags = self.read_u32(record + 4).unwrap();
            self.log.push((func, code, flags));
            if self.watchers.contains(&func) {
                0
            } else {
                self.ran.push((func, code));
                u64::from(!self.declines.contains(&(func, code)))
            }
        } else if self.bodies.contains(&func) {
            if let Some(body) = self.body {
                body(self, &ctx, func);
            }
            0
        } else {
            self.ran.push((func, 0));
            self.log.push((func, 0, 0));
            if func == self.raiser && !self.raised {
                // RaiseException(E2) from inside the termination
                // handler: its caller is the sentinel.
                self.raised = true;
                let at = self.regs.gpr[4] as u32 - 8;
                self.write_u64(at, SENTINEL_BASE as u64).unwrap();
                self.regs.gpr[4] = at as u64;
                let code = self.raise.unwrap_or(E2);
                let outcome = call(&ctx, self, "RaiseException", &[code as u64, 0, 0, 0]).unwrap();
                self.exit = self.exit.or(outcome.exit_code);
            }
            0
        };
        self.levels.pop();
        self.regs = saved;
        // On at the callback's return in this very level: it ends.
        if let Some(regs) = self.resumed.take_if(|regs| regs.rip == u64::from(SENTINEL_BASE) && regs.gpr[4] < u64::from(level)) {
            return Some(regs.gpr[0]);
        }
        if self.resumed.is_some() || self.exit.is_some() {
            return None;
        }
        Some(result)
    }
}

/// An x64 image at BASE: functions (begin, end RVAs, scopes) each with
/// `sub rsp, 0x28` as its prolog and `__C_specific_handler` (at
/// NESTED_HANDLER) as its language handler.
fn x64_image(memory: &mut Nested, functions: &[(u32, u32, &[CScope])]) {
    let functions: Vec<_> = functions.iter().map(|&(begin, end, scopes)| (begin, end, NESTED_HANDLER, scopes)).collect();
    x64_image_with(memory, &functions);
}

/// `x64_image` with each function's language handler given.
pub(super) fn x64_image_with(memory: &mut Nested, functions: &[(u32, u32, u64, &[CScope])]) {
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
    for (i, &(begin, end, handler, scopes)) in functions.iter().enumerate() {
        let info = 0x6000 + i as u32 * 0x100;
        let entry = base + 0x5000 + i as u32 * 12;
        memory.write_u32(entry, begin).unwrap();
        memory.write_u32(entry + 4, end).unwrap();
        memory.write_u32(entry + 8, info).unwrap();
        // Version 1, UNW_FLAG_EHANDLER | UNW_FLAG_UHANDLER, a 4-byte
        // prolog, one code: UWOP_ALLOC_SMALL 0x28 at offset 4.
        memory.write_bytes(base + info, &[1 | (3 << 3), 4, 1, 0, 4, 0x42, 0, 0]).unwrap();
        memory.write_u32(base + info + 8, (handler - BASE) as u32).unwrap();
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
    // (RaiseException's records carry EXCEPTION_SOFTWARE_ORIGINATE, #1431.)
    let (dispatching, unwinding) = (EH_SOFTWARE_ORIGINATE, EH_SOFTWARE_ORIGINATE | EH_UNWINDING);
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
pub(super) fn collided_stack(memory: &mut Nested) -> (u64, u64, u64) {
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
    assert_eq!(visits, [EH_SOFTWARE_ORIGINATE, EH_SOFTWARE_ORIGINATE | EH_UNWINDING], "the innermost frame: E1's dispatch and E1's unwind, nothing of E2");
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
    ctx.shared.borrow_mut().seh.collided.push((u64::from(call_sp), Collided { context: context.into(), unwound: false, levels: vec![0x0090_0000], dc: dc.into() }));
    // The handler changes the record before the walk reaches it (CoreCLR
    // puts the resume frame's nonvolatile registers in before it calls
    // a catch): the walk goes on with the record as it is then.
    frame.gpr[5] = 0x0012_3450;
    ctx_write(&mut memory, context, &frame, false);
    memory.write_u64(call_sp - 0x200, SENTINEL_BASE as u64).unwrap();
    let mut regs = FullRegisters::default();
    regs.rip = SENTINEL_BASE as u64;
    let (mut unwound, mut levels, mut collided) = (true, vec![0x0090_0000, u64::from(call_sp), u64::from(call_sp - 0x200)], None);
    assert!(settle(&ctx, &mut memory, &mut regs, &mut unwound, &mut levels, &mut collided));
    assert_eq!((regs.rip, regs.gpr[4], unwound), (frame.rip, inner, false), "the frame being unwound");
    assert_eq!(regs.gpr[5], 0x0012_3450, "the unwind's context record as the handler left it");
    assert_eq!(levels, vec![0x0090_0000], "the unwind's own levels");
    assert_eq!(collided.map(|c| c.dc), Some(dc.into()));
    // From there the walk goes on out as usual.
    let step = step(&ctx, &mut memory, UNW_FLAG_UHANDLER, &regs, unwound, &mut levels).unwrap();
    assert_eq!((step.frame, step.next.rip, step.next.gpr[4]), (inner, BASE + 0x2015, middle));
}
