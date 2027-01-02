//! An exception of a 64-bit program whose stack is above 4 GiB (#2006):
//! the 64-bit MSYS2 runtime's thread stacks are at 0x6_0000_0000, whose
//! low half is 0. The dispatch places the EXCEPTION_RECORD and the CONTEXT
//! under the stack pointer, hands them and the dispatcher context to the
//! handlers, and RtlUnwindEx, a long jump and __C_specific_handler read and
//! write them, all at their whole addresses: cut, they went to the low
//! 64 KiB and the handlers got pointers to nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::test_support::{module_with_a_handler, BASE};
use super::*;
use crate::win32::nt6::testing::High;

/// A thread stack above 4 GiB with a low half of 0.
const STACK: u64 = 0x6_0000_0000;
/// The stack pointer of the call that raises.
const SP: u64 = STACK + 0x8000;

/// A thread of a 64-bit program: its memory, its registers, the handlers
/// called (each answering `verdict`) and where it was resumed.
struct Thread {
    m: High,
    regs: FullRegisters,
    calls: Vec<(u64, Vec<u64>)>,
    verdict: u64,
    resumed: Option<FullRegisters>,
}

impl GuestMemory for Thread {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.m.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        self.m.read_bytes_at(va, len)
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        self.m.write_bytes_at(va, bytes)
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.calls.push((func, args.to_vec()));
        Some(self.verdict)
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
}

fn program() -> (ApiContext, Thread) {
    let ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = true;
    ctx.modules.borrow_mut().push(crate::win32::LoadedModule { name: "msys-2.0.dll".into(), image_base: BASE as u32, size: 0x1_0000, ..Default::default() });
    let mut m = High::new();
    module_with_a_handler(&mut m);
    let mut regs = FullRegisters::default();
    regs.gpr[4] = SP;
    // Called from the module's function, past its prologue.
    m.write_u64_at(SP, BASE + 0x1050).unwrap();
    (ctx, Thread { m, regs, calls: Vec::new(), verdict: 0, resumed: None })
}

fn written_low(t: &Thread) -> Vec<u32> {
    (0..0x1_0000u32).filter(|a| t.m.low.memory.0.contains_key(a)).take(4).collect()
}

#[test]
fn an_exception_raised_on_a_stack_above_4_gib_is_dispatched_there_whole() {
    let (ctx, mut t) = program();
    // RaiseException(code, 0, 2, arguments), its arguments on the stack.
    let arguments = STACK + 0x9000;
    t.m.write_u64_at(arguments, 0x1111_2222_3333).unwrap();
    t.m.write_u64_at(arguments + 8, 0x4444).unwrap();
    call(&ctx, &mut t, "RaiseException", &[0xE000_0001, 0, 2, arguments]).unwrap();
    // The module's language handler: (record, frame, context, dispatcher
    // context), the record and the context under the stack pointer.
    assert_eq!(t.calls.len(), 1, "one handler: {:x?}", t.calls);
    let (handler, args) = t.calls[0].clone();
    assert_eq!(handler, BASE + 0x1800);
    let (record, frame, context, dc) = (args[0], args[1], args[2], args[3]);
    assert!((STACK..SP).contains(&record), "the record under the stack pointer, whole: {record:#x}");
    assert!((STACK..SP).contains(&context), "the context under the stack pointer, whole: {context:#x}");
    assert_eq!(frame, SP + 8, "the function's frame");
    assert_eq!(t.m.read_u32_at(record), Some(0xE000_0001), "ExceptionCode");
    assert_eq!(t.m.read_u32_at(record + 0x18), Some(2), "NumberParameters");
    assert_eq!((t.m.read_u64_at(record + 0x20), t.m.read_u64_at(record + 0x28)), (Some(0x1111_2222_3333), Some(0x4444)));
    let raised = context64::decode(&t.m.read_bytes_at(context, context64::CONTEXT_SIZE as usize).unwrap());
    assert_eq!(raised.gpr[4], SP, "the context's Rsp: the call's");
    // The dispatcher context: ControlPc, ImageBase, EstablisherFrame.
    assert_eq!((t.m.read_u64_at(dc), t.m.read_u64_at(dc + 8), t.m.read_u64_at(dc + 0x18)), (Some(BASE + 0x1050), Some(BASE), Some(SP + 8)));
    // The stack pointer went under the record while the handler ran.
    assert!(t.regs.gpr[4] < record && t.regs.gpr[4] > STACK, "the stack pointer {:#x} under the record", t.regs.gpr[4]);
    // ExceptionContinueExecution: on at the context read back from above 4 GiB.
    let resumed = t.resumed.clone().expect("resumed");
    assert_eq!((resumed.rip, resumed.gpr[4]), (raised.rip, SP));
    assert!(written_low(&t).is_empty(), "written at the low halves: {:x?}", written_low(&t));
}

#[test]
fn rtl_unwind_ex_and_a_long_jump_take_their_record_above_4_gib_whole() {
    let (ctx, mut t) = program();
    // RtlUnwindEx(frame, target, record, value, context, history) to the
    // function's own frame, the record on the stack.
    let record = STACK + 0x100;
    t.m.write_bytes_at(record, &context64::record(0xC000_0005, 0, BASE + 0x1050, &[])).unwrap();
    call(&ctx, &mut t, "RtlUnwindEx", &[SP + 8, BASE + 0x1080, record, 0x55, 0, 0]).unwrap();
    assert_eq!(t.m.read_u32_at(record + 4), Some(EH_UNWINDING | EH_TARGET_UNWIND), "the flags written there");
    let resumed = t.resumed.take().expect("resumed");
    assert_eq!((resumed.rip, resumed.gpr[0], resumed.gpr[4]), (BASE + 0x1080, 0x55, SP + 8), "at the target, RAX the value");
    // A long jump: STATUS_LONGJUMP, its _JUMP_BUFFER above 4 GiB too.
    let buffer = STACK + 0x400;
    t.m.write_u64_at(buffer + 0x08, 0xB0B0).unwrap();
    t.m.write_u64_at(buffer + 0x10, STACK + 0x7000).unwrap();
    t.m.write_u64_at(buffer + 0x50, BASE + 0x10A0).unwrap();
    t.m.write_bytes_at(buffer + 0x60, &[0x66; 16]).unwrap();
    t.m.write_bytes_at(record, &context64::record(0x8000_0026, 0, BASE + 0x1050, &[buffer])).unwrap();
    call(&ctx, &mut t, "RtlUnwindEx", &[SP + 8, BASE + 0x1080, record, 0, 0, 0]).unwrap();
    let resumed = t.resumed.take().expect("resumed");
    assert_eq!((resumed.rip, resumed.gpr[3], resumed.gpr[4], resumed.xmm[6]), (BASE + 0x10A0, 0xB0B0, STACK + 0x7000, [0x66; 16]), "the buffer's");
    assert!(written_low(&t).is_empty(), "written at the low halves: {:x?}", written_low(&t));
}

#[test]
fn c_specific_handler_takes_its_record_context_and_dispatcher_context_above_4_gib_whole() {
    let (ctx, mut t) = program();
    let (record, context, dc, table) = (STACK + 0x100, STACK + 0x200, STACK + 0x800, STACK + 0x900);
    // A filter over 0x1000..0x1100 with its __except block; the
    // dispatcher context at 0x1050 in the function.
    let scope = |t: &mut Thread, handler: u32, jump: u32| {
        for (i, value) in [1u32, 0x1000, 0x1100, handler, jump].into_iter().enumerate() {
            t.m.write_u32_at(table + 4 * i as u64, value).unwrap();
        }
    };
    t.m.write_bytes_at(record, &context64::record(0xC000_0005, 0, BASE + 0x1050, &[])).unwrap();
    for (at, value) in [(0, BASE + 0x1050), (8, BASE), (0x20, 0), (0x38, table)] {
        t.m.write_u64_at(dc + at, value).unwrap();
    }
    t.m.write_u32_at(dc + 0x48, 0).unwrap();
    scope(&mut t, 0x1600, 0x1700);
    // EXCEPTION_CONTINUE_SEARCH (0) from the filter: ExceptionContinueSearch.
    assert_eq!(call(&ctx, &mut t, "__C_specific_handler", &[record, SP + 8, context, dc]).unwrap().wide, Some(1));
    let (filter, args) = t.calls.pop().expect("the filter");
    assert_eq!((filter, args[1]), (BASE + 0x1600, SP + 8));
    assert_eq!((t.m.read_u64_at(args[0]), t.m.read_u64_at(args[0] + 8)), (Some(record), Some(context)), "EXCEPTION_POINTERS whole");
    // Unwinding: the __finally runs, ScopeIndex written past it.
    t.m.write_u32_at(record + 4, EH_UNWINDING).unwrap();
    scope(&mut t, 0x1600, 0);
    call(&ctx, &mut t, "__C_specific_handler", &[record, SP + 8, context, dc]).unwrap();
    assert_eq!(t.calls.pop(), Some((BASE + 0x1600, vec![1, SP + 8])));
    assert_eq!(t.m.read_u32_at(dc + 0x48), Some(1), "ScopeIndex in the dispatcher context above 4 GiB");
    assert!(written_low(&t).is_empty(), "written at the low halves: {:x?}", written_low(&t));
}

#[test]
fn rtl_raise_exception_reads_and_updates_a_record_above_4_gib_whole() {
    let (ctx, mut t) = program();
    // Caller's EXCEPTION_RECORD right at STACK (0x6_0000_0000, low half 0).
    let caller_record = STACK;
    let chained = STACK + 0x200;
    let mut bytes = context64::record(0xE000_2735, 0, 0x5678, &[0x1111_2222_3333, 0x4444]);
    bytes[8..16].copy_from_slice(&chained.to_le_bytes());
    t.m.write_bytes_at(caller_record, &bytes).unwrap();

    call(&ctx, &mut t, "RtlRaiseException", &[caller_record]).unwrap();
    assert_eq!(t.calls.len(), 1, "one handler: {:x?}", t.calls);
    let dispatched = t.calls[0].1[0];
    assert_ne!(dispatched, caller_record, "handlers get the copy placed on the stack");
    assert!((STACK..SP).contains(&dispatched), "dispatched record above 4 GiB: {dispatched:#x}");
    assert_eq!(t.m.read_u32_at(dispatched + 4), Some(EH_SOFTWARE_ORIGINATE));
    assert_eq!(t.m.read_u64_at(dispatched + 0x10), Some(BASE + 0x1050));

    // ExceptionContinueExecution (verdict 0): resumed at the caller, and the
    // caller's own record above 4 GiB has flags 0x80 and the return address.
    let resumed = t.resumed.clone().expect("resumed");
    assert_eq!((resumed.rip, resumed.gpr[4]), (BASE + 0x1050, SP + 8));
    assert_eq!(t.m.read_u32_at(caller_record), Some(0xE000_2735));
    assert_eq!(t.m.read_u32_at(caller_record + 4), Some(EH_SOFTWARE_ORIGINATE), "flags written back above 4 GiB");
    assert_eq!(t.m.read_u64_at(caller_record + 8), Some(chained));
    assert_eq!(t.m.read_u64_at(caller_record + 0x10), Some(BASE + 0x1050), "return address written back above 4 GiB");
    assert_eq!(t.m.read_u32_at(caller_record + 0x18), Some(2));
    assert_eq!((t.m.read_u64_at(caller_record + 0x20), t.m.read_u64_at(caller_record + 0x28)), (Some(0x1111_2222_3333), Some(0x4444)));
    assert!(written_low(&t).is_empty(), "written at the low halves: {:x?}", written_low(&t));
}
