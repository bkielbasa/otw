//! The stacks threads are made with (#2587), against what Windows
//! reserved for the same calls in programs with the same headers
//! (otw-kernel's `testdata/stack2587-windows.txt`), what a call without
//! room fails with, and the bounds every query gives of a stack.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::thread_tests::{context, Thread};
use super::unicode_command_lines::{started, Program, ARG, OUT};
use super::*;
use crate::kernel::pe::ImportName;
use crate::kernel::stack::{Header, MOST_64};
use crate::kernel::syscall::Args;

const WINDOWS: &str = include_str!("../../../../otw-kernel/src/testdata/stack2587-windows.txt");

/// The kept lines of `call`: (its sizes, "reservation" as 1; the
/// program's header; the stack's size).
fn kept(call: &str) -> Vec<([u32; 2], Header, u32)> {
    let hex = |text: &str| if text == "reservation" { 1 } else { u32::from_str_radix(text, 16).unwrap() };
    let pair = |text: &str| {
        let mut sizes = text.split(' ').map(hex);
        [sizes.next().unwrap(), sizes.next().unwrap_or(0)]
    };
    WINDOWS
        .lines()
        .filter_map(|line| line.strip_prefix(call)?.strip_prefix(' '))
        .map(|line| {
            let (asked, size) = line.split_once(" -> ").unwrap();
            let (asked, of) = asked.split_once(" in ").unwrap();
            let [reserve, commit] = pair(of);
            (pair(asked), Header { reserve: reserve.into(), commit: commit.into() }, hex(size))
        })
        .collect()
}

/// A program of this width with this header, and its first thread.
fn program(x64: bool, header: Header) -> (ApiContext, Thread) {
    let ctx = context(x64, true);
    ctx.shared.borrow_mut().stack = header;
    let mut memory = Thread::default();
    memory.x64 = x64;
    (ctx, memory)
}

#[test]
fn create_thread_reserves_what_windows_does() {
    let lines = kept("CreateThread");
    assert_eq!(lines.len(), 29);
    for x64 in [false, true] {
        for &([size, reservation], header, stack) in &lines {
            let (ctx, mut memory) = program(x64, header);
            let flags = if reservation != 0 { STACK_SIZE_PARAM_IS_A_RESERVATION } else { 0 };
            assert_ne!(dispatch(&ctx, &mut memory, "CreateThread", &[0, size, 0x40_1000, 0, flags, 0]).unwrap().value, 0);
            assert_eq!(memory.stacks, [stack], "x64 {x64}: CreateThread {size:#x} flags {flags:#x} in {header:x?}");
        }
    }
}

#[test]
fn the_native_calls_take_a_commit_and_a_reserve() {
    // NtCreateThreadEx(&thread, access, attributes, process, start,
    // parameter, flags, zero bits, commit, reserve, list) and
    // RtlCreateUserThread(process, descriptor, suspended, zero bits,
    // reserve, commit, start, parameter, &thread, &id).
    const ME: u64 = u64::MAX;
    const AT: u64 = 0x2_0000;
    for name in ["NtCreateThreadEx", "RtlCreateUserThread"] {
        let lines = kept(name);
        assert_eq!(lines.len(), 7);
        for ([commit, reserve], header, stack) in lines {
            let (commit, reserve) = (u64::from(commit), u64::from(reserve));
            let (ctx, mut memory) = program(true, header);
            let args = match name {
                "NtCreateThreadEx" => vec![AT, 0x1F_FFFF, 0, ME, 0x40_1000, 0, 0, 0, commit, reserve, 0],
                _ => vec![ME, 0, 0, 0, reserve, commit, 0x40_1000, 0, AT, 0],
            };
            let outcome = crate::win32::x64::call(&ctx, &mut memory, "ntdll.dll", &ImportName::ByName(name.into()), &Args::new(args, true), 0).unwrap();
            assert_eq!(outcome.value, 0, "{name}");
            assert_eq!(memory.stacks, [stack], "{name} {commit:#x} {reserve:#x} in {header:x?}");
        }
    }
}

#[test]
fn a_32_bit_programs_stack_without_room_fails_as_on_windows() {
    // Measured: 7fff0000 as a reservation, error 487; the seventh thread
    // of 256 MiB, error 8.
    let (ctx, mut memory) = program(false, Header::default());
    memory.room = Some(0x100_0000);
    for (size, error) in [(0x7FFF_0000, 487), (0x1000_0000, 8)] {
        assert_eq!(dispatch(&ctx, &mut memory, "CreateThread", &[0, size, 0x40_1000, 0, STACK_SIZE_PARAM_IS_A_RESERVATION, 0]).unwrap().value, 0);
        assert_eq!(ctx.shared.borrow().last_error, error, "{size:#x}");
    }
    assert!(ctx.shared.borrow().sync.starts.is_empty(), "nothing waits for a thread that was not made");
}

#[test]
fn a_64_bit_programs_thread_is_made_with_the_stack_there_is_room_for() {
    let (ctx, mut memory) = program(true, Header { reserve: 0x4000_0000_0000, commit: 0x1000 });
    let make =|memory: &mut Thread| dispatch(&ctx, memory, "CreateThread", &[0, 0, 0x40_1000, 0, 0, 0]).unwrap().value;
    assert_ne!(make(&mut memory), 0);
    assert_eq!(memory.stacks, [MOST_64 as u32], "the most below 4 GiB");
    memory.room = Some(0x100_0000);
    assert_ne!(make(&mut memory), 0);
    assert_eq!(memory.stacks[1..], [0x10_0000]);
    memory.room = Some(0);
    assert_eq!(make(&mut memory), 0);
    assert_eq!(ctx.shared.borrow().last_error, 8);
}

#[test]
fn every_query_gives_the_same_bounds_of_an_8_mib_stack() {
    // .NET, Go and the JVM read them; Windows' agree (run 52406687978).
    const TEB: u32 = crate::kernel::layout::TIB_BASE;
    const LOW: u32 = 0x1000_0000;
    const END: u32 = 0x1080_0000;
    for x64 in [false, true] {
        let (ctx, mut memory) = program(x64, Header { reserve: 0x80_0000, commit: 0x1000 });
        let (width, bottom) = if x64 { (8, 0x1478) } else { (4, 0xE0C) };
        for (at, value) in [(width, END), (2 * width, LOW), (bottom, LOW)] {
            memory.write_u32(TEB + at, value).unwrap();
        }
        let mut call = |name: &str, args: &[u32]| {
            let args = if x64 { Args::new(args.iter().map(|&a| a.into()).collect(), true) } else { Args::narrow(args) };
            crate::kernel::syscall::SystemCalls::call(&ctx, &mut memory, "KERNEL32.dll", &ImportName::ByName(name.into()), &args, 0).unwrap();
            [0, width, 2 * width, 3 * width].map(|at| memory.read_u32(0x2_0000 + at).unwrap())
        };
        assert_eq!(call("GetCurrentThreadStackLimits", &[0x2_0000, 0x2_0000 + width])[..2], [LOW, END], "x64 {x64}");
        // MEMORY_BASIC_INFORMATION: BaseAddress, AllocationBase, ...,
        // RegionSize; region after region up to StackBase.
        let mut at = LOW;
        while at < END {
            let info = call("VirtualQuery", &[at, 0x2_0000, if x64 { 48 } else { 28 }]);
            assert_eq!(info[..2], [at, LOW], "x64 {x64}: one allocation");
            assert_ne!(info[3], 0);
            at += info[3];
        }
        assert_eq!(at, END);
    }
}

#[test]
fn create_process_refuses_a_stack_no_address_space_holds() {
    // Measured: 7FF00000 in a 32-bit program, error 8; C0000000, 87.
    for (reserve, error) in [(0x80_0000u32, None), (0x7FF0_0000, Some(8)), (0xC000_0000, Some(87))] {
        let mut p = Program::new(&format!("stack-{reserve:x}"), true);
        p.launches();
        let mut file = crate::kernel::pe::testing::pe(false, false, &[], &[]);
        file[0x58 + 72..0x58 + 76].copy_from_slice(&reserve.to_le_bytes());
        file[0x58 + 76..0x58 + 80].copy_from_slice(&0x1000u32.to_le_bytes());
        std::fs::write(crate::win32::crt::host_path(b"C:\\deep.exe").unwrap(), file).unwrap();
        let line = p.wide(ARG, "C:\\deep.exe");
        let before = started().len();
        let made = p.call("KERNEL32.dll", "CreateProcessW", &[0, line, 0, 0, 0, 0, 0, 0, OUT + 0x100, OUT]);
        assert_eq!(made, u32::from(error.is_none()), "{reserve:#x}");
        assert_eq!(started().len() - before, made as usize);
        if let Some(error) = error {
            assert_eq!(p.ctx.shared.borrow().last_error, error, "{reserve:#x}");
        }
    }
}
