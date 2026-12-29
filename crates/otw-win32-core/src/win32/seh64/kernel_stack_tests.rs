//! How much stack a dispatch and an unwind keep while they call a handler
//! (#2748): on the bare-metal kernel a handler that faults again brings
//! another of each, all on one kernel stack.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::*;

const REGISTERS: usize = std::mem::size_of::<FullRegisters>();

#[test]
fn what_is_held_during_a_handlers_call_has_no_registers_by_value() {
    let held = [
        ("a dispatch", std::mem::size_of::<InGuest>()),
        ("a frame's step", std::mem::size_of::<Step>()),
        ("an unwind's end", std::mem::size_of::<Walked>()),
        ("a collided unwind", std::mem::size_of::<Collided>()),
    ];
    for (what, bytes) in held {
        assert!(bytes <= 128, "{what}: {bytes} bytes (a register set is {REGISTERS})");
    }
}

/// A program whose top-level filter, or whose frame's handler, faults
/// again, `most` times.
struct Faults<'a> {
    ctx: &'a ApiContext,
    memory: Recorded,
    regs: FullRegisters,
    most: usize,
    /// What a handler does: the next exception, or the next unwind.
    again: fn(&ApiContext, &mut Faults),
    /// Where the host's stack was at each handler's call.
    stack: Vec<usize>,
}

impl GuestMemory for Faults<'_> {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        Some(self.regs.clone())
    }
    #[inline(never)]
    fn call_guest_at(&mut self, _func: u64, _args: &[u64]) -> Option<u64> {
        let here = 0u8;
        self.stack.push(std::ptr::addr_of!(here) as usize);
        if self.stack.len() <= self.most {
            let (ctx, again) = (self.ctx, self.again);
            again(ctx, self);
        }
        Some(0xFFFF_FFFF)
    }
}

/// The stack one level takes: the largest of six.
fn level(regs: FullRegisters, again: fn(&ApiContext, &mut Faults)) -> usize {
    let ctx = ApiContext { image_base: BASE as u32, ..ApiContext::default() };
    ctx.shared.borrow_mut().unhandled_filter = 0x8800;
    let mut memory = Recorded::default();
    module_with_a_handler(&mut memory);
    // (Its handler called when unwinding too: UNW_FLAG_UHANDLER.)
    let info = BASE as u32 + 0x2000;
    let flags = memory.read_bytes(info, 1).unwrap()[0];
    memory.write_bytes(info, &[flags | (UNW_FLAG_UHANDLER as u8) << 3]).unwrap();
    let mut faults = Faults { ctx: &ctx, memory, regs, most: 6, again, stack: Vec::new() };
    again(&ctx, &mut faults);
    assert_eq!(faults.stack.len(), 7, "every handler faulted");
    faults.stack.windows(2).map(|at| at[0].abs_diff(at[1])).max().unwrap()
}

// (Unoptimised, as the tests are built, a frame has a slot for every
// value; the kernel's own frames are smaller: `scripts/kernel-frames.py`.)

#[test]
fn a_dispatch_within_a_handler_takes_little_stack() {
    let bytes = level(FullRegisters::default(), |ctx, memory| {
        memory.write_u32(RECORD, 0xC000_0005).unwrap();
        dispatch_and_finish(ctx, memory, RECORD.into(), 0x4000, 2);
    });
    assert!(bytes < 4 * REGISTERS, "{bytes} bytes a level");
}

#[test]
fn an_unwind_within_a_handler_takes_little_stack() {
    let mut regs = FullRegisters { rip: BASE + 0x1050, ..FullRegisters::default() };
    regs.gpr[4] = 0x9000;
    let bytes = level(regs, |ctx, memory| {
        let from = registers::current(memory);
        walk_unwinding(ctx, memory, from, false, Target::Frame(0), 0, RECORD.into(), false);
    });
    assert!(bytes < 4 * REGISTERS, "{bytes} bytes a level");
}
