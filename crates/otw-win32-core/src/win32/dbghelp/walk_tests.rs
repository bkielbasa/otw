//! StackWalk64, StackWalkEx, SymFunctionTableAccess64 and
//! RtlCaptureStackBackTrace against Windows' answers (`dbg1613.c`, run
//! 51344621535): the relations between a walk's frames, on stacks laid
//! out by hand.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::memory::Registers;
use crate::win32::dbghelp::test_support::{call, image, measured, process, Memory, EXPORTS, ME, PROGRAM, X64, X86};

const FRAME: u64 = 0x9000;
const CONTEXT: u64 = 0xA000;

fn frame(memory: &Memory) -> [u64; 4] {
    [ADDR_PC, ADDR_RETURN, ADDR_FRAME, ADDR_STACK].map(|at| memory.u64_at(FRAME + at))
}

fn params(memory: &Memory) -> [u64; 4] {
    core::array::from_fn(|i| memory.u64_at(FRAME + PARAMS + i as u64 * 8))
}

// ── 32-bit: the frame pointers ──────────────────────────────────────────

const EBP3: u64 = 0x7_F000;
const EBP2: u64 = 0x7_F040;
const EBP1: u64 = 0x7_F080;
const ESP3: u64 = 0x7_EFF8;
const IN_F3: u64 = PROGRAM + 0x1330;
const RET_F2: u64 = PROGRAM + 0x1320;
const RET_F1: u64 = PROGRAM + 0x1308;
const RET_MAIN: u64 = PROGRAM + 0x1010;

/// walk_f1 -> walk_f2 -> walk_f3, each with its frame pointer; walk_f1's
/// caller's saved EBP 0.
fn x86_stack(memory: &mut Memory) {
    for (ebp, saved, ret) in [(EBP3, EBP2, RET_F2), (EBP2, EBP1, RET_F1), (EBP1, 0, RET_MAIN)] {
        memory.put32(ebp, saved as u32);
        memory.put32(ebp + 4, ret as u32);
    }
    for i in 0..4 {
        memory.put32(EBP3 + 8 + i * 4, 0x30 + i as u32);
        memory.put32(EBP2 + 8 + i * 4, 0x20 + i as u32);
    }
}

fn start_x86(memory: &mut Memory) {
    memory.put(FRAME, &[0; 272]);
    memory.put64(FRAME + ADDR_PC, IN_F3);
    memory.put64(FRAME + ADDR_FRAME, EBP3);
    memory.put64(FRAME + ADDR_STACK, ESP3);
}

#[test]
fn a_32_bit_walk_follows_the_frame_pointers_and_moves_the_context() {
    let (ctx, mut memory) = process(false);
    x86_stack(&mut memory);
    start_x86(&mut memory);
    let walk = |ctx: &ApiContext, memory: &mut Memory| call(ctx, memory, "StackWalk64", &[0x14C, ME, 0xFFFF_FFFE, FRAME, CONTEXT, 0, 0, 0, 0]);
    assert_eq!(walk(&ctx, &mut memory), (1, 0));
    assert_eq!(frame(&memory), [IN_F3, RET_F2, EBP3, ESP3], "the frame given, its return above the saved EBP");
    assert_eq!(params(&memory), [0x30, 0x31, 0x32, 0x33], "the four slots above the return address");
    assert_eq!(memory.u32_at(FRAME + VIRTUAL), 1);
    assert_eq!([ADDR_PC, ADDR_RETURN].map(|at| memory.u32_at(FRAME + at + 12)), [3, 3], "AddrModeFlat");
    assert_eq!((memory.u32_at(CONTEXT + X86_EIP), memory.u32_at(CONTEXT + X86_EBP), memory.u32_at(CONTEXT + X86_ESP)), (IN_F3 as u32, EBP3 as u32, ESP3 as u32));
    assert_eq!(walk(&ctx, &mut memory), (1, 0));
    assert_eq!(frame(&memory), [RET_F2, RET_F1, EBP2, EBP3 + 8], "the caller: its stack 8 above the frame before");
    assert_eq!(params(&memory), [0x20, 0x21, 0x22, 0x23]);
    assert_eq!((memory.u32_at(CONTEXT + X86_EIP), memory.u32_at(CONTEXT + X86_EBP), memory.u32_at(CONTEXT + X86_ESP)), (RET_F2 as u32, EBP2 as u32, (EBP3 + 8) as u32));
    assert_eq!(walk(&ctx, &mut memory).0, 1);
    assert_eq!(frame(&memory), [RET_F1, RET_MAIN, EBP1, EBP2 + 8]);
    assert_eq!(walk(&ctx, &mut memory).0, 1);
    assert_eq!(frame(&memory), [RET_MAIN, 0, 0, EBP1 + 8], "a saved EBP of 0: the last frame");
    let last = frame(&memory);
    assert_eq!(walk(&ctx, &mut memory), (0, 0));
    assert_eq!(frame(&memory), last, "left as it was");
    for line in [
        "StackWalk64 #0 -> 1 err=487 pc=f3+ ret=f2+ pcmode=3 retmode=3 ctxpc=pc ctxsp=stack frame-stack=8 frame-ctxfp=same stack-ctxsp=0 far=0 virtual=1 functable=0 params0=0 kdhelp_thread=0",
        "  between: stack-prevframe=8 stack-prevstack=12 prevret=pc prevparams=home",
        "StackWalk64 #9 -> 0 err=0 pc=ntdll.dll ret=0 pcmode=3 retmode=3 ctxpc=pc ctxsp=stack frame-stack=8 frame-ctxfp=same stack-ctxsp=0 far=0 virtual=1 functable=0 params0=set kdhelp_thread=0",
    ] {
        assert!(measured(X86, line), "{line}");
    }
}

#[test]
fn a_32_bit_walk_from_nothing_says_true_with_a_partial_copy() {
    let (ctx, mut memory) = process(false);
    memory.put(FRAME, &[0; 272]);
    assert_eq!(call(&ctx, &mut memory, "StackWalk64", &[0x14C, ME, 0, FRAME, CONTEXT, 0, 0, 0, 0]), (1, 299));
    assert_eq!(frame(&memory), [0; 4]);
    assert_eq!(memory.u32_at(FRAME + VIRTUAL), 1);
    // (stack-ctxsp: 0 less the context's stack pointer, which varies.)
    assert!(X86.lines().any(|l| l.starts_with("StackWalk64-zero #0 -> 1 err=299 pc=0 ret=0 pcmode=0 retmode=0 ctxpc=f3+ ctxsp=other frame-stack=0 frame-ctxfp=other stack-ctxsp=-") && l.ends_with(" far=0 virtual=1 functable=0 params0=0 kdhelp_thread=0")));
    // Another machine's walk: FALSE, no error.
    assert_eq!(call(&ctx, &mut memory, "StackWalk64", &[0x1234, ME, 0, FRAME, CONTEXT, 0, 0, 0, 0]), (0, 0));
    assert!(measured(X86, "StackWalk64 machine=0x1234 -> 0 err=0"));
}

// ── 64-bit: the unwind data ─────────────────────────────────────────────

const RSP0: u64 = 0x7_F000;
const RSP1: u64 = RSP0 + 0x30;
const RSP2: u64 = RSP1 + 0x30;
const IN_F2: u64 = PROGRAM + 0x1150;
const RET_IN_F1: u64 = PROGRAM + 0x1050;

/// Two functions (f1 0x1000.., f2 0x1100..) that reserve 0x28 bytes
/// each; f2 at 0x1150 called from f1, f1 returning to 0 (a thread's end).
fn x64_process() -> (ApiContext, Memory) {
    let (ctx, mut memory) = process(true);
    image(&mut memory, PROGRAM, true, EXPORTS, &[[0x1000, 0x1100, 0x2000], [0x1100, 0x1200, 0x2000]]);
    // UNWIND_INFO: version 1, a prolog of 4, one code: UWOP_ALLOC_SMALL 0x28.
    memory.put(PROGRAM + 0x2000, &[0x01, 0x04, 0x01, 0x00, 0x04, 0x42, 0, 0]);
    memory.put64(RSP0 + 0x28, RET_IN_F1);
    memory.put64(RSP1 + 0x28, 0);
    for i in 0..4 {
        memory.put64(RSP1 + i * 8, 0x11 * (i + 1));
    }
    (ctx, memory)
}

fn start_x64(memory: &mut Memory) {
    let mut regs = FullRegisters::default();
    regs.rip = IN_F2;
    regs.gpr[4] = RSP0;
    context64::write(memory, CONTEXT as u32, &regs);
    memory.put(FRAME, &[0; 272]);
    memory.put32(FRAME + FRAME_EX_SIZE, STACKFRAME_EX_SIZE);
}

#[test]
fn a_64_bit_walk_unwinds_the_context_frame_by_frame() {
    for ex in [false, true] {
        let (ctx, mut memory) = x64_process();
        start_x64(&mut memory);
        let name = if ex { "StackWalkEx" } else { "StackWalk64" };
        let walk = |ctx: &ApiContext, memory: &mut Memory| call(ctx, memory, name, &[0x8664, ME, 0xFFFF_FFFF_FFFF_FFFE, FRAME, CONTEXT, 0, 0, 0, 0, 0]);
        assert_eq!(walk(&ctx, &mut memory), (1, 0));
        assert_eq!(frame(&memory), [IN_F2, RET_IN_F1, RSP1 - 16, RSP0], "{name}: AddrFrame 16 below the caller's stack");
        assert_eq!(params(&memory), [0x11, 0x22, 0x33, 0x44], "the home slots above the return address");
        assert_eq!(memory.u32_at(FRAME + VIRTUAL), 1);
        let regs = context64::read(&mut memory, CONTEXT as u32);
        assert_eq!((regs.rip, regs.gpr[4]), (IN_F2, RSP0), "the first frame: the context as it is");
        if ex {
            assert_eq!(memory.u32_at(FRAME + INLINE_FRAME_CONTEXT) & 0xFFFF, 0x0100);
        }
        assert_eq!(walk(&ctx, &mut memory), (1, 0));
        assert_eq!(frame(&memory), [RET_IN_F1, 0, RSP2 - 16, RSP1]);
        let regs = context64::read(&mut memory, CONTEXT as u32);
        assert_eq!((regs.rip, regs.gpr[4]), (RET_IN_F1, RSP1), "the context unwound to the caller");
        if ex {
            assert_eq!(memory.u32_at(FRAME + INLINE_FRAME_CONTEXT) & 0xFFFF, 0x8100);
        }
        assert_eq!(walk(&ctx, &mut memory), (0, 0), "after a frame returning to 0");
        assert_eq!(frame(&memory)[0], RET_IN_F1);
    }
    for line in [
        "StackWalk64 #1 -> 1 err=0 pc=f3+ ret=f2+ pcmode=3 retmode=3 ctxpc=pc ctxsp=stack frame-stack=32 frame-ctxfp=other stack-ctxsp=0 far=0 virtual=1 functable=0 params0=set kdhelp_thread=0",
        "  between: stack-prevframe=16 stack-prevstack=48 prevret=pc prevparams=home",
        "StackWalk64 #8 -> 1 err=0 pc=ntdll.dll ret=0 pcmode=3 retmode=3 ctxpc=pc ctxsp=stack frame-stack=64 frame-ctxfp=other stack-ctxsp=0 far=0 virtual=1 functable=0 params0=0 kdhelp_thread=0",
        "StackWalk64 #9 -> 0 err=0 pc=ntdll.dll ret=0 pcmode=3 retmode=3 ctxpc=pc ctxsp=stack frame-stack=64 frame-ctxfp=other stack-ctxsp=0 far=0 virtual=1 functable=0 params0=0 kdhelp_thread=0",
        "StackWalk64-zero #0 -> 1 err=0 pc=probe+ ret=f3+ pcmode=3 retmode=3 ctxpc=pc ctxsp=stack frame-stack=1920 frame-ctxfp=other stack-ctxsp=0 far=0 virtual=1 functable=0 params0=set kdhelp_thread=0",
        "StackWalkEx size=12 -> 0 err=0",
    ] {
        assert!(measured(X64, line), "{line}");
    }
    // A 64-bit walk starts from the context whatever the frame says.
    let (ctx, mut memory) = x64_process();
    start_x64(&mut memory);
    memory.put64(FRAME + ADDR_PC, 0x1234);
    assert_eq!(call(&ctx, &mut memory, "StackWalk64", &[0x8664, ME, 0, FRAME, CONTEXT, 0, 0, 0, 0]).0, 1);
    assert_eq!(frame(&memory)[0], IN_F2);
    // StackWalkEx takes only its own size.
    memory.put(FRAME, &[0; 272]);
    memory.put32(FRAME + FRAME_EX_SIZE, 12);
    assert_eq!(call(&ctx, &mut memory, "StackWalkEx", &[0x8664, ME, 0, FRAME, CONTEXT, 0, 0, 0, 0, 0]), (0, 0));
}

#[test]
fn sym_function_table_access_gives_a_copy_of_the_entry() {
    let (ctx, mut memory) = x64_process();
    assert_eq!(call(&ctx, &mut memory, "SymFunctionTableAccess64", &[ME, IN_F2]), (0, 6), "no session");
    call(&ctx, &mut memory, "SymInitialize", &[ME, 0, 1]);
    let (copy, error) = call(&ctx, &mut memory, "SymFunctionTableAccess64", &[ME, IN_F2]);
    assert_eq!(error, 0);
    assert!(copy != 0 && copy != PROGRAM + 0x3800 + 12, "a copy, not the image's own");
    assert_eq!([0, 4, 8].map(|o| memory.u32_at(copy + o)), [0x1100, 0x1200, 0x2000]);
    assert_eq!(call(&ctx, &mut memory, "SymFunctionTableAccess64", &[ME, PROGRAM + 0x1300]), (0, 487), "a leaf: none");
    assert_eq!(call(&ctx, &mut memory, "SymFunctionTableAccess64", &[ME, 0x10]), (0, 487));
    assert!(measured(X64, "SymFunctionTableAccess64 walk_f2+2 -> set err=0 rtl=set same_as_rtl=1 copy=1"));
    assert!(measured(X64, "  entry in image=0"));
    assert!(measured(X64, "SymFunctionTableAccess64 alpha -> 0 err=487 same_as_rtl=0 copy=0"));
    // A 32-bit process: no FPO data without a PDB.
    let (ctx, mut memory) = process(false);
    call(&ctx, &mut memory, "SymInitialize", &[ME, 0, 1]);
    assert_eq!(call(&ctx, &mut memory, "SymFunctionTableAccess64", &[ME, PROGRAM + 0x1010]), (0, 487));
    assert!(measured(X86, "SymFunctionTableAccess64 alpha -> 0 err=487"));
}

#[test]
fn rtl_capture_stack_back_trace_starts_at_its_callers_return_address() {
    let (ctx, mut memory) = x64_process();
    let mut regs = FullRegisters::default();
    regs.gpr[4] = RSP0 - 8;
    memory.put64(RSP0 - 8, IN_F2);
    memory.full = Some(regs);
    let count = capture_back_trace(&ctx, &mut memory, 0, 64, 0xB000, 0xB800);
    assert_eq!(count, 2);
    assert_eq!((memory.u64_at(0xB000), memory.u64_at(0xB008)), (IN_F2, RET_IN_F1));
    assert_eq!(memory.u32_at(0xB800), (IN_F2 + RET_IN_F1) as u32, "the hash: their sum");
    assert_eq!(capture_back_trace(&ctx, &mut memory, 1, 1, 0xC000, 0), 1);
    assert_eq!(memory.u64_at(0xC000), RET_IN_F1);
    assert_eq!(capture_back_trace(&ctx, &mut memory, 0, 0, 0xC000, 0xB800), 0);
    assert_eq!(capture_back_trace(&ctx, &mut memory, 100, 10, 0xC000, 0xB800), 0);
    for line in ["RtlCaptureStackBackTrace(0,64) -> 9 hash=sum", "RtlCaptureStackBackTrace(2,2) -> 2 first=f2+", "RtlCaptureStackBackTrace(0,0) -> 0", "RtlCaptureStackBackTrace(100,10) -> 0"] {
        assert!(measured(X64, line), "{line}");
    }

    // 32-bit: the return address on top of the stack, then the EBP chain.
    let (ctx, mut memory) = process(false);
    x86_stack(&mut memory);
    memory.put32(0x7_EFF0, IN_F3 as u32);
    memory.registers = Some(Registers { esp: 0x7_EFF0, ebp: EBP3 as u32, ..Default::default() });
    assert_eq!(capture_back_trace(&ctx, &mut memory, 0, 64, 0xB000, 0xB800), 4);
    let frames: Vec<u32> = (0..4).map(|i| memory.u32_at(0xB000 + i * 4)).collect();
    assert_eq!(frames, [IN_F3, RET_F2, RET_F1, RET_MAIN].map(|a| a as u32));
    assert_eq!(memory.u32_at(0xB800), frames.iter().fold(0u32, |sum, &f| sum.wrapping_add(f)));
    assert!(measured(X86, "RtlCaptureStackBackTrace(0,64) -> 10 hash=sum"));
}
