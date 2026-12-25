//! Tests of nested runs: callbacks, hooks under flushed translations and runs parked on stacks of their own.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// A callback the system made at stack pointer `started` (its frame
/// below that, the sentinel as its return address) that stops at the
/// sentinel: with the stack pointer still at or below `started` it
/// returned; above it, the program left it by a jump and has now
/// returned from an outer callback, which goes on with every register
/// as it is. CoreCLR does that after each `catch`: it restores the
/// catching frame's registers itself from inside the handler
/// RtlUnwindEx called, and the stale inner level then resumed at
/// 0xBAD0 (a .NET 8 program whose finally blocks throw, #437); 32-bit
/// programs do it with `longjmp`.
#[test]
fn a_callback_ending_above_where_it_started_is_an_outer_ones_return() {
    let started = 0x0080_0000u32;
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    let registers = [(Reg::RBX, 0x1111_2222_3333_4444u64), (Reg::RBP, 0x0080_0400), (Reg::R12, 0xCCCC), (Reg::R15, 0xFFFF_0000_0000_000F), (Reg::RAX, 7)];
    for (register, value) in registers {
        uc.reg_write(register, value).unwrap();
    }
    // Returned from its own frame: at most back where it started.
    for rsp in [started - 0x88 + 8, started] {
        uc.reg_write(Reg::RSP, u64::from(rsp)).unwrap();
        assert!(left_callback64(&uc, u64::from(started)).is_none(), "rsp {rsp:#x}");
    }
    // In an outer frame: that callback returns, with these registers.
    uc.reg_write(Reg::RSP, u64::from(started) + 0x230).unwrap();
    let (resume, full) = left_callback64(&uc, u64::from(started)).expect("left");
    assert_eq!(resume, memory::Resume { eip: SENTINEL_BASE, esp: started + 0x230, ebp: 0x0080_0400, regs: None, eflags: None });
    let full = full.expect("a 64-bit thread's every register");
    assert_eq!((full.gpr[3], full.gpr[4], full.gpr[5], full.gpr[12], full.gpr[15], full.gpr[0]), (0x1111_2222_3333_4444, u64::from(started) + 0x230, 0x0080_0400, 0xCCCC, 0xFFFF_0000_0000_000F, 7));

    // A 32-bit callback: the registers a longjmp restores.
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
    for (register, value) in [(Reg::EAX, 1u64), (Reg::EBX, 2), (Reg::ECX, 3), (Reg::EDX, 4), (Reg::ESI, 5), (Reg::EDI, 6), (Reg::EBP, 0x0080_0100)] {
        uc.reg_write(register, value).unwrap();
    }
    uc.reg_write(Reg::ESP, u64::from(started)).unwrap();
    assert!(left_callback(&uc, started).is_none());
    uc.reg_write(Reg::ESP, u64::from(started) + 0x40).unwrap();
    assert_eq!(left_callback(&uc, started), Some(memory::Resume { eip: SENTINEL_BASE, esp: started + 0x40, ebp: 0x0080_0100, regs: Some([1, 2, 3, 4, 5, 6]), eflags: None }));
}

/// An engine with code at 0x1000: `add rax, 1` four times, `nop`
/// (hooked, at `HOOKED`), `add rax, 1` eight times; and at 0x2000 code
/// the hook runs nested: 64 times `add rbx, 1`, a block of its own each
/// (`jmp` to the next).
fn engine() -> Unicorn<'static, ()> {
    let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
    uc.mem_map(0x1000, 0x2000, unicorn_engine::Prot::ALL).unwrap();
    let add = [0x48, 0x83, 0xC0, 0x01];
    let mut outer = add.repeat(4);
    outer.push(0x90);
    outer.extend(add.repeat(8));
    uc.mem_write(0x1000, &outer).unwrap();
    let mut inner = Vec::new();
    for _ in 0..64 {
        inner.extend([0x48, 0x83, 0xC3, 0x01, 0xEB, 0x00]);
    }
    uc.mem_write(0x2000, &inner).unwrap();
    uc
}

const HOOKED: u64 = 0x1000 + 4 * 4;
const OUTER_END: u64 = HOOKED + 1 + 8 * 4;
const INNER_END: u64 = 0x2000 + 64 * 6;

/// A hook that runs guest code nested (as API calls run callbacks and
/// other threads) whose translations replace the outer ones (the
/// translation buffer was flushed meanwhile): the outer code goes on
/// correctly, its instruction's hook not run again.
#[test]
fn hooks_survive_nested_code_flushing_translations() {
    let mut uc = engine();
    let calls = Rc::new(std::cell::Cell::new(0));
    let seen = calls.clone();
    uc.add_code_hook(HOOKED, HOOKED, move |uc, _, _| {
        seen.set(seen.get() + 1);
        // As a thread switch does: the registers saved, other code
        // run, the registers back.
        let mut saved = uc.context_alloc().unwrap();
        uc.context_save(&mut saved).unwrap();
        uc.ctl_flush_tb().unwrap();
        uc.emu_start(0x2000, INNER_END, 0, 0).unwrap();
        let rbx = uc.reg_read(Reg::RBX).unwrap();
        uc.context_restore(&saved).unwrap();
        uc.reg_write(Reg::RBX, rbx).unwrap();
    })
    .unwrap();
    uc.emu_start(0x1000, OUTER_END, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::RBX).unwrap(), 64);
    assert_eq!(uc.reg_read(Reg::RAX).unwrap(), 12);
    assert_eq!(calls.get(), 1);
    // The instruction's hooks run again the next time it runs.
    uc.emu_start(0x1000, OUTER_END, 0, 0).unwrap();
    assert_eq!(calls.get(), 2);
    assert_eq!(uc.reg_read(Reg::RAX).unwrap(), 24);
}

unsafe extern "C" {
    fn otw_nested_level(uc: *mut std::ffi::c_void) -> i32;
}

fn nested_level(uc: &Unicorn<'_, ()>) -> i32 {
    // SAFETY: an open engine.
    unsafe { otw_nested_level(uc.get_handle() as *mut std::ffi::c_void) }
}

/// Where the code at 0x2000 is hooked to park the host stack it runs
/// on (`parking_hook`).
const PARKS: u64 = 0x2000 + 20 * 6;

/// The host stack the code at 0x2000 runs on now.
type Running = Rc<std::cell::Cell<Option<crate::strand::Handle>>>;

/// Hook `PARKS`: the stack that runs (`Running`) parks there, in the
/// middle of its run, each time `parks` says so.
fn parking_hook(uc: &mut Unicorn<'static, ()>, parks: Rc<std::cell::Cell<bool>>) -> Running {
    let running = Running::default();
    let on = running.clone();
    uc.add_code_hook(PARKS, PARKS, move |_, _, _| {
        if parks.replace(false) {
            on.get().expect("a stack runs").park();
        }
    })
    .unwrap();
    running
}

/// A host stack that runs the code at 0x2000 on the engine `uc`, with
/// the registers as they are when it is first run.
fn inner_stack(uc: &Unicorn<'static, ()>) -> Box<HostStack> {
    let link = Rc::new(StrandLink::default());
    let engine = uc.get_handle() as usize;
    let result = link.clone();
    let body = move |_: crate::strand::Handle| {
        // SAFETY: the test's engine, open until the stack is done.
        let mut uc = unsafe { Unicorn::<()>::from_handle(engine as *mut _) }.unwrap();
        result.result.set(Some(uc.emu_start(0x2000, INNER_END, 0, 0)));
    };
    // SAFETY: the engine outlives the stack (each test ends it).
    unsafe { HostStack::new(link, Box::new(body)) }.unwrap()
}

/// #489: a thread's run on a host stack of its own, parked in the
/// middle (inside a hook, as a thread waits in an API call), while
/// the run that gave it the CPU, itself inside a hook, goes on and
/// ends: each stack finds its own levels of `uc_emu_start`. The
/// parked run is then gone on with from outside any run, and ends.
#[test]
fn a_run_parked_on_a_stack_of_its_own_lets_the_one_under_it_go_on_and_end() {
    let mut uc = engine();
    let running = parking_hook(&mut uc, Rc::new(std::cell::Cell::new(true)));
    let host = inner_stack(&uc);
    running.set(Some(host.strand.handle()));
    let stack = Rc::new(RefCell::new(Some(host)));
    let mine = Rc::new(EngineLevels::new().unwrap());
    let parked: Rc<RefCell<Option<unicorn_engine::Context>>> = Rc::default();
    let (in_hook, levels, at_park) = (stack.clone(), mine.clone(), parked.clone());
    uc.add_code_hook(HOOKED, HOOKED, move |uc, _, _| {
        // As a thread switch does: this thread's registers saved,
        // the other's run, its registers kept, these back.
        let mut saved = uc.context_alloc().unwrap();
        uc.context_save(&mut saved).unwrap();
        assert_eq!(nested_level(uc), 1);
        in_hook.borrow_mut().as_mut().unwrap().run(uc, &levels, 0);
        assert_eq!(nested_level(uc), 1, "this stack's levels are back");
        let mut other = uc.context_alloc().unwrap();
        uc.context_save(&mut other).unwrap();
        *at_park.borrow_mut() = Some(other);
        uc.context_restore(&saved).unwrap();
    })
    .unwrap();
    uc.emu_start(0x1000, OUTER_END, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::RAX).unwrap(), 12, "the outer run went on to its end");
    assert_eq!(uc.reg_read(Reg::RIP).unwrap(), OUTER_END);
    assert_eq!(nested_level(&uc), 0);
    let mut host = stack.borrow_mut().take().unwrap();
    assert!(host.strand.parked());
    // Translations made anew meanwhile: the parked hook's return
    // finds its block gone and goes on from the instruction.
    uc.ctl_flush_tb().unwrap();
    uc.context_restore(parked.borrow().as_ref().unwrap()).unwrap();
    host.run(&uc, &mine, 0);
    assert!(host.strand.done());
    assert_eq!(host.link.result.take(), Some(Ok(())));
    assert_eq!(uc.reg_read(Reg::RBX).unwrap(), 64, "the parked run went on to its end, each instruction once");
    assert_eq!(nested_level(&uc), 0);
}

/// The same with stacks parked in any order: two threads' runs, each
/// parked in its hook, go on in the order they parked (first parked,
/// first to go on: not the order nested runs end in).
#[test]
fn runs_parked_on_stacks_of_their_own_go_on_in_any_order() {
    let mut uc = engine();
    let parks = Rc::new(std::cell::Cell::new(true));
    let running = parking_hook(&mut uc, parks.clone());
    let (mut first, mut second) = (inner_stack(&uc), inner_stack(&uc));
    let mine = EngineLevels::new().unwrap();
    let mut contexts = Vec::new();
    for stack in [&mut first, &mut second] {
        uc.reg_write(Reg::RBX, 0).unwrap();
        parks.set(true);
        running.set(Some(stack.strand.handle()));
        stack.run(&uc, &mine, 0);
        assert!(stack.strand.parked());
        let mut context = uc.context_alloc().unwrap();
        uc.context_save(&mut context).unwrap();
        assert_eq!(uc.reg_read(Reg::RBX).unwrap(), 20);
        contexts.push(context);
    }
    for (stack, context) in [&mut first, &mut second].into_iter().zip(&contexts) {
        uc.context_restore(context).unwrap();
        running.set(Some(stack.strand.handle()));
        stack.run(&uc, &mine, 0);
        assert!(stack.strand.done());
        assert_eq!(stack.link.result.take(), Some(Ok(())));
        assert_eq!(uc.reg_read(Reg::RBX).unwrap(), 64);
    }
    assert_eq!(nested_level(&uc), 0);
}

/// The same where the hook moves the instruction pointer on (as an
/// API call returns): the code goes on there.
#[test]
fn hooks_moving_on_survive_nested_code_flushing_translations() {
    let mut uc = engine();
    uc.add_code_hook(HOOKED, HOOKED, move |uc, _, _| {
        uc.ctl_flush_tb().unwrap();
        uc.emu_start(0x2000, INNER_END, 0, 0).unwrap();
        // Skip the nop and the first two additions.
        uc.reg_write(Reg::RIP, HOOKED + 1 + 2 * 4).unwrap();
    })
    .unwrap();
    uc.emu_start(0x1000, OUTER_END, 0, 0).unwrap();
    assert_eq!(uc.reg_read(Reg::RBX).unwrap(), 64);
    assert_eq!(uc.reg_read(Reg::RAX).unwrap(), 10);
}
