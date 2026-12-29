//! Code a program writes through one mapping of its memory and runs
//! through another, without FlushInstructionCache (#2739): an x86
//! processor sees the store, so the engine must (vendor/
//! unicorn-engine-sys/OTW.md). CoreCLR writes a jump stub so, where a
//! freed method was that had run: ILSpy ran the freed method's end, a
//! `ret`, and went on at address 0.

use super::*;
use unicorn_engine::{Arch, Mode, RegisterX86 as Reg};

/// Where the memory is run, where it is written, the code that writes, and
/// where all code goes on to and is stopped.
const RX: u64 = 0x6074_0000;
const RW: u64 = 0x4100_0000;
const WRITER: u64 = 0x40_0000;
const STOP: u64 = WRITER + PAGE;
const PAGE: u64 = 0x1000;

struct Cpu {
    space: Arc<AddressSpace>,
    uc: Unicorn<'static, ()>,
    cursor: Cursor,
}

impl Cpu {
    fn new() -> Self {
        let space = AddressSpace::new();
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_64).unwrap();
        let cursor = space.attach(&mut uc);
        let mut cpu = Self { space, uc, cursor };
        cpu.map(WRITER, 2 * PAGE, &SharedMemory::new(2 * PAGE as usize).unwrap(), 0);
        cpu
    }

    /// One with `size` bytes mapped at RX and at RW, in either order.
    fn twice(size: u64, run_first: bool) -> Self {
        let mut cpu = Self::new();
        let memory = SharedMemory::new(size as usize).unwrap();
        for at in if run_first { [RX, RW] } else { [RW, RX] } {
            cpu.map(at, size, &memory, 0);
        }
        cpu
    }

    fn map(&mut self, at: u64, size: u64, memory: &Arc<SharedMemory>, offset: usize) {
        assert!(self.space.map_memory(&mut self.uc, &mut self.cursor, at, size, memory.clone(), offset));
    }

    /// `mov eax, value` at `at`, then on to STOP, put there by the host
    /// before anything ran.
    fn put(&mut self, at: u64, value: u8) {
        let mut code = vec![0xB8, value, 0, 0, 0, 0xE9];
        code.extend((STOP.wrapping_sub(at + 10) as u32).to_le_bytes());
        self.uc.mem_write(at, &code).unwrap();
    }

    /// Run the code at `at`: EAX.
    fn run(&mut self, at: u64) -> u64 {
        self.uc.emu_start(at, STOP, 0, 0).unwrap();
        self.uc.reg_read(Reg::RAX).unwrap()
    }

    /// The program stores `value` at `at` with `store`, an instruction that
    /// writes AL at [RDI].
    fn store_with(&mut self, store: &[u8], at: u64, value: u8) {
        let mut code = store.to_vec();
        code.push(0xE9);
        code.extend((PAGE as u32 - store.len() as u32 - 5).to_le_bytes());
        self.uc.mem_write(WRITER, &code).unwrap();
        self.uc.reg_write(Reg::RDI, at).unwrap();
        self.uc.reg_write(Reg::RAX, value.into()).unwrap();
        self.uc.emu_start(WRITER, STOP, 0, 0).unwrap();
    }

    /// `mov [rdi], al`.
    fn store(&mut self, at: u64, value: u8) {
        self.store_with(&[0x88, 0x07], at, value);
    }

    fn slow_writes(&self) -> u64 {
        extern "C" {
            fn otw_slow_writes(uc: *mut ::std::ffi::c_void) -> u64;
        }
        // SAFETY: the engine is alive, and the function only reads a count.
        unsafe { otw_slow_writes(self.uc.get_handle() as *mut ::std::ffi::c_void) }
    }
}

#[test]
fn code_stored_through_another_mapping_runs_without_a_flush() {
    for run_first in [true, false] {
        let mut cpu = Cpu::twice(2 * PAGE, run_first);
        cpu.put(RX, 1);
        assert_eq!(cpu.run(RX), 1);
        // Again and again: each time it ran anew, the stores to the other
        // mapping, let through by then, are looked at again.
        for value in 2..6 {
            cpu.store(RW + 1, value);
            assert_eq!(cpu.run(RX), value.into(), "mapped to run first: {run_first}");
        }
    }
}

#[test]
fn a_page_stored_to_before_its_code_ran_is_looked_at_once_it_has() {
    let mut cpu = Cpu::twice(2 * PAGE, true);
    cpu.put(RX, 1);
    // No code of it translated yet: such stores go straight through.
    cpu.store(RW + 0x800, 9);
    cpu.store(RW + 0x801, 9);
    assert_eq!(cpu.run(RX), 1);
    cpu.store(RW + 1, 2);
    assert_eq!(cpu.run(RX), 2);
}

#[test]
fn an_exchange_through_another_mapping_changes_the_code_too() {
    let mut cpu = Cpu::twice(2 * PAGE, true);
    cpu.put(RX, 1);
    assert_eq!(cpu.run(RX), 1);
    cpu.store_with(&[0x86, 0x07], RW + 1, 2); // xchg [rdi], al
    assert_eq!(cpu.run(RX), 2);
}

#[test]
fn code_across_two_pages_is_found_from_either() {
    // `mov eax, imm32` with its last two bytes in the second page.
    let at = PAGE - 3;
    let mut cpu = Cpu::twice(3 * PAGE, true);
    cpu.put(RX + at, 1);
    assert_eq!(cpu.run(RX + at), 1);
    cpu.store(RW + at + 1, 2);
    assert_eq!(cpu.run(RX + at), 2, "its first page");
    cpu.store(RW + at + 4, 1);
    assert_eq!(cpu.run(RX + at), 0x0100_0002, "its second page");
}

#[test]
fn views_of_parts_of_the_memory_are_told_apart() {
    // A section with a view of all of it to run, and two of a part each to
    // write, one of them starting inside the other.
    let mut cpu = Cpu::new();
    let section = SharedMemory::new(8 * PAGE as usize).unwrap();
    let (wide, narrow) = (RW, RW + 0x10_0000);
    cpu.map(wide, 4 * PAGE, &section, 2 * PAGE as usize);
    cpu.map(RX, 8 * PAGE, &section, 0);
    cpu.map(narrow, PAGE, &section, 4 * PAGE as usize);
    for page in 0..6 {
        cpu.put(RX + page * PAGE, 1);
        assert_eq!(cpu.run(RX + page * PAGE), 1);
    }
    cpu.store(wide + 1, 2);
    cpu.store(narrow + 1, 3);
    cpu.store(wide + 3 * PAGE + 1, 4);
    let found: Vec<u64> = (0..6).map(|page| cpu.run(RX + page * PAGE)).collect();
    assert_eq!(found, [1, 1, 2, 1, 3, 4]);
    // The narrow view gone and another there: the wide one still reaches
    // what both had.
    assert!(cpu.space.unmap(&mut cpu.uc, &mut cpu.cursor, narrow, PAGE));
    cpu.map(narrow, PAGE, &section, 5 * PAGE as usize);
    cpu.store(wide + 2 * PAGE + 1, 5);
    cpu.store(narrow + 1, 6);
    let found: Vec<u64> = (0..6).map(|page| cpu.run(RX + page * PAGE)).collect();
    assert_eq!(found, [1, 1, 2, 1, 5, 6]);
}

#[test]
fn code_that_changes_what_follows_it_through_another_mapping_runs_the_change() {
    let mut cpu = Cpu::twice(2 * PAGE, true);
    // `mov byte [rdi], 3`, then `mov eax, 2` in the same block, whose
    // immediate it is.
    cpu.uc.mem_write(RX, &[0xC6, 0x07, 3]).unwrap();
    cpu.put(RX + 3, 2);
    cpu.uc.reg_write(Reg::RDI, RW + 4).unwrap();
    assert_eq!(cpu.run(RX), 3);
}

#[test]
fn stores_near_no_code_stay_fast() {
    let mut cpu = Cpu::twice(4 * PAGE, true);
    cpu.put(RX, 1);
    assert_eq!(cpu.run(RX), 1);
    // The first store to a page is looked at, the later ones are not. (A
    // `mov [rdi], al` for each run of the writer.)
    cpu.store(RW + 2 * PAGE, 1);
    let before = cpu.slow_writes();
    for value in 0..50 {
        cpu.store(RW + 2 * PAGE + 8, value);
    }
    assert_eq!(cpu.slow_writes(), before);
    // To the page with the code each one is, while it has some.
    cpu.store(RW + 0x800, 1);
    cpu.store(RW + 0x808, 1);
    assert_eq!(cpu.slow_writes(), before + 2);
    assert_eq!(cpu.run(RX), 1);
}
