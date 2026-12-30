//! `malloc`, `free` and `calloc`'s machine code on OTW's own x86
//! interpreter, which runs an x64 program on an ARM64 machine (#3028):
//! the same answers and the same memory as on a processor.

use super::{CALLOC_X64, FREE_X64, MALLOC_X64};
use crate::kernel::syscall::{placed, Native};
use crate::kernel::x86emu::{reg, Access, Cpu, Exit, Fault, Memory, Mode, Seg};
use crate::win32::{POOL_CLASSES_AT, POOL_CLASS_BYTES, POOL_TEB_CACHE};

const CODE: u64 = 0x100;
const THUNK: u64 = 0x800;
const RETURN: u64 = 0x900;
const STACK: u64 = 0x1F00;
const TEB: u64 = 0x2000;
const PAGE: u32 = 0x5000;
const DIRECTORY: u32 = 0x7000;
const TABLE: u32 = 0x8000;
const BLOCKS: u32 = 0x20000;
const END: usize = 0x30000;

struct Flat(Vec<u8>);

impl Flat {
    fn u32_at(&self, at: u32) -> u32 {
        u32::from_le_bytes(self.0[at as usize..][..4].try_into().unwrap())
    }
    fn set_u32(&mut self, at: u32, value: u32) {
        self.0[at as usize..][..4].copy_from_slice(&value.to_le_bytes());
    }
    /// What the table says of `block`.
    fn state(&self, block: u32) -> u16 {
        let at = (TABLE + (block >> 4) * 2) as usize;
        u16::from_le_bytes([self.0[at], self.0[at + 1]])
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

/// A thread whose list for 64 bytes holds two blocks.
fn memory() -> Flat {
    let mut memory = Flat(vec![0; END]);
    memory.0[THUNK as usize] = 0xF4;
    memory.0[RETURN as usize] = 0xF4;
    memory.set_u32(TEB as u32 + POOL_TEB_CACHE, PAGE);
    memory.set_u32(PAGE, DIRECTORY);
    memory.set_u32(DIRECTORY, TABLE);
    let list = PAGE + POOL_CLASSES_AT + 3 * POOL_CLASS_BYTES;
    for (index, value) in [2, BLOCKS, BLOCKS + 64].into_iter().enumerate() {
        memory.set_u32(list + 4 * index as u32, value);
    }
    memory
}

fn count(memory: &Flat) -> u32 {
    memory.u32_at(PAGE + POOL_CLASSES_AT + 3 * POOL_CLASS_BYTES)
}

/// Runs `code` with two arguments: its result, or None if it went on to
/// its system call (with the arguments as they came).
fn run(memory: &mut Flat, code: &'static [u8], args: [u64; 2]) -> Option<u64> {
    let placed = placed(Native { code, slow: true }, CODE, THUNK);
    memory.0[CODE as usize..][..placed.len()].copy_from_slice(&placed);
    memory.0[STACK as usize..][..8].copy_from_slice(&RETURN.to_le_bytes());
    let mut cpu = Cpu::new();
    cpu.mode = Mode::Long64;
    cpu.base[Seg::Gs as usize] = TEB;
    cpu.gpr[reg::ESP] = STACK;
    cpu.gpr[reg::ECX] = args[0];
    cpu.gpr[reg::EDX] = args[1];
    cpu.rip = CODE;
    assert_eq!(cpu.run(memory, 10_000), Exit::Halt);
    if cpu.rip & !1 == THUNK {
        assert_eq!((cpu.gpr[reg::ESP], cpu.gpr[reg::ECX]), (STACK, args[0]));
        if code == &CALLOC_X64[..] {
            assert_eq!(cpu.gpr[reg::EDX], args[1]);
        }
        return None;
    }
    assert_eq!((cpu.rip & !1, cpu.gpr[reg::ESP]), (RETURN, STACK + 8));
    Some(cpu.gpr[reg::EAX])
}

#[test]
fn the_interpreter_takes_a_block_and_gives_it_back() {
    let mut memory = memory();
    let block = BLOCKS + 64;
    assert_eq!(run(&mut memory, &MALLOC_X64, [50, 0]), Some(u64::from(block)));
    assert_eq!((count(&memory), memory.state(block)), (1, 51));
    // Freed: on the list again, and no block the program has. A second
    // free, a pointer into it and one above 4 GiB are the call's.
    assert!(run(&mut memory, &FREE_X64, [u64::from(block), 0]).is_some());
    assert_eq!((count(&memory), memory.state(block)), (2, 0));
    for pointer in [u64::from(block), u64::from(block) + 8, u64::from(block) | 1 << 32] {
        assert_eq!(run(&mut memory, &FREE_X64, [pointer, 0]), None, "{pointer:#x}");
    }
    assert_eq!(count(&memory), 2);
    assert!(run(&mut memory, &FREE_X64, [0, 0]).is_some(), "free(NULL)");
    // calloc: the same block, all 64 bytes of it zeroed.
    memory.0[block as usize..][..64].fill(0xEE);
    assert_eq!(run(&mut memory, &CALLOC_X64, [7, 7]), Some(u64::from(block)));
    assert_eq!((count(&memory), memory.state(block)), (1, 50));
    assert!(memory.0[block as usize..][..64].iter().all(|&b| b == 0));
    assert_eq!(memory.0[block as usize + 64], 0, "and nothing after it");
    // The last one, then an empty list: the call's. So are a size of 0,
    // one too big and a product that does not fit.
    assert_eq!(run(&mut memory, &MALLOC_X64, [64, 0]), Some(u64::from(BLOCKS)));
    assert_eq!(run(&mut memory, &MALLOC_X64, [64, 0]), None);
    assert_eq!(run(&mut memory, &MALLOC_X64, [0, 0]), None);
    assert_eq!(run(&mut memory, &MALLOC_X64, [513, 0]), None);
    assert_eq!(run(&mut memory, &CALLOC_X64, [1 << 62, 8]), None);
    // A thread without lists yet.
    memory.set_u32(TEB as u32 + POOL_TEB_CACHE, 0);
    assert_eq!(run(&mut memory, &MALLOC_X64, [64, 0]), None);
    assert_eq!(run(&mut memory, &FREE_X64, [u64::from(block), 0]), None);
}
