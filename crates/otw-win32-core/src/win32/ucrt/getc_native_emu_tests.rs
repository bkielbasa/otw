//! `fgetc` and `ungetc`'s machine code alone, on OTW's own x86
//! interpreter (#3030): what it answers over a window, when it goes on to
//! the call, and two threads on one stream stopped after every
//! instruction of the other.

use super::getc_native::{FGETC_X64, UNGETC_X64};
use super::getc_window::{BUFFER, CLOSED, END, WORD};
use crate::kernel::syscall::{placed, Native};
use crate::kernel::x86emu::{reg, Access, Cpu, Exit, Fault, Memory, Mode, Seg};
use crate::win32::native::CS_OWNER;

const FGETC: u64 = 0x100;
const UNGETC: u64 = 0x200;
const THUNK: u64 = 0x800;
const RETURN: u64 = 0x900;
/// Each thread's stack and information block, by its number (1 or 2).
const STACK: u64 = 0x1000;
const TEB: u64 = 0x2000;
const FILE: u32 = 0x3000;
const ROOM: u32 = 0x4000;
const END_OF_MEMORY: usize = 0x5000;
const TEXT: &[u8] = b"abcdef";
const GENERATION: u32 = 7;
/// More instructions than either function runs.
const ENOUGH: u64 = 100;

struct Flat(Vec<u8>);

impl Flat {
    fn u32_at(&self, at: u32) -> u32 {
        u32::from_le_bytes(self.0[at as usize..][..4].try_into().unwrap())
    }
    fn set_u32(&mut self, at: u32, value: u32) {
        self.0[at as usize..][..4].copy_from_slice(&value.to_le_bytes());
    }
    /// The place, with the generation checked to be as it was.
    fn place(&self) -> u32 {
        assert_eq!(self.u32_at(FILE + WORD + 4), GENERATION, "the generation is OTW's alone");
        self.u32_at(FILE + WORD)
    }
    fn set_owner(&mut self, thread: u32) {
        self.set_u32(FILE + 48 + CS_OWNER, thread);
    }
}

impl Memory for Flat {
    fn read(&mut self, address: u64, buf: &mut [u8]) -> Result<(), Fault> {
        let at = address as usize;
        let bytes = self.0.get(at..at + buf.len()).ok_or(Fault { address, access: Access::Read })?;
        buf.copy_from_slice(bytes);
        Ok(())
    }
    fn write(&mut self, address: u64, data: &[u8]) -> Result<(), Fault> {
        let at = address as usize;
        let bytes = self.0.get_mut(at..at + data.len()).ok_or(Fault { address, access: Access::Write })?;
        bytes.copy_from_slice(data);
        Ok(())
    }
    fn fetch(&mut self, address: u64, buf: &mut [u8]) -> Result<usize, Fault> {
        let at = address as usize;
        let count = buf.len().min(self.0.len().saturating_sub(at));
        if count == 0 {
            return Err(Fault { address, access: Access::Execute });
        }
        buf[..count].copy_from_slice(&self.0[at..at + count]);
        Ok(count)
    }
}

/// A stream that shows `TEXT` from its start, locked by nobody.
fn memory() -> Flat {
    let mut memory = Flat(vec![0; END_OF_MEMORY]);
    for (at, code) in [(FGETC, &FGETC_X64[..]), (UNGETC, &UNGETC_X64[..])] {
        let code: &'static [u8] = code;
        let placed = placed(Native { code, slow: true }, at, THUNK);
        memory.0[at as usize..][..placed.len()].copy_from_slice(&placed);
    }
    memory.0[THUNK as usize] = 0xF4;
    memory.0[RETURN as usize] = 0xF4;
    for thread in [1, 2] {
        memory.set_u32(TEB as u32 + thread * 0x100 + 0x48, thread);
    }
    memory.0[ROOM as usize..][..TEXT.len()].copy_from_slice(TEXT);
    memory.set_u32(FILE + BUFFER, ROOM);
    memory.set_u32(FILE + END, TEXT.len() as u32);
    memory.set_u32(FILE + WORD, 0);
    memory.set_u32(FILE + WORD + 4, GENERATION);
    memory
}

/// A thread in the middle of a function.
struct Running {
    cpu: Cpu,
    stack: u64,
    code: u64,
    args: [u64; 2],
}

/// `thread` (1 or 2) at the start of the function at `code`.
fn start(memory: &mut Flat, thread: u32, code: u64, args: [u64; 2]) -> Running {
    let stack = STACK + u64::from(thread) * 0x100;
    memory.0[stack as usize..][..8].copy_from_slice(&RETURN.to_le_bytes());
    let mut cpu = Cpu::new();
    cpu.mode = Mode::Long64;
    cpu.base[Seg::Gs as usize] = TEB + u64::from(thread) * 0x100;
    cpu.gpr[reg::ESP] = stack;
    cpu.gpr[reg::ECX] = args[0];
    cpu.gpr[reg::EDX] = args[1];
    cpu.rip = code;
    Running { cpu, stack, code, args }
}

impl Running {
    /// Runs `budget` instructions more: None while it is not over, then
    /// its answer, `Some(None)` if it went on to its system call (with
    /// the arguments as they came).
    fn go(&mut self, memory: &mut Flat, budget: u64) -> Option<Option<u64>> {
        match self.cpu.run(memory, budget) {
            Exit::Limit => return None,
            exit => assert_eq!(exit, Exit::Halt),
        }
        if self.cpu.rip & !1 == THUNK {
            // (`fgetc` has one argument: RDX is its own to change.)
            let second = if self.code == UNGETC { self.cpu.gpr[reg::EDX] } else { self.args[1] };
            assert_eq!((self.cpu.gpr[reg::ESP], self.cpu.gpr[reg::ECX], second), (self.stack, self.args[0], self.args[1]));
            return Some(None);
        }
        assert_eq!((self.cpu.rip & !1, self.cpu.gpr[reg::ESP]), (RETURN, self.stack + 8));
        Some(Some(self.cpu.gpr[reg::EAX]))
    }

    fn finish(&mut self, memory: &mut Flat) -> Option<u64> {
        self.go(memory, ENOUGH).expect("the function ends")
    }
}

fn fgetc(memory: &mut Flat, thread: u32) -> Option<u64> {
    start(memory, thread, FGETC, [u64::from(FILE), 0]).finish(memory)
}

fn ungetc(memory: &mut Flat, thread: u32, character: u64) -> Option<u64> {
    start(memory, thread, UNGETC, [character, u64::from(FILE)]).finish(memory)
}

#[test]
fn the_characters_come_in_order_and_the_end_is_the_calls() {
    let mut memory = memory();
    for (index, &byte) in TEXT.iter().enumerate() {
        assert_eq!(fgetc(&mut memory, 1), Some(u64::from(byte)));
        assert_eq!(memory.place(), index as u32 + 1);
    }
    assert_eq!(fgetc(&mut memory, 1), None, "the fill's end");
    assert_eq!(memory.place(), TEXT.len() as u32);
    // A character above 0x7F is not a negative number.
    memory.0[ROOM as usize] = 0xE9;
    memory.set_u32(FILE + WORD, 0);
    assert_eq!(fgetc(&mut memory, 1), Some(0xE9));
}

#[test]
fn a_character_goes_back_when_it_is_the_one_before_the_place() {
    let mut memory = memory();
    assert_eq!(ungetc(&mut memory, 1, u64::from(b'a')), None, "the buffer's start");
    assert_eq!(fgetc(&mut memory, 1), Some(u64::from(b'a')));
    assert_eq!(fgetc(&mut memory, 1), Some(u64::from(b'b')));
    assert_eq!(ungetc(&mut memory, 1, u64::from(b'b')), Some(u64::from(b'b')));
    assert_eq!(memory.place(), 1);
    assert_eq!(fgetc(&mut memory, 1), Some(u64::from(b'b')));
    // Another character, EOF, and values that are no characters (their
    // low byte the one before the place): the call's, nothing done.
    for character in [u64::from(b'x'), 0xFFFF_FFFF, 0x162, 0xFFFF_FF62, 0x1_0000_0062] {
        let served = ungetc(&mut memory, 1, character);
        // (The function reads ECX: the last is 'b' to it.)
        assert_eq!(served, (character == 0x1_0000_0062).then_some(u64::from(b'b')), "{character:#x}");
        memory.set_u32(FILE + WORD, 2);
    }
    // The last character of the fill, at its end.
    memory.set_u32(FILE + WORD, TEXT.len() as u32);
    assert_eq!(ungetc(&mut memory, 1, u64::from(b'f')), Some(u64::from(b'f')));
    assert_eq!(memory.place(), TEXT.len() as u32 - 1);
    assert_eq!(memory.0[ROOM as usize..][..TEXT.len()], *TEXT, "the fill is only read");
}

#[test]
fn no_stream_and_no_window_are_the_calls() {
    let mut memory = memory();
    assert_eq!(start(&mut memory, 1, FGETC, [0, 0]).finish(&mut memory), None);
    assert_eq!(start(&mut memory, 1, UNGETC, [u64::from(b'a'), 0]).finish(&mut memory), None);
    // Taken back by OTW.
    memory.set_u32(FILE + WORD, CLOSED);
    assert_eq!(fgetc(&mut memory, 1), None);
    assert_eq!(ungetc(&mut memory, 1, u64::from(b'a')), None);
    assert_eq!(memory.place(), CLOSED);
    // A `FILE` that was never shown anything: all of it 0.
    for field in [BUFFER, END, WORD, WORD + 4] {
        memory.set_u32(FILE + field, 0);
    }
    assert_eq!(fgetc(&mut memory, 1), None);
    assert_eq!(ungetc(&mut memory, 1, 0), None);
    assert_eq!(memory.u32_at(FILE + WORD), 0);
}

#[test]
fn a_stream_another_thread_has_locked_is_the_calls() {
    let mut memory = memory();
    memory.set_owner(2);
    assert_eq!(fgetc(&mut memory, 1), None);
    assert_eq!(memory.place(), 0);
    // The thread that has it reads, and gives back.
    assert_eq!(fgetc(&mut memory, 2), Some(u64::from(b'a')));
    assert_eq!(ungetc(&mut memory, 1, u64::from(b'a')), None);
    assert_eq!(ungetc(&mut memory, 2, u64::from(b'a')), Some(u64::from(b'a')));
    assert_eq!(memory.place(), 0);
    assert_eq!(memory.u32_at(FILE + 48 + CS_OWNER), 2, "the lock is only looked at");
}

/// How many instructions the function at `code` runs with `args` when
/// nothing comes between.
fn length(code: u64, args: [u64; 2], place: u32) -> u64 {
    let mut memory = memory();
    memory.set_u32(FILE + WORD, place);
    let mut running = start(&mut memory, 1, code, args);
    (1..ENOUGH).find(|_| running.go(&mut memory, 1).is_some()).expect("the function ends")
}

#[test]
fn two_threads_never_take_the_same_character_and_lose_none() {
    let steps = length(FGETC, [u64::from(FILE), 0], 0);
    let mut both = 0;
    // The first thread stops after each of its instructions; the second
    // reads a character meanwhile.
    for stop in 0..=steps {
        let mut memory = memory();
        let mut first = start(&mut memory, 1, FGETC, [u64::from(FILE), 0]);
        let early = first.go(&mut memory, stop);
        let second = fgetc(&mut memory, 2);
        let first = early.unwrap_or_else(|| first.finish(&mut memory));
        let mut taken: Vec<u64> = [first, second].into_iter().flatten().collect();
        taken.sort_unstable();
        // Each character taken once, in order from the start; a thread
        // that lost the exchange makes the call and took nothing.
        assert_eq!(taken, TEXT[..taken.len()].iter().map(|&b| u64::from(b)).collect::<Vec<_>>(), "stopped after {stop}");
        assert_eq!(memory.place(), taken.len() as u32, "stopped after {stop}");
        assert!(second.is_some(), "the thread that was not stopped is served");
        both += u32::from(taken.len() == 2);
    }
    assert!(both >= 2, "before its first instruction and after its last");
    assert!(u64::from(both) <= steps, "and one that read the word before the other moved it lost");
}

#[test]
fn a_reader_and_a_thread_that_gives_back_leave_the_place_right() {
    let steps = length(UNGETC, [u64::from(b'b'), u64::from(FILE)], 2);
    for stop in 0..=steps {
        // The place is after "ab". One thread gives 'b' back, stopped
        // after each instruction; the other reads meanwhile.
        let mut memory = memory();
        memory.set_u32(FILE + WORD, 2);
        let mut first = start(&mut memory, 1, UNGETC, [u64::from(b'b'), u64::from(FILE)]);
        let early = first.go(&mut memory, stop);
        let read = fgetc(&mut memory, 2).expect("served");
        let back = early.unwrap_or_else(|| first.finish(&mut memory));
        match (back, read) {
            // Given back first: the reader read it again.
            (Some(_), 0x62) => assert_eq!(memory.place(), 2, "stopped after {stop}"),
            // The reader first: 'c' is not 'b' (the call's), or the
            // exchange failed.
            (None, 0x63) => assert_eq!(memory.place(), 3, "stopped after {stop}"),
            // It saw 'b' before the place, then the reader took 'c', and
            // the exchange found another place: never this.
            other => panic!("stopped after {stop}: {other:?}"),
        }
    }
}

#[test]
fn a_window_taken_back_meanwhile_fails_the_exchange_wherever_the_place_is() {
    let steps = length(FGETC, [u64::from(FILE), 0], 0);
    let mut lost = 0;
    for stop in 0..=steps {
        let mut memory = memory();
        let mut reader = start(&mut memory, 1, FGETC, [u64::from(FILE), 0]);
        let early = reader.go(&mut memory, stop);
        // OTW takes the window back and shows it again where it was,
        // with other bytes (a stream moved and filled anew), as
        // `getc_window` does: the place closed, the fill, a new
        // generation, the place.
        let before = memory.u32_at(FILE + WORD);
        memory.set_u32(FILE + WORD, CLOSED);
        memory.0[ROOM as usize..][..TEXT.len()].copy_from_slice(b"uvwxyz");
        memory.set_u32(FILE + WORD + 4, GENERATION + 1);
        memory.set_u32(FILE + WORD, before);
        let answer = early.unwrap_or_else(|| reader.finish(&mut memory));
        let now = memory.u32_at(FILE + WORD);
        match answer {
            // Its exchange was done before the window was taken back: of
            // the old fill, and OTW knew.
            Some(0x61) => assert_eq!((before, now), (1, 1), "stopped after {stop}"),
            // It read the word after the window was shown: the new fill.
            Some(0x75) => assert_eq!((before, now), (0, 1), "stopped after {stop}"),
            // It read the word before: the call's, nothing taken.
            None => {
                assert_eq!((before, now), (0, 0), "stopped after {stop}");
                lost += 1;
            }
            other => panic!("stopped after {stop}: {other:?}"),
        }
    }
    assert!(lost >= 3, "the word was read before: {lost}");
}

#[test]
fn a_thread_that_stops_in_the_middle_has_done_nothing_or_all() {
    for (code, args, place) in [(FGETC, [u64::from(FILE), 0], 2u32), (UNGETC, [u64::from(b'b'), u64::from(FILE)], 2)] {
        let steps = length(code, args, place);
        let moved = if code == FGETC { place + 1 } else { place - 1 };
        for stop in 0..steps {
            // It never runs again (ended, or killed).
            let mut memory = memory();
            memory.set_u32(FILE + WORD, place);
            let mut stopped = start(&mut memory, 1, code, args);
            let before = memory.0.clone();
            assert!(stopped.go(&mut memory, stop).is_none());
            let now = memory.place();
            assert!(now == place || now == moved, "{now}");
            // Nothing but the place changed, the stack and the lock
            // neither: the other thread reads the character that is next.
            let mut but_for_the_place = memory.0.clone();
            but_for_the_place[(FILE + WORD) as usize..][..4].copy_from_slice(&place.to_le_bytes());
            assert!(but_for_the_place == before, "stopped after {stop}");
            assert_eq!(fgetc(&mut memory, 2), Some(u64::from(TEXT[now as usize])));
        }
    }
}
