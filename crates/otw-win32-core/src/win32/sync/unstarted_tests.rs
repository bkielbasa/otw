//! A thread created suspended, read and changed before it runs, against
//! what Windows printed (`cont2348.c`, section `suspended`, #2348).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::memory::{GuestMemoryAt, Registers, Resume};
use crate::win32::nt6::{set_thread_context, thread_context};

const WINDOWS: &str = include_str!("../testdata/cont2348-windows.txt");
/// Thread ids of this file's own: they are system-wide.
const FIRST_THREAD: u32 = 0x2348_2000;
const ROUTINE: u32 = 0x40_1000;
const OTHER: u32 = 0x40_2000;
const CONTEXT: u64 = 0x2000;
const LIVE_SP: u64 = 0x9000;

/// The number after `name` in Windows' line starting with `line`.
fn windows(x64: bool, line: &str, name: &str) -> u64 {
    let section = WINDOWS.split(if x64 { "[x64]\n" } else { "[x86]\n" }).nth(1).unwrap().split("\n[").next().unwrap();
    let rest = section.lines().find_map(|text| text.strip_prefix(line)).unwrap();
    u64::from_str_radix(rest.split(&format!("{name} ")).nth(1).unwrap().split(' ').next().unwrap(), 16).unwrap()
}

/// The process's memory, as its first thread (or the new one) sees it.
struct Process {
    bytes: Vec<u8>,
    x64: bool,
    thread: u32,
    resume: Option<Resume>,
    full: Option<FullRegisters>,
}

impl GuestMemory for Process {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.bytes.get(va as usize..va as usize + len).map(<[u8]>::to_vec)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.bytes.get_mut(va as usize..va as usize + bytes.len())?.copy_from_slice(bytes);
        Some(())
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        if self.x64 { 8 } else { 4 }
    }
    fn current_thread(&self) -> u32 {
        self.thread
    }
    fn registers(&mut self) -> Option<Registers> {
        Some(Registers { esp: LIVE_SP as u32, ..Default::default() })
    }
    fn full_registers(&mut self) -> Option<FullRegisters> {
        let mut full = FullRegisters { eflags: 0x202, ..Default::default() };
        full.gpr[4] = LIVE_SP;
        Some(full)
    }
    fn request_resume(&mut self, resume: Resume) {
        self.resume = Some(resume);
    }
    fn request_resume_full(&mut self, full: FullRegisters) {
        self.full = Some(full);
    }
}

/// Offsets in a CONTEXT and the size of a register there.
struct Places {
    flags: u64,
    routine: u64,
    parameter: u64,
    pc: u64,
    eflags: u64,
    dr0: u64,
    size: u64,
    all: u32,
}

fn places(x64: bool) -> Places {
    if x64 {
        Places { flags: 0x30, routine: 0x80, parameter: 0x88, pc: 0xF8, eflags: 0x44, dr0: 0x48, size: 8, all: 0x10_0013 }
    } else {
        Places { flags: 0, routine: 0xB0, parameter: 0xA4, pc: 0xB8, eflags: 0xC0, dr0: 4, size: 4, all: 0x1_0013 }
    }
}

impl Process {
    fn word(&mut self, at: u64) -> u64 {
        if self.x64 { self.read_u64_at(at) } else { self.read_u32_at(at).map(u64::from) }.unwrap()
    }
    fn put(&mut self, at: u64, value: u64) {
        let bytes = value.to_le_bytes();
        self.write_bytes(at as u32, &bytes[..if self.x64 { 8 } else { 4 }]).unwrap();
    }
}

/// Thread `id` as CreateThread(CREATE_SUSPENDED) leaves it, to run
/// ROUTINE(7), and its context read into [`CONTEXT`].
fn created(x64: bool, id: u32) -> (ApiContext, Process) {
    let ctx = ApiContext::default();
    let mut memory = Process { bytes: vec![0; 0x1_0000], x64, thread: 1, resume: None, full: None };
    crate::kernel::suspend::suspend(id);
    note(&ctx, id, ROUTINE, 7);
    memory.write_u32_at(CONTEXT + places(x64).flags, places(x64).all).unwrap();
    assert!(thread_context(&ctx, &mut memory, id, CONTEXT), "read, x64 {x64}");
    (ctx, memory)
}

fn done(id: u32) {
    crate::kernel::suspend::forget(id);
    crate::kernel::debugregs::forget(id);
}

#[test]
fn its_context_has_the_routine_and_the_argument() {
    for x64 in [false, true] {
        let id = FIRST_THREAD + u32::from(x64);
        let (_ctx, mut memory) = created(x64, id);
        let at = places(x64);
        assert_eq!(memory.word(CONTEXT + at.routine), ROUTINE.into());
        assert_eq!(memory.word(CONTEXT + at.parameter), windows(x64, "same: get", "argument"));
        assert_eq!(u64::from(memory.read_u32_at(CONTEXT + at.eflags).unwrap()), windows(x64, "same: get", "flags"));
        done(id);
    }
}

#[test]
fn set_as_it_was_it_starts_as_it_was() {
    for x64 in [false, true] {
        let id = FIRST_THREAD + 0x10 + u32::from(x64);
        let (ctx, mut memory) = created(x64, id);
        assert!(set_thread_context(&ctx, &mut memory, id, CONTEXT));
        assert_eq!(windows(x64, "same: set 1", "error"), 0);
        assert_eq!(start(&ctx, &mut memory, id, ROUTINE, 7), Start::Routine(ROUTINE, 7));
        // It runs now: no first context is left to read or set.
        assert!(!is(&ctx, id) && registers(&ctx, &mut memory, id).is_none());
        done(id);
    }
}

#[test]
fn a_routine_or_argument_set_is_the_one_it_starts_with() {
    for x64 in [false, true] {
        let at = places(x64);
        // (The probe's other routine exits with 2; its argument 7 made 9
        // gives 109 where 107 was.)
        assert_eq!((windows(x64, "entry: wait", "exit"), windows(x64, "argument: wait", "ran")), (2, 0x109));
        for (which, place, value, expected) in [
            (0, at.routine, u64::from(OTHER), Start::Routine(OTHER, 7)),
            (1, at.parameter, 9, Start::Routine(ROUTINE, 9)),
        ] {
            let id = FIRST_THREAD + 0x20 + 2 * which + u32::from(x64);
            let (ctx, mut memory) = created(x64, id);
            memory.put(CONTEXT + place, value);
            assert!(set_thread_context(&ctx, &mut memory, id, CONTEXT));
            memory.put(CONTEXT + place, 0);
            assert!(thread_context(&ctx, &mut memory, id, CONTEXT));
            assert_eq!(memory.word(CONTEXT + place), value, "read back, x64 {x64}");
            assert_eq!(start(&ctx, &mut memory, id, ROUTINE, 7), expected, "x64 {x64}");
            done(id);
        }
    }
}

#[test]
fn a_breakpoint_set_in_it_is_the_threads() {
    for x64 in [false, true] {
        let id = FIRST_THREAD + 0x30 + u32::from(x64);
        let (ctx, mut memory) = created(x64, id);
        let at = places(x64);
        for (index, value) in [(0, u64::from(ROUTINE) + 2), (1, windows(x64, "debug get", "dr1")), (5, 1)] {
            memory.put(CONTEXT + at.dr0 + at.size * index, value);
        }
        assert!(set_thread_context(&ctx, &mut memory, id, CONTEXT));
        for index in 0..6 {
            memory.put(CONTEXT + at.dr0 + at.size * index, 0xFF);
        }
        assert!(thread_context(&ctx, &mut memory, id, CONTEXT));
        let read = [0, 1, 4, 5].map(|index| memory.word(CONTEXT + at.dr0 + at.size * index));
        let kept = |name: &str| windows(x64, "debug get", name);
        assert_eq!(read, [u64::from(ROUTINE) + 2, kept("dr1"), kept("dr6"), kept("dr7")], "x64 {x64}");
        assert_eq!(crate::kernel::debugregs::execute_hit(id, u64::from(ROUTINE) + 2).map(|(bits, _)| bits), Some(1));
        done(id);
    }
}

#[test]
fn a_program_counter_set_is_where_it_starts_on_its_own_stack() {
    for x64 in [false, true] {
        let id = FIRST_THREAD + 0x40 + u32::from(x64);
        let (ctx, mut memory) = created(x64, id);
        memory.put(CONTEXT + places(x64).pc, OTHER.into());
        assert!(set_thread_context(&ctx, &mut memory, id, CONTEXT));
        let Start::Registers(full) = start(&ctx, &mut memory, id, ROUTINE, 7) else { panic!("x64 {x64}") };
        go(&mut memory, *full);
        if x64 {
            let full = memory.full.unwrap();
            assert_eq!((full.rip, full.gpr[4], full.gpr[1], full.gpr[2]), (OTHER.into(), LIVE_SP, ROUTINE.into(), 7));
        } else {
            let resume = memory.resume.unwrap();
            assert_eq!((resume.eip, resume.esp, resume.regs), (OTHER, LIVE_SP as u32, Some([ROUTINE, 7, 0, 0, 0, 0])));
        }
        done(id);
    }
}
