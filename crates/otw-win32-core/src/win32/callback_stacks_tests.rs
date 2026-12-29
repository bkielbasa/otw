//! The stacks a program's callbacks run on (#2595): registered waits, whose
//! object is signalled all the while, call back in a 32-bit, an x64 and an
//! ARM64 program, on stacks of the size Windows reserved for the same
//! header (`pool2595.c`, `stack2587.c`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::memory::FullRegisters;
use crate::kernel::stack::Header;
use crate::win32::nt6::testing::{x64, x86};
use crate::win32::own_code::testing::Noting;
use crate::win32::sync::Object;
use crate::win32::workers::WAIT_THREAD;

const MEGABYTE: u32 = 0x10_0000;
/// Where the waits' threads start, and where they end.
const ENTRY: u32 = 0x7000_0420;
const END: u64 = 0x7000_0010;
/// A thread's stack pointer at its start (RSP is 8 mod 16 there; an ARM64
/// one's, always 0 mod 16, is 8 lower).
const SP: u32 = 0x6AD0_FF38;
const OWN: [u32; 3] = [0x6AD1_0000, 0x6AD0_0000, 0x6AD0_0000];
const CALLBACK: u64 = 0x40_1000;
const PLENTY: u32 = 0x7000_0000;
const WIDTHS: [Width; 3] = [Width::X86, Width::X64, Width::Arm64];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Width {
    X86,
    X64,
    Arm64,
}

/// A program whose header reserves `reserve`, and the threads of its waits.
struct Program {
    ctx: ApiContext,
    memory: Noting,
    width: Width,
    object: u32,
}

impl Program {
    fn new(width: Width, reserve: u32, room: u32) -> Self {
        let (ctx, _) = if width == Width::X86 { x86() } else { x64() };
        let ctx = ApiContext { builtin: std::rc::Rc::new([(WAIT_THREAD.to_string(), ENTRY)].into_iter().collect()), ..ctx };
        ctx.shared.borrow_mut().stack = Header { reserve: reserve.into(), commit: 0x1000 };
        let mut memory = Noting::new(width != Width::X86);
        memory.arm64 = width == Width::Arm64;
        memory.room = room;
        let object = crate::win32::sync::dispatch(&ctx, &mut memory, "CreateEventW", &[0, 1, 1, 0]).unwrap().value;
        Self { ctx, memory, width, object }
    }

    fn api(&mut self, name: &str, args: &[u64]) -> u64 {
        crate::win32::nt::call(&self.ctx, &mut self.memory, name, args).unwrap_or_else(|| panic!("{name}")).wide.unwrap_or(0)
    }

    /// A registered wait on the signalled event: its block.
    fn wait(&mut self) -> u32 {
        const AT: u32 = 0x9000;
        let args = [AT.into(), self.object.into(), CALLBACK, 5, u32::MAX.into(), 0];
        assert_eq!(self.api("RegisterWaitForSingleObject", &args), 1);
        self.memory.read_ptr(AT).unwrap() as u32
    }

    /// The running thread's stack bounds, as its TEB has them.
    fn bounds(&mut self) -> [u32; 3] {
        super::bounds(&mut self.memory).map(|at| at as u32)
    }

    /// Thread `id` starts in its entry, on its own stack.
    fn start(&mut self, id: u32, block: u32) {
        self.memory.thread = id;
        set_bounds(&mut self.memory, OWN.map(u64::from));
        self.memory.at_entry(SP, END);
        if self.width == Width::Arm64 {
            let mut full = FullRegisters { arm64_sp: (SP - 8).into(), ..Default::default() };
            full.arm64_x[30] = END;
            self.memory.full = Some(full);
        }
        self.enter(block);
    }

    fn enter(&mut self, block: u32) {
        self.memory.resumed = None;
        self.memory.resumed_full = None;
        self.api(WAIT_THREAD, &[block.into()]);
    }

    /// Where the thread was sent on: address and stack pointer.
    fn on_at(&self) -> (u64, u32) {
        match self.width {
            Width::X86 => self.memory.resumed.map(|r| (r.eip.into(), r.esp)),
            Width::X64 => self.memory.resumed_full.as_ref().map(|r| (r.rip, r.gpr[4] as u32)),
            Width::Arm64 => self.memory.resumed_full.as_ref().map(|r| (r.arm64_pc, r.arm64_sp as u32)),
        }
        .expect("the thread goes on")
    }

    /// The callback's stack: where the thread is in it, and the TEB's word.
    fn in_callback(&mut self) -> [u32; 3] {
        let (at, sp) = self.on_at();
        assert_eq!(at, CALLBACK);
        let bounds = self.bounds();
        assert!(bounds[1] < sp && sp < bounds[0], "{:?}: {sp:#x} in {bounds:x?}", self.width);
        match self.width {
            Width::X86 => assert_eq!(self.memory.read_u32(sp), Some(ENTRY)),
            Width::X64 => assert_eq!((sp % 16, self.memory.read_u64(sp)), (8, Some(ENTRY.into()))),
            Width::Arm64 => assert_eq!(sp % 16, 0),
        }
        bounds
    }

    /// The callback returns into the entry, once.
    fn step(&mut self) {
        if self.width == Width::Arm64 {
            self.memory.full = self.memory.resumed_full.clone();
        } else {
            self.memory.returned(0);
        }
        self.enter(0);
    }

    /// The callback returns; its thread goes back to its own stack and
    /// through its entry again.
    fn returns(&mut self) {
        self.step();
        let (at, sp) = self.on_at();
        assert_eq!(at, ENTRY.into(), "{:?}: the entry again", self.width);
        assert!(sp <= SP && sp > SP - 0x100, "on its own stack: {sp:#x}");
        assert_eq!(self.bounds(), OWN);
        self.memory.full = self.memory.resumed_full.clone().or_else(|| {
            let mut full = FullRegisters::default();
            full.gpr[4] = sp.into();
            Some(full)
        });
        self.enter(0);
    }

    fn mapped(&self) -> Vec<u32> {
        self.memory.regions.iter().map(|&(_, size)| size).collect()
    }
}

#[test]
fn a_callback_has_the_stack_the_header_reserves_and_its_thread_waits_on_its_own() {
    for width in WIDTHS {
        for reserve in [MEGABYTE, 8 * MEGABYTE] {
            let mut program = Program::new(width, reserve, PLENTY);
            let block = program.wait();
            assert_eq!(program.memory.stacks, [WAITING_STACK]);
            assert_eq!(program.mapped(), [], "nothing for a wait that has not called");
            program.start(8, block);
            let first = program.in_callback();
            assert_eq!((first[0] - first[2], first[1]), (reserve, first[2]), "{width:?}");
            // Called again and again on the same one.
            for _ in 0..3 {
                program.returns();
                assert_eq!(program.in_callback(), first);
            }
            assert_eq!(program.mapped(), [reserve]);
            assert!(program.memory.calls.is_empty());
        }
    }
}

#[test]
fn callbacks_have_the_stacks_windows_gave_them() {
    let hex = |text: &str| u32::from_str_radix(text, 16).unwrap();
    let lines: Vec<(u32, u32)> = include_str!("testdata/pool2595-windows.txt")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| (hex(line.split_once(' ').unwrap().0), hex(line.split_once(": size ").unwrap().1)))
        .collect();
    assert_eq!(lines.len(), 24);
    for width in WIDTHS {
        for &(reserve, size) in &lines {
            let mut program = Program::new(width, reserve, PLENTY);
            let block = program.wait();
            program.start(8, block);
            let bounds = program.in_callback();
            assert_eq!(bounds[0] - bounds[2], size, "{width:?} {reserve:#x}");
        }
    }
}

#[test]
fn a_32_bit_program_has_hundreds_of_waits_with_a_large_reserve() {
    // 500 stacks of 8 MiB would be 4 GB.
    let mut program = Program::new(Width::X86, 8 * MEGABYTE, 64 * MEGABYTE);
    let blocks: Vec<u32> = (0..500).map(|_| program.wait()).collect();
    assert_eq!(program.memory.stacks, [WAITING_STACK; 500]);
    for (id, &block) in (100..).zip(&blocks) {
        program.start(id, block);
        let bounds = program.in_callback();
        assert_eq!(bounds[0] - bounds[2], 8 * MEGABYTE);
        // Unregistered while its callback runs: its thread ends after it.
        assert_eq!(program.api("UnregisterWait", &[block.into()]), 1);
        program.step();
        program.memory.full = Some(FullRegisters::default());
        program.enter(0);
        assert_eq!(program.on_at().0, END);
        thread_exited(&program, id);
    }
    assert_eq!(program.mapped(), [8 * MEGABYTE]);
    assert!(program.ctx.shared.borrow().callback_stacks.lent.is_empty());
}

fn thread_exited(program: &Program, id: u32) {
    crate::win32::sync::thread_exited(&program.ctx, id, 0);
}

#[test]
fn callbacks_under_way_at_once_have_a_stack_each_and_few_are_kept() {
    for (reserve, kept) in [(MEGABYTE, 4), (16 * MEGABYTE, 2), (64 * MEGABYTE, 0)] {
        for width in WIDTHS {
            let mut program = Program::new(width, reserve, PLENTY);
            let mut stacks = Vec::new();
            let mut resumed = Vec::new();
            for id in 100..106 {
                let block = program.wait();
                program.start(id, block);
                stacks.push(program.in_callback());
                resumed.push((id, block, program.memory.resumed, program.memory.resumed_full.clone()));
            }
            stacks.sort_unstable();
            stacks.dedup();
            assert_eq!(stacks.len(), 6, "{width:?}: none shared");
            assert_eq!(program.mapped(), [reserve; 6]);
            // Each ends inside its callback (ExitThread).
            for (id, ..) in resumed {
                thread_exited(&program, id);
            }
            // The next callback takes one of theirs; most others go.
            let block = program.wait();
            program.start(200, block);
            assert!(stacks.contains(&program.in_callback()));
            assert_eq!(program.mapped().len(), kept + 1, "{width:?} {reserve:#x}");
        }
    }
}

#[test]
fn a_stack_is_not_given_away_while_its_thread_is_on_it() {
    for width in WIDTHS {
        let mut program = Program::new(width, MEGABYTE, PLENTY);
        let (one, other) = (program.wait(), program.wait());
        program.start(8, one);
        let first = program.in_callback();
        // Back in its entry, still on the lent stack; another thread's
        // callback starts before it has gone on.
        program.step();
        let sent = (program.memory.resumed, program.memory.resumed_full.clone());
        assert_eq!(program.on_at().0, ENTRY.into());
        program.start(9, other);
        let second = program.in_callback();
        assert_ne!(second, first, "{width:?}");
        // The first goes on: its stack is free now, and it takes it again.
        program.memory.thread = 8;
        set_bounds(&mut program.memory, OWN.map(u64::from));
        (program.memory.resumed, program.memory.resumed_full) = sent;
        let sp = program.on_at().1;
        let mut full = program.memory.resumed_full.clone().unwrap_or_default();
        full.gpr[4] = sp.into();
        program.memory.full = Some(full);
        program.enter(0);
        assert_eq!(program.in_callback(), first);
    }
}

#[test]
fn without_room_a_callback_has_a_smaller_stack_or_its_threads_own() {
    for width in WIDTHS {
        let mut program = Program::new(width, 8 * MEGABYTE, 3 * MEGABYTE);
        let block = program.wait();
        program.start(8, block);
        let bounds = program.in_callback();
        assert_eq!(bounds[0] - bounds[2], MEGABYTE);
        program.returns();
        program.in_callback();
        assert_eq!(program.mapped(), [MEGABYTE], "the smaller one is not kept beside it");

        let mut program = Program::new(width, 8 * MEGABYTE, 0);
        let block = program.wait();
        program.start(8, block);
        for _ in 0..2 {
            assert_eq!(program.in_callback(), OWN);
            program.step();
        }
    }
}

#[test]
fn a_header_that_asks_for_no_more_than_a_waiting_thread_has_gets_that() {
    // `reserve 10000 commit 1000`: 64 KiB for the pool's threads too.
    for width in WIDTHS {
        let mut program = Program::new(width, 0x1_0000, PLENTY);
        let block = program.wait();
        program.start(8, block);
        assert_eq!(program.in_callback(), OWN);
        assert_eq!(program.mapped(), []);
    }
}

#[test]
fn a_wait_unregistered_in_its_own_callback_ends_on_its_own_stack() {
    for width in WIDTHS {
        let mut program = Program::new(width, MEGABYTE, PLENTY);
        let block = program.wait();
        // (The thread the wait's handle names: the runner said 7.)
        program.start(7, block);
        program.in_callback();
        assert_eq!(program.api("UnregisterWaitEx", &[block.into(), u64::MAX]), 1, "it does not wait for itself");
        program.step();
        assert_eq!(program.on_at().0, ENTRY.into());
        program.memory.full = Some(FullRegisters::default());
        program.enter(0);
        let (at, sp) = program.on_at();
        assert_eq!(at, END);
        assert!((SP - 8..=SP + 8).contains(&sp), "{width:?}: {sp:#x}");
        assert_eq!(program.bounds(), OWN);
        assert_eq!(own_code::running(&program.ctx, 7), None);
        let object = program.object;
        assert!(matches!(program.ctx.shared.borrow().sync.objects.get(&object), Some(Object::Event { .. })));
    }
}

#[test]
fn a_thread_there_is_one_of_has_the_headers_reserve_from_the_start() {
    for width in WIDTHS {
        for (reserve, size) in [(MEGABYTE, MEGABYTE), (8 * MEGABYTE, 8 * MEGABYTE), (0x1_0000, 0x1_0000), (0x1000, MEGABYTE), (0x4000_0000, 0x1000_0000)] {
            let mut program = Program::new(width, reserve, PLENTY);
            assert_eq!(thread(&program.ctx, &mut program.memory, ENTRY, 3), Some(7));
            assert_eq!(program.memory.threads, [(ENTRY, 3)]);
            assert_eq!(program.memory.stacks, [size], "{width:?} {reserve:#x}");
        }
    }
}
